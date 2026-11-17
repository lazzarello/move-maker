use chrono::{DateTime, Duration, NaiveDate, Utc};
fn main() {
    let deadline = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
    let now: DateTime<Utc> = Utc::now();
    let security = "AVGO";
    let shares: i32 = 3000;
    let (_, price_cents) = mock_price(security, now);
    // let duration: Duration = 0; // every 2 hours from 7:00 to 16:00 PST get a new value
    let recipient = "6785253093";
    let max_shares = &shares / 2;
    let (sale_value_cents, tax_owed_cents) = sale_value_and_tax_cents(max_shares, price_cents);
    let profit_cents = sale_value_cents - tax_owed_cents;
    println!(
        "Broadcom (AVGO) price: ${}.{:02}",
        price_cents / 100,
        price_cents % 100
    );
    println!(
        "Broadcom (AVGO) profit: ${}.{:02}; value: ${}.{:02}; tax: -${}.{:02}",
        profit_cents / 100,
        profit_cents % 100,
        sale_value_cents / 100,
        sale_value_cents % 100,
        tax_owed_cents / 100,
        tax_owed_cents % 100
    );
}

/// Returns `(timestamp, price_usd_cents)` with an inclusive $300.00–$400.00 range.
/// Echoes the supplied timestamp unchanged; accepts any symbol without validation.
fn mock_price(_symbol: &str, timestamp: DateTime<Utc>) -> (DateTime<Utc>, i64) {
    (timestamp, fastrand::i64(30_000..=40_000))
}

fn sale_value_and_tax_cents(max_shares: i32, price_cents: i64) -> (i128, i128) {
    let sale_value_cents = i128::from(max_shares) * i128::from(price_cents);
    let tax_percent = 25;
    // Round this single sale's tax to the nearest cent, with half cents rounded up.
    let tax_owed_cents = (sale_value_cents * tax_percent + 50) / 100;
    (sale_value_cents, tax_owed_cents)
}

#[cfg(test)]
mod tests {
    use super::{mock_price, sale_value_and_tax_cents};
    use chrono::{DateTime, Utc};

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
        assert_eq!(sale_value_and_tax_cents(max_shares, 0), (0, 0));
    }

    #[test]
    // this might be too narrow but works for now
    fn one_sale_uses_max_shares_and_returns_twenty_five_percent_tax() {
        let max_shares = 30000 / 2;
        assert_eq!(
            sale_value_and_tax_cents(max_shares, 12345),
            (185175000, 46293750)
        );
    }

    #[test]
    fn fractional_cent_tax_rounds_to_nearest_cent_with_ties_up() {
        assert_eq!(sale_value_and_tax_cents(1, 1), (1, 0));
        assert_eq!(sale_value_and_tax_cents(1, 3), (3, 1));
        assert_eq!(sale_value_and_tax_cents(1, 4), (4, 1));
        assert_eq!(sale_value_and_tax_cents(1, 10), (10, 3));
    }
}
