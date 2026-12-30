use moonrise_domain::policy::is_risky_label;
use moonrise_domain::router::{is_certain, rank};
use uiautomation::controls::ControlType;
use uiautomation::patterns::{UIInvokePattern, UISelectionItemPattern};
use uiautomation::types::{Handle, TreeScope, UIProperty};
use uiautomation::variants::Variant;
use uiautomation::{UIAutomation, UIElement};
use windows::Win32::Foundation::HWND;

use crate::win::{self, Outcome, fail};

const MAX_READ: usize = 6000;
const MAX_ELEMENTS: usize = 60;
const BROWSERS: [&str; 4] = ["firefox.exe", "chrome.exe", "msedge.exe", "brave.exe"];

fn root(automation: &UIAutomation, window: HWND) -> Outcome<UIElement> {
    automation
        .element_from_handle(Handle::from(window.0 as isize))
        .map_err(fail)
}

fn content(automation: &UIAutomation, window: HWND) -> Outcome<UIElement> {
    let start = root(automation, window)?;
    let process = win::describe(window).process;
    if !BROWSERS.iter().any(|b| process.eq_ignore_ascii_case(b)) {
        return Ok(start);
    }
    let documents = automation
        .create_property_condition(
            UIProperty::ControlType,
            Variant::from(ControlType::Document as i32),
            None,
        )
        .and_then(|condition| start.find_all(TreeScope::Descendants, &condition))
        .unwrap_or_default();
    Ok(documents.into_iter().find(visible).unwrap_or(start))
}

fn snapshot(window: HWND) -> Outcome<Vec<UIElement>> {
    let automation = UIAutomation::new().map_err(fail)?;
    let cache = automation.create_cache_request().map_err(fail)?;
    for property in [
        UIProperty::Name,
        UIProperty::ControlType,
        UIProperty::IsOffscreen,
        UIProperty::IsEnabled,
        UIProperty::IsPassword,
    ] {
        cache.add_property(property).map_err(fail)?;
    }
    let everything = automation.create_true_condition().map_err(fail)?;
    content(&automation, window)?
        .find_all_build_cache(TreeScope::Descendants, &everything, &cache)
        .map_err(fail)
}

pub fn password_focused() -> bool {
    let focused = UIAutomation::new().and_then(|a| a.get_focused_element());
    focused.and_then(|e| e.is_password()).unwrap_or(false)
}

pub enum Found {
    One(UIElement),
    Several(Vec<String>),
}

fn visible(element: &UIElement) -> bool {
    !element.is_offscreen().unwrap_or(true) && element.is_enabled().unwrap_or(false)
}

pub fn focused() -> Option<UIElement> {
    UIAutomation::new().ok()?.get_focused_element().ok()
}

pub fn selected_tab(window: HWND) -> Option<UIElement> {
    let automation = UIAutomation::new().ok()?;
    let title = win::describe(window).title;
    let condition = automation
        .create_property_condition(
            UIProperty::ControlType,
            Variant::from(ControlType::TabItem as i32),
            None,
        )
        .ok()?;
    let tabs = root(&automation, window)
        .ok()?
        .find_all(TreeScope::Descendants, &condition)
        .ok()?;
    tabs.into_iter().find(|tab| {
        let selected = tab
            .get_pattern::<UISelectionItemPattern>()
            .and_then(|p| p.is_selected());
        selected.unwrap_or(false) && tab.get_name().is_ok_and(|n| title.starts_with(&n))
    })
}

pub fn select(tab: &UIElement) -> bool {
    tab.get_pattern::<UISelectionItemPattern>()
        .and_then(|p| p.select())
        .is_ok()
}

fn is_sure(said: &str, label: &str) -> bool {
    is_certain(said, label) && (is_risky_label(said) || !is_risky_label(label))
}

pub fn find(window: HWND, name: &str) -> Outcome<Found> {
    let automation = UIAutomation::new().map_err(fail)?;
    let missing = || format!("I could not find “{name}” in this window");
    let found = automation
        .create_matcher()
        .from(root(&automation, window)?)
        .contains_name(name)
        .depth(40)
        .timeout(2000)
        .find_all()
        .map_err(|_| missing())?;
    let mut shown: Vec<UIElement> = found.into_iter().filter(visible).collect();
    let names: Vec<String> = shown
        .iter()
        .map(|e| e.get_name().unwrap_or_default())
        .collect();
    let best = rank(name, &names);
    let first = best.first().copied().ok_or_else(missing)?;
    let mut distinct: Vec<String> = best.iter().map(|i| names[*i].clone()).collect();
    distinct.dedup();
    if distinct.len() > 1 || !is_sure(name, &names[first]) {
        return Ok(Found::Several(distinct));
    }
    let element = shown.swap_remove(first);
    if element.is_password().unwrap_or(true) {
        return Err("I never touch password fields".to_owned());
    }
    Ok(Found::One(element))
}

pub type Listed = (String, String, UIElement);

pub fn observe(window: HWND) -> Outcome<(Vec<Listed>, String)> {
    let all = snapshot(window)?;
    let (shown, hidden): (Vec<_>, Vec<_>) = all
        .iter()
        .partition(|e| !e.is_cached_offscreen().unwrap_or(true));
    let text = text(shown.into_iter().chain(hidden));
    let elements = all
        .into_iter()
        .filter_map(|element| {
            let control = element.get_cached_control_type().ok()?;
            let usable = matches!(
                control,
                ControlType::Button
                    | ControlType::Hyperlink
                    | ControlType::Edit
                    | ControlType::ComboBox
                    | ControlType::MenuItem
                    | ControlType::TabItem
                    | ControlType::ListItem
                    | ControlType::CheckBox
                    | ControlType::RadioButton
                    | ControlType::TreeItem
            ) && !element.is_cached_offscreen().ok()?
                && element.is_cached_enabled().ok()?
                && !element.is_cached_password().ok()?;
            let name = element.get_cached_name().ok()?;
            let name: String = name.trim().chars().take(80).collect();
            (usable && !name.is_empty()).then(|| (format!("{control:?}"), name, element))
        })
        .take(MAX_ELEMENTS)
        .collect();
    Ok((elements, text))
}

fn text<'a>(elements: impl IntoIterator<Item = &'a UIElement>) -> String {
    let mut text = String::new();
    let mut last = String::new();
    for element in elements {
        if element.is_cached_password().unwrap_or(true) {
            continue;
        }
        let Ok(name) = element.get_cached_name() else {
            continue;
        };
        if !name.trim().is_empty() && name != last {
            text.push_str(name.trim());
            text.push('\n');
            last = name;
        }
        if text.len() > MAX_READ {
            break;
        }
    }
    text
}

pub fn is_field(element: &UIElement) -> bool {
    matches!(
        element.get_control_type(),
        Ok(ControlType::Edit | ControlType::ComboBox)
    )
}

pub fn activate(element: &UIElement) -> Outcome<()> {
    if is_field(element) {
        return element.set_focus().map_err(fail);
    }
    match element.get_pattern::<UIInvokePattern>() {
        Ok(invoke) => invoke.invoke().map_err(fail),
        Err(_) => element.click().map_err(fail),
    }
}

pub fn read(window: HWND) -> Outcome<String> {
    Ok(text(&snapshot(window)?))
}

#[cfg(test)]
mod tests {
    use super::is_sure;

    #[test]
    fn a_partial_name_never_presses_a_risky_button() {
        for (said, label) in [
            ("end", "Send"),
            ("ave", "Save"),
            ("top", "Stop"),
            ("all", "Delete all"),
        ] {
            assert!(!is_sure(said, label), "{said}");
        }
        assert!(is_sure("Send", "Send (Ctrl-Enter)"));
        assert!(is_sure("compose", "Compose"));
    }
}
