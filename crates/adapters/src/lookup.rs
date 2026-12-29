use std::time::Duration;

use ishara_domain::currency::{Conversion, asks_for_rate, conversion};
use ishara_domain::wire::Response;
use reqwest::Url;
use serde_json::Value;

const RATES: &str = "https://api.frankfurter.dev/v2/rate/";
const SEARCH: &str = "https://en.wikipedia.org/w/api.php";
const CHANGING: &[&str] = &[
    "today",
    "today's",
    "tonight",
    "tomorrow",
    "now",
    "current",
    "currently",
    "latest",
    "newest",
    "live",
    "weather",
    "forecast",
    "news",
    "price",
    "prices",
    "score",
];

async fn get(address: Url) -> Result<String, String> {
    let failed = |e: reqwest::Error| format!("The connection failed: {}", e.without_url());
    reqwest::Client::builder()
        .user_agent(concat!("Ishara/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(failed)?
        .get(address)
        .send()
        .await
        .map_err(failed)?
        .error_for_status()
        .map_err(failed)?
        .text()
        .await
        .map_err(failed)
}

fn quote(reply: &str, amount: f64, from: &str, to: &str) -> Option<(String, String)> {
    let reply: Value = serde_json::from_str(reply).ok()?;
    let rate = reply["rate"].as_f64().filter(|rate| *rate > 0.0)?;
    let date = reply["date"].as_str()?;
    let converted = amount * rate;
    let back = 1.0 / rate;
    let each = format!("1 {from} = {rate} {to}");
    let text = if amount == 1.0 {
        format!("{each} (1 {to} = {back:.4} {from})")
    } else {
        format!("{amount} {from} = {converted:.2} {to} ({each})")
    };
    Some((text, format!("Frankfurter, rates dated {date}")))
}

async fn rate(amount: f64, from: &str, to: &str) -> Result<Response, String> {
    let address = Url::parse(&format!("{RATES}{from}/{to}")).map_err(|e| e.to_string())?;
    let reply = get(address).await?;
    let (text, source) = quote(&reply, amount, from, to).ok_or("The rates service sent no rate")?;
    Ok(Response::Answer { text, source })
}

fn found(reply: &str) -> Result<Response, String> {
    let reply: Value = serde_json::from_str(reply).map_err(|e| e.to_string())?;
    let mut pages: Vec<&Value> = reply["query"]["pages"]
        .as_object()
        .map(|pages| pages.values().collect())
        .unwrap_or_default();
    pages.sort_by_key(|page| page["index"].as_u64());
    let title = pages
        .first()
        .and_then(|page| page["title"].as_str())
        .ok_or("Wikipedia had nothing on that")?;
    let extracts = pages
        .iter()
        .filter_map(|page| {
            Some(format!(
                "{}: {}",
                page["title"].as_str()?,
                page["extract"].as_str()?
            ))
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok(Response::Found {
        text: format!(
            "From Wikipedia, which may be out of date. If it does not answer the request, say you could not find it. Never guess.\n{extracts}"
        ),
        source: format!("Wikipedia, {title}"),
    })
}

fn changes(query: &str) -> bool {
    query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .any(|word| CHANGING.contains(&word))
}

async fn search(query: &str) -> Result<Response, String> {
    if changes(query) {
        return Err("I only have live figures for currency rates so far".to_owned());
    }
    let address = Url::parse_with_params(
        SEARCH,
        [
            ("action", "query"),
            ("format", "json"),
            ("generator", "search"),
            ("gsrsearch", query),
            ("gsrlimit", "3"),
            ("prop", "extracts"),
            ("exintro", "1"),
            ("explaintext", "1"),
            ("exsentences", "4"),
        ],
    )
    .map_err(|e| e.to_string())?;
    found(&get(address).await?)
}

pub async fn lookup(query: &str) -> Result<Response, String> {
    let Conversion { amount, codes } = conversion(query);
    match codes.as_slice() {
        [from, to, ..] => rate(amount, from, to).await,
        _ if asks_for_rate(query) => Ok(Response::Answer {
            text: "Which two currencies, for example Saudi riyal to euro?".to_owned(),
            source: "nothing looked up yet".to_owned(),
        }),
        _ => search(query).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_is_worked_out_in_code() {
        let reply = r#"{"date":"2026-12-29","base":"SAR","quote":"EUR","rate":0.25}"#;
        let (text, source) = quote(reply, 100.0, "SAR", "EUR").unwrap_or_default();
        assert_eq!(text, "100 SAR = 25.00 EUR (1 SAR = 0.25 EUR)");
        assert_eq!(source, "Frankfurter, rates dated 2026-12-29");
        assert!(quote(r#"{"message":"not found"}"#, 1.0, "SAR", "EUR").is_none());
    }

    #[test]
    fn an_article_is_named_as_the_source() {
        let reply = r#"{"query":{"pages":{"2":{"index":2,"title":"B","extract":"second"},"1":{"index":1,"title":"A","extract":"first"}}}}"#;
        let Ok(Response::Found { text, source }) = found(reply) else {
            panic!("nothing found");
        };
        assert!(text.ends_with("\nA: first\nB: second"));
        assert_eq!(source, "Wikipedia, A");
        assert!(found("{}").is_err());
    }

    #[test]
    fn changing_facts_are_not_taken_from_an_encyclopedia() {
        assert!(changes("What's the weather in Dublin today?"));
        assert!(!changes("Who wrote Hamlet?"));
    }
}
