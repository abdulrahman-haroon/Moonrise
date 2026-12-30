use std::cmp::Reverse;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use moonrise_domain::action::{Action, host};
use moonrise_domain::policy::is_bank;
use moonrise_domain::wire::{Link, Response};
use reqwest::header::{CONTENT_TYPE, LOCATION};
use reqwest::{ClientBuilder, StatusCode, Url, redirect};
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
const MAX_PASSAGE: usize = 400;
const MAX_PASSAGES: usize = 6;
const MIN_PASSAGE: usize = 160;
const TITLE_CREDIT: f64 = 0.9;
const TITLE_BOOST: f64 = 0.8;
const FIGURE_BOOST: f64 = 1.3;
const PAUSE: Duration = Duration::from_secs(1);
const FIGURE_SPAN: usize = 8;
const PASSAGES: &str = "From Wikipedia, which may be out of date. Only the passages closest to the search are here; read_result gives a full article.";
const BUSY: &str = "Wikipedia is too busy to search right now";
const LIMITED: &str = "That service needs a minute before it can be asked again";
const NOTHING: &str = "Wikipedia had nothing on that";
const CITATION: [&str; 5] = ["Retrieved", "ISBN", "doi:", "Archived from", "v t e "];
const COMMON: [&str; 45] = [
    "a", "an", "and", "are", "at", "away", "be", "by", "did", "do", "does", "far", "for", "from",
    "had", "has", "have", "how", "in", "is", "it", "its", "long", "many", "much", "of", "on", "or",
    "s", "than", "that", "the", "there", "to", "was", "were", "what", "when", "where", "which",
    "who", "whom", "whose", "why", "with",
];
const HEADLINES: &str = "Recent headlines, newest first. They cannot be read in the background: to tell the user more about one, use open_result, then its text is shown on the screen.";
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn failed(error: reqwest::Error) -> String {
    format!("The connection failed: {}", error.without_url())
}

fn client() -> ClientBuilder {
    reqwest::Client::builder()
        .user_agent(concat!("Moonrise/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(8))
}

async fn get<V: AsRef<str>>(base: &str, query: &[(&str, V)]) -> Result<String, String> {
    let mut address = Url::parse(base).map_err(|e| e.to_string())?;
    if !query.is_empty() {
        let pairs = query.iter().map(|(key, value)| (*key, value.as_ref()));
        address.query_pairs_mut().extend_pairs(pairs);
    }
    let reply = client()
        .build()
        .map_err(failed)?
        .get(address)
        .send()
        .await
        .map_err(failed)?;
    if reply.status() == StatusCode::TOO_MANY_REQUESTS {
        return Err(LIMITED.to_owned());
    }
    reply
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
    let mut text = text.replace('<', "‹");
    if let Some((end, _)) = text.char_indices().nth(MAX_CHARS) {
        text.truncate(text[..end].rfind(' ').unwrap_or(end));
    }
    Response::Found {
        text,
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

fn keywords(query: &str) -> Vec<&str> {
    let mut kept: Vec<&str> = Vec::new();
    for word in query.split_whitespace() {
        let word = word.trim_matches(|c: char| c.is_ascii_punctuation() && !"+#".contains(c));
        if !word.is_empty()
            && !kept.contains(&word)
            && !COMMON.contains(&word.to_lowercase().as_str())
        {
            kept.push(word);
        }
    }
    if kept.is_empty() {
        kept.push(query);
    }
    kept
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty() && !COMMON.contains(word))
        .map(str::to_owned)
        .collect()
}

fn stem(word: &str) -> &str {
    match word.char_indices().rev().nth(1) {
        Some((end, _)) if end > 4 => &word[..end],
        _ => word,
    }
}

fn mentions(words: &[String], term: &str) -> bool {
    words.iter().any(|word| word.starts_with(term))
}

fn citation(passage: &str) -> bool {
    CITATION.iter().any(|mark| passage.contains(mark))
        || passage.split(' ').any(|word| {
            word.strip_suffix(").").is_some_and(|word| {
                let digits = word.trim_start_matches('(');
                digits.len() == 4 && digits.bytes().all(|b| b.is_ascii_digit())
            })
        })
}

fn passages(text: &str) -> Vec<String> {
    let mut passages = Vec::new();
    let mut passage = String::new();
    for word in text.split_whitespace() {
        if !passage.is_empty() {
            passage.push(' ');
        }
        passage.push_str(word);
        let full =
            passage.len() > MIN_PASSAGE && word.ends_with('.') || passage.len() > MAX_PASSAGE;
        if full {
            passages.push(std::mem::take(&mut passage));
        }
    }
    if !passage.is_empty() {
        passages.push(passage);
    }
    let mut opening = true;
    passages.retain(|p| std::mem::take(&mut opening) || !citation(p));
    passages
}

fn articles(replies: &[Value]) -> Vec<(&str, Vec<String>)> {
    let mut articles: Vec<(&str, Vec<String>)> = Vec::new();
    for reply in replies {
        let mut pages: Vec<&Value> = reply["query"]["pages"]
            .as_object()
            .map(|pages| pages.values().collect())
            .unwrap_or_default();
        pages.sort_by_key(|page| page["index"].as_u64());
        for page in pages {
            let content = &page["cirrusdoc"][0]["source"];
            let text = content["text"].as_str().or(page["extract"].as_str());
            if let (Some(title), Some(text)) = (page["title"].as_str(), text)
                && !articles.iter().any(|(known, _)| *known == title)
            {
                let boxes = content["auxiliary_text"].as_array().into_iter().flatten();
                let texts = [text].into_iter().chain(boxes.filter_map(Value::as_str));
                articles.push((title, texts.flat_map(passages).collect()));
            }
        }
    }
    articles
}

fn closest(query: &str, articles: &[(&str, Vec<String>)]) -> Vec<(usize, usize)> {
    let asked = words(query);
    let mut terms: Vec<&str> = asked.iter().map(|word| stem(word)).collect();
    terms.sort_unstable();
    terms.dedup();
    let split: Vec<Vec<Vec<String>>> = articles
        .iter()
        .map(|(_, passages)| passages.iter().map(|p| words(p)).collect())
        .collect();
    let total = split.iter().flatten().count() as f64;
    let weights: Vec<(&str, f64)> = terms
        .into_iter()
        .map(|term| {
            let hits = split.iter().flatten().filter(|p| mentions(p, term)).count();
            (term, (1.0 + total / (1.0 + hits as f64)).ln())
        })
        .collect();
    let mut ranked: Vec<(f64, usize, usize)> = Vec::new();
    for (a, ((title, _), passages)) in articles.iter().zip(&split).enumerate() {
        let title = words(title);
        let named = |word: &&String| weights.iter().any(|(term, _)| word.starts_with(term));
        let fit = title.iter().filter(named).count() as f64 / title.len().max(1) as f64;
        for (p, passage) in passages.iter().enumerate() {
            let score: f64 = weights
                .iter()
                .map(|(term, weight)| {
                    if mentions(passage, term) {
                        *weight
                    } else if mentions(&title, term) {
                        weight * TITLE_CREDIT
                    } else {
                        0.0
                    }
                })
                .sum();
            let measured = passage.windows(FIGURE_SPAN).any(|span| {
                span.iter()
                    .any(|w| w.starts_with(|c: char| c.is_ascii_digit()))
                    && weights
                        .iter()
                        .any(|(term, _)| !mentions(&title, term) && mentions(span, term))
            });
            let boost = if measured { FIGURE_BOOST } else { 1.0 };
            ranked.push((score * boost * (1.0 + TITLE_BOOST * fit * fit), a, p));
        }
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    ranked.truncate(MAX_PASSAGES);
    ranked.into_iter().map(|(_, a, p)| (a, p)).collect()
}

fn encyclopedia(query: &str, replies: &[Value]) -> Result<Response, String> {
    let articles = articles(replies);
    let mut chosen: Vec<(usize, Vec<usize>)> = Vec::new();
    for (article, passage) in closest(query, &articles) {
        match chosen.iter_mut().find(|(known, _)| *known == article) {
            Some((_, picked)) => picked.push(passage),
            None => chosen.push((article, vec![passage])),
        }
    }
    if !articles.is_empty() && !chosen.iter().any(|(known, _)| *known == 0) {
        chosen.push((0, Vec::new()));
    }
    let asked = words(query);
    let subject = |article: usize| {
        let title = words(articles[article].0);
        !title.is_empty()
            && title
                .iter()
                .all(|word| asked.iter().any(|said| stem(said) == stem(word)))
    };
    chosen.sort_by_key(|(article, picked)| (!subject(*article), Reverse(picked.len())));
    if chosen.is_empty() {
        return Err(NOTHING.to_owned());
    }
    let mut texts = Vec::new();
    let mut links = Vec::new();
    for (rank, (index, picked)) in chosen.iter().enumerate() {
        let (title, passages) = &articles[*index];
        let opening = if rank == 0 { 0..2 } else { 0..1 };
        let rest = picked.iter().copied().filter(|p| !opening.contains(p));
        let shown: Vec<&str> = opening
            .clone()
            .chain(rest)
            .filter_map(|p| passages.get(p).map(String::as_str))
            .collect();
        texts.push(format!("{title}: {}", shown.join(" … ")));
        links.push(Link {
            title: format!("Wikipedia: {title}"),
            url: article(title).ok_or(NOTHING)?.to_string(),
            readable: true,
        });
    }
    let titles: Vec<&str> = chosen.iter().map(|(index, _)| articles[*index].0).collect();
    Ok(found(
        &format!("{PASSAGES}\n{}", texts.join("\n")),
        format!("Wikipedia, {}", titles.join("; ")),
        links,
    ))
}

fn searched(reply: &str) -> Result<Value, String> {
    let reply = json(reply)?;
    match reply["error"]["code"].as_str() {
        None => Ok(reply),
        Some("ratelimited") => Err(LIMITED.to_owned()),
        Some(code) if code.contains("too-busy") => Err(BUSY.to_owned()),
        Some(_) => Err("Wikipedia could not run that search".to_owned()),
    }
}

async fn search(query: &str, profile: &str) -> Result<Value, String> {
    let pairs = [
        ("action", "query"),
        ("format", "json"),
        ("generator", "search"),
        ("gsrsearch", query),
        ("gsrqiprofile", profile),
        ("gsrlimit", "3"),
        ("prop", "cirrusdoc|extracts"),
        ("cdincludes", "text|auxiliary_text"),
        ("exintro", "1"),
        ("explaintext", "1"),
    ];
    searched(&get(WIKIPEDIA, &pairs).await?)
}

fn answered(query: &str, replies: [Result<Value, String>; 2]) -> Result<Response, String> {
    let mut failure = None;
    let mut read = Vec::new();
    for reply in replies {
        match reply {
            Ok(reply) => read.push(reply),
            Err(reason) => failure = Some(reason),
        }
    }
    encyclopedia(query, &read).map_err(|nothing| failure.unwrap_or(nothing))
}

async fn wikipedia(query: &str) -> Result<Response, String> {
    let keywords = keywords(query);
    let (every, any) = (keywords.join(" "), keywords.join(" OR "));
    let mut exact = search(&every, "engine_autoselect").await;
    let wide = search(&any, "classic").await;
    if [&exact, &wide]
        .iter()
        .all(|r| r.as_ref().is_err_and(|e| e == BUSY))
    {
        tokio::time::sleep(PAUSE).await;
        exact = search(&every, "engine_autoselect").await;
    }
    answered(query, [exact, wide])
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

    fn page(title: &str, text: &str, boxes: &[&str]) -> Value {
        serde_json::json!({
            "title": title,
            "cirrusdoc": [{ "source": { "text": text, "auxiliary_text": boxes } }]
        })
    }

    fn reply(pages: &[Value]) -> Value {
        let pages: serde_json::Map<String, Value> = pages
            .iter()
            .enumerate()
            .map(|(i, page)| {
                let mut page = page.clone();
                page["index"] = (i + 1).into();
                ((pages.len() - i).to_string(), page)
            })
            .collect();
        serde_json::json!({ "query": { "pages": pages } })
    }

    #[test]
    fn every_way_of_asking_the_distance_to_mars_finds_the_figure() {
        let mars = page(
            "Mars",
            "Mars is the fourth planet from the Sun. It is also known as the \"Red Planet\", for its orange-red appearance. Mars is a desert-like rocky planet with a tenuous atmosphere that is primarily carbon dioxide (CO2). The solar day (or sol) on Mars is only slightly longer than an Earth day: 24 hours, 39 minutes, and 35.244 seconds. A Martian year is equal to 1.8809 Earth years, or 1 year, 320 days, and 18.2 hours.",
            &[],
        );
        let history = "Astronomers have studied this orbit for centuries. ".repeat(20);
        let orbit = page(
            "Orbit of Mars",
            &format!(
                "{history}Mars has an orbit with a semimajor axis of 1.524 astronomical units (228 million km) (12.673 light minutes), and an eccentricity of 0.0934. The planet orbits the Sun in 687 days and travels 9.55 AU in doing so, making the average orbital speed 24 km/s. The eccentricity is greater than that of any other planet except Mercury, and this causes a large difference between the aphelion and perihelion distances. Mars comes closer to Earth more than any other planet except Venus at its nearest—56 million km is the closest distance between Mars and Earth, whereas the closest Venus comes to Earth is 40 million km."
            ),
            &["Closest approach to Earth 0.3727 55.76 Farthest distance from Earth 2.675 400.2"],
        );
        let replies = [reply(&[mars, orbit])];
        for query in [
            "distance from Earth to Mars",
            "distance to Mars",
            "distance from Earth to Mars how far away is Mars",
        ] {
            let (text, source, links) = parts(encyclopedia(query, &replies));
            assert!(
                text.contains("56 million km is the closest"),
                "{query}: {text}"
            );
            assert!(text.contains("may be out of date"));
            assert!(source.contains("Orbit of Mars"), "{query}: {source}");
            assert!(links.iter().all(|link| link.readable));
        }
        assert_eq!(
            keywords("distance from Earth to Mars, how far away is Mars?"),
            ["distance", "Earth", "Mars"]
        );
    }

    #[test]
    fn the_best_match_stays_even_when_other_articles_say_more() {
        let history = page(
            "History of the telephone",
            "Alexander Graham Bell was awarded the first patent (1876).",
            &[],
        );
        let claims = "Many people invented a telephone, and who invented the telephone first is disputed by those who invented others. ".repeat(20);
        let others = page("Telephone claims", &claims, &[]);
        let replies = [reply(&[history, others])];
        let (text, _, _) = parts(encyclopedia("who invented the telephone", &replies));
        assert!(text.contains("Alexander Graham Bell"), "{text}");
    }

    #[test]
    fn a_long_text_is_never_cut_inside_a_number() {
        let text = format!("{} 1,234,567 people", "x".repeat(MAX_CHARS - 5));
        let (cut, _, _) = parts(Ok(found(&text, String::new(), Vec::new())));
        assert!(!cut.contains('1'));
    }

    #[test]
    fn a_busy_search_is_not_reported_as_nothing_found() {
        let busy = r#"{"error":{"code":"cirrussearch-too-busy-error","info":"Search is currently too busy. Please try again later."}}"#;
        let failed = || searched(busy);
        assert_eq!(failed().unwrap_err(), BUSY);
        assert_ne!(
            searched(r#"{"error":{"code":"badvalue"}}"#).unwrap_err(),
            BUSY
        );
        let empty = || searched(r#"{"batchcomplete":""}"#);
        let reason = |replies| answered("Mars", replies).unwrap_err();
        assert_eq!(reason([failed(), failed()]), BUSY);
        assert_eq!(reason([empty(), failed()]), BUSY);
        assert_eq!(reason([empty(), empty()]), NOTHING);
        let good = Ok(reply(&[page("Mars", "A planet.", &[])]));
        assert!(answered("Mars", [failed(), good]).is_ok());
    }

    #[test]
    fn a_figure_in_the_info_box_is_found_and_citations_are_not() {
        let ghent = page(
            "Ghent",
            "Ghent is a city and a municipality in the East Flanders province of the Flemish Region of Belgium. It is the capital and largest city of the province and the third largest in the country. Smith, J. (2011). Population and housing in Ghent. \"Population of Ghent 2011\". Retrieved 22 August 2026.",
            &[
                "Area • Total 157.77 km2 Population (2022-01-01) • Total 265,086 <b> • Density 1,680.2/km2",
            ],
        );
        let (text, source, _) = parts(encyclopedia("population of Ghent", &[reply(&[ghent])]));
        assert!(text.contains("265,086 ‹b>"), "{text}");
        assert!(!text.contains("Retrieved"), "{text}");
        assert_eq!(source, "Wikipedia, Ghent");
    }

    #[test]
    fn an_article_without_its_full_text_falls_back_to_the_opening() {
        let bare = serde_json::json!({ "title": "B c", "extract": "second" });
        let replies = [reply(std::slice::from_ref(&bare)), reply(&[bare])];
        let (text, _, links) = parts(encyclopedia("b", &replies));
        assert!(text.ends_with("\nB c: second"));
        assert_eq!(
            links,
            [Link {
                title: "Wikipedia: B c".to_owned(),
                url: "https://en.wikipedia.org/wiki/B_c".to_owned(),
                readable: true,
            }]
        );
    }

    #[test]
    fn search_words_keep_names_and_drop_operators() {
        assert_eq!(keywords("who made \"C++\" -fast"), ["made", "C++", "fast"]);
        assert_eq!(keywords("the who"), ["the who"]);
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
