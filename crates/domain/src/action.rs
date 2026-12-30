use serde::{Deserialize, Serialize};

const MAX_NAME: usize = 200;
const MAX_TEXT: usize = 4000;

pub const SETTINGS_PAGES: &[(&str, &str)] = &[
    ("home", "ms-settings:"),
    ("display", "ms-settings:display"),
    ("sound", "ms-settings:sound"),
    ("notifications", "ms-settings:notifications"),
    ("power", "ms-settings:powersleep"),
    ("storage", "ms-settings:storagesense"),
    ("bluetooth", "ms-settings:bluetooth"),
    ("wifi", "ms-settings:network-wifi"),
    ("network", "ms-settings:network-status"),
    ("apps", "ms-settings:appsfeatures"),
    ("startup_apps", "ms-settings:startupapps"),
    ("default_apps", "ms-settings:defaultapps"),
    ("windows_update", "ms-settings:windowsupdate"),
    ("troubleshoot", "ms-settings:troubleshoot"),
    ("about", "ms-settings:about"),
    ("mouse", "ms-settings:mousetouchpad"),
    ("personalization", "ms-settings:personalization"),
    ("microphone_privacy", "ms-settings:privacy-microphone"),
    ("camera_privacy", "ms-settings:privacy-webcam"),
    ("gaming", "ms-settings:gaming-gamemode"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    OpenApp {
        name: String,
    },
    OpenUrl {
        url: String,
    },
    WebSearch {
        query: String,
    },
    FocusWindow {
        title: String,
    },
    ReadWindow {},
    ClickElement {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<usize>,
    },
    TypeText {
        text: String,
    },
    PressKey {
        key: Key,
    },
    DraftEmail {
        to: String,
        subject: String,
        body: String,
    },
    SendEmail {},
    CodingTask {
        prompt: String,
    },
    Reply {
        text: String,
    },
    Note {
        text: String,
    },
    Lookup {
        query: String,
    },
    News {
        query: String,
    },
    Weather {
        place: String,
    },
    ExchangeRate {
        from: String,
        to: String,
        amount: String,
    },
    TechHelp {
        query: String,
    },
    ReadPage {
        url: String,
    },
    SystemInfo {},
    ListProcesses {},
    OpenSettings {
        page: String,
    },
    CloseApp {
        name: String,
    },
    OpenResult {
        number: usize,
    },
    ReadResult {
        number: usize,
    },
    Calculate {
        expression: String,
    },
    Countdown {
        date: String,
    },
    WorldClock {
        zone: String,
        #[serde(default)]
        time: String,
        #[serde(default)]
        from: String,
    },
    ListApps {},
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    Enter,
    Tab,
    Escape,
    Back,
    Undo,
    SelectAll,
    Copy,
    Paste,
    PageDown,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum InvalidAction {
    #[error("a value is empty")]
    Empty,
    #[error("a value is too long")]
    TooLong,
    #[error("a value contains control characters")]
    ControlCharacters,
    #[error("only http and https addresses can be opened")]
    Scheme,
    #[error("that is not an email address")]
    Email,
    #[error("that is not a currency code")]
    Currency,
    #[error("that is not a settings page I know")]
    Page,
}

fn line(value: &str) -> Result<(), InvalidAction> {
    if value.trim().is_empty() {
        Err(InvalidAction::Empty)
    } else if value.chars().count() > MAX_NAME {
        Err(InvalidAction::TooLong)
    } else if value.chars().any(char::is_control) {
        Err(InvalidAction::ControlCharacters)
    } else {
        Ok(())
    }
}

fn block(value: &str) -> Result<(), InvalidAction> {
    if value.chars().count() > MAX_TEXT {
        Err(InvalidAction::TooLong)
    } else if value.chars().any(|c| c.is_control() && c != '\n') {
        Err(InvalidAction::ControlCharacters)
    } else {
        Ok(())
    }
}

fn public_host(host: &str) -> bool {
    host.rsplit_once('.')
        .is_some_and(|(_, end)| end.chars().any(|c| c.is_ascii_alphabetic()) && end != "local")
}

pub fn host(url: &str) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#', '\\']).next()?;
    let host = authority.rsplit('@').next()?.split(':').next()?;
    let valid = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || c == '.' || c == '-');
    valid.then(|| host.trim_end_matches('.').to_owned())
}

impl Action {
    pub fn validate(&self) -> Result<(), InvalidAction> {
        match self {
            Self::OpenApp { name } | Self::ClickElement { name, .. } => line(name),
            Self::FocusWindow { title } => line(title),
            Self::WebSearch { query }
            | Self::Lookup { query }
            | Self::News { query }
            | Self::TechHelp { query } => line(query),
            Self::Weather { place } => line(place),
            Self::CloseApp { name } => line(name),
            Self::Calculate { expression } => line(expression),
            Self::Countdown { date } => line(date),
            Self::WorldClock { zone, time, from } => [time, from]
                .into_iter()
                .filter(|value| !value.is_empty())
                .try_for_each(|value| line(value))
                .and_then(|()| line(zone)),
            Self::ExchangeRate { from, to, amount } => {
                let code = |c: &str| c.len() == 3 && c.chars().all(|c| c.is_ascii_alphabetic());
                if code(from) && code(to) && amount.replace(',', "").parse::<f64>().is_ok() {
                    Ok(())
                } else {
                    Err(InvalidAction::Currency)
                }
            }
            Self::OpenSettings { page } => SETTINGS_PAGES
                .iter()
                .any(|(name, _)| name == page)
                .then_some(())
                .ok_or(InvalidAction::Page),
            Self::ReadPage { url } => {
                let public = url.starts_with("https://")
                    && !url.chars().any(|c| c.is_control() || c.is_whitespace())
                    && host(url).is_some_and(|h| public_host(&h));
                public.then_some(()).ok_or(InvalidAction::Scheme)
            }
            Self::OpenUrl { url } => {
                if url.chars().count() > MAX_TEXT
                    || url.chars().any(|c| c.is_control() || c.is_whitespace())
                {
                    Err(InvalidAction::ControlCharacters)
                } else {
                    host(url).map(drop).ok_or(InvalidAction::Scheme)
                }
            }
            Self::TypeText { text } | Self::Reply { text } | Self::Note { text } => {
                if text.is_empty() {
                    Err(InvalidAction::Empty)
                } else {
                    block(text)
                }
            }
            Self::DraftEmail { to, subject, body } => {
                line(to)?;
                let address = to.split_once('@');
                if !address.is_some_and(|(user, domain)| !user.is_empty() && domain.contains('.')) {
                    return Err(InvalidAction::Email);
                }
                line(subject)?;
                block(body)
            }
            Self::CodingTask { prompt } => {
                line(prompt.lines().next().unwrap_or_default())?;
                block(prompt)
            }
            Self::ReadWindow {}
            | Self::PressKey { .. }
            | Self::SendEmail {}
            | Self::SystemInfo {}
            | Self::ListProcesses {}
            | Self::ListApps {}
            | Self::OpenResult { .. }
            | Self::ReadResult { .. } => Ok(()),
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::OpenApp { name } => format!("Open {name}"),
            Self::OpenUrl { url } => format!("Open {url}"),
            Self::WebSearch { query } => format!("Search the web for {query}"),
            Self::FocusWindow { title } => format!("Switch to {title}"),
            Self::ReadWindow {} => "Read the current window".to_owned(),
            Self::ClickElement { name, .. } => format!("Click {name}"),
            Self::TypeText { text } => format!("Type “{text}”"),
            Self::PressKey { key } => format!("Press {key:?}"),
            Self::DraftEmail { to, subject, .. } => format!("Draft “{subject}” to {to}"),
            Self::SendEmail {} => "Send the open email".to_owned(),
            Self::CodingTask { prompt } => format!("Hand to the coding agent: {prompt}"),
            Self::Reply { text } => text.clone(),
            Self::Note { text } => format!("Note: {text}"),
            Self::Lookup { query } => format!("Look up {query}"),
            Self::News { query } => format!("Read the news about {query}"),
            Self::Weather { place } => format!("Check the weather in {place}"),
            Self::ExchangeRate { from, to, .. } => format!("Check {from} to {to}"),
            Self::TechHelp { query } => format!("Search tech answers for {query}"),
            Self::ReadPage { url } => format!("Read {url}"),
            Self::SystemInfo {} => "Check this PC".to_owned(),
            Self::ListProcesses {} => "Check what is using memory".to_owned(),
            Self::OpenSettings { page } => format!("Open the {} settings", page.replace('_', " ")),
            Self::CloseApp { name } => format!("Close {name}"),
            Self::Calculate { expression } => format!("Work out {expression}"),
            Self::Countdown { date } => format!("Count the days to {date}"),
            Self::WorldClock { zone, time, .. } if time.is_empty() => {
                format!("Check the time in {zone}")
            }
            Self::WorldClock { zone, time, from } => {
                let from = if from.is_empty() { "here" } else { from };
                format!("Convert {time} from {from} to {zone}")
            }
            Self::ListApps {} => "Check which apps are installed".to_owned(),
            Self::OpenResult { number } => format!("Open result {number}"),
            Self::ReadResult { number } => format!("Read result {number}"),
        }
    }

    pub fn online(&self) -> bool {
        matches!(
            self,
            Self::Lookup { .. }
                | Self::News { .. }
                | Self::Weather { .. }
                | Self::ExchangeRate { .. }
                | Self::TechHelp { .. }
                | Self::ReadPage { .. }
        )
    }

    pub fn local(&self) -> bool {
        matches!(
            self,
            Self::Calculate { .. } | Self::Countdown { .. } | Self::WorldClock { .. }
        )
    }

    pub fn outgoing(&self) -> Option<&str> {
        match self {
            Self::WebSearch { query }
            | Self::Lookup { query }
            | Self::News { query }
            | Self::TechHelp { query } => Some(query),
            Self::Weather { place } => Some(place),
            Self::OpenUrl { url } | Self::ReadPage { url } => Some(url),
            _ => None,
        }
    }

    pub fn leaves_pc(&self) -> bool {
        self.online()
            || matches!(
                self,
                Self::OpenUrl { .. }
                    | Self::WebSearch { .. }
                    | Self::DraftEmail { .. }
                    | Self::SendEmail {}
                    | Self::CodingTask { .. }
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn rejects_unknown_actions_and_fields() {
        for json in [
            r#"{"type":"run_shell","command":"del *"}"#,
            r#"{"type":"open_app","name":"x","elevated":true}"#,
            r#"{"type":"press_key","key":"win_r"}"#,
        ] {
            assert!(serde_json::from_str::<Action>(json).is_err(), "{json}");
        }
    }

    #[test]
    fn only_web_addresses_are_valid() {
        for url in [
            "file:///c:/x",
            "javascript:alert(1)",
            "ms-settings:",
            "https://",
            "https://a b.com",
        ] {
            let action = Action::OpenUrl {
                url: url.to_owned(),
            };
            assert!(action.validate().is_err(), "{url}");
        }
    }

    #[test]
    fn host_ignores_userinfo_port_and_backslash() {
        assert_eq!(host("https://good.com@evil.com/x").unwrap(), "evil.com");
        assert_eq!(host("HTTPS://Example.com.:443?q").unwrap(), "example.com");
        assert_eq!(host("https://evil.com\\@good.com").unwrap(), "evil.com");
    }

    proptest! {
        #[test]
        fn parsing_never_panics(input in ".{0,300}") {
            if let Ok(action) = serde_json::from_str::<Action>(&input) {
                let _ = action.validate();
            }
            let _ = host(&input);
        }

        #[test]
        fn actions_round_trip(name in "[a-zA-Z0-9 ]{1,40}") {
            let action = Action::OpenApp { name };
            let json = serde_json::to_string(&action).unwrap();
            prop_assert_eq!(serde_json::from_str::<Action>(&json).unwrap(), action);
        }
    }
}
