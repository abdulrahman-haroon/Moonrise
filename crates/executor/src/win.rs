use std::path::PathBuf;

use moonrise_domain::policy::Window;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{
    ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW, IVirtualDesktopManager, ShellExecuteW,
    VirtualDesktopManager,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow,
};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, w};

pub type Outcome<T> = Result<T, String>;

pub fn fail(error: impl std::fmt::Display) -> String {
    format!("Windows refused: {error}")
}

pub fn shell_open(target: &str) -> Outcome<()> {
    let target = HSTRING::from(target);
    // SAFETY: both strings are NUL-terminated and live for the duration of the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err("Windows could not open that".to_owned())
    }
}

fn title(window: HWND) -> String {
    let mut buffer = [0u16; 512];
    // SAFETY: the buffer is writable and its length is passed by the slice.
    let length = unsafe { GetWindowTextW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..usize::try_from(length).unwrap_or(0)])
}

fn process_name(window: HWND) -> String {
    let mut id = 0;
    let mut buffer = [0u16; 1024];
    let mut length = 1024;
    // SAFETY: out-pointers are valid, and the process handle is closed before returning.
    let found = unsafe {
        GetWindowThreadProcessId(window, Some(&mut id));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) else {
            return String::new();
        };
        let found = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        found
    };
    if found.is_err() {
        return String::new();
    }
    let path = String::from_utf16_lossy(&buffer[..length as usize]);
    path.rsplit('\\').next().unwrap_or_default().to_owned()
}

pub fn default_browser() -> Outcome<PathBuf> {
    let mut buffer = [0u16; 1024];
    let mut length = 1024;
    // SAFETY: the buffer is writable and its length is passed alongside it.
    let found = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            w!("https"),
            w!("open"),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut length,
        )
    };
    found.ok().map_err(fail)?;
    let path = String::from_utf16_lossy(&buffer[..(length as usize).saturating_sub(1)]);
    Ok(PathBuf::from(path))
}

pub fn foreground() -> HWND {
    // SAFETY: takes no arguments and returns a possibly null handle.
    unsafe { GetForegroundWindow() }
}

pub fn describe(handle: HWND) -> Window {
    let process = process_name(handle);
    let title = title(handle);
    let own = process.to_lowercase().starts_with("moonrise") || title.starts_with("Moonrise");
    Window {
        process,
        title,
        password_focused: false,
        own,
    }
}

unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
    // SAFETY: `list` is the Vec passed by `windows_with_titles`, alive during enumeration.
    let list = unsafe { &mut *(list.0 as *mut Vec<(HWND, String)>) };
    // SAFETY: the handle comes from EnumWindows.
    if unsafe { IsWindowVisible(window) }.as_bool() {
        let title = title(window);
        if !title.is_empty() {
            list.push((window, title));
        }
    }
    true.into()
}

pub fn on_current_desktop(window: HWND) -> bool {
    // SAFETY: COM is initialised in `main`; the class and interface ids match.
    let manager: windows::core::Result<IVirtualDesktopManager> =
        unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) };
    // SAFETY: a stale handle makes the call fail without undefined behaviour.
    manager
        .and_then(|m| unsafe { m.IsWindowOnCurrentVirtualDesktop(window) })
        .is_ok_and(|on| on.as_bool())
}

pub fn windows_with_titles() -> Vec<(HWND, String)> {
    let mut list: Vec<(HWND, String)> = Vec::new();
    // SAFETY: the callback only runs during this call, while `list` is borrowed.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut list as isize)) };
    list.retain(|(window, _)| on_current_desktop(*window));
    list
}

pub fn focus(window: HWND) -> Outcome<()> {
    // SAFETY: a stale handle makes these calls fail without undefined behaviour.
    let focused = unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window)
    };
    if focused.as_bool() {
        Ok(())
    } else {
        Err("Windows would not let me switch windows".to_owned())
    }
}

pub fn processes() -> Outcome<Vec<(u32, String)>> {
    let mut list = Vec::new();
    // SAFETY: the snapshot handle is closed, and `entry` has its size set as required.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(fail)?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next.is_ok() {
            let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let exe = String::from_utf16_lossy(&entry.szExeFile[..end]);
            list.push((entry.th32ProcessID, exe));
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    Ok(list)
}

pub fn running(names: &[&str]) -> bool {
    processes().map_or(true, |list| {
        list.iter()
            .any(|(_, exe)| names.iter().any(|n| exe.eq_ignore_ascii_case(n)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_running_processes() {
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_str().unwrap();
        assert!(running(&[name]));
        assert!(!running(&["definitely-not-running.exe"]));
    }

    #[test]
    fn describes_a_missing_window_without_failing() {
        let window = describe(HWND::default());
        assert!(window.process.is_empty() && window.title.is_empty());
    }
}
