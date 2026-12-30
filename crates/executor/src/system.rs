use std::thread;
use std::time::{Duration, Instant};

use moonrise_domain::action::SETTINGS_PAGES;
use moonrise_domain::policy::is_blocked_program;
use moonrise_domain::wire::Response;
use windows::Win32::Foundation::{CloseHandle, FILETIME, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::{
    GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::System::Threading::{
    GetSystemTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
use windows::core::HSTRING;

use crate::win::{self, Outcome, fail};

const SAMPLE: Duration = Duration::from_millis(500);
const CLOSING: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(150);
const TOP: usize = 10;
const MB: u64 = 1 << 20;
const GB: f64 = (1u64 << 30) as f64;
const PROTECTED: &[&str] = &[
    "applicationframehost",
    "csrss",
    "dwm",
    "explorer",
    "lsass",
    "services",
    "svchost",
    "system",
    "winlogon",
];

fn found(text: String) -> Response {
    Response::Found {
        text,
        source: "this PC".to_owned(),
        links: Vec::new(),
    }
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / GB)
}

fn times() -> Outcome<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = Default::default();
    // SAFETY: the three out-pointers are valid for the duration of the call.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.map_err(fail)?;
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    Ok((ticks(idle), ticks(kernel) + ticks(user)))
}

fn cpu_percent() -> Outcome<u64> {
    let (idle, total) = times()?;
    thread::sleep(SAMPLE);
    let (idle_after, total_after) = times()?;
    let total = total_after.saturating_sub(total).max(1);
    let busy = total.saturating_sub(idle_after.saturating_sub(idle));
    Ok(busy * 100 / total)
}

pub fn info() -> Outcome<Response> {
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `memory` is writable and has its length set as required.
    unsafe { GlobalMemoryStatusEx(&mut memory) }.map_err(fail)?;
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
    let (mut free, mut total) = (0, 0);
    // SAFETY: the path is NUL-terminated and both out-pointers are valid.
    unsafe {
        GetDiskFreeSpaceExW(
            &HSTRING::from(format!("{drive}\\")),
            Some(&mut free),
            Some(&mut total),
            None,
        )
    }
    .map_err(fail)?;
    // SAFETY: takes no arguments and only reads the system tick counter.
    let minutes = unsafe { GetTickCount64() } / 60_000;
    Ok(found(format!(
        "RAM: {} used of {} ({}%), {} free\nCPU: {}% busy\nDrive {drive}: {} free of {} ({}% used)\nRunning for: {} days {} hours {} minutes",
        gigabytes(memory.ullTotalPhys - memory.ullAvailPhys),
        gigabytes(memory.ullTotalPhys),
        memory.dwMemoryLoad,
        gigabytes(memory.ullAvailPhys),
        cpu_percent()?,
        gigabytes(free),
        gigabytes(total),
        100 - free * 100 / total.max(1),
        minutes / 1440,
        minutes / 60 % 24,
        minutes % 60,
    )))
}

fn working_set(id: u32) -> Option<u64> {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: `counters` is writable with its size passed, and the handle is closed here.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let read = K32GetProcessMemoryInfo(
            process,
            &mut counters,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        );
        let _ = CloseHandle(process);
        read.as_bool().then_some(counters.WorkingSetSize as u64)
    }
}

pub fn processes() -> Outcome<Response> {
    let mut apps: Vec<(String, usize, u64)> = Vec::new();
    for (id, name) in win::processes()? {
        let Some(bytes) = working_set(id) else {
            continue;
        };
        match apps.iter_mut().find(|a| a.0.eq_ignore_ascii_case(&name)) {
            Some(app) => {
                app.1 += 1;
                app.2 += bytes;
            }
            None => apps.push((name, 1, bytes)),
        }
    }
    apps.sort_by_key(|a| std::cmp::Reverse(a.2));
    let lines: Vec<String> = apps
        .iter()
        .take(TOP)
        .map(|(name, count, bytes)| format!("{name}: {} MB, processes: {count}", bytes / MB))
        .collect();
    Ok(found(format!(
        "Programs using the most memory (protected system processes are not counted):\n{}",
        lines.join("\n")
    )))
}

pub fn open_settings(page: &str) -> Outcome<Response> {
    let (_, address) = SETTINGS_PAGES
        .iter()
        .find(|(name, _)| *name == page)
        .ok_or("That is not a settings page I know")?;
    win::shell_open(address)?;
    Ok(Response::Done {
        summary: format!("Opened the {} settings", page.replace('_', " ")),
    })
}

fn stem(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_owned()
}

fn protected(stem: &str) -> bool {
    PROTECTED.contains(&stem) || is_blocked_program(stem)
}

fn targets(name: &str, open: &[String]) -> Outcome<Vec<usize>> {
    let wanted = stem(name);
    if protected(&wanted) {
        return Err("I never close that".to_owned());
    }
    let pick = |matches: &dyn Fn(&str) -> bool| -> Vec<usize> {
        (0..open.len())
            .filter(|i| !protected(&open[*i]) && matches(&open[*i]))
            .collect()
    };
    let mut found = pick(&|process| process == wanted);
    if found.is_empty() && wanted.len() >= 3 {
        found = pick(&|process| process.contains(&wanted));
        if found.iter().any(|i| open[*i] != open[found[0]]) {
            return Err(format!(
                "More than one app matches {name}, so say which one"
            ));
        }
    }
    if found.is_empty() {
        return Err(format!("No window of {name} is open"));
    }
    Ok(found)
}

pub fn close_app(name: &str) -> Outcome<Response> {
    let (windows, open): (Vec<_>, Vec<_>) = win::windows_with_titles()
        .into_iter()
        .filter_map(|(window, _)| {
            let seen = win::describe(window);
            (!seen.own).then(|| (window, stem(&seen.process)))
        })
        .unzip();
    let found = targets(name, &open)?;
    let app = &open[found[0]];
    for i in &found {
        // SAFETY: WM_CLOSE carries no pointers, and a stale handle only makes the call fail.
        unsafe { PostMessageW(Some(windows[*i]), WM_CLOSE, WPARAM(0), LPARAM(0)) }.map_err(fail)?;
    }
    let remains = || {
        let left = win::windows_with_titles();
        found
            .iter()
            .any(|i| left.iter().any(|w| w.0 == windows[*i]))
    };
    let deadline = Instant::now() + CLOSING;
    while remains() && Instant::now() < deadline {
        thread::sleep(POLL);
    }
    let summary = if remains() {
        format!("Asked {app} to close, but it is still open. It may be waiting for you to save")
    } else {
        format!("Closed the {app} window")
    };
    Ok(Response::Done { summary })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(response: Outcome<Response>) -> String {
        match response {
            Ok(Response::Found { text, source, .. }) => {
                assert_eq!(source, "this PC");
                println!("{text}");
                text
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reports_this_pc() {
        let info = text(info());
        for label in ["RAM: ", "CPU: ", "Drive ", "Running for: "] {
            assert!(info.contains(label), "{info}");
        }
        assert!(text(processes()).lines().count() > 1);
    }

    #[test]
    fn closing_targets_one_app_and_never_a_protected_one() {
        let open: Vec<String> = ["spotify", "explorer", "code", "vscodium", "code"]
            .map(String::from)
            .to_vec();
        assert_eq!(targets("Spotify.exe", &open), Ok(vec![0]));
        assert_eq!(targets("code", &open), Ok(vec![2, 4]));
        assert_eq!(targets("spot", &open), Ok(vec![0]));
        assert!(targets("cod", &open).is_err());
        assert!(targets("explorer", &open).is_err());
        assert!(targets("plore", &open).is_err());
        assert!(close_app("definitely-not-running").is_err());
    }
}
