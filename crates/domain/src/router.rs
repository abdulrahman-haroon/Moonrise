use crate::action::{Action, Key};
use crate::currency::{asks_for_rate, conversion};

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
    "can i",
    "can we",
    "oh",
    "hey",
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

const SITES: &[(&str, &str)] = &[
    ("skyscanner", "skyscanner.net"),
    ("google flights", "google.com/travel/flights"),
    ("kayak", "kayak.com"),
    ("momondo", "momondo.com"),
    ("google", "google.com"),
    ("youtube", "youtube.com"),
    ("gmail", "mail.google.com"),
    ("github", "github.com"),
    ("wikipedia", "wikipedia.org"),
    ("booking", "booking.com"),
    ("amazon", "amazon.com"),
    ("linkedin", "linkedin.com"),
];

#[derive(Debug, PartialEq, Eq)]
pub enum Memory {
    Name(String),
    Remember(String),
    Forget(String),
    Recall,
}

pub fn memory(heard: &str) -> Option<Memory> {
    let text = clean(heard);
    let lower = text.to_lowercase();
    if matches!(
        lower.as_str(),
        "what do you remember" | "what do you know about me"
    ) {
        return Some(Memory::Recall);
    }
    let name = after(
        &text,
        &[
            "your name is",
            "your name will be",
            "call yourself",
            "i'll call you",
            "i will call you",
            "i'm going to call you",
        ],
    );
    if let Some(name) = name {
        let name = name.trim_matches(|c: char| !c.is_alphanumeric());
        return (!name.is_empty() && name.split(' ').count() <= 2)
            .then(|| Memory::Name(name.to_owned()));
    }
    if let Some(fact) = after(&text, &["remember that", "remember"]) {
        return Some(Memory::Remember(fact.to_owned()));
    }
    after(&text, &["forget that", "forget about", "forget"])
        .filter(|f| !matches!(f.to_lowercase().as_str(), "it" | "that" | "about it"))
        .map(|f| Memory::Forget(f.to_owned()))
}

fn close(heard: &str, name: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (heard.chars().collect(), name.chars().collect());
    if a == b {
        return true;
    }
    if b.len() < 4 || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    a.len().max(b.len()) - start - end <= 1
}

pub fn wake(heard: &str, name: &str) -> Option<String> {
    let name: Vec<String> = name.split_whitespace().map(str::to_lowercase).collect();
    let words: Vec<&str> = heard.split_whitespace().collect();
    let bare = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    if name.is_empty() {
        return None;
    }
    let unglued = |w: String| {
        ["hey", "hai", "ha", "hi"]
            .iter()
            .find_map(|greeting| w.strip_prefix(greeting).filter(|left| *left == name[0]))
            .map(str::to_owned)
            .unwrap_or(w)
    };
    let mut rest = words.as_slice();
    let mut called = false;
    loop {
        let skip = rest
            .first()
            .is_some_and(|w| matches!(bare(w).as_str(), "hey" | "hi" | "ok" | "okay"));
        let said = &rest[usize::from(skip)..];
        let first: Vec<String> = said
            .iter()
            .take(name.len())
            .map(|w| unglued(bare(w)))
            .collect();
        if said.len() < name.len() || !close(&first.join(" "), &name.join(" ")) {
            break;
        }
        rest = &said[name.len()..];
        called = true;
    }
    called.then(|| rest.join(" "))
}

fn address(target: &str) -> Option<String> {
    let letters = |s: &str| {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let said = letters(target);
    if let Some((_, site)) = SITES.iter().find(|(name, _)| letters(name) == said) {
        return Some(format!("https://{site}"));
    }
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

const ASKING: &[&str] = &[
    "what", "what's", "whats", "who", "who's", "when", "where", "why", "how", "which", "is", "are",
    "does", "was", "tell me", "give me",
];

const ON_THIS_PC: &[&str] = &[
    "open", "browser", "firefox", "chrome", "edge", "tab", "youtube", "google", "website", "site",
    "page", "window", "screen", "click", "type", "search", "mail", "email", "inbox", "message",
    "file", "folder", "app", "this", "these", "here", "my", "you", "your", "time", "date",
];

fn question(text: &str) -> Option<Action> {
    let lower = text.to_lowercase();
    let on_this_pc = lower
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .any(|word| ON_THIS_PC.contains(&word))
        || lower.contains("go to");
    let asking = ASKING.iter().any(|start| after(text, &[start]).is_some())
        || conversion(text).codes.len() > 1
        || asks_for_rate(text);
    (asking && !on_this_pc).then(|| Action::Lookup {
        query: text.to_owned(),
    })
}

pub fn route(heard: &str) -> Route {
    let text = clean(heard);
    if text.is_empty() {
        return Route::Nothing;
    }
    if let Some(control) = control(&text.to_lowercase()) {
        return Route::Control(control);
    }
    command(&text)
        .or_else(|| question(&text))
        .map_or(Route::Plan, Route::Action)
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
    fn questions_are_answered_without_the_browser() {
        for heard in [
            "Can you give me today's currency exchange?",
            "What's the weather in Dublin today?",
            "Who is the president of France",
            "How much is 100 euros in riyals?",
            "Saudi riyal to euro",
        ] {
            assert!(matches!(action(heard), Action::Lookup { .. }), "{heard}");
        }
    }

    #[test]
    fn requests_that_name_the_browser_or_this_pc_are_not_questions() {
        for heard in [
            "Open Firefox and search for today's currency exchange",
            "What is on this page?",
            "Show me the euro rate on Google",
            "What's in my inbox?",
            "What time is it?",
            "find flights to Rome",
        ] {
            assert!(
                !matches!(route(heard), Route::Action(Action::Lookup { .. })),
                "{heard}"
            );
        }
        assert!(matches!(action("open Firefox"), Action::OpenApp { .. }));
        assert!(matches!(
            action("search for the euro rate"),
            Action::WebSearch { .. }
        ));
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
    fn known_sites_open_as_pages() {
        assert_eq!(
            route("Can I open Skyscanner?"),
            action_route("https://skyscanner.net")
        );
        assert_eq!(
            route("open Sky's Canner."),
            action_route("https://skyscanner.net")
        );
    }

    fn action_route(url: &str) -> Route {
        Route::Action(Action::OpenUrl {
            url: url.to_owned(),
        })
    }

    #[test]
    fn memory_comes_only_from_plain_commands() {
        assert_eq!(
            memory("Your name is Nova."),
            Some(Memory::Name("Nova".to_owned()))
        );
        assert_eq!(
            memory("remember that I fly from Dublin"),
            Some(Memory::Remember("I fly from Dublin".to_owned()))
        );
        assert_eq!(
            memory("forget Dublin"),
            Some(Memory::Forget("Dublin".to_owned()))
        );
        assert_eq!(memory("what do you remember?"), Some(Memory::Recall));
        assert_eq!(memory("open the page about your name is Nova"), None);
    }

    #[test]
    fn only_speech_starting_with_the_name_wakes() {
        assert_eq!(
            wake("Hey Nova, open Firefox.", "Nova"),
            Some("open Firefox.".to_owned())
        );
        assert_eq!(wake("Nova.", "Nova"), Some(String::new()));
        assert_eq!(wake("Hainova.", "Nova"), Some(String::new()));
        assert_eq!(
            wake("Hanova, open Firefox", "Nova"),
            Some("open Firefox".into())
        );
        assert_eq!(wake("Nova, Nova.", "Nova"), Some(String::new()));
        assert_eq!(
            wake("Nova, hey Nova, open Firefox", "Nova"),
            Some("open Firefox".to_owned())
        );
        assert_eq!(
            wake("Noba what time is it", "Nova"),
            Some("what time is it".to_owned())
        );
        assert_eq!(wake("I watched a supernova last night", "Nova"), None);
        assert_eq!(wake("Tell Nova to stop", "Nova"), None);
        assert_eq!(wake("anything", ""), None);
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
