use std::thread;
use std::time::{Duration, Instant};

use ishara_domain::action::{Action, Key};
use ishara_domain::policy::{Window, is_blocked_program};
use ishara_domain::router::rank;
use ishara_domain::wire::Response;
use uiautomation::UIElement;
use windows::Win32::Foundation::HWND;

use crate::win::Outcome;
use crate::{apps, cursor, input, screen, ui, win};

const WAIT: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(1200);
const SEARCH_PAGE: &str = "https://www.google.com/";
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

fn done(summary: impl Into<String>) -> Response {
    Response::Done {
        summary: summary.into(),
    }
}

fn no_game() -> Outcome<()> {
    if win::running(GAMES) {
        Err("A protected game is running, so I will not read or control anything".into())
    } else {
        Ok(())
    }
}

fn front(approved: Option<&Window>) -> Outcome<(HWND, Window)> {
    no_game()?;
    let handle = win::foreground();
    let current = win::describe(handle);
    let expected = approved.ok_or("I do not know which window you meant")?;
    if current.own || current.process != expected.process {
        return Err(format!(
            "I expected {} in front but found {}, so I did not act",
            expected.process, current.process
        ));
    }
    if ui::password_focused() {
        return Err("I never touch password fields".into());
    }
    Ok((handle, current))
}

fn wait<T>(mut find: impl FnMut() -> Option<T>) -> Option<T> {
    let started = Instant::now();
    loop {
        if let Some(found) = find() {
            return Some(found);
        }
        if started.elapsed() > WAIT {
            return None;
        }
        thread::sleep(POLL);
    }
}

fn bring(wanted: impl Fn(&Window) -> bool) -> Option<HWND> {
    wait(|| {
        let handle = win::foreground();
        if wanted(&win::describe(handle)) {
            return Some(handle);
        }
        let (handle, _) = win::windows_with_titles()
            .into_iter()
            .find(|(handle, _)| wanted(&win::describe(*handle)))?;
        input::claim_input()
            .and_then(|()| win::focus(handle))
            .ok()?;
        None
    })
}

fn stepped(
    handle: HWND,
    label: impl Into<String>,
    expect: Option<String>,
    more: bool,
) -> Outcome<Response> {
    thread::sleep(SETTLE);
    let window = win::describe(handle);
    let (handle, window) = front(Some(&window))?;
    Ok(Response::Stepped {
        label: label.into(),
        expect,
        window,
        image: screen::capture(handle)?,
        more,
    })
}

pub fn look(window: &Window) -> Outcome<Response> {
    thread::sleep(SETTLE);
    let (handle, _) = front(Some(window))?;
    Ok(Response::Shot {
        image: screen::capture(handle)?,
    })
}

fn point_at(element: &UIElement, watch: &input::Watch) -> Outcome<()> {
    let area = element.get_bounding_rectangle().map_err(win::fail)?;
    cursor::glide(
        (area.get_left() + area.get_right()) / 2,
        (area.get_top() + area.get_bottom()) / 2,
        watch,
    )
}

fn open_page(url: &str, title: &str) -> Outcome<HWND> {
    no_game()?;
    let browser = win::default_browser()?;
    win::shell_open(url)?;
    let title = title.to_lowercase();
    bring(|w| w.process.eq_ignore_ascii_case(&browser) && w.title.to_lowercase().contains(&title))
        .ok_or_else(|| format!("I opened the page, but {browser} did not come to the front"))
}

fn search_box(handle: HWND) -> Outcome<UIElement> {
    wait(|| ui::search_box(handle))
        .ok_or_else(|| "I could not find the search box on the page".to_owned())
}

fn search(query: &str, window: Option<&Window>, stage: usize) -> Outcome<Response> {
    let watch = input::Watch::start()?;
    match stage {
        0 => {
            let handle = open_page(SEARCH_PAGE, "Google")?;
            point_at(&search_box(handle)?, &watch)?;
            let expect = "A web browser shows the Google page with a search box.";
            stepped(handle, "Opened Google", Some(expect.to_owned()), true)
        }
        1 => {
            let (handle, _) = front(window)?;
            let field = search_box(handle)?;
            point_at(&field, &watch)?;
            field.set_focus().map_err(win::fail)?;
            front(window)?;
            input::press(Key::SelectAll)?;
            input::type_text(query, &watch)?;
            let expect = format!("A search box contains the text “{query}”.");
            stepped(handle, "Typed the search", Some(expect), true)
        }
        _ => {
            let (handle, _) = front(window)?;
            watch.check()?;
            input::press(Key::Enter)?;
            thread::sleep(SETTLE);
            let expect = format!("Search results for “{query}” are shown.");
            stepped(handle, "Searched", Some(expect), false)
        }
    }
}

fn open_app(name: &str) -> Outcome<Response> {
    no_game()?;
    let apps = apps::installed()?;
    let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
    let matches: Vec<usize> = rank(name, &names)
        .into_iter()
        .filter(|i| !is_blocked_program(names[*i]))
        .collect();
    let index = match matches.as_slice() {
        [] => return Err(format!("I could not find an app called {name}")),
        [only] => *only,
        several => {
            return Ok(Response::Choices {
                options: several
                    .iter()
                    .take(5)
                    .map(|i| names[*i].to_owned())
                    .collect(),
            });
        }
    };
    let name = names[index];
    let before = win::foreground();
    apps[index].launch()?;
    let wanted = name.to_lowercase();
    let handle = wait(|| {
        let handle = win::foreground();
        let window = win::describe(handle);
        let changed = handle != before && !window.own && !window.title.is_empty();
        (changed || window.title.to_lowercase().contains(&wanted)).then_some(handle)
    })
    .or_else(|| bring(|w| w.title.to_lowercase().contains(&wanted)))
    .ok_or_else(|| format!("I started {name}, but its window did not appear"))?;
    let expect = format!("The program {name} is open.");
    stepped(handle, format!("Opened {name}"), Some(expect), false)
}

fn focus(title: &str) -> Outcome<Response> {
    no_game()?;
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
    input::claim_input()?;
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
    let (handle, current) = front(approved)?;
    if *action == (Action::ReadWindow {}) {
        return Ok(Response::Content {
            text: ui::read(handle)?,
        });
    }
    let watch = input::Watch::start()?;
    match action {
        Action::TypeText { text } => {
            if let Some(field) = ui::focused() {
                point_at(&field, &watch)?;
            }
            front(approved)?;
            input::type_text(text, &watch)?;
            let start: String = text.chars().take(60).collect();
            let expect = format!("The text “{start}” appears in the window.");
            stepped(handle, "Typed it", Some(expect), false)
        }
        Action::PressKey { key } => {
            watch.check()?;
            input::press(*key)?;
            Ok(done(action.summary()))
        }
        Action::ClickElement { name } => click(handle, name, &watch),
        Action::SendEmail {} => {
            if !current.title.to_lowercase().contains("mail") {
                return Err("The window in front is not your mail".into());
            }
            match click(handle, "Send", &watch)? {
                Response::Choices { .. } => {
                    Err("I found more than one Send button, so I did not press any".into())
                }
                _ => {
                    let expect = "The email has been sent and the draft is closed.";
                    stepped(handle, "Sent", Some(expect.to_owned()), false)
                }
            }
        }
        _ => Err("That is not something I can do in a window".into()),
    }
}

fn click(handle: HWND, name: &str, watch: &input::Watch) -> Outcome<Response> {
    let element = match ui::find(handle, name)? {
        ui::Found::One(element) => element,
        ui::Found::Several(options) => return Ok(Response::Choices { options }),
    };
    point_at(&element, watch)?;
    let before = screen::capture(handle)?;
    watch.check()?;
    ui::activate(&element)?;
    thread::sleep(SETTLE);
    if screen::capture(handle)? == before {
        return Err(format!("I clicked “{name}”, but nothing changed"));
    }
    stepped(handle, format!("Clicked {name}"), None, false)
}

fn page(address: &str, label: String, expect: &str) -> Outcome<Response> {
    let handle = open_page(address, "")?;
    stepped(handle, label, Some(expect.to_owned()), false)
}

pub fn run(
    action: &Action,
    window: Option<&Window>,
    folder: Option<&str>,
    stage: usize,
) -> Outcome<Response> {
    match action {
        Action::OpenApp { name } => open_app(name),
        Action::OpenUrl { url } => page(
            url,
            format!("Opened {url}"),
            "A web browser shows a loaded page, not a blank tab or an error.",
        ),
        Action::WebSearch { query } => search(query, window, stage),
        Action::DraftEmail { to, subject, body } => page(
            &url(
                "https://mail.google.com/mail/",
                &[
                    ("view", "cm"),
                    ("fs", "1"),
                    ("to", to),
                    ("su", subject),
                    ("body", body),
                ],
            ),
            "Opened the draft. Say “send it” when you are ready".to_owned(),
            "A Gmail window shows an email draft being written.",
        ),
        Action::FocusWindow { title } => focus(title),
        Action::CodingTask { prompt } => crate::coding::hand_off(prompt, folder).map(done),
        Action::Reply { text } => Ok(done(text.clone())),
        _ => control(action, window),
    }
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
    fn typing_is_refused_when_another_window_is_in_front() {
        let approved = Window {
            process: "not-running.exe".to_owned(),
            ..Window::default()
        };
        let action = Action::TypeText {
            text: "x".to_owned(),
        };
        let reason = run(&action, Some(&approved), None, 0).unwrap_err();
        assert!(reason.contains("so I did not act"), "{reason}");
    }
}
