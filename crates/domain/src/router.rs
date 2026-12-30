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
    "hey moonrise",
    "hey moon rise",
    "okay moonrise",
    "okay moon rise",
    "moonrise",
    "moon rise",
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
const AGREEING: &[&str] = &["yes", "yeah", "yep", "yup", "sure"];
const POLITE: &[&str] = &[
    "go", "ahead", "on", "then", "do", "it", "that", "please", "and", "look", "okay", "ok",
];
const NUMBERS: &[&str] = &[
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
];

const POINTERS: &[&str] = &["a", "an", "the", "this", "that", "these", "those"];
const STAND_INS: &[&str] = &["it", "one", "ones", "app", "apps"];
const CERTAIN: u8 = 3;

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

fn misheard(heard: &str, name: &str) -> bool {
    name.chars().count() >= 4
        && heard.chars().count() == name.chars().count()
        && heard.chars().take(2).eq(name.chars().take(2))
        && heard
            .chars()
            .all(|c| "aeiouhwy".contains(c) || name.contains(c))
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
        let greeting = rest.first().map(|w| bare(w)).unwrap_or_default();
        let skip = matches!(greeting.as_str(), "hey" | "hi" | "ok" | "okay");
        let hailed = matches!(greeting.as_str(), "hey" | "hi");
        let said = &rest[usize::from(skip)..];
        let first = |count: usize| {
            said.iter()
                .take(count)
                .map(|w| unglued(bare(w)))
                .collect::<Vec<_>>()
        };
        let split = name.len() + 1;
        let like = |heard: String, name: String| {
            close(&heard, &name) || (hailed && misheard(&heard, &name))
        };
        let taken = if said.len() >= name.len() && like(first(name.len()).join(" "), name.join(" "))
        {
            name.len()
        } else if said.len() >= split && first(split).concat() == name.concat() {
            split
        } else {
            break;
        };
        rest = &said[taken..];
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

fn agrees(lower: &str) -> bool {
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|word| !word.is_empty())
        .collect();
    let clear = words.iter().any(|word| AGREEING.contains(word))
        || words
            .windows(2)
            .any(|pair| matches!(pair, ["go", "ahead" | "on"] | ["do", "it" | "that"]));
    clear
        && words
            .iter()
            .all(|word| AGREEING.contains(word) || POLITE.contains(word))
}

fn control(lower: &str) -> Option<Control> {
    match lower {
        "stop" | "stop it" | "stop everything" => Some(Control::Stop),
        "cancel" | "never mind" | "nevermind" | "no" | "don't send" | "don't send it" => {
            Some(Control::Cancel)
        }
        "confirm" | "send it" => Some(Control::Confirm),
        other if agrees(other) => Some(Control::Confirm),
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

pub fn trails_off(said: &str) -> Option<&str> {
    let said = said.trim_end();
    (said.ends_with("...") || said.ends_with('…')).then(|| said.trim_end_matches(['.', '…']))
}

pub fn plain(name: &str) -> String {
    let mut depth = 0_usize;
    let kept: String = name
        .chars()
        .filter(|c| {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                _ => return depth == 0,
            }
            false
        })
        .collect();
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    if kept.is_empty() {
        name.trim().to_owned()
    } else {
        kept
    }
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '+')
        .collect::<String>()
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

fn asked(query: &str) -> Vec<String> {
    words(query)
        .into_iter()
        .skip_while(|w| POINTERS.contains(&w.as_str()))
        .collect()
}

fn named(query: &str) -> Vec<String> {
    let mut words = asked(query);
    while words.pop_if(|w| STAND_INS.contains(&w.as_str())).is_some() {}
    words
}

pub fn is_vague(query: &str) -> bool {
    named(query).is_empty()
}

fn score(query: &str, name: &str) -> Option<u8> {
    let (said, wanted) = (words(query), named(query));
    let (full, bare) = (words(name), words(&plain(name)));
    if said.is_empty() {
        return None;
    }
    if [said, asked(query)]
        .iter()
        .any(|w| w.concat() == full.concat())
    {
        return Some(0);
    }
    if wanted.is_empty() {
        return None;
    }
    let (phrase, label) = (wanted.join(" "), full.join(" "));
    let similar = |w: &String| full.iter().any(|n| close(w, n));
    if wanted.concat() == bare.concat() {
        Some(1)
    } else if full.contains(&phrase) || label.ends_with(&format!(" {phrase}")) {
        Some(2)
    } else if wanted.iter().all(|w| full.contains(w)) {
        Some(CERTAIN)
    } else if label.starts_with(&phrase) {
        Some(4)
    } else if close(&wanted.concat(), &bare.concat()) || wanted.iter().all(similar) {
        Some(5)
    } else {
        None
    }
}

pub fn is_certain(query: &str, name: &str) -> bool {
    score(query, name).is_some_and(|s| s <= CERTAIN)
}

pub fn rank<S: AsRef<str>>(query: &str, names: &[S]) -> Vec<usize> {
    let scored: Vec<(usize, u8)> = names
        .iter()
        .enumerate()
        .filter_map(|(i, n)| score(query, n.as_ref()).map(|s| (i, s)))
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
    fn questions_go_to_the_model_and_commands_do_not() {
        for heard in [
            "Can you give me today's currency exchange?",
            "What's the latest AI news today?",
            "My PC is slow",
            "What is on this page?",
        ] {
            assert_eq!(route(heard), Route::Plan, "{heard}");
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
            action("Hey Moonrise, could you open the Calculator please?"),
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
        assert_eq!(
            wake("Hey moon rise, open Firefox", "Moonrise"),
            Some("open Firefox".to_owned())
        );
        assert_eq!(wake("The moon will rise", "Moonrise"), None);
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
        assert_eq!(
            wake("Hey Noah, what time is it", "Nova"),
            Some("what time is it".into())
        );
        assert_eq!(wake("Noah called me", "Nova"), None);
        assert_eq!(wake("Okay nope", "Nova"), None);
        assert_eq!(wake("Hey there", "Nova"), None);
        assert_eq!(wake("Hey, note that down", "Nova"), None);
        assert_eq!(wake("Hi, nope", "Nova"), None);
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
    fn a_natural_yes_agrees_but_nothing_else_does() {
        for yes in [
            "yes",
            "Yeah, go ahead and look.",
            "yeah go on then",
            "okay do it",
            "go ahead",
        ] {
            assert_eq!(route(yes), Route::Control(Control::Confirm), "{yes}");
        }
        for other in [
            "okay",
            "okay thanks",
            "yes but not that one",
            "don't do it",
            "yes and delete the rest",
            "go to it",
            "are you sure",
        ] {
            assert_ne!(route(other), Route::Control(Control::Confirm), "{other}");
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

    #[test]
    fn ranking_reads_past_qualifiers_and_small_mishearings() {
        let names = [
            "Sticky Notes (Preview)",
            "Notepad",
            "Notepad++",
            "Visual Studio Code",
            "Outlook (PWA)",
            "Outlook",
            "iTunes",
            "Cloudflare One Client",
            "Spotify",
        ];
        for (query, found, certain) in [
            ("sticky notes", 0, true),
            ("Sticky Notes (Preview)", 0, true),
            ("the notes one", 0, true),
            ("notes", 0, true),
            ("stick notes", 0, false),
            ("sticky nodes", 0, false),
            ("note pad", 1, true),
            ("notepad", 1, true),
            ("notepad++", 2, true),
            ("visual code", 3, true),
            ("outlook", 5, true),
            ("spotify app", 8, true),
            ("spotifi", 8, false),
        ] {
            assert_eq!(rank(query, &names), [found], "{query}");
            assert_eq!(is_certain(query, names[found]), certain, "{query}");
        }
        for query in [
            "it",
            "the one",
            "that one",
            "wordpad",
            "yellow",
            "the yellow ones",
            "sticky tape",
        ] {
            assert!(rank(query, &names).is_empty(), "{query}");
        }
        assert!(is_vague("the one"));
        assert!(!is_vague("the notes one"));
    }

    #[test]
    fn names_containing_one_or_app_are_found_whole() {
        let names = [
            "Recovery Drive",
            "OneDrive",
            "OneNote",
            "Notepad",
            "Windows Security",
            "Windows App",
        ];
        for (query, found) in [
            ("one drive app", 1),
            ("the one note app", 2),
            ("the windows app", 5),
        ] {
            assert_eq!(rank(query, &names), [found], "{query}");
            assert!(is_certain(query, names[found]), "{query}");
        }
        assert!(rank("that app", &names).is_empty());
    }

    #[test]
    fn only_a_sentence_that_trails_off_is_waited_for() {
        assert_eq!(
            trails_off("what time is it if..."),
            Some("what time is it if")
        );
        assert_eq!(trails_off("and then… "), Some("and then"));
        assert_eq!(trails_off("what time is it."), None);
    }

    #[test]
    fn part_of_a_word_is_never_certain() {
        assert_eq!(rank("word", &["WordPad", "Word"]), [1]);
        assert_eq!(rank("word", &["WordPad", "Notepad"]), [0]);
        assert!(!is_certain("word", "WordPad"));
        assert!(is_certain("word", "Word"));
    }

    #[test]
    fn qualifiers_in_brackets_are_dropped() {
        assert_eq!(plain("Sticky Notes (Preview)"), "Sticky Notes");
        assert_eq!(plain("Services (IIS) Manager"), "Services Manager");
        assert_eq!(plain("(x86)"), "(x86)");
        assert_eq!(plain("a) b"), "a b");
    }

    proptest! {
        #[test]
        fn routing_never_panics(heard in "\\PC{0,80}") {
            let _ = route(&heard);
        }
    }
}
