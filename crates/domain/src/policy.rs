use serde::{Deserialize, Serialize};

use crate::action::{Action, Key, host};

const BLOCKED_PROGRAMS: &[&str] = &[
    "1password",
    "bitwarden",
    "keepass",
    "keepassxc",
    "lastpass",
    "dashlane",
    "protonpass",
    "credential manager",
    "credentialuibroker",
    "consent",
    "windows security",
    "sechealthui",
    "securityhealthhost",
    "registry editor",
    "regedit",
];
const TERMINALS: &[&str] = &[
    "windowsterminal",
    "cmd",
    "powershell",
    "pwsh",
    "conhost",
    "wezterm-gui",
    "alacritty",
    "mintty",
];
const BANK_HOSTS: &[&str] = &[
    "paypal.com",
    "wise.com",
    "revolut.com",
    "monzo.com",
    "starlingbank.com",
    "chase.com",
    "hsbc.com",
    "barclays.co.uk",
];
const LONG_ADDRESS: usize = 300;
const RISKY_LABELS: &[&str] = &[
    "send",
    "delete",
    "remove",
    "pay",
    "buy",
    "purchase",
    "book",
    "checkout",
    "reserve",
    "order",
    "post",
    "publish",
    "submit",
    "install",
    "uninstall",
    "confirm",
    "transfer",
    "format",
    "reset",
    "sign out",
    "log out",
    "accept",
    "allow",
    "yes",
    "ok",
    "save",
    "share",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    pub apps: Vec<String>,
    pub domains: Vec<String>,
}

impl Default for Permissions {
    fn default() -> Self {
        let own = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect();
        Self {
            apps: own(&["firefox", "code", "devenv", "notepad", "explorer"]),
            domains: own(&[
                "mail.google.com",
                "github.com",
                "youtube.com",
                "google.com",
                "duckduckgo.com",
            ]),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub process: String,
    pub title: String,
    pub password_focused: bool,
    pub own: bool,
}

pub struct Context<'a> {
    pub permissions: &'a Permissions,
    pub window: Option<&'a Window>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Read,
    Reversible,
    Irreversible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    Click,
    HeldKeySpeech,
}

#[derive(Debug)]
pub struct Cleared {
    action: Action,
    tier: Tier,
    consent: Option<Consent>,
}

impl Cleared {
    pub fn action(&self) -> &Action {
        &self.action
    }

    pub fn tier(&self) -> Tier {
        self.tier
    }

    pub fn consent(&self) -> Option<Consent> {
        self.consent
    }
}

#[derive(Debug)]
pub struct Pending {
    action: Action,
}

impl Pending {
    pub fn action(&self) -> &Action {
        &self.action
    }

    pub fn confirm(self, consent: Consent) -> Cleared {
        Cleared {
            action: self.action,
            tier: Tier::Irreversible,
            consent: Some(consent),
        }
    }
}

#[derive(Debug)]
pub enum Verdict {
    Run(Cleared),
    Ask(Pending),
    Refuse(String),
}

fn stem(process: &str) -> String {
    let lower = process.trim().to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_owned()
}

fn has_word(text: &str, phrase: &str) -> bool {
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let wanted: Vec<&str> = phrase.split(' ').collect();
    words.windows(wanted.len()).any(|w| w == wanted)
}

pub fn is_blocked_program(name: &str) -> bool {
    let name = stem(name);
    BLOCKED_PROGRAMS.iter().any(|p| has_word(&name, p))
}

fn within(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|p| p.ends_with('.'))
}

fn is_bank(host: &str) -> bool {
    host.contains("bank") || BANK_HOSTS.iter().any(|b| within(host, b))
}

fn refuse(reason: &str) -> Result<Tier, String> {
    Err(reason.to_owned())
}

fn control_tier(action: &Action, context: &Context) -> Result<Tier, String> {
    let Some(window) = context.window else {
        return refuse("I could not tell which window is in front");
    };
    if window.own {
        return refuse("I never operate my own windows");
    }
    if window.password_focused {
        return refuse("I never touch password fields");
    }
    let process = stem(&window.process);
    let title = window.title.to_lowercase();
    if is_blocked_program(&process) || is_blocked_program(&title) {
        return refuse("That app holds passwords or protects this PC");
    }
    if has_word(&title, "bank") || has_word(&title, "banking") || has_word(&title, "paypal") {
        return refuse("I never act on banking pages");
    }
    if !context.permissions.apps.iter().any(|a| stem(a) == process) {
        return Err(format!("{process} is not in your allowed apps"));
    }
    let terminal = TERMINALS.contains(&process.as_str());
    let risky = match action {
        Action::ClickElement { name, .. } => {
            let name = name.to_lowercase();
            let refusing = ["essential", "necessary"]
                .iter()
                .any(|w| has_word(&name, w));
            RISKY_LABELS
                .iter()
                .filter(|l| !(refusing && matches!(**l, "accept" | "allow")))
                .any(|l| has_word(&name, l))
        }
        Action::TypeText { text } => terminal || text.contains('\n'),
        Action::PressKey { key } => *key == Key::Enter || terminal && *key == Key::Paste,
        _ => false,
    };
    Ok(match action {
        Action::ReadWindow {} => Tier::Read,
        _ if risky => Tier::Irreversible,
        _ => Tier::Reversible,
    })
}

fn tier(action: &Action, context: &Context) -> Result<Tier, String> {
    match action {
        Action::Reply { .. } | Action::Note { .. } | Action::FocusWindow { .. } => Ok(Tier::Read),
        Action::OpenApp { name } => {
            if is_blocked_program(name) {
                refuse("That app holds passwords or protects this PC")
            } else {
                Ok(Tier::Read)
            }
        }
        Action::OpenUrl { url } => {
            let Some(host) = host(url) else {
                return refuse("That is not a web address");
            };
            if is_bank(&host) {
                refuse("I never open banking sites")
            } else if url.len() <= LONG_ADDRESS
                || context.permissions.domains.iter().any(|d| within(&host, d))
            {
                Ok(Tier::Reversible)
            } else {
                Ok(Tier::Irreversible)
            }
        }
        Action::WebSearch { .. } | Action::Lookup { .. } | Action::DraftEmail { .. } => {
            Ok(Tier::Reversible)
        }
        Action::SendEmail {} | Action::CodingTask { .. } => Ok(Tier::Irreversible),
        Action::ReadWindow {}
        | Action::ClickElement { .. }
        | Action::TypeText { .. }
        | Action::PressKey { .. } => control_tier(action, context),
    }
}

pub fn evaluate(action: Action, context: &Context) -> Verdict {
    if let Err(invalid) = action.validate() {
        return Verdict::Refuse(invalid.to_string());
    }
    let tier = match tier(&action, context) {
        Ok(tier) => tier,
        Err(reason) => return Verdict::Refuse(reason),
    };
    if tier == Tier::Irreversible {
        Verdict::Ask(Pending { action })
    } else {
        Verdict::Run(Cleared {
            action,
            tier,
            consent: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(process: &str, title: &str) -> Window {
        Window {
            process: process.to_owned(),
            title: title.to_owned(),
            ..Window::default()
        }
    }

    fn judge(action: Action, window: Option<&Window>) -> &'static str {
        let permissions = Permissions::default();
        let context = Context {
            permissions: &permissions,
            window,
        };
        match evaluate(action, &context) {
            Verdict::Run(_) => "run",
            Verdict::Ask(_) => "ask",
            Verdict::Refuse(_) => "refuse",
        }
    }

    fn url(u: &str) -> Action {
        Action::OpenUrl { url: u.to_owned() }
    }

    #[test]
    fn refusing_optional_cookies_does_not_ask() {
        let browser = window("firefox", "Flights");
        assert_eq!(judge(click("Accept essential only"), Some(&browser)), "run");
        assert_eq!(judge(click("Accept all"), Some(&browser)), "ask");
    }

    fn click(name: &str) -> Action {
        Action::ClickElement {
            name: name.to_owned(),
            target: None,
        }
    }

    fn type_text(text: &str) -> Action {
        Action::TypeText {
            text: text.to_owned(),
        }
    }

    #[test]
    fn opening_apps_runs_but_password_managers_are_refused() {
        let open = |n: &str| Action::OpenApp { name: n.to_owned() };
        assert_eq!(judge(open("Firefox"), None), "run");
        assert_eq!(judge(open("KeePassXC"), None), "refuse");
        assert_eq!(judge(open("Windows Security"), None), "refuse");
    }

    #[test]
    fn sites_open_without_asking_unless_the_address_carries_a_lot() {
        let long = format!("/?d={}", "x".repeat(LONG_ADDRESS));
        assert_eq!(judge(url("https://www.skyscanner.net"), None), "run");
        assert_eq!(
            judge(url(&format!("https://github.com{long}")), None),
            "run"
        );
        assert_eq!(judge(url(&format!("https://evil.io{long}")), None), "ask");
        assert_eq!(judge(url("https://mybank.com"), None), "refuse");
        assert_eq!(judge(url("https://www.paypal.com"), None), "refuse");
        assert_eq!(judge(url("file:///c:/"), None), "refuse");
    }

    #[test]
    fn outbound_actions_always_ask() {
        assert_eq!(judge(Action::SendEmail {}, None), "ask");
        let task = Action::CodingTask {
            prompt: "fix it".to_owned(),
        };
        assert_eq!(judge(task, None), "ask");
    }

    #[test]
    fn control_needs_a_known_allowed_window() {
        let editor = window("Code.exe", "main.rs");
        assert_eq!(judge(type_text("hi"), Some(&editor)), "run");
        assert_eq!(judge(type_text("hi"), None), "refuse");
        let other = window("spotify.exe", "Spotify");
        assert_eq!(judge(type_text("hi"), Some(&other)), "refuse");
    }

    #[test]
    fn blocked_targets_are_refused() {
        let password = Window {
            password_focused: true,
            ..window("firefox", "Sign in")
        };
        let own = Window {
            own: true,
            ..window("firefox", "x")
        };
        for target in [
            password,
            own,
            window("keepassxc", "db"),
            window("firefox", "My Bank - Accounts"),
        ] {
            assert_eq!(
                judge(type_text("hi"), Some(&target)),
                "refuse",
                "{target:?}"
            );
        }
    }

    #[test]
    fn risky_input_asks() {
        let browser = window("firefox", "Inbox");
        for action in [
            click("Send"),
            click("Delete forever"),
            type_text("a\nb"),
            Action::PressKey { key: Key::Enter },
        ] {
            assert_eq!(judge(action.clone(), Some(&browser)), "ask", "{action:?}");
        }
        assert_eq!(judge(click("Compose"), Some(&browser)), "run");
        assert_eq!(judge(click("Bookmarks"), Some(&browser)), "run");
    }

    #[test]
    fn typing_in_a_terminal_asks() {
        let mut permissions = Permissions::default();
        permissions.apps.push("pwsh".to_owned());
        let terminal = window("pwsh.exe", "PowerShell");
        let context = Context {
            permissions: &permissions,
            window: Some(&terminal),
        };
        assert!(matches!(
            evaluate(type_text("ls"), &context),
            Verdict::Ask(_)
        ));
    }

    #[test]
    fn only_a_confirmation_clears_a_pending_action() {
        let permissions = Permissions::default();
        let context = Context {
            permissions: &permissions,
            window: None,
        };
        let Verdict::Ask(pending) = evaluate(Action::SendEmail {}, &context) else {
            panic!("sending must ask");
        };
        let cleared = pending.confirm(Consent::Click);
        assert_eq!(cleared.consent(), Some(Consent::Click));
        assert_eq!(cleared.tier(), Tier::Irreversible);
    }
}
