use chrono::{DateTime, FixedOffset, Local, NaiveDate, Timelike, Utc};
mod auth;
mod quote;
mod signal;

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

const TAX_PERCENT: i128 = 15; // long-term capital gains estimate
const MOCK_BASIS_PER_SOLD_SHARE_CENTS: i64 = 14_248;

// Samples immediately at startup; Signal is disabled unless --send-signal is supplied.
// Poll every 1.5 hours (10 seconds with --debug), with three opportunities including startup.
// Only actual times in [07:00, 16:00) fixed PST (UTC-08:00) are sampled.
// Late starts may log fewer than three samples;
// there is no catch-up or waiting for the next day's window.
// Appends UTC RFC3339 timestamps and (per-share price, tax for max_shares),
// both in USD cents, to prices.log in the current directory; flushes each line.
fn main() -> anyhow::Result<()> {
    let options = signal::parse_args(std::env::args().skip(1))?;
    if options.help {
        println!(
            "Usage: move-maker [--send-signal] [--debug] | --etrade\nDefault: mock polling only, no Signal connections.\n--send-signal  Send each recorded sample via loopback TCP JSON-RPC; requires settings.json.\n--debug        Poll at startup, +10s and +20s instead of +90m and +180m; PST window still applies.\n--etrade       Print one live AVGO quote and sale estimate; no polling or Signal.\n-h, --help     Show this help and exit."
        );
        return Ok(());
    }
    let settings_path = Path::new("settings.json");
    if options.etrade {
        let config = signal::Config::load(settings_path, false)?;
        return quote::run(config.shares / 2);
    }
    let deadline = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
    if deadline_has_passed(Local::now().date_naive(), deadline) {
        println!("[poll] Deadline {deadline} has passed; exiting without polling or sending.");
        return Ok(());
    }
    let interval = options.poll_interval();
    println!(
        "[poll] Three sample opportunities including startup; interval={} seconds.",
        interval.as_secs()
    );
    let security = "AVGO";
    let config = signal::Config::load(settings_path, options.send_signal)?;
    let max_shares = config.shares / 2;
    // VMware November 2023 historical price: https://www.digrin.com/stocks/detail/VMW/price
    // shortcut: $142.48 per sold AVGO share is a mock, not a merger/split conversion;
    // replace with actual allocated basis before using this estimate for taxes.
    let sold_cost_amounts_cents = [i64::from(max_shares) * MOCK_BASIS_PER_SOLD_SHARE_CENTS];
    // Alternatively list transaction cost amounts allocated ONLY to these sold shares.
    let signal = if let Some((sender, recipient)) = config.phones {
        let client = signal::connect("127.0.0.1:7583", &sender, Duration::from_secs(5))
            .inspect_err(|error| println!("[signal] ERROR: {error}"))?;
        Some((client, recipient))
    } else {
        println!("[signal] Disabled: local polling only; use --send-signal to enable sending.");
        None
    };
    poll_prices(
        Path::new("prices.log"),
        security,
        max_shares,
        &sold_cost_amounts_cents,
        interval,
        Utc::now,
        |value, basis, tax| match &signal {
            Some((signal, recipient)) => signal
                .send(recipient, signal::message(value, basis, tax))
                .inspect_err(|error| println!("[signal] ERROR: {error}")),
            None => Ok(()),
        },
    )?;
    Ok(())
}

fn deadline_has_passed(today: NaiveDate, deadline: NaiveDate) -> bool {
    today > deadline
}

fn in_polling_window(timestamp: DateTime<Utc>) -> bool {
    let hour = timestamp
        .with_timezone(&FixedOffset::west_opt(8 * 60 * 60).unwrap())
        .hour();
    (7..16).contains(&hour)
}

fn poll_prices(
    log_path: &Path,
    security: &str,
    max_shares: i32,
    sold_cost_amounts_cents: &[i64],
    interval: Duration,
    mut now: impl FnMut() -> DateTime<Utc>,
    mut record: impl FnMut(i128, i128, i128) -> io::Result<()>,
) -> io::Result<()> {
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)?;
    let sold_basis_cents = sold_cost_amounts_cents
        .iter()
        .map(|&cost| i128::from(cost))
        .sum();
    let start = Instant::now();
    for opportunity in 0..=2 {
        // Anchor waits to the start so logging time does not extend the run.
        let wait = (interval * opportunity).saturating_sub(start.elapsed());
        if !wait.is_zero() {
            println!(
                "[poll] Waiting {:.1} seconds for sample {} of 3.",
                wait.as_secs_f64(),
                opportunity + 1
            );
        }
        thread::sleep(wait);
        let timestamp = now();
        println!("[poll] Sample {} of 3 at {timestamp}.", opportunity + 1);
        if !in_polling_window(timestamp) {
            println!("[poll] Skipped: outside 07:00–16:00 fixed PST (UTC-08:00); no message sent.");
            continue;
        }
        let (timestamp, price_cents) = mock_price(security, timestamp);
        let (sale_value_cents, tax_owed_cents) =
            sale_value_and_tax_cents(max_shares, price_cents, sold_cost_amounts_cents);
        writeln!(
            log,
            "{} (price_usd_cents={}, tax_usd_cents={})",
            timestamp.to_rfc3339(),
            price_cents,
            tax_owed_cents
        )?;
        log.flush()?;
        println!(
            "Broadcom (AVGO) price: {}",
            format_cents(i128::from(price_cents))
        );
        println!(
            "{}",
            sale_summary(sale_value_cents, sold_basis_cents, tax_owed_cents)
        );
        record(sale_value_cents, sold_basis_cents, tax_owed_cents)?;
    }
    println!("[poll] Completed all three sample opportunities.");
    Ok(())
}

/// Returns `(timestamp, price_usd_cents)` with an inclusive $300.00–$400.00 range.
/// Echoes the supplied timestamp unchanged; accepts any symbol without validation.
fn mock_price(_symbol: &str, timestamp: DateTime<Utc>) -> (DateTime<Utc>, i64) {
    (timestamp, fastrand::i64(30_000..=40_000))
}

/// All money is USD cents. Each basis entry is a total cost allocated to shares
/// in this sale, NOT a per-share price or the basis of unsold holdings.
/// Pass &[TOTAL_SOLD_BASIS_CENTS] for a constant, or &[] for zero basis.
fn sale_value_and_tax_cents(
    max_shares: i32,
    price_cents: i64,
    sold_cost_amounts_cents: &[i64],
) -> (i128, i128) {
    assert!(max_shares >= 0, "shares must be nonnegative");
    assert!(price_cents >= 0, "price must be nonnegative");
    assert!(
        sold_cost_amounts_cents.iter().all(|&cost| cost >= 0),
        "basis must be nonnegative"
    );
    let sale_value_cents = i128::from(max_shares) * i128::from(price_cents);
    let sold_basis_cents: i128 = sold_cost_amounts_cents
        .iter()
        .map(|&cost| i128::from(cost))
        .sum();
    let taxable_gain_cents = (sale_value_cents - sold_basis_cents).max(0);
    // Round once after aggregating basis, to nearest cent with half cents up.
    let tax_owed_cents = (taxable_gain_cents * TAX_PERCENT + 50) / 100;
    (sale_value_cents, tax_owed_cents)
}

fn format_cents(cents: i128) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let magnitude = cents.unsigned_abs();
    format!("{sign}${}.{:02}", magnitude / 100, magnitude % 100)
}

fn sale_summary(value_cents: i128, basis_cents: i128, tax_cents: i128) -> String {
    let profit_cents = value_cents - basis_cents - tax_cents;
    format!(
        "Broadcom (AVGO) profit: {}; value: {}; tax: -{}",
        format_cents(profit_cents),
        format_cents(value_cents),
        format_cents(tax_cents)
    )
}

#[cfg(test)]
mod tests {
    use super::{
        TAX_PERCENT, deadline_has_passed, format_cents, in_polling_window, mock_price, poll_prices,
        sale_summary, sale_value_and_tax_cents,
    };
    use chrono::{DateTime, NaiveDate, Utc};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    // Independent rounding reference for the small monetary fixtures below.
    fn expected_tax_cents(gain_cents: i128) -> i128 {
        (gain_cents.max(0) as f64 * TAX_PERCENT as f64 / 100.0).round() as i128
    }

    struct TempLog(PathBuf);

    impl TempLog {
        fn new() -> Self {
            let directory = std::env::temp_dir().join(format!(
                "move-maker-{}-{}",
                std::process::id(),
                fastrand::u64(..)
            ));
            fs::create_dir(&directory).unwrap();
            Self(directory.join("prices.log"))
        }
    }

    impl Drop for TempLog {
        fn drop(&mut self) {
            fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn deadline_only_expires_after_the_deadline_date() {
        let deadline = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        for (date, expected) in [
            ("2026-12-29", false),
            ("2026-12-30", false),
            ("2026-12-31", true),
            ("2027-01-01", true),
        ] {
            assert_eq!(
                deadline_has_passed(date.parse().unwrap(), deadline),
                expected
            );
        }
    }

    #[test]
    fn polling_at_startup_and_twice_at_one_second_intervals() {
        let log = TempLog::new();
        let start = Instant::now();
        let mut calls = 0;
        let mut timestamps = Vec::new();
        let sold_cost_amounts_cents = [1500 * 14_248];
        poll_prices(
            &log.0,
            "AVGO",
            1500,
            &sold_cost_amounts_cents,
            Duration::from_secs(1),
            || {
                calls += 1;
                let elapsed = start.elapsed();
                assert!(elapsed >= Duration::from_secs(calls - 1));
                if calls == 1 {
                    assert!(
                        elapsed < Duration::from_secs(1),
                        "startup sample was delayed"
                    );
                }
                // Previous samples must already be visible before the next poll.
                assert_eq!(
                    fs::read_to_string(&log.0).unwrap().lines().count(),
                    (calls - 1) as usize
                );
                let timestamp = "2026-06-01T17:00:00Z".parse::<DateTime<Utc>>().unwrap()
                    + chrono::Duration::seconds((calls - 1) as i64);
                timestamps.push(timestamp);
                timestamp
            },
            |_, _, _| Ok(()),
        )
        .unwrap();
        let elapsed = start.elapsed();
        eprintln!("startup sample and two real one-second intervals took {elapsed:?}");
        assert!(elapsed >= Duration::from_secs(2));
        assert_eq!(calls, 3);
        let contents = fs::read_to_string(&log.0).unwrap();
        let lines: Vec<_> = contents.lines().collect();
        assert_eq!(lines.len(), 3);
        for (line, expected_timestamp) in lines.iter().zip(timestamps) {
            let (timestamp, tuple) = line.split_once(" (price_usd_cents=").unwrap();
            assert_eq!(
                timestamp.parse::<DateTime<Utc>>().unwrap(),
                expected_timestamp
            );
            let (price, tax) = tuple
                .strip_suffix(')')
                .unwrap()
                .split_once(", tax_usd_cents=")
                .unwrap();
            let price: i64 = price.parse().unwrap();
            let tax: i128 = tax.parse().unwrap();
            assert!((30_000..=40_000).contains(&price));
            assert_eq!(
                tax,
                sale_value_and_tax_cents(1500, price, &sold_cost_amounts_cents).1
            );
            let gain_cents = i128::from(price) * 1500 - i128::from(sold_cost_amounts_cents[0]);
            assert_eq!(tax, expected_tax_cents(gain_cents));
        }
    }

    #[test]
    fn fixed_pst_window_boundaries_and_utc_rollover() {
        for (timestamp, expected) in [
            ("2026-01-01T14:59:59Z", false),
            ("2026-01-01T15:00:00Z", true),
            ("2026-01-01T23:59:59Z", true),
            ("2026-01-02T00:00:00Z", false),
            ("2026-01-02T07:59:59Z", false),
            ("2026-07-01T14:59:59Z", false),
            ("2026-07-01T15:00:00Z", true),
            ("2026-07-02T00:00:00Z", false),
        ] {
            assert_eq!(
                in_polling_window(timestamp.parse().unwrap()),
                expected,
                "{timestamp}"
            );
        }
    }

    #[test]
    fn polling_appends_and_skips_out_of_window_opportunities() {
        let log = TempLog::new();
        fs::write(&log.0, "existing history\n").unwrap();
        let mut calls = 0;
        poll_prices(
            &log.0,
            "AVGO",
            1500,
            &[],
            Duration::ZERO,
            || {
                calls += 1;
                if calls == 1 {
                    "2026-01-01T23:59:59Z"
                } else {
                    "2026-01-02T00:00:00Z"
                }
                .parse()
                .unwrap()
            },
            |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(calls, 3);
        let contents = fs::read_to_string(&log.0).unwrap();
        assert!(
            contents.starts_with("existing history\n2026-01-01T23:59:59+00:00 (price_usd_cents=")
        );
        assert_eq!(contents.lines().count(), 2);
        poll_prices(
            &log.0,
            "AVGO",
            1500,
            &[],
            Duration::ZERO,
            || "2026-01-02T01:00:00Z".parse().unwrap(),
            |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&log.0).unwrap(), contents);
    }

    #[test]
    fn polling_propagates_open_errors() {
        let log = TempLog::new();
        assert!(
            poll_prices(
                log.0.parent().unwrap(),
                "AVGO",
                1500,
                &[],
                Duration::ZERO,
                || { panic!("must not poll after failing to open the log") },
                |_, _, _| panic!("must not send after a log I/O error")
            )
            .is_err()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn polling_propagates_write_errors() {
        assert!(
            poll_prices(
                std::path::Path::new("/dev/full"),
                "AVGO",
                1500,
                &[],
                Duration::ZERO,
                || { "2026-01-01T17:00:00Z".parse().unwrap() },
                |_, _, _| panic!("must not send after a log I/O error")
            )
            .is_err()
        );
    }

    #[test]
    fn polling_stops_on_send_error_without_retry_or_later_samples() {
        let log = TempLog::new();
        let mut samples = 0;
        let mut sends = 0;
        let error = poll_prices(
            &log.0,
            "AVGO",
            50,
            &[],
            Duration::ZERO,
            || {
                samples += 1;
                "2026-01-01T17:00:00Z".parse().unwrap()
            },
            |_, _, _| {
                sends += 1;
                assert_eq!(fs::read_to_string(&log.0).unwrap().lines().count(), 1);
                Err(std::io::Error::other("send rejected"))
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "send rejected");
        assert_eq!((samples, sends), (1, 1));
    }

    #[test]
    fn mock_price_echoes_query_timestamp() {
        for input in ["2000-01-01T00:00:00Z", "2030-12-31T23:59:59.123456789Z"] {
            let timestamp: DateTime<Utc> = input.parse().unwrap();
            assert_eq!(mock_price("AVGO", timestamp).0, timestamp);
        }
    }

    #[test]
    fn mock_price_returns_avgo_prices_in_whole_usd_cents() {
        let timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
        for _ in 0..100 {
            let (_, price_usd_cents): (_, i64) = mock_price("AVGO", timestamp);
            assert!((30_000..=40_000).contains(&price_usd_cents));
        }
    }

    #[test]
    fn one_sale_at_scaffold_zero_price_returns_zero_value_and_tax() {
        let max_shares = 30000 / 2;
        assert_eq!(sale_value_and_tax_cents(max_shares, 0, &[]), (0, 0));
    }

    #[test]
    fn one_sale_uses_max_shares_and_configured_tax_percent() {
        let max_shares = 30000 / 2;
        assert_eq!(
            sale_value_and_tax_cents(max_shares, 12345, &[]),
            (185175000, expected_tax_cents(185175000))
        );
    }

    #[test]
    fn fractional_cent_tax_rounds_to_nearest_cent_with_ties_up() {
        for price in 1..=100 {
            assert_eq!(
                sale_value_and_tax_cents(1, price, &[]),
                (i128::from(price), expected_tax_cents(i128::from(price))),
                "price_cents = {price}"
            );
        }
    }

    #[test]
    fn constant_and_transaction_basis_match_for_partial_sale() {
        // Ten shares held at $1 basis each; only five sold at $3 each.
        const SOLD_BASIS_CENTS: i64 = 500;
        let (value, tax) = sale_value_and_tax_cents(5, 300, &[SOLD_BASIS_CENTS]);
        let expected_tax = expected_tax_cents(1000);
        assert_eq!((value, tax), (1500, expected_tax));
        assert_eq!(sale_value_and_tax_cents(5, 300, &[200, 300]), (value, tax));
        assert_eq!(
            sale_summary(value, 500, tax),
            format!(
                "Broadcom (AVGO) profit: {}; value: $15.00; tax: -{}",
                format_cents(1000 - expected_tax),
                format_cents(expected_tax)
            )
        );
    }

    #[test]
    fn zero_basis_preserves_original_output() {
        assert_eq!(
            sale_value_and_tax_cents(1, 400, &[0]),
            sale_value_and_tax_cents(1, 400, &[])
        );
        let (value, tax) = sale_value_and_tax_cents(1, 400, &[]);
        let expected_tax = expected_tax_cents(400);
        assert_eq!(
            sale_summary(value, 0, tax),
            format!(
                "Broadcom (AVGO) profit: {}; value: $4.00; tax: -{}",
                format_cents(400 - expected_tax),
                format_cents(expected_tax)
            )
        );
    }

    #[test]
    fn break_even_losses_and_empty_sales_owe_no_tax() {
        for (shares, price, basis, expected_value) in [
            (1, 100, 100, 100),
            (1, 100, 101, 100),
            (1, 0, 100, 0),
            (0, 100, 0, 0),
        ] {
            assert_eq!(
                sale_value_and_tax_cents(shares, price, &[basis]),
                (expected_value, 0)
            );
        }
        assert_eq!(
            sale_summary(100, 101, 0),
            "Broadcom (AVGO) profit: -$0.01; value: $1.00; tax: -$0.00"
        );
    }

    #[test]
    fn nonzero_basis_is_aggregated_before_rounding() {
        for price in 101..=200 {
            assert_eq!(
                sale_value_and_tax_cents(1, price, &[100]),
                (
                    i128::from(price),
                    expected_tax_cents(i128::from(price) - 100)
                ),
                "price_cents = {price}"
            );
        }
        // Aggregate both gains before rounding tax, rather than rounding each lot.
        assert_eq!(
            sale_value_and_tax_cents(2, 102, &[100, 100]),
            (204, expected_tax_cents(4))
        );
        // Summing transaction amounts must not overflow i64.
        assert_eq!(
            sale_value_and_tax_cents(1, 100, &[i64::MAX, i64::MAX]),
            (100, 0)
        );
    }

    #[test]
    fn signed_money_formats_correctly() {
        for (cents, expected) in [
            (0, "$0.00"),
            (123, "$1.23"),
            (-1, "-$0.01"),
            (-123, "-$1.23"),
        ] {
            assert_eq!(format_cents(cents), expected);
        }
    }

    #[test]
    #[should_panic(expected = "shares must be nonnegative")]
    fn rejects_negative_shares() {
        sale_value_and_tax_cents(-1, 100, &[]);
    }

    #[test]
    #[should_panic(expected = "price must be nonnegative")]
    fn rejects_negative_price() {
        sale_value_and_tax_cents(1, -1, &[]);
    }

    #[test]
    #[should_panic(expected = "basis must be nonnegative")]
    fn rejects_negative_basis_even_when_total_is_positive() {
        sale_value_and_tax_cents(1, 100, &[100, -1]);
    }
}
