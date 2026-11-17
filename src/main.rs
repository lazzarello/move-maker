use chrono::{DateTime, Duration, NaiveDate, Utc};
fn main() {
    let deadline = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
    let now: DateTime<Utc> = Utc::now();
    let security = "AVGO";
    let shares: i32 = 30000;
    let price_cents: i64 = 0;
    // let duration: Duration = 0; // every 2 hours from 7:00 to 16:00 PST get a new value
    let recipient = "6785253093";
    let tax = 0.15;
    let max_shares = &shares / 2;
    println!("Hello, world!");
}
