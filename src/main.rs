use chrono::{DateTime, Duration, NaiveDate, Utc};
fn main() {
    let deadline = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
    let now: DateTime<Utc> = Utc::now();
    let security = "AVGO";
    let shares: i32 = 3000;
    let price_cents: i64 = 33850;
    // let duration: Duration = 0; // every 2 hours from 7:00 to 16:00 PST get a new value
    let recipient = "6785253093";
    let max_shares = &shares / 2;
    let (sale_value_cents, tax_owed_cents) = sale_value_and_tax_cents(max_shares, price_cents);
    let profit_cents = sale_value_cents - tax_owed_cents;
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

fn sale_value_and_tax_cents(max_shares: i32, price_cents: i64) -> (i128, i128) {
    let sale_value_cents = i128::from(max_shares) * i128::from(price_cents);
    let tax_percent = 25;
    // Round this single sale's tax to the nearest cent, with half cents rounded up.
    let tax_owed_cents = (sale_value_cents * tax_percent + 50) / 100;
    (sale_value_cents, tax_owed_cents)
}

#[cfg(test)]
mod tests {
    use super::sale_value_and_tax_cents;

    #[test]
    fn one_sale_at_scaffold_zero_price_returns_zero_value_and_tax() {
        let max_shares = 30000 / 2;
        assert_eq!(sale_value_and_tax_cents(max_shares, 0), (0, 0));
    }

    #[test]
    fn one_sale_uses_max_shares_and_returns_fifteen_percent_tax() {
        let max_shares = 30000 / 2;
        assert_eq!(
            sale_value_and_tax_cents(max_shares, 12345),
            (185175000, 27776250)
        );
    }

    #[test]
    fn fractional_cent_tax_rounds_to_nearest_cent_with_ties_up() {
        assert_eq!(sale_value_and_tax_cents(1, 3), (3, 0));
        assert_eq!(sale_value_and_tax_cents(1, 4), (4, 1));
        assert_eq!(sale_value_and_tax_cents(1, 10), (10, 2));
    }
}
