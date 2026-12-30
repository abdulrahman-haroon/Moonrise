use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use ishara_domain::action::{Action, host};
use ishara_domain::policy::is_bank;
use ishara_domain::wire::{Link, Response};
use reqwest::header::{CONTENT_TYPE, LOCATION};
use reqwest::{ClientBuilder, Url, redirect};
use serde_json::Value;

const RATES: &str = "https://api.frankfurter.dev/v2/rate/";
const WIKIPEDIA: &str = "https://en.wikipedia.org/w/api.php";
const NEWS: &str = "https://news.google.com/rss/search";
const PLACES: &str = "https://geocoding-api.open-meteo.com/v1/search";
const FORECAST: &str = "https://api.open-meteo.com/v1/forecast";
const EXCERPTS: &str = "https://api.stackexchange.com/2.3/search/excerpts";
const MAX_CHARS: usize = 3000;
const MIN_PAGE_CHARS: usize = 200;
const MAX_DOWNLOAD: usize = 2_000_000;
const MAX_HOPS: usize = 4;
const DAYS: usize = 7;
const HEADLINES: &str = "Recent headlines, newest first. They cannot be read in the background: to tell the user more about one, use open_result, then its text is shown on the screen.";
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn failed(error: reqwest::Error) -> String {
    format!("The connection failed: {}", error.without_url())
}

fn client() -> ClientBuilder {
    reqwest::Client::builder()
        .user_agent(concat!("Ishara/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(8))
}

async fn get<V: AsRef<str>>(base: &str, query: &[(&str, V)]) -> Result<String, String> {
    let mut address = Url::parse(base).map_err(|e| e.to_string())?;
    if !query.is_empty() {
        let pairs = query.iter().map(|(key, value)| (*key, value.as_ref()));
        address.query_pairs_mut().extend_pairs(pairs);
    }
    client()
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

fn json(reply: &str) -> Result<Value, String> {
    serde_json::from_str(reply).map_err(|_| "The service sent an unreadable reply".to_owned())
}

fn found(text: &str, source: String, mut links: Vec<Link>) -> Response {
    for link in &mut links {
        link.title = link.title.replace('<', "‹").replace(char::is_control, "");
    }
    Response::Found {
        text: text.replace('<', "‹").chars().take(MAX_CHARS).collect(),
        source,
        links,
    }
}

fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "hellip" => Some('…'),
        "ndash" => Some('–'),
        "mdash" => Some('—'),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

fn decode(text: &str) -> String {
    let mut parts = text.split('&');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let known = part
            .split_once(';')
            .and_then(|(name, rest)| Some((entity(name)?, rest)));
        match known {
            Some((c, rest)) => {
                out.push(c);
                out.push_str(rest);
            }
            None => {
                out.push('&');
                out.push_str(part);
            }
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn skipped(tag: &str) -> Option<&'static str> {
    [
        "script", "style", "noscript", "template", "svg", "head", "nav", "header", "footer",
        "aside",
    ]
    .into_iter()
    .find(|name| {
        tag.strip_prefix(name)
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-'))
    })
}

fn tag_end(html: &str, from: usize) -> Option<usize> {
    let mut quote = None;
    let mut last = b' ';
    for (i, byte) in html.bytes().enumerate().skip(from) {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if byte == b'>' => return Some(i + 1),
            None if last == b'=' && matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None => {}
        }
        if !byte.is_ascii_whitespace() {
            last = byte;
        }
    }
    None
}

fn strip(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    let mut at = lower.find("<main").unwrap_or(0);
    while let Some(open) = lower[at..].find('<').map(|i| at + i) {
        out.push_str(&html[at..open]);
        out.push(' ');
        let tag = &lower[open + 1..];
        let end = if tag.starts_with("!--") {
            lower[open..].find("-->").map(|i| open + i + 3)
        } else {
            let from = match skipped(tag) {
                Some(name) => lower[open..].find(&format!("</{name}")).map(|i| open + i),
                None => Some(open),
            };
            from.and_then(|from| tag_end(html, from))
        };
        at = end.unwrap_or(html.len());
    }
    out.push_str(&html[at..]);
    decode(&out)
}

fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let rest = &xml[xml.find(&format!("<{name}"))?..];
    let rest = &rest[rest.find('>')? + 1..];
    Some(&rest[..rest.find(&format!("</{name}>"))?])
}

pub fn weekday(date: &str) -> Option<&'static str> {
    let mut parts = date.split('-').map(|part| part.parse::<usize>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    let shift = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4].get(month.checked_sub(1)?)?;
    let year = if month < 3 {
        year.checked_sub(1)?
    } else {
        year
    };
    let index = (year + year / 4 - year / 100 + year / 400 + shift + day) % 7;
    let names = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    names.get(index).copied()
}

fn when(published: &str) -> (&str, usize, &str, &str) {
    let mut parts = published.split_whitespace().skip(1);
    let mut next = || parts.next().unwrap_or_default();
    let (day, month, year, time) = (next(), next(), next(), next());
    let month = MONTHS.iter().position(|m| *m == month).unwrap_or_default();
    (year, month, day, time)
}

fn headlines(feed: &str) -> Result<Response, String> {
    let mut items: Vec<(&str, String, String, String)> = feed
        .split("<item>")
        .skip(1)
        .take(20)
        .filter_map(|item| {
            let outlet = decode(element(item, "source").unwrap_or_default());
            let title = decode(element(item, "title")?);
            let title = title
                .strip_suffix(&format!(" - {outlet}"))
                .unwrap_or(&title)
                .to_owned();
            let publisher = item
                .split_once("<source url=\"")
                .and_then(|(_, rest)| host(rest.split('"').next()?));
            let url = if publisher.is_some_and(|host| !is_bank(&host)) {
                decode(element(item, "link").unwrap_or_default())
            } else {
                String::new()
            };
            Some((element(item, "pubDate")?, title, outlet, url))
        })
        .collect();
    items.sort_by(|a, b| when(b.0).cmp(&when(a.0)));
    items.truncate(8);
    if items.is_empty() {
        return Err("I found no recent news on that".to_owned());
    }
    let mut outlets: Vec<&str> = Vec::new();
    for (_, _, outlet, _) in &items {
        if !outlet.is_empty() && !outlets.contains(&outlet.as_str()) {
            outlets.push(outlet);
        }
    }
    outlets.truncate(3);
    let source = format!("Google News: {}", outlets.join(", "));
    let mut text = HEADLINES.to_owned();
    let mut links = Vec::new();
    for (published, title, outlet, url) in &items {
        let date: Vec<&str> = published.split_whitespace().skip(1).take(3).collect();
        let title = format!("{}: {title} ({outlet})", date.join(" "));
        if url.starts_with("https://") {
            links.push(Link {
                title,
                url: url.clone(),
                readable: false,
            });
        } else {
            text.push('\n');
            text.push_str(&title);
        }
    }
    Ok(found(&text, source, links))
}

async fn news(query: &str) -> Result<Response, String> {
    let query = format!("{query} when:7d");
    let pairs = [
        ("q", query.as_str()),
        ("hl", "en-US"),
        ("gl", "US"),
        ("ceid", "US:en"),
    ];
    headlines(&get(NEWS, &pairs).await?)
}

fn sky(code: Option<u64>) -> &'static str {
    match code {
        Some(0) => "clear",
        Some(1) => "mainly clear",
        Some(2) => "partly cloudy",
        Some(3) => "overcast",
        Some(45 | 48) => "fog",
        Some(51..=55) => "drizzle",
        Some(56 | 57 | 66 | 67) => "freezing rain",
        Some(61..=65) => "rain",
        Some(71..=77) => "snow",
        Some(80..=82) => "rain showers",
        Some(85 | 86) => "snow showers",
        Some(95..=99) => "thunderstorm",
        _ => "unknown sky",
    }
}

fn forecast(place: &str, reply: &str) -> Result<Response, String> {
    let reply = json(reply)?;
    let now = &reply["current"];
    let daily = &reply["daily"];
    let missing = || "The weather service sent no forecast".to_owned();
    let temperature = now["temperature_2m"].as_f64().ok_or_else(missing)?;
    let mut lines = vec![
        format!("Weather for {place}."),
        format!(
            "Now: {temperature}°C, feels like {}°C, {}, wind {} km/h, precipitation {} mm.",
            now["apparent_temperature"],
            sky(now["weather_code"].as_u64()),
            now["wind_speed_10m"],
            now["precipitation"],
        ),
    ];
    for i in 0..DAYS {
        if let Some(date) = daily["time"][i].as_str() {
            let day = match i {
                0 => "Today, ",
                1 => "Tomorrow, ",
                _ => "",
            };
            lines.push(format!(
                "{day}{} {date}: {}, high {}°C, low {}°C, chance of rain {}%, wind up to {} km/h.",
                weekday(date).unwrap_or_default(),
                sky(daily["weather_code"][i].as_u64()),
                daily["temperature_2m_max"][i],
                daily["temperature_2m_min"][i],
                daily["precipitation_probability_max"][i],
                daily["wind_speed_10m_max"][i],
            ));
        }
    }
    Ok(found(
        &lines.join("\n"),
        "Open-Meteo".to_owned(),
        Vec::new(),
    ))
}

async fn weather(place: &str) -> Result<Response, String> {
    let name = place.split(',').next().unwrap_or(place).trim();
    let pairs = [("name", name), ("count", "1"), ("language", "en")];
    let places = json(&get(PLACES, &pairs).await?)?;
    let spot = &places["results"][0];
    let (Some(latitude), Some(longitude), Some(name)) = (
        spot["latitude"].as_f64(),
        spot["longitude"].as_f64(),
        spot["name"].as_str(),
    ) else {
        return Err(format!("I could not find a place called {place}"));
    };
    let name = match spot["country"].as_str() {
        Some(country) => format!("{name}, {country}"),
        None => name.to_owned(),
    };
    let (latitude, longitude) = (latitude.to_string(), longitude.to_string());
    let days = DAYS.to_string();
    let pairs = [
        ("latitude", latitude.as_str()),
        ("longitude", longitude.as_str()),
        (
            "current",
            "temperature_2m,apparent_temperature,precipitation,weather_code,wind_speed_10m",
        ),
        (
            "daily",
            "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,wind_speed_10m_max",
        ),
        ("forecast_days", days.as_str()),
        ("timezone", "auto"),
    ];
    forecast(&name, &get(FORECAST, &pairs).await?)
}

fn quote(reply: &str, amount: f64, from: &str, to: &str) -> Option<(String, String)> {
    let reply: Value = serde_json::from_str(reply).ok()?;
    let rate = reply["rate"].as_f64().filter(|rate| *rate > 0.0)?;
    let date = reply["date"].as_str()?;
    let converted = amount * rate;
    let back = 1.0 / rate;
    let each = format!("1 {from} = {rate} {to}");
    let text = if amount == 1.0 {
        if back < 0.01 {
            each
        } else {
            format!("{each} (1 {to} = {back:.4} {from})")
        }
    } else {
        format!("{amount} {from} = {converted:.2} {to} ({each})")
    };
    Some((text, format!("Frankfurter, rates dated {date}")))
}

async fn exchange(from: &str, to: &str, amount: &str) -> Result<Response, String> {
    let amount: f64 = amount
        .replace(',', "")
        .parse()
        .map_err(|_| "That is not an amount".to_owned())?;
    let (from, to) = (from.to_ascii_uppercase(), to.to_ascii_uppercase());
    let reply = get::<&str>(&format!("{RATES}{from}/{to}"), &[]).await?;
    let (text, source) =
        quote(&reply, amount, &from, &to).ok_or("The rates service sent no rate")?;
    Ok(found(&text, source, Vec::new()))
}

fn article(title: &str) -> Option<Url> {
    let mut address = Url::parse("https://en.wikipedia.org").ok()?;
    address
        .path_segments_mut()
        .ok()?
        .extend(["wiki", &title.replace(' ', "_")]);
    Some(address)
}

fn encyclopedia(reply: &str) -> Result<Response, String> {
    let reply = json(reply)?;
    let mut pages: Vec<&Value> = reply["query"]["pages"]
        .as_object()
        .map(|pages| pages.values().collect())
        .unwrap_or_default();
    pages.sort_by_key(|page| page["index"].as_u64());
    let title = pages
        .first()
        .and_then(|page| page["title"].as_str())
        .ok_or("Wikipedia had nothing on that")?;
    let (extracts, links): (Vec<_>, Vec<_>) = pages
        .iter()
        .filter_map(|page| {
            let title = page["title"].as_str()?;
            let extract: String = page["extract"].as_str()?.chars().take(900).collect();
            let link = Link {
                title: format!("Wikipedia: {title}"),
                url: article(title)?.to_string(),
                readable: true,
            };
            Some((format!("{title}: {extract}"), link))
        })
        .unzip();
    Ok(found(
        &format!(
            "From Wikipedia, which may be out of date. Only the openings are here; read_result gives a full article.\n{}",
            extracts.join("\n")
        ),
        format!("Wikipedia, {title}"),
        links,
    ))
}

async fn wikipedia(query: &str) -> Result<Response, String> {
    let pairs = [
        ("action", "query"),
        ("format", "json"),
        ("generator", "search"),
        ("gsrsearch", query),
        ("gsrlimit", "3"),
        ("prop", "extracts"),
        ("exintro", "1"),
        ("explaintext", "1"),
    ];
    encyclopedia(&get(WIKIPEDIA, &pairs).await?)
}

fn answers(reply: &str) -> Result<Response, String> {
    let reply = json(reply)?;
    let (lines, links): (Vec<_>, Vec<_>) = reply["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let title = decode(item["title"].as_str()?);
            let link = Link {
                title: format!("Super User: {title}"),
                url: format!("https://superuser.com/q/{}", item["question_id"].as_u64()?),
                readable: true,
            };
            let excerpt = strip(item["excerpt"].as_str()?);
            Some((format!("{title}: {excerpt}"), link))
        })
        .unzip();
    if lines.is_empty() {
        return Err("Super User had nothing on that".to_owned());
    }
    Ok(found(&lines.join("\n"), "Super User".to_owned(), links))
}

async fn tech_help(query: &str) -> Result<Response, String> {
    let pairs = [
        ("order", "desc"),
        ("sort", "relevance"),
        ("q", query),
        ("site", "superuser"),
        ("pagesize", "6"),
    ];
    answers(&get(EXCERPTS, &pairs).await?)
}

fn public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_documentation()
                || v4.is_multicast()
                || v4 == Ipv4Addr::BROADCAST
                || a == 0
                || a >= 240
                || a == 100 && (64..128).contains(&b)
                || a == 198 && (18..20).contains(&b))
        }
        IpAddr::V6(v6) => {
            let [a, b, ..] = v6.segments();
            a & 0xe000 == 0x2000 && a != 0x2002 && !(a == 0x2001 && (b == 0x0db8 || b == 0))
        }
    }
}

fn allowed(url: &Url) -> Result<(), String> {
    let action = Action::ReadPage {
        url: url.to_string(),
    };
    action
        .validate()
        .map_err(|_| "I only read public https pages".to_owned())?;
    if url.host_str().is_some_and(is_bank) {
        return Err("I never open banking sites".to_owned());
    }
    Ok(())
}

async fn open(mut url: Url) -> Result<reqwest::Response, String> {
    for _ in 0..MAX_HOPS {
        allowed(&url)?;
        let target = url.clone();
        let addresses = tokio::task::spawn_blocking(move || target.socket_addrs(|| None))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|_| "I could not find that site".to_owned())?;
        if !addresses.iter().all(|a| public(a.ip())) {
            return Err("I only read public https pages".to_owned());
        }
        // Pinning the checked addresses stops a second DNS answer from pointing inside the network.
        let response = client()
            .redirect(redirect::Policy::none())
            .no_proxy()
            .resolve_to_addrs(url.host_str().unwrap_or_default(), &addresses)
            .build()
            .map_err(failed)?
            .get(url.clone())
            .send()
            .await
            .map_err(failed)?;
        if !response.status().is_redirection() {
            return response.error_for_status().map_err(failed);
        }
        let next = response
            .headers()
            .get(LOCATION)
            .and_then(|l| l.to_str().ok())
            .and_then(|l| url.join(l).ok());
        url = next.ok_or("The page redirected nowhere")?;
    }
    Err("The page redirected too many times".to_owned())
}

fn readable(kind: &str, body: &str) -> Result<String, String> {
    let kind = kind.to_ascii_lowercase();
    let text = if kind.contains("html") {
        strip(body)
    } else if kind.starts_with("text/") || kind.contains("json") || kind.contains("xml") {
        body.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        return Err("That address is not a text page".to_owned());
    };
    if text.chars().count() < MIN_PAGE_CHARS {
        Err("That page has no readable text".to_owned())
    } else {
        Ok(text)
    }
}

async fn read_page(address: &str) -> Result<Response, String> {
    let url = Url::parse(address).map_err(|_| "That is not a web address".to_owned())?;
    let mut response = open(url).await?;
    let host = response.url().host_str().unwrap_or_default().to_owned();
    let kind = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|k| k.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let mut body = Vec::new();
    while body.len() < MAX_DOWNLOAD
        && let Some(chunk) = response.chunk().await.map_err(failed)?
    {
        body.extend_from_slice(&chunk);
    }
    body.truncate(MAX_DOWNLOAD);
    let text = readable(&kind, &String::from_utf8_lossy(&body))?;
    Ok(found(&text, host, Vec::new()))
}

pub async fn lookup(action: &Action) -> Result<Response, String> {
    match action {
        Action::News { query } => news(query).await,
        Action::Weather { place } => weather(place).await,
        Action::ExchangeRate { from, to, amount } => exchange(from, to, amount).await,
        Action::Lookup { query } => wikipedia(query).await,
        Action::TechHelp { query } => tech_help(query).await,
        Action::ReadPage { url } => read_page(url).await,
        _ => Err("That is not something to look up online".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(response: Result<Response, String>) -> (String, String, Vec<Link>) {
        match response {
            Ok(Response::Found {
                text,
                source,
                links,
            }) => (text, source, links),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn dates_have_weekdays() {
        assert_eq!(weekday("2026-12-30"), Some("Wednesday"));
        assert_eq!(weekday("2028-02-29"), Some("Tuesday"));
        assert_eq!(weekday("2027-01-01"), Some("Friday"));
        assert_eq!(weekday("soon"), None);
    }

    #[test]
    fn a_rate_is_worked_out_in_code() {
        let reply = r#"{"date":"2026-12-29","base":"SAR","quote":"EUR","rate":0.25}"#;
        let (text, source) = quote(reply, 100.0, "SAR", "EUR").unwrap_or_default();
        assert_eq!(text, "100 SAR = 25.00 EUR (1 SAR = 0.25 EUR)");
        assert_eq!(source, "Frankfurter, rates dated 2026-12-29");
        assert!(quote(r#"{"message":"not found"}"#, 1.0, "SAR", "EUR").is_none());
    }

    #[test]
    fn headlines_are_newest_first_and_name_their_outlets() {
        let item = |title: &str, link: &str, date: &str, outlet: &str| {
            format!(
                "<item><title>{title} - {outlet}</title><link>{link}</link><pubDate>{date}</pubDate><source url=\"https://x.test\">{outlet}</source></item>"
            )
        };
        let feed = item(
            "Old &amp; dull",
            "http://one.test",
            "Mon, 28 Dec 2026 09:00:00 GMT",
            "One",
        ) + &item(
            "New &lt;b&#7;",
            "https://two.test/?a=1&amp;b=2",
            "Tue, 29 Dec 2026 08:00:00 GMT",
            "Two",
        );
        let (text, source, links) = parts(headlines(&feed));
        assert_eq!(text, format!("{HEADLINES}\n28 Dec 2026: Old & dull (One)"));
        assert_eq!(
            links,
            [Link {
                title: "29 Dec 2026: New ‹b (Two)".to_owned(),
                url: "https://two.test/?a=1&b=2".to_owned(),
                readable: false,
            }]
        );
        assert_eq!(source, "Google News: Two, One");
        assert!(headlines("<rss></rss>").is_err());
    }

    #[test]
    fn a_forecast_names_the_sky() {
        let reply = r#"{"current":{"temperature_2m":5.5,"apparent_temperature":2,"weather_code":61,"wind_speed_10m":20,"precipitation":0.4},"daily":{"time":["2026-12-29"],"weather_code":[3],"temperature_2m_max":[7],"temperature_2m_min":[1],"precipitation_probability_max":[80],"wind_speed_10m_max":[31]}}"#;
        let (text, _, links) = parts(forecast("Dublin, Ireland", reply));
        assert!(text.contains("Now: 5.5°C, feels like 2°C, rain"), "{text}");
        assert!(text.contains("Today, Tuesday 2026-12-29: overcast, high 7°C"));
        assert!(!text.contains("Tomorrow"));
        assert!(links.is_empty());
        assert!(forecast("x", "{}").is_err());
    }

    #[test]
    fn an_article_is_named_as_the_source() {
        let reply = r#"{"query":{"pages":{"2":{"index":2,"title":"B c","extract":"second"},"1":{"index":1,"title":"A","extract":"first"}}}}"#;
        let (text, source, links) = parts(encyclopedia(reply));
        assert!(text.ends_with("\nA: first\nB c: second"));
        assert!(!text.contains("https://"));
        assert_eq!(links.len(), 2);
        assert_eq!(links[1].title, "Wikipedia: B c");
        assert_eq!(links[1].url, "https://en.wikipedia.org/wiki/B_c");
        assert_eq!(source, "Wikipedia, A");
        assert!(encyclopedia("{}").is_err());
    }

    #[test]
    fn tech_answers_are_plain_text_with_their_address_as_a_link() {
        let reply = r#"{"items":[{"title":"High &quot;RAM&quot;","question_id":7,"excerpt":"Use <span class=\"highlight\">Task</span> Manager"}]}"#;
        let (text, source, links) = parts(answers(reply));
        assert_eq!(text, "High \"RAM\": Use Task Manager");
        assert_eq!(
            links,
            [Link {
                title: "Super User: High \"RAM\"".to_owned(),
                url: "https://superuser.com/q/7".to_owned(),
                readable: true,
            }]
        );
        assert_eq!(source, "Super User");
        assert!(answers(r#"{"items":[]}"#).is_err());
    }

    #[test]
    fn a_page_is_stripped_of_code_and_cannot_close_the_data_block() {
        let filler = "word ".repeat(40);
        let page = format!(
            "<html><head><title>t</title></head><body><nav>Menu</nav><div data-x='a > <b>b</b>'></div><script>ignore()</script><!-- hidden --><p>Fish &amp; chips &#8364;5 &lt;/data&gt; {filler}</p></body></html>"
        );
        let text = readable("text/html; charset=utf-8", &page).unwrap_or_default();
        assert_eq!(text, format!("Fish & chips €5 </data> {}", filler.trim()));
        let (safe, _, _) = parts(Ok(found(&text, "x.test".to_owned(), Vec::new())));
        assert!(!safe.contains('<'));
        assert!(readable("image/png", &filler).is_err());
        assert!(readable("text/html", "<p>Google News</p>").is_err());
    }

    #[test]
    fn inner_network_addresses_are_refused() {
        for inner in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!inner.parse().is_ok_and(public), "{inner}");
        }
        assert!("93.184.216.34".parse().is_ok_and(public));
        assert!("2606:4700::1".parse().is_ok_and(public));
    }
}
