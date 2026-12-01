use crate::{
    MOCK_BASIS_PER_SOLD_SHARE_CENTS, POLL_INTERVAL, auth, format_cents, sale_summary,
    sale_value_and_tax_cents, signal,
};
use anyhow::{Result, anyhow, ensure};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use chrono_tz::America::New_York;
use etrade::{accounts::QuoteStatus, options::QuoteData};
use serde::Deserialize;
use std::{
    io::{self, IsTerminal},
    ops::Range,
    process::{Command, Stdio},
    time::Duration,
};

fn market_session(date: NaiveDate) -> Result<Option<Range<DateTime<Utc>>>> {
    // shortcut: published Nasdaq schedules through 2027 only; update before 2028 or use a maintained calendar feed.
    ensure!(
        matches!(date.year(), 2026 | 2027),
        "No Nasdaq trading calendar for {}; update the calendar before polling.",
        date.year()
    );
    let close_hour = match (date.year(), date.month(), date.day()) {
        (2026, 1, 1 | 19)
        | (2026, 2, 16)
        | (2026, 4, 3)
        | (2026, 5, 25)
        | (2026, 6, 19)
        | (2026, 7, 3)
        | (2026, 9, 7)
        | (2026, 11, 26)
        | (2026, 12, 25)
        | (2027, 1, 1 | 18)
        | (2027, 2, 15)
        | (2027, 3, 26)
        | (2027, 5, 31)
        | (2027, 6, 18)
        | (2027, 7, 5)
        | (2027, 9, 6)
        | (2027, 11, 25)
        | (2027, 12, 24) => return Ok(None),
        (_, _, _) if date.weekday().number_from_monday() > 5 => return Ok(None),
        (2026, 11, 27) | (2026, 12, 24) | (2027, 11, 26) => 13,
        _ => 16,
    };
    let eastern = |hour, minute| {
        date.and_hms_opt(hour, minute, 0)
            .unwrap()
            .and_local_timezone(New_York)
            .single()
            .unwrap()
            .to_utc()
    };
    Ok(Some(eastern(9, 30)..eastern(close_hour, 0)))
}

async fn poll_session(
    window: &Range<DateTime<Utc>>,
    debug: bool,
    now: impl Fn() -> DateTime<Utc>,
    mut sleep: impl AsyncFnMut(Duration),
    mut sample: impl AsyncFnMut() -> Result<()>,
) -> Result<()> {
    if debug && !window.contains(&now()) {
        println!("[etrade] Nasdaq regular session is closed; no debug quotes requested.");
        return Ok(());
    }
    let mut next = window.start;
    let mut samples = 0;
    while next < window.end {
        let current = now();
        if current >= window.end {
            break;
        }
        if current < next {
            sleep((next - current).to_std()?).await;
            continue;
        }
        sample().await?;
        samples += 1;
        if debug {
            if samples == 3 {
                break;
            }
            // Leave a full gap even if the first quote had to wait for browser approval.
            next = now() + Duration::from_secs(10);
        } else {
            next = current + POLL_INTERVAL;
        }
    }
    Ok(())
}

pub fn run(config: signal::Config, debug: bool) -> Result<()> {
    let now = Utc::now();
    let today = now.with_timezone(&New_York).date_naive();
    let Some(window) = market_session(today)? else {
        println!("[etrade] No Nasdaq regular session on {today} (Eastern).");
        return Ok(());
    };
    if now >= window.end || (debug && now < window.start) {
        println!("[etrade] Nasdaq regular session is closed; no quotes requested.");
        return Ok(());
    }
    let send = signal::delivery(config.phones)?;
    let runtime = tokio::runtime::Runtime::new()?;
    // The crate can panic with upstream transport details; never print those details.
    std::panic::set_hook(Box::new(|_| {
        eprintln!("E-Trade request failed unexpectedly.")
    }));
    runtime.block_on(poll_session(
        &window,
        debug,
        Utc::now,
        async |delay| {
            println!(
                "[etrade] Waiting until {} Eastern.",
                (Utc::now() + delay).with_timezone(&New_York)
            );
            tokio::time::sleep(delay).await;
        },
        async || {
            sample(&window, config.shares / 2, |message| {
                // Signal drives its own runtime; leave E-Trade's runtime before calling it.
                tokio::task::block_in_place(|| send(message))
            })
            .await
        },
    ))?;
    if !debug {
        println!("[etrade] No more polls in today's Nasdaq session.");
    }
    Ok(())
}

async fn sample(
    window: &Range<DateTime<Utc>>,
    max_shares: i32,
    deliver: impl FnOnce(String) -> io::Result<()>,
) -> Result<()> {
    // Recheck the saved token at each poll; sleep or suspension may have made it inactive.
    let mut authentication = auth::authenticate().await?;
    let now = Utc::now();
    if !window.contains(&now) {
        return Ok(());
    }
    // Use the crate's transport directly: its quotes helper unwraps the envelope
    // and does not map the documented messages field.
    let request = authentication.session.send(
        http::Method::GET,
        "/v1/market/quote/AVGO",
        Some(etrade::options::GetQuotesRequest {
            detail_flag: Some(etrade::options::DetailFlag::All),
            ..Default::default()
        }),
        BrowserAuthorization(window.clone()),
    );
    let response: QuoteEnvelope = tokio::time::timeout((window.end - now).to_std()?, request)
        .await
        .map_err(|_| anyhow!("Nasdaq session ended before the E-Trade request completed."))?
        .map_err(|_| anyhow!(
            "E-Trade authorization/quote request failed. Check production credentials, browser approval, connectivity and realtime market-data entitlement."
        ))?;
    authentication.record_success().await?;
    publish_quote(response, max_shares, deliver)
}

fn publish_quote(
    response: QuoteEnvelope,
    max_shares: i32,
    deliver: impl FnOnce(String) -> io::Result<()>,
) -> Result<()> {
    let (timestamp, price_cents) = avgo_price(response)?;
    let sold_basis_cents = i64::from(max_shares) * MOCK_BASIS_PER_SOLD_SHARE_CENTS;
    let (sale_value_cents, tax_owed_cents) =
        sale_value_and_tax_cents(max_shares, price_cents, &[sold_basis_cents]);
    println!(
        "Broadcom (AVGO) price: {}",
        format_cents(i128::from(price_cents))
    );
    println!(
        "{}",
        sale_summary(
            sale_value_cents,
            i128::from(sold_basis_cents),
            tax_owed_cents
        )
    );
    println!(
        "Realtime quote as of {timestamp}; price is the last reported trade. Sale estimate uses mock cost basis."
    );
    deliver(signal::message(
        sale_value_cents,
        i128::from(sold_basis_cents),
        tax_owed_cents,
        Some(price_cents),
    ))?;
    Ok(())
}

pub(crate) fn prompt(label: &str) -> Result<String> {
    ensure!(
        io::stdin().is_terminal(),
        "Authorization requires an interactive terminal."
    );
    let input = rpassword::prompt_password(label)
        .map_err(|_| anyhow!("Could not read interactive input."))?;
    let value = input.trim();
    ensure!(!value.is_empty(), "Interactive input must not be empty.");
    ensure!(
        value.chars().all(|c| c.is_ascii_graphic()),
        "Interactive input must contain only printable non-space ASCII characters."
    );
    Ok(value.to_owned())
}

fn authorization_browser(url: &str) -> Result<Option<Command>> {
    ensure!(
        url.starts_with("https://us.etrade.com/e/t/etws/authorize?")
            && url.chars().all(|c| c.is_ascii_graphic()),
        "E-Trade returned an invalid authorization URL."
    );
    let opener = match std::env::consts::OS {
        "linux" => "xdg-open",
        "macos" => "open",
        _ => return Ok(None),
    };
    let mut command = Command::new(opener);
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(Some(command))
}

#[derive(Clone)]
struct BrowserAuthorization(Range<DateTime<Utc>>);

#[async_trait::async_trait]
impl etrade::CallbackProvider for BrowserAuthorization {
    async fn verifier_code(&self, url: &str) -> Result<String> {
        ensure!(
            io::stdin().is_terminal(),
            "Browser authorization requires an interactive terminal."
        );
        ensure!(self.0.contains(&Utc::now()), "Nasdaq session is closed.");
        let opener = authorization_browser(url)?;
        eprintln!(
            "Approve access in your browser. If it doesn't open, use this official URL:\n{url}"
        );
        if let Some(mut opener) = opener
            && let Ok(mut child) = opener.spawn()
        {
            // Reap the opener without holding up the verifier prompt.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        let verifier = prompt("E-Trade verifier code (hidden): ")?;
        ensure!(self.0.contains(&Utc::now()), "Nasdaq session is closed.");
        Ok(verifier)
    }
}

#[derive(Deserialize)]
struct QuoteEnvelope {
    #[serde(rename = "QuoteResponse")]
    response: QuoteBody,
}

#[derive(Deserialize)]
struct QuoteBody {
    #[serde(rename = "QuoteData", alias = "quoteData")]
    quotes: Vec<QuoteData>,
    #[serde(default, alias = "Messages", alias = "messageList")]
    messages: etrade::Messages,
}

fn avgo_price(envelope: QuoteEnvelope) -> Result<(DateTime<Utc>, i64)> {
    let response = envelope.response;
    ensure!(
        response.messages.is_empty(),
        "E-Trade returned quote messages; no price used."
    );
    ensure!(
        response.quotes.len() == 1,
        "Expected exactly one AVGO quote."
    );
    let quote = &response.quotes[0];
    ensure!(
        quote.error_message.is_empty(),
        "E-Trade reported a quote error."
    );
    let product = quote
        .product
        .as_ref()
        .ok_or_else(|| anyhow!("Missing quote product."))?;
    ensure!(
        product.symbol == "AVGO" && matches!(product.security_type, Some(etrade::SecurityType::Eq)),
        "Expected an AVGO equity quote."
    );
    ensure!(
        matches!(quote.quote_status, Some(QuoteStatus::Realtime)),
        "Realtime AVGO data unavailable (delayed, closed, extended-hours or missing status); no price used."
    );
    ensure!(
        quote.date_time_utc > 0,
        "Missing or invalid quote timestamp."
    );
    let timestamp = DateTime::from_timestamp(quote.date_time_utc, 0)
        .ok_or_else(|| anyhow!("Invalid quote timestamp."))?;
    let details = quote
        .all
        .as_ref()
        .ok_or_else(|| anyhow!("Missing quote details."))?;
    Ok((timestamp, price_to_cents(details.last_trade)?))
}

fn price_to_cents(price: f64) -> Result<i64> {
    let cents = (price * 100.0).round();
    // i64::MAX rounds up when represented as f64, so the upper bound is exclusive.
    ensure!(
        price.is_finite() && price > 0.0 && cents >= 1.0 && cents < i64::MAX as f64,
        "Missing, invalid or out-of-range AVGO price."
    );
    Ok(cents as i64)
}

#[cfg(test)]
mod tests {
    use super::{
        DateTime, QuoteEnvelope, Utc, authorization_browser, avgo_price, market_session,
        poll_session, price_to_cents, publish_quote,
    };
    use serde_json::{Value, json};
    use std::cell::Cell;

    #[test]
    fn market_session_accounts_for_dst_holidays_and_early_closes() {
        for (date, open, close) in [
            ("2026-12-23", "14:30:00", "21:00:00"),
            ("2026-07-02", "13:30:00", "20:00:00"),
            ("2026-12-24", "14:30:00", "18:00:00"),
            ("2027-11-26", "14:30:00", "18:00:00"),
        ] {
            let window = market_session(date.parse().unwrap()).unwrap().unwrap();
            assert_eq!(
                window.start,
                format!("{date}T{open}Z").parse::<DateTime<Utc>>().unwrap()
            );
            assert_eq!(
                window.end,
                format!("{date}T{close}Z").parse::<DateTime<Utc>>().unwrap()
            );
        }
        for date in ["2026-12-25", "2026-12-26", "2026-07-03", "2027-03-26"] {
            assert!(
                market_session(date.parse().unwrap()).unwrap().is_none(),
                "{date}"
            );
        }
        assert!(market_session("2028-01-03".parse().unwrap()).is_err());
    }

    #[tokio::test]
    async fn polls_through_the_session_every_ninety_minutes() {
        for (date, start_offset, expected_offsets) in [
            ("2026-12-23", -30, &[0, 90, 180, 270, 360][..]),
            ("2026-12-23", 120, &[120, 210, 300][..]),
            ("2026-12-24", -30, &[0, 90, 180][..]),
            ("2026-12-24", 30, &[30, 120][..]), // next poll would land exactly at close
            ("2026-12-24", 210, &[][..]),
        ] {
            let window = market_session(date.parse().unwrap()).unwrap().unwrap();
            let clock = Cell::new(window.start + chrono::Duration::minutes(start_offset));
            let mut samples = Vec::new();
            poll_session(
                &window,
                false,
                || clock.get(),
                async |delay| clock.set(clock.get() + delay),
                async || {
                    samples.push((clock.get() - window.start).num_minutes());
                    clock.set(clock.get() + chrono::Duration::minutes(5));
                    Ok(())
                },
            )
            .await
            .unwrap();
            assert_eq!(
                samples, expected_offsets,
                "{date} with startup offset {start_offset}"
            );
        }
    }

    #[tokio::test]
    async fn waking_after_close_does_not_run_the_missed_poll() {
        let window = market_session("2026-12-23".parse().unwrap())
            .unwrap()
            .unwrap();
        let clock = Cell::new(window.start);
        let mut samples = 0;
        poll_session(
            &window,
            false,
            || clock.get(),
            async |_| clock.set(window.end),
            async || {
                samples += 1;
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(samples, 1);
    }

    #[tokio::test]
    async fn debug_polls_at_most_three_times_without_waiting_for_open() {
        let window = market_session("2026-12-24".parse().unwrap())
            .unwrap()
            .unwrap();
        let close = (window.end - window.start).num_seconds();
        for (start, first_poll_time, expected) in [
            (-1, 0, &[][..]),
            (0, 0, &[0, 10, 20][..]),
            (0, 15, &[0, 25, 35][..]),
            (close - 10, 0, &[close - 10][..]),
            (close, 0, &[][..]),
        ] {
            let clock = Cell::new(window.start + chrono::Duration::seconds(start));
            let mut samples = Vec::new();
            poll_session(
                &window,
                true,
                || clock.get(),
                async |delay| clock.set(clock.get() + delay),
                async || {
                    samples.push((clock.get() - window.start).num_seconds());
                    if samples.len() == 1 {
                        clock.set(clock.get() + chrono::Duration::seconds(first_poll_time));
                    }
                    Ok(())
                },
            )
            .await
            .unwrap();
            assert_eq!(samples, expected, "startup offset {start}");
        }
    }

    #[tokio::test]
    async fn debug_stops_on_the_first_error() {
        let window = market_session("2026-12-24".parse().unwrap())
            .unwrap()
            .unwrap();
        let error = poll_session(
            &window,
            true,
            || window.start,
            async |_| panic!("must not sleep or retry after a failed quote"),
            async || Err(anyhow::anyhow!("test quote error")),
        )
        .await
        .unwrap_err();
        assert_eq!(error.to_string(), "test quote error");
    }

    #[test]
    fn browser_opener_only_accepts_the_official_url_and_keeps_it_intact() {
        let url = "https://us.etrade.com/e/t/etws/authorize?key=test&token=long%2Btest%2Ftoken%3D";
        let command = authorization_browser(url).unwrap();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert!(command.unwrap().get_args().eq([url]));
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        assert!(command.is_none());
        for url in [
            "https://us.etrade.com.example/e/t/etws/authorize?token=test",
            "https://us.etrade.com/e/t/etws/authorize?token=split\nline",
        ] {
            let error = authorization_browser(url).unwrap_err();
            assert_eq!(
                error.to_string(),
                "E-Trade returned an invalid authorization URL."
            );
        }
    }

    fn quote_fixture() -> Value {
        json!({"QuoteResponse": {"QuoteData": [{
            "Product": {"symbol": "AVGO", "securityType": "EQ"},
            "quoteStatus": "REALTIME",
            "dateTimeUTC": 1767225600_i64,
            "All": {"lastTrade": 345.678}
        }]}})
    }

    #[test]
    fn only_valid_live_quotes_reach_delivery() {
        let quote = serde_json::from_value(quote_fixture()).unwrap();
        let mut messages = Vec::new();
        publish_quote(quote, 2, |message| {
            messages.push(message);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            messages,
            [
                "AVGO live price: $345.68; profit: $345.44, sale: $691.36, tax: $60.96 (mock cost basis)"
            ]
        );

        let mut invalid = quote_fixture();
        invalid["QuoteResponse"]["QuoteData"][0]["quoteStatus"] = json!("DELAYED");
        let quote = serde_json::from_value(invalid).unwrap();
        assert!(publish_quote(quote, 2, |_| panic!("must not send an invalid quote")).is_err());
    }

    fn extract(value: Value) -> anyhow::Result<(DateTime<Utc>, i64)> {
        avgo_price(serde_json::from_value::<QuoteEnvelope>(value)?)
    }

    #[test]
    fn extracts_realtime_avgo_quote_and_preserves_timestamp() {
        let (time, cents) = extract(quote_fixture()).unwrap();
        assert_eq!(time.timestamp(), 1767225600);
        assert_eq!(cents, 34568);
        let mut fixture = quote_fixture();
        let body = fixture["QuoteResponse"].as_object_mut().unwrap();
        let quotes = body.remove("QuoteData").unwrap();
        body.insert("quoteData".into(), quotes);
        assert!(extract(fixture).is_ok());
    }

    #[test]
    fn rejects_unavailable_or_unsupported_statuses() {
        for status in [
            json!("DELAYED"),
            json!("CLOSING"),
            json!("EH_REALTIME"),
            json!("EH_BEFORE_OPEN"),
            json!("EH_CLOSED"),
            json!("INVALID"),
            json!("INDICATIVE_REALTIME"),
            Value::Null,
        ] {
            let mut fixture = quote_fixture();
            fixture["QuoteResponse"]["QuoteData"][0]["quoteStatus"] = status;
            assert!(extract(fixture).is_err());
        }
    }

    #[test]
    fn rejects_missing_or_untrustworthy_quote_fields() {
        for field in ["Product", "All", "dateTimeUTC", "quoteStatus"] {
            let mut fixture = quote_fixture();
            fixture["QuoteResponse"]["QuoteData"][0]
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(extract(fixture).is_err(), "{field}");
        }
        for (pointer, value) in [
            ("/Product/symbol", json!("OTHER")),
            ("/Product/securityType", json!("OPTN")),
            ("/All/lastTrade", json!(0)),
            ("/All/lastTrade", json!(-10)),
            ("/All/lastTrade", Value::Null),
            ("/All/lastTrade", json!("345.67")),
            ("/dateTimeUTC", json!(-1)),
            ("/dateTimeUTC", json!(i64::MAX)),
        ] {
            let mut fixture = quote_fixture();
            *fixture["QuoteResponse"]["QuoteData"][0]
                .pointer_mut(pointer)
                .unwrap() = value;
            assert!(extract(fixture).is_err(), "{pointer}");
        }
        let mut fixture = quote_fixture();
        fixture["QuoteResponse"]["QuoteData"][0]["All"] = json!({});
        assert!(extract(fixture).is_err());
    }

    #[test]
    fn rejects_quote_errors_and_response_messages_without_exposing_them() {
        for field in ["messages", "Messages", "messageList"] {
            let mut fixture = quote_fixture();
            fixture["QuoteResponse"][field] = json!({"Message": [{
                "type": "ERROR", "description": "sensitive upstream text", "code": 100
            }]});
            let error = extract(fixture).unwrap_err().to_string();
            assert!(!error.contains("sensitive upstream text"));
        }
        let mut fixture = quote_fixture();
        fixture["QuoteResponse"]["QuoteData"][0]["errorMessage"] = json!("sensitive upstream text");
        let error = extract(fixture).unwrap_err().to_string();
        assert!(!error.contains("sensitive upstream text"));
    }

    #[test]
    fn rejects_malformed_empty_or_multiple_quote_envelopes() {
        for fixture in [
            json!({}),
            json!({"QuoteResponse": {}}),
            json!({"QuoteResponse": {"QuoteData": []}}),
            json!({"QuoteResponse": {"QuoteData": {}}}),
        ] {
            assert!(extract(fixture).is_err());
        }
        let mut fixture = quote_fixture();
        let duplicate = fixture["QuoteResponse"]["QuoteData"][0].clone();
        fixture["QuoteResponse"]["QuoteData"]
            .as_array_mut()
            .unwrap()
            .push(duplicate);
        assert!(extract(fixture).is_err());
    }

    #[test]
    fn converts_prices_to_cents_with_rounding_and_strict_bounds() {
        for (price, cents) in [
            (345.67, 34567),
            (12.344, 1234),
            (12.346, 1235),
            (1.125, 113),
            (0.01, 1),
        ] {
            assert_eq!(price_to_cents(price).unwrap(), cents);
        }
        for price in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            -1.0,
            0.0,
            0.001,
            f64::MAX,
            i64::MAX as f64 / 100.0,
        ] {
            assert!(price_to_cents(price).is_err(), "{price}");
        }
    }
}
