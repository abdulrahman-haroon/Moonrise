const NAMES: &[(&str, &str)] = &[
    ("saudi riyal", "SAR"),
    ("saudi reality", "SAR"),
    ("qatari riyal", "QAR"),
    ("omani rial", "OMR"),
    ("indian rupee", "INR"),
    ("pakistani rupee", "PKR"),
    ("us dollar", "USD"),
    ("american dollar", "USD"),
    ("canadian dollar", "CAD"),
    ("australian dollar", "AUD"),
    ("kuwaiti dinar", "KWD"),
    ("bahraini dinar", "BHD"),
    ("turkish lira", "TRY"),
    ("swiss franc", "CHF"),
    ("egyptian pound", "EGP"),
    ("british pound", "GBP"),
    ("saudi", "SAR"),
    ("riyal", "SAR"),
    ("sar", "SAR"),
    ("euro", "EUR"),
    ("eur", "EUR"),
    ("dollar", "USD"),
    ("usd", "USD"),
    ("pound", "GBP"),
    ("sterling", "GBP"),
    ("gbp", "GBP"),
    ("dirham", "AED"),
    ("aed", "AED"),
    ("inr", "INR"),
    ("pkr", "PKR"),
    ("yen", "JPY"),
    ("jpy", "JPY"),
    ("yuan", "CNY"),
    ("franc", "CHF"),
    ("lira", "TRY"),
];

#[derive(Debug, Clone, PartialEq)]
pub struct Conversion {
    pub amount: f64,
    pub codes: Vec<&'static str>,
}

pub fn conversion(heard: &str) -> Conversion {
    let words: Vec<String> = heard
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .replace(',', "")
                .to_lowercase()
        })
        .collect();
    let mut codes = Vec::new();
    let mut amount = None;
    let mut counted = None;
    let mut at = 0;
    while at < words.len() {
        if let Ok(number) = words[at].parse::<f64>() {
            amount = Some((number, codes.len()));
        }
        let found = NAMES.iter().find_map(|(name, code)| {
            let parts: Vec<&str> = name.split(' ').collect();
            let said = words.get(at..at + parts.len())?;
            said.iter()
                .zip(&parts)
                .all(|(word, part)| word == part || word.strip_suffix('s') == Some(part))
                .then_some((*code, parts.len()))
        });
        let Some((code, length)) = found else {
            at += 1;
            continue;
        };
        if amount.is_some_and(|(_, before)| before == codes.len()) && counted.is_none() {
            counted = Some(code);
        }
        if !codes.contains(&code) {
            codes.push(code);
        }
        at += length;
    }
    if let Some(first) = counted {
        codes.sort_by_key(|code| *code != first);
    }
    Conversion {
        amount: amount.map_or(1.0, |(number, _)| number),
        codes,
    }
}

pub fn asks_for_rate(heard: &str) -> bool {
    let lower = heard.to_lowercase();
    ["exchange rate", "currency exchange", "currency rate"]
        .iter()
        .any(|phrase| lower.contains(phrase))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn currencies_keep_the_spoken_direction() {
        let said = |text: &str| conversion(text).codes;
        assert_eq!(said("from Saudi reality to Euro."), ["SAR", "EUR"]);
        assert_eq!(said("Saudi riyals to euros"), ["SAR", "EUR"]);
        assert_eq!(said("today's currency exchange"), [""; 0]);
        let converted = conversion("how many riyals is 1,000 euros?");
        assert_eq!(converted.amount, 1000.0);
        assert_eq!(converted.codes, ["EUR", "SAR"]);
    }
}
