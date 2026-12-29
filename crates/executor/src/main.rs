mod apps;
mod coding;
mod input;
mod ui;
mod win;

use std::io::{BufRead, Write};
use std::thread;

use ishara_domain::action::Action;
use ishara_domain::policy::{Window, is_blocked_program};
use ishara_domain::router::rank;
use ishara_domain::wire::{Request, Response};
use uiautomation::UIAutomation;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, RegisterHotKey, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG};

use crate::win::Outcome;

const GAMES: &[&str] = &[
    "VALORANT.exe",
    "VALORANT-Win64-Shipping.exe",
    "cs2.exe",
    "r5apex.exe",
    "r5apex_dx12.exe",
    "FortniteClient-Win64-Shipping.exe",
    "RainbowSix.exe",
    "EscapeFromTarkov.exe",
];
pub const STOPPED_BY_KEY: i32 = 3;

fn stop_key() {
    thread::spawn(|| {
        // SAFETY: registers and waits for a hotkey on this thread with a valid MSG.
        unsafe {
            if RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT, u32::from(VK_ESCAPE.0)).is_err() {
                eprintln!("could not register Ctrl+Alt+Esc");
                return;
            }
            let mut message = MSG::default();
            if GetMessageW(&mut message, None, 0, 0).0 > 0 {
                std::process::exit(STOPPED_BY_KEY);
            }
        }
    });
}

fn done(summary: impl Into<String>) -> Response {
    Response::Done {
        summary: summary.into(),
    }
}

fn probe() -> Window {
    let mut window = win::describe(win::foreground());
    window.password_focused = ui::password_focused();
    window
}

fn open_app(name: &str) -> Outcome<Response> {
    let apps = apps::installed()?;
    let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
    let matches: Vec<usize> = rank(name, &names)
        .into_iter()
        .filter(|i| !is_blocked_program(names[*i]))
        .collect();
    match matches.as_slice() {
        [] => Err(format!("I could not find an app called {name}")),
        [only] => {
            apps[*only].launch()?;
            Ok(done(format!("Opened {}", names[*only])))
        }
        several => Ok(Response::Choices {
            options: several
                .iter()
                .take(5)
                .map(|i| names[*i].to_owned())
                .collect(),
        }),
    }
}

fn focus(title: &str) -> Outcome<Response> {
    let windows = win::windows_with_titles();
    let titles: Vec<&str> = windows.iter().map(|w| w.1.as_str()).collect();
    let matches = rank(title, &titles);
    let loose = || {
        let wanted = title.to_lowercase();
        titles
            .iter()
            .position(|t| t.to_lowercase().contains(&wanted))
    };
    let index = matches
        .first()
        .copied()
        .or_else(loose)
        .ok_or_else(|| format!("No open window matches {title}"))?;
    win::focus(windows[index].0)?;
    Ok(done(format!("Switched to {}", titles[index])))
}

fn url(base: &str, parameters: &[(&str, &str)]) -> String {
    let encode = |value: &str| {
        value
            .bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    char::from(b).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    let query: Vec<String> = parameters
        .iter()
        .map(|(k, v)| format!("{k}={}", encode(v)))
        .collect();
    format!("{base}?{}", query.join("&"))
}

fn control(action: &Action, approved: Option<&Window>) -> Outcome<Response> {
    if win::running(GAMES) {
        return Err("A protected game is running, so I will not read or control anything".into());
    }
    let handle = win::foreground();
    let current = win::describe(handle);
    let expected = approved.ok_or("I do not know which window you meant")?;
    if current.own || current.process != expected.process {
        return Err("The window in front changed, so I did not act".into());
    }
    if ui::password_focused() {
        return Err("I never touch password fields".into());
    }
    if *action == (Action::ReadWindow {}) {
        return Ok(Response::Content {
            text: ui::read(handle)?,
        });
    }
    let watch = input::Watch::start()?;
    match action {
        Action::TypeText { text } => {
            input::type_text(text, &watch)?;
            Ok(done("Typed it"))
        }
        Action::PressKey { key } => {
            watch.check()?;
            input::press(*key)?;
            Ok(done(action.summary()))
        }
        Action::ClickElement { name } => {
            watch.check()?;
            let options = ui::click(handle, name)?;
            Ok(if options.is_empty() {
                done(format!("Clicked {name}"))
            } else {
                Response::Choices { options }
            })
        }
        Action::SendEmail {} => {
            let title = current.title.to_lowercase();
            if !title.contains("mail") {
                return Err("The window in front is not your mail".into());
            }
            watch.check()?;
            if ui::click(handle, "Send")?.is_empty() {
                Ok(done("Sent"))
            } else {
                Err("I found more than one Send button, so I did not press any".into())
            }
        }
        _ => Err("That is not something I can do in a window".into()),
    }
}

fn run(action: &Action, window: Option<&Window>, folder: Option<&str>) -> Outcome<Response> {
    match action {
        Action::OpenApp { name } => open_app(name),
        Action::OpenUrl { url } => {
            win::shell_open(url)?;
            Ok(done(format!("Opened {url}")))
        }
        Action::WebSearch { query } => {
            win::shell_open(&url("https://duckduckgo.com/", &[("q", query)]))?;
            Ok(done(format!("Searched for {query}")))
        }
        Action::DraftEmail { to, subject, body } => {
            win::shell_open(&url(
                "https://mail.google.com/mail/",
                &[
                    ("view", "cm"),
                    ("fs", "1"),
                    ("to", to),
                    ("su", subject),
                    ("body", body),
                ],
            ))?;
            Ok(done("Opened the draft. Say “send it” when you are ready"))
        }
        Action::FocusWindow { title } => {
            if win::running(GAMES) {
                Err("A protected game is running, so I will not switch windows".into())
            } else {
                focus(title)
            }
        }
        Action::CodingTask { prompt } => coding::hand_off(prompt, folder).map(done),
        Action::Reply { text } => Ok(done(text.clone())),
        _ => control(action, window),
    }
}

fn handle(request: Request) -> Response {
    match request {
        Request::Probe => Response::Window { window: probe() },
        Request::Run {
            action,
            window,
            folder,
        } => action
            .validate()
            .map_err(|e| e.to_string())
            .and_then(|()| run(&action, window.as_ref(), folder.as_deref()))
            .unwrap_or_else(|reason| Response::Failed { reason }),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _com = UIAutomation::new()?;
    stop_key();
    let mut output = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let response = match serde_json::from_str(&line?) {
            Ok(request) => handle(request),
            Err(error) => Response::Failed {
                reason: format!("unreadable request: {error}"),
            },
        };
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_values_cannot_add_parameters() {
        assert_eq!(
            url("https://x.test/", &[("q", "a&b=c d#é")]),
            "https://x.test/?q=a%26b%3Dc%20d%23%C3%A9"
        );
    }

    #[test]
    fn invalid_actions_are_refused_again_here() {
        let response = handle(Request::Run {
            action: Action::OpenUrl {
                url: "file:///c:/".to_owned(),
            },
            window: None,
            folder: None,
        });
        assert!(matches!(response, Response::Failed { .. }));
    }

    #[test]
    fn input_without_an_approved_window_is_refused() {
        let response = handle(Request::Run {
            action: Action::TypeText {
                text: "x".to_owned(),
            },
            window: None,
            folder: None,
        });
        assert!(matches!(response, Response::Failed { .. }));
    }
}
