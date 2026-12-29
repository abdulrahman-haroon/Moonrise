use ishara_domain::router::rank;
use uiautomation::UIAutomation;
use uiautomation::patterns::UIInvokePattern;
use uiautomation::types::Handle;
use windows::Win32::Foundation::HWND;

use crate::win::{Outcome, fail};

const MAX_READ: usize = 6000;

fn root(automation: &UIAutomation, window: HWND) -> Outcome<uiautomation::UIElement> {
    automation
        .element_from_handle(Handle::from(window.0 as isize))
        .map_err(fail)
}

pub fn password_focused() -> bool {
    let focused = UIAutomation::new().and_then(|a| a.get_focused_element());
    focused.and_then(|e| e.is_password()).unwrap_or(false)
}

pub fn click(window: HWND, name: &str) -> Outcome<Vec<String>> {
    let automation = UIAutomation::new().map_err(fail)?;
    let found = automation
        .create_matcher()
        .from(root(&automation, window)?)
        .contains_name(name)
        .depth(40)
        .timeout(2000)
        .find_all()
        .map_err(|_| format!("I could not find “{name}” in this window"))?;
    let visible: Vec<_> = found
        .into_iter()
        .filter(|e| !e.is_offscreen().unwrap_or(true) && e.is_enabled().unwrap_or(false))
        .collect();
    let names: Vec<String> = visible
        .iter()
        .map(|e| e.get_name().unwrap_or_default())
        .collect();
    let best = rank(name, &names);
    let Some(first) = best.first().copied() else {
        return Err(format!("I could not find “{name}” in this window"));
    };
    let mut distinct: Vec<String> = best.iter().map(|i| names[*i].clone()).collect();
    distinct.dedup();
    if distinct.len() > 1 {
        return Ok(distinct);
    }
    let element = &visible[first];
    if element.is_password().unwrap_or(true) {
        return Err("I never touch password fields".to_owned());
    }
    match element.get_pattern::<UIInvokePattern>() {
        Ok(invoke) => invoke.invoke().map_err(fail)?,
        Err(_) => element.click().map_err(fail)?,
    }
    Ok(Vec::new())
}

pub fn read(window: HWND) -> Outcome<String> {
    let automation = UIAutomation::new().map_err(fail)?;
    let elements = automation
        .create_matcher()
        .from(root(&automation, window)?)
        .depth(30)
        .timeout(3000)
        .filter_fn(Box::new(|e: &uiautomation::UIElement| {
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
