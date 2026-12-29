use crate::action::{Action, Key};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Stop,
    Cancel,
    Confirm,
    Pick(usize),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    Control(Control),
    Action(Action),
    Plan,
    Nothing,
}

const FILLERS: &[&str] = &[
    "please",
    "hey ishara",
    "okay ishara",
    "ishara",
    "can you",
    "could you",
    "would you",
    "i want you to",
    "um",
    "uh",
    "okay",
];
const VERBS: &[&str] = &[
    "open",
    "launch",
    "start",
    "search",
    "type",
    "click",
    "switch",
    "go",
    "send",
    "draft",
    "write",
    "read",
    "find",
    "play",
    "close",
    "press",
    "email",
    "tell",
    "compare",
    "give",
    "summarise",
    "summarize",
];
const NUMBERS: &[&str] = &[
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
];

fn clean(heard: &str) -> String {
    let mut text = heard.trim().trim_end_matches(['.', '!', '?', ',']).trim();
    loop {
        let before = text;
        for filler in FILLERS {
            if let Some(head) = text.get(..filler.len())
                && head.eq_ignore_ascii_case(filler)
            {
                let rest = &text[filler.len()..];
                if rest.is_empty() || rest.starts_with([' ', ',']) {
                    text = rest.trim_start_matches([' ', ',']);
                }
            }
        }
        if let Some(cut) = text.len().checked_sub(" please".len())
            && text
                .get(cut..)
                .is_some_and(|t| t.eq_ignore_ascii_case(" please"))
        {
            text = text[..cut].trim_end_matches([' ', ',']);
        }
        if text == before {
            return text.to_owned();
        }
    }
}

fn after<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes.iter().find_map(|p| {
        let head = text.get(..p.len())?;
        let rest = text.get(p.len()..)?.strip_prefix(' ')?.trim();
        (head.eq_ignore_ascii_case(p) && !rest.is_empty()).then_some(rest)
    })
}

fn is_compound(lower: &str) -> bool {
    lower.contains(" then ")
        || lower
            .replace(", ", " and ")
            .split(" and ")
            .skip(1)
            .any(|rest| VERBS.iter().any(|v| rest.split(' ').next() == Some(*v)))
}

fn number(word: &str) -> Option<usize> {
    let word = word
        .strip_prefix("number ")
        .or_else(|| word.strip_prefix("the "))
        .unwrap_or(word);
    let word = word.strip_suffix(" one").unwrap_or(word);
    let ordinal = ["first", "second", "third", "fourth", "fifth"]
        .iter()
        .position(|w| *w == word);
    NUMBERS
        .iter()
        .position(|w| *w == word)
        .or(ordinal)
        .map(|i| i + 1)
        .or_else(|| word.parse().ok().filter(|n| (1..=9).contains(n)))
}

fn address(target: &str) -> Option<String> {
    let joined = target.replace(" dot ", ".");
    if joined.starts_with("http://") || joined.starts_with("https://") {
        return (!joined.contains(' ')).then_some(joined);
    }
    let (host, _) = joined.split_once('/').unwrap_or((&joined, ""));
    let looks_like_domain = !joined.contains(' ')
        && host.rsplit_once('.').is_some_and(|(name, tld)| {
            !name.is_empty()
                && ["com", "org", "net", "io", "dev", "uk", "edu", "ai"]
                    .contains(&tld.to_ascii_lowercase().as_str())
        });
    looks_like_domain.then(|| format!("https://{joined}"))
}

fn control(lower: &str) -> Option<Control> {
    match lower {
        "stop" | "stop it" | "stop everything" => Some(Control::Stop),
        "cancel" | "never mind" | "nevermind" | "no" | "don't send" | "don't send it" => {
            Some(Control::Cancel)
        }
        "confirm" | "yes" | "yes do it" | "send it" | "do it" | "go ahead" => {
            Some(Control::Confirm)
        }
        other => number(other).map(Control::Pick),
    }
}

fn command(text: &str) -> Option<Action> {
    let owned = |s: &str| s.to_owned();
    match text.to_lowercase().as_str() {
        "undo" | "undo that" => return Some(Action::PressKey { key: Key::Undo }),
        "go back" => return Some(Action::PressKey { key: Key::Back }),
        "press enter" => return Some(Action::PressKey { key: Key::Enter }),
        "press escape" => return Some(Action::PressKey { key: Key::Escape }),
        "press tab" => return Some(Action::PressKey { key: Key::Tab }),
        "select all" => {
            return Some(Action::PressKey {
                key: Key::SelectAll,
            });
        }
        "copy" | "copy that" => return Some(Action::PressKey { key: Key::Copy }),
        "paste" | "paste that" => return Some(Action::PressKey { key: Key::Paste }),
        "read this window" | "read the window" | "what's on screen" => {
            return Some(Action::ReadWindow {});
        }
        _ => {}
    }
    if let Some(text) = after(text, &["type"]) {
        return Some(Action::TypeText { text: owned(text) });
    }
    if let Some(prompt) = after(
        text,
        &["ask the coding agent to", "coding task", "ask copilot to"],
    ) {
        return Some(Action::CodingTask {
            prompt: owned(prompt),
        });
    }
    if is_compound(&text.to_lowercase()) {
        return None;
    }
    if let Some(query) = after(
        text,
        &["search the web for", "search for", "google", "search"],
    ) {
        return Some(Action::WebSearch {
            query: owned(query),
        });
    }
    if let Some(name) = after(text, &["click on", "click"]) {
        return Some(Action::ClickElement {
            name: owned(name),
            target: None,
        });
    }
    if let Some(title) = after(text, &["switch to"]) {
        return Some(Action::FocusWindow {
            title: owned(title),
        });
    }
    if let Some(target) = after(text, &["go to", "open", "launch", "start"]) {
        if let Some(url) = address(target) {
            return Some(Action::OpenUrl { url });
        }
        let name = after(target, &["the"]).unwrap_or(target);
        return (name.split(' ').count() <= 4).then(|| Action::OpenApp { name: owned(name) });
    }
    None
}

pub fn route(heard: &str) -> Route {
    let text = clean(heard);
    if text.is_empty() {
        return Route::Nothing;
    }
    if let Some(control) = control(&text.to_lowercase()) {
        return Route::Control(control);
    }
    command(&text).map_or(Route::Plan, Route::Action)
}

pub fn rank<S: AsRef<str>>(query: &str, names: &[S]) -> Vec<usize> {
    let normalise = |s: &str| {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == ' ')
            .collect::<String>()
    };
    let query = normalise(query);
    let compact = query.replace(' ', "");
    if compact.is_empty() {
        return Vec::new();
    }
    let score = |name: &str| {
        let name = normalise(name);
        if name == query || name.replace(' ', "") == compact {
            Some(0)
        } else if name.split(' ').any(|w| w == query) || name.ends_with(&format!(" {query}")) {
            Some(1)
        } else if name.starts_with(&query) {
            Some(2)
        } else {
            None
        }
    };
    let scored: Vec<(usize, u8)> = names
        .iter()
        .enumerate()
        .filter_map(|(i, n)| score(n.as_ref()).map(|s| (i, s)))
        .collect();
    let best = scored.iter().map(|(_, s)| *s).min();
    scored
        .into_iter()
        .filter(|(_, s)| Some(*s) == best)
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn action(heard: &str) -> Action {
        match route(heard) {
            Route::Action(action) => action,
            other => panic!("{heard}: {other:?}"),
        }
    }

    #[test]
    fn simple_commands_need_no_model() {
        let open = |n: &str| Action::OpenApp { name: n.to_owned() };
        assert_eq!(action("Open Firefox."), open("Firefox"));
        assert_eq!(
            action("Hey Ishara, could you open the Calculator please?"),
            open("Calculator")
        );
        assert_eq!(
            action("go to github dot com"),
            Action::OpenUrl {
                url: "https://github.com".to_owned()
            }
        );
        assert_eq!(
            action("search for salt and pepper"),
            Action::WebSearch {
                query: "salt and pepper".to_owned()
            }
        );
        assert_eq!(
            action("type Hello and open the door"),
            Action::TypeText {
                text: "Hello and open the door".to_owned()
            }
        );
    }

    #[test]
    fn compound_and_open_ended_requests_go_to_the_planner() {
        for heard in [
            "open Firefox and search for rust",
            "search for the Rust blog, open the newest post and tell me one feature",
            "search for flights to Rome and compare the prices",
            "send the report to Sam",
            "open the file I was working on yesterday afternoon",
            "what is on my calendar",
        ] {
            assert_eq!(route(heard), Route::Plan, "{heard}");
        }
    }

    #[test]
    fn control_words() {
        let control = |c| Route::Control(c);
        assert_eq!(route("Stop!"), control(Control::Stop));
        assert_eq!(route("never mind"), control(Control::Cancel));
        assert_eq!(route("Send it."), control(Control::Confirm));
        for two in ["two", "number two", "the second one", "2"] {
            assert_eq!(route(two), control(Control::Pick(2)), "{two}");
        }
        assert_eq!(route("  um  "), Route::Nothing);
    }

    #[test]
    fn ranking_prefers_exact_matches_and_returns_ties() {
        let names = [
            "Visual Studio 2022",
            "Visual Studio Code",
            "Firefox",
            "Steam",
        ];
        assert_eq!(rank("firefox", &names), [2]);
        assert_eq!(rank("fire fox", &names), [2]);
        assert_eq!(rank("visual studio", &names), [0, 1]);
        assert_eq!(rank("code", &names), [1]);
        assert!(rank("photoshop", &names).is_empty());
        assert!(rank("!!", &names).is_empty());
    }

    proptest! {
        #[test]
        fn routing_never_panics(heard in "\\PC{0,80}") {
            let _ = route(&heard);
        }
    }
}
