use std::cell::RefCell;
use std::thread;
use std::time::{Duration, Instant};

use moonrise_domain::action::{Action, Key};
use moonrise_domain::policy::{Window, is_blocked_program};
use moonrise_domain::router::{is_certain, is_vague, plain, rank};
use moonrise_domain::wire::Response;
use uiautomation::UIElement;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use crate::apps::Kind;
use crate::win::Outcome;
use crate::{apps, cursor, input, screen, system, ui, win};

const WAIT: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_millis(150);
const SETTLE: Duration = Duration::from_millis(700);
const PAGE_TEXT: usize = 3500;
const LOAD: Duration = Duration::from_millis(500);
const SEARCH_PAGE: &str = "https://www.google.com/search";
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

thread_local! {
    static SEEN: RefCell<Vec<(String, UIElement)>> = const { RefCell::new(Vec::new()) };
    static TAB: RefCell<Option<(isize, UIElement)>> = const { RefCell::new(None) };
}

fn refocus(expected: &Window) {
    let found = win::windows_with_titles().into_iter().find(|(handle, _)| {
        let window = win::describe(*handle);
        window.process == expected.process && window.title == expected.title
    });
    if let Some((handle, _)) = found
        && input::claim_input()
            .and_then(|()| win::focus(handle))
            .is_ok()
    {
        thread::sleep(POLL);
    }
}

fn front(approved: Option<&Window>) -> Outcome<(HWND, Window)> {
    no_game()?;
    let expected = approved.ok_or("I do not know which window you meant")?;
    if win::describe(win::foreground()).process != expected.process {
        input::wait_until_idle();
        refocus(expected);
    }
    let handle = win::foreground();
    let current = win::describe(handle);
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

fn stepped(handle: HWND, label: impl Into<String>, expect: Option<String>) -> Outcome<Response> {
    thread::sleep(SETTLE);
    let window = win::describe(handle);
    let (handle, window) = front(Some(&window))?;
    Ok(Response::Stepped {
        label: label.into(),
        expect,
        window,
        image: screen::capture(handle)?,
    })
}

pub fn look(window: &Window) -> Outcome<Response> {
    thread::sleep(SETTLE);
    let (handle, _) = front(Some(window))?;
    Ok(Response::Shot {
        image: screen::capture(handle)?,
    })
}

pub fn observe(window: &Window) -> Outcome<Response> {
    let (handle, current) = front(Some(window))?;
    let (found, visible) = ui::observe(handle)?;
    let mut text = format!("Window: {} ({})\n", current.title, current.process);
    for (number, (kind, name, _)) in found.iter().enumerate() {
        text.push_str(&format!("[{}] {kind} \"{name}\"\n", number + 1));
    }
    let others: Vec<String> = win::windows_with_titles()
        .into_iter()
        .map(|(_, title)| title)
        .filter(|title| *title != current.title && !title.starts_with("Moonrise"))
        .take(8)
        .collect();
    text.push_str(&format!("Other open windows: {}\n", others.join(" | ")));
    let page: String = visible.chars().take(PAGE_TEXT).collect();
    text.push_str("Visible text:\n");
    text.push_str(&page);
    let elements = found.iter().map(|(_, name, _)| name.clone()).collect();
    SEEN.set(
        found
            .into_iter()
            .map(|(_, name, element)| (name, element))
            .collect(),
    );
    Ok(Response::Observation { text, elements })
}

fn point_at(element: &UIElement, watch: &input::Watch) -> Outcome<()> {
    let area = element.get_bounding_rectangle().map_err(win::fail)?;
    cursor::glide(
        (area.get_left() + area.get_right()) / 2,
        (area.get_top() + area.get_bottom()) / 2,
        watch,
    )
}

fn browser() -> Outcome<(std::path::PathBuf, String)> {
    let path = win::default_browser()?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or("I could not tell which browser you use")?;
    Ok((path, name))
}

fn is_our_tab(handle: HWND) -> bool {
    let ours = TAB.with_borrow(|tab| {
        tab.as_ref()
            .filter(|(window, _)| *window == handle.0 as isize)
            .map(|(_, element)| element.clone())
    });
    ours.is_some_and(|tab| {
        ui::selected_tab(handle)
            .is_some_and(|now| now.get_runtime_id().ok() == tab.get_runtime_id().ok())
    })
}

fn keep_tab(handle: HWND) {
    TAB.set(ui::selected_tab(handle).map(|tab| (handle.0 as isize, tab)));
}

fn go_to_tab(handle: HWND) -> Outcome<()> {
    input::wait_until_idle();
    input::claim_input()?;
    win::focus(handle)?;
    thread::sleep(POLL);
    front(Some(&win::describe(handle)))?;
    let reused = TAB.with_borrow(|tab| {
        tab.as_ref()
            .is_some_and(|(window, element)| *window == handle.0 as isize && ui::select(element))
    });
    if reused { Ok(()) } else { input::new_tab() }
}

fn visit(url: &str) -> Outcome<HWND> {
    no_game()?;
    let (path, name) = browser()?;
    let ours = |w: &Window| w.process.eq_ignore_ascii_case(&name);
    let open: Vec<HWND> = win::windows_with_titles()
        .into_iter()
        .map(|(handle, _)| handle)
        .filter(|handle| ours(&win::describe(*handle)))
        .collect();
    let remembered = TAB.with_borrow(|tab| tab.as_ref().map(|(window, _)| *window));
    let target = open
        .iter()
        .find(|handle| Some(handle.0 as isize) == remembered)
        .or_else(|| open.first())
        .copied();
    let handle = match target {
        Some(handle) => {
            go_to_tab(handle)?;
            let before = win::describe(handle).title;
            input::visit(url)?;
            wait(|| (win::describe(handle).title != before).then_some(()));
            handle
        }
        None => {
            input::claim_input()?;
            std::process::Command::new(&path)
                .args(["--new-window", url])
                .spawn()
                .map_err(win::fail)?;
            bring(ours).ok_or_else(|| format!("I started {name}, but its window did not appear"))?
        }
    };
    thread::sleep(LOAD);
    keep_tab(handle);
    Ok(handle)
}

fn open_app(name: &str) -> Outcome<Response> {
    no_game()?;
    let apps = apps::installed()?;
    let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
    let mut matches: Vec<usize> = rank(name, &names)
        .into_iter()
        .filter(|i| !is_blocked_program(names[*i]))
        .collect();
    if matches.len() > 1 {
        let main: Vec<usize> = matches
            .iter()
            .copied()
            .filter(|i| apps[*i].kind() != Kind::Extra)
            .collect();
        if !main.is_empty() {
            matches = main;
        }
    }
    let index = match matches.as_slice() {
        [] => {
            return Err(format!(
                "{name} is not installed. Use list_apps to see which apps are"
            ));
        }
        [only]
            if is_certain(name, names[*only])
                && (apps[*only].kind() != Kind::Extra
                    || names[*only].eq_ignore_ascii_case(name)) =>
        {
            *only
        }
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
    let wanted = name.to_lowercase();
    if let Some((handle, _)) = win::windows_with_titles()
        .into_iter()
        .find(|(_, title)| title.to_lowercase().ends_with(&wanted))
    {
        input::claim_input()?;
        win::focus(handle)?;
        return stepped(handle, format!("Switched to {name}"), None);
    }
    let before = win::foreground();
    apps[index].launch()?;
    let handle = wait(|| {
        let handle = win::foreground();
        let window = win::describe(handle);
        let changed = handle != before && !window.own && !window.title.is_empty();
        (changed || window.title.to_lowercase().contains(&wanted)).then_some(handle)
    })
    .or_else(|| {
        let wanted = plain(name).to_lowercase();
        bring(|w| w.title.to_lowercase().contains(&wanted))
    })
    .ok_or_else(|| format!("I started {name}, but its window did not appear"))?;
    let expect = format!("The program {name} is open.");
    stepped(handle, format!("Opened {name}"), Some(expect))
}

fn focus(title: &str) -> Outcome<Response> {
    no_game()?;
    let windows = win::windows_with_titles();
    let titles: Vec<&str> = windows.iter().map(|w| w.1.as_str()).collect();
    let matches = rank(title, &titles);
    let loose = || {
        if is_vague(title) {
            return None;
        }
        let wanted = title.to_lowercase();
        titles
            .iter()
            .position(|t| t.to_lowercase().contains(&wanted))
    };
    let index = matches
        .first()
        .copied()
        .filter(|i| is_certain(title, titles[*i]))
        .or_else(loose)
        .ok_or_else(|| format!("No open window matches {title}"))?;
    input::claim_input()?;
    win::focus(windows[index].0)?;
    Ok(done(format!("Switched to {title}")))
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

fn scroll(handle: HWND, watch: &input::Watch) -> Outcome<Response> {
    let mut area = RECT::default();
    // SAFETY: `area` is a valid RECT that outlives the call.
    unsafe { GetWindowRect(handle, &mut area) }.map_err(win::fail)?;
    let centre = ((area.left + area.right) / 2, (area.top + area.bottom) / 2);
    cursor::glide(centre.0, centre.1, watch)?;
    input::scroll_down(handle, centre)?;
    thread::sleep(POLL);
    Ok(done("Scrolled down"))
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
            let field = ui::focused();
            if let Some(field) = &field {
                point_at(field, &watch)?;
            }
            front(approved)?;
            input::type_text(text, &watch, || {
                front(approved)?;
                field
                    .as_ref()
                    .map_or(Ok(()), |f| f.set_focus().map_err(win::fail))
            })?;
            let start: String = text.chars().take(60).collect();
            let expect = format!("The text “{start}” appears in the window.");
            stepped(handle, "Typed it", Some(expect))
        }
        Action::PressKey { key: Key::PageDown } => scroll(handle, &watch),
        Action::PressKey { key } => {
            watch.check()?;
            front(approved)?;
            input::press(*key)?;
            Ok(done(action.summary()))
        }
        Action::ClickElement { name, target } => click(handle, name, *target, &watch),
        Action::SendEmail {} => {
            if !current.title.to_lowercase().contains("mail") {
                return Err("The window in front is not your mail".into());
            }
            match click(handle, "Send", None, &watch)? {
                Response::Choices { .. } => {
                    Err("I found more than one Send button, so I did not press any".into())
                }
                _ => {
                    let expect = "The email has been sent and the draft is closed.";
                    stepped(handle, "Sent", Some(expect.to_owned()))
                }
            }
        }
        _ => Err("That is not something I can do in a window".into()),
    }
}

fn click(
    handle: HWND,
    name: &str,
    target: Option<usize>,
    watch: &input::Watch,
) -> Outcome<Response> {
    let seen = target.and_then(|number| {
        SEEN.with_borrow(|seen| {
            number
                .checked_sub(1)
                .and_then(|i| seen.get(i))
                .filter(|(known, _)| known == name)
                .map(|(_, element)| element.clone())
        })
    });
    let element = match seen {
        Some(element) => element,
        None => match ui::find(handle, name)? {
            ui::Found::One(element) => element,
            ui::Found::Several(options) => return Ok(Response::Choices { options }),
        },
    };
    point_at(&element, watch)?;
    let before = screen::capture(handle)?;
    watch.check()?;
    front(Some(&win::describe(handle)))?;
    let ours = is_our_tab(handle);
    ui::activate(&element)?;
    thread::sleep(SETTLE);
    let label = if ui::is_field(&element) || screen::capture(handle)? != before {
        format!("Clicked {name}")
    } else {
        format!("Clicked {name}, but nothing visibly changed")
    };
    if ours {
        keep_tab(handle);
    }
    stepped(handle, label, None)
}

fn page(address: &str, label: String, expect: Option<&str>) -> Outcome<Response> {
    let handle = visit(address)?;
    stepped(handle, label, expect.map(str::to_owned))
}

pub fn run(action: &Action, window: Option<&Window>, folder: Option<&str>) -> Outcome<Response> {
    match action {
        Action::OpenApp { name } => open_app(name),
        Action::OpenUrl { url } => page(
            url,
            format!("Opened {url}"),
            Some("A web browser shows a loaded page, not a blank tab or an error."),
        ),
        Action::WebSearch { query } => page(
            &url(SEARCH_PAGE, &[("q", query)]),
            format!("Searched for {query}"),
            None,
        ),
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
            Some("A Gmail window shows an email draft being written."),
        ),
        Action::FocusWindow { title } => focus(title),
        Action::CodingTask { prompt } => crate::coding::hand_off(prompt, folder).map(done),
        Action::Reply { text } => Ok(done(text.clone())),
        Action::SystemInfo {} => system::info(),
        Action::ListProcesses {} => system::processes(),
        Action::ListApps {} => apps::list(),
        Action::OpenSettings { page } => no_game().and_then(|()| system::open_settings(page)),
        Action::CloseApp { name } => no_game().and_then(|()| system::close_app(name)),
        action if action.online() => Err("Lookups do not run on this PC".into()),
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
    fn a_missing_app_points_to_the_list_and_names_no_other() {
        let _com = uiautomation::UIAutomation::new().unwrap();
        for name in ["definitely-not-here", "it", "the one"] {
            assert_eq!(
                open_app(name).unwrap_err(),
                format!("{name} is not installed. Use list_apps to see which apps are")
            );
        }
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
        let reason = run(&action, Some(&approved), None).unwrap_err();
        assert!(reason.contains("so I did not act"), "{reason}");
    }
}
