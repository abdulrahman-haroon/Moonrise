use ishara_domain::router::rank;
use uiautomation::controls::ControlType;
use uiautomation::patterns::UIInvokePattern;
use uiautomation::types::Handle;
use uiautomation::{UIAutomation, UIElement};
use windows::Win32::Foundation::HWND;

use crate::win::{Outcome, fail};

const MAX_READ: usize = 6000;

fn root(automation: &UIAutomation, window: HWND) -> Outcome<UIElement> {
    automation
        .element_from_handle(Handle::from(window.0 as isize))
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

pub fn search_box(window: HWND) -> Option<UIElement> {
    let automation = UIAutomation::new().ok()?;
    let found = automation
        .create_matcher()
        .from(root(&automation, window).ok()?)
        .depth(40)
        .timeout(0)
        .filter_fn(Box::new(|e: &UIElement| {
            let field = matches!(
                e.get_control_type()?,
                ControlType::ComboBox | ControlType::Edit
            );
            Ok(field && e.get_name()? == "Search" && !e.is_password()?)
        }))
        .find_all()
        .ok()?;
    found.into_iter().find(visible)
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
    if distinct.len() > 1 {
        return Ok(Found::Several(distinct));
    }
    let element = shown.swap_remove(first);
    if element.is_password().unwrap_or(true) {
        return Err("I never touch password fields".to_owned());
    }
    Ok(Found::One(element))
}

pub fn activate(element: &UIElement) -> Outcome<()> {
    match element.get_pattern::<UIInvokePattern>() {
        Ok(invoke) => invoke.invoke().map_err(fail),
        Err(_) => element.click().map_err(fail),
    }
}

pub fn read(window: HWND) -> Outcome<String> {
    let automation = UIAutomation::new().map_err(fail)?;
    let elements = automation
        .create_matcher()
        .from(root(&automation, window)?)
        .depth(30)
        .timeout(3000)
        .filter_fn(Box::new(|e: &UIElement| {
            Ok(!e.is_password()? && !e.get_name()?.trim().is_empty())
        }))
        .find_all()
        .map_err(fail)?;
    let mut text = String::new();
    let mut last = String::new();
    for name in elements.iter().filter_map(|e| e.get_name().ok()) {
        if name != last {
            text.push_str(name.trim());
            text.push('\n');
            last = name;
        }
        if text.len() > MAX_READ {
            break;
        }
    }
    Ok(text)
}
