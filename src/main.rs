use anyhow::{Result, anyhow, ensure};
use chrono::{DateTime, Utc};
use etrade::{accounts::QuoteStatus, options::QuoteData};
use serde::Deserialize;
use std::io::{self, IsTerminal};

mod auth;

const TAX_PERCENT: i128 = 15; // long-term capital gains

#[tokio::main]
async fn main() -> Result<()> {
    // The crate can panic with upstream transport details; never print those details.
    std::panic::set_hook(Box::new(|_| {
        eprintln!("E-Trade request failed unexpectedly.")
    }));
    let mut authentication = auth::authenticate().await?;
    // Use the crate's transport directly: its quotes helper unwraps the envelope
    // and does not map the documented messages field.
    let response: QuoteEnvelope = authentication.session.send(
        http::Method::GET,
        "/v1/market/quote/AVGO",
        Some(etrade::options::GetQuotesRequest {
            detail_flag: Some(etrade::options::DetailFlag::All),
            ..Default::default()
        }),
        BrowserAuthorization,
    ).await.map_err(|_| anyhow!(
        "E-Trade authorization/quote request failed. Check production credentials, browser approval, connectivity and realtime market-data entitlement."
    ))?;
    authentication.record_success().await?;
    let (timestamp, price_cents) = avgo_price(response)?;
    let shares: i32 = 570;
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
    println!("Realtime quote as of {timestamp}; price is the last reported trade.");
    Ok(())
}

fn prompt(label: &str) -> Result<String> {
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

#[derive(Clone)]
struct BrowserAuthorization;

#[async_trait::async_trait]
impl etrade::CallbackProvider for BrowserAuthorization {
    async fn verifier_code(&self, url: &str) -> Result<String> {
        ensure!(
            io::stdin().is_terminal(),
            "Browser authorization requires an interactive terminal."
        );
        ensure!(
            url.starts_with("https://us.etrade.com/e/t/etws/authorize?")
                && url.chars().all(|c| c.is_ascii_graphic()),
            "E-Trade returned an invalid authorization URL."
        );
        eprintln!("Open this official URL in your browser and approve access:\n{url}");
        prompt("E-Trade verifier code (hidden): ")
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
/// Returns `(timestamp, price_usd_cents)` with an inclusive $300.00–$400.00 range.
/// Echoes the supplied timestamp unchanged; accepts any symbol without validation.
fn mock_price(_symbol: &str, timestamp: DateTime<Utc>) -> (DateTime<Utc>, i64) {
    (timestamp, fastrand::i64(30_000..=40_000))
}

fn sale_value_and_tax_cents(max_shares: i32, price_cents: i64) -> (i128, i128) {
    let sale_value_cents = i128::from(max_shares) * i128::from(price_cents);
    // Round this single sale's tax to the nearest cent, with half cents rounded up.
    let tax_owed_cents = (sale_value_cents * TAX_PERCENT + 50) / 100;
    (sale_value_cents, tax_owed_cents)
}

#[cfg(test)]
mod tests {
    use super::{
        QuoteEnvelope, TAX_PERCENT, avgo_price, mock_price, price_to_cents,
        sale_value_and_tax_cents,
    };
    use serde_json::{Value, json};

    fn quote_fixture() -> Value {
        json!({"QuoteResponse": {"QuoteData": [{
            "Product": {"symbol": "AVGO", "securityType": "EQ"},
            "quoteStatus": "REALTIME",
            "dateTimeUTC": 1767225600_i64,
            "All": {"lastTrade": 345.678}
        }]}})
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

    #[test]
    fn production_share_count_preserves_half_sale_and_fifteen_percent_tax() {
        assert_eq!(sale_value_and_tax_cents(570 / 2, 34567), (9851595, 1477739));
    }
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
    fn one_sale_uses_max_shares_and_configured_tax_percent() {
        let max_shares = 30000 / 2;
        let expected_tax = (185175000.0 * TAX_PERCENT as f64 / 100.0).round() as i128;
        assert_eq!(
            sale_value_and_tax_cents(max_shares, 12345),
            (185175000, expected_tax)
        );
    }

    #[test]
    fn fractional_cent_tax_rounds_to_nearest_cent_with_ties_up() {
        for price_cents in 1..=100 {
            let expected_tax = (price_cents as f64 * TAX_PERCENT as f64 / 100.0).round() as i128;
            assert_eq!(
                sale_value_and_tax_cents(1, price_cents),
                (i128::from(price_cents), expected_tax),
                "price_cents = {price_cents}"
            );
        }
    }
}
