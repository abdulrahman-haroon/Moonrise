use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ishara_domain::action::Key;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE,
    VK_LEFT, VK_MENU, VK_NEXT, VK_RETURN, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLMHF_INJECTED, MSG,
    MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_MOUSEMOVE, WM_QUIT,
    WM_SYSKEYDOWN,
};

use crate::win::Outcome;

const TAKEOVER: &str = "You used the keyboard or mouse, so I paused";
const MOVE_THRESHOLD: i32 = 80;
const TYPING: Duration = Duration::from_millis(65);
const MAX_TYPING: Duration = Duration::from_secs(15);

static USER_ACTED: AtomicBool = AtomicBool::new(false);
static START_X: AtomicI32 = AtomicI32::new(i32::MIN);
static START_Y: AtomicI32 = AtomicI32::new(i32::MIN);

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 && matches!(message.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        // SAFETY: for a keyboard hook with code >= 0, `data` points to KBDLLHOOKSTRUCT.
        let event = unsafe { &*(data.0 as *const KBDLLHOOKSTRUCT) };
        if !event.flags.contains(LLKHF_INJECTED) {
            USER_ACTED.store(true, Ordering::SeqCst);
        }
    }
    // SAFETY: forwards the unchanged arguments to the next hook.
    unsafe { CallNextHookEx(None, code, message, data) }
}

unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for a mouse hook with code >= 0, `data` points to MSLLHOOKSTRUCT.
        let event = unsafe { &*(data.0 as *const MSLLHOOKSTRUCT) };
        if event.flags & LLMHF_INJECTED == 0 {
            if message.0 as u32 == WM_MOUSEMOVE {
                let start_x = START_X.load(Ordering::SeqCst);
                if start_x == i32::MIN {
                    START_X.store(event.pt.x, Ordering::SeqCst);
                    START_Y.store(event.pt.y, Ordering::SeqCst);
                } else if (event.pt.x - start_x).abs() > MOVE_THRESHOLD
                    || (event.pt.y - START_Y.load(Ordering::SeqCst)).abs() > MOVE_THRESHOLD
                {
                    USER_ACTED.store(true, Ordering::SeqCst);
                }
            } else {
                USER_ACTED.store(true, Ordering::SeqCst);
            }
        }
    }
    // SAFETY: forwards the unchanged arguments to the next hook.
    unsafe { CallNextHookEx(None, code, message, data) }
}

pub struct Watch {
    thread: u32,
    handle: Option<thread::JoinHandle<()>>,
}

impl Watch {
    pub fn start() -> Outcome<Self> {
        USER_ACTED.store(false, Ordering::SeqCst);
        START_X.store(i32::MIN, Ordering::SeqCst);
        let (ready, started) = mpsc::channel();
        let handle = thread::spawn(move || {
            let mut message = MSG::default();
            // SAFETY: hooks are installed and removed on this thread, which pumps messages.
            unsafe {
                let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
                let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0);
                let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0);
                let id = (keys.is_ok() && mouse.is_ok()).then(|| GetCurrentThreadId());
                let _ = ready.send(id);
                if id.is_some() {
                    while GetMessageW(&mut message, None, 0, 0).0 > 0 {}
                }
                for hook in [keys, mouse].into_iter().flatten() {
                    let _ = UnhookWindowsHookEx(hook);
                }
            }
        });
        match started.recv() {
            Ok(Some(id)) => Ok(Self {
                thread: id,
                handle: Some(handle),
            }),
            _ => Err("I could not watch for your input, so I did not act".to_owned()),
        }
    }

    pub fn check(&self) -> Outcome<()> {
        if USER_ACTED.load(Ordering::SeqCst) {
            Err(TAKEOVER.to_owned())
        } else {
            Ok(())
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: posts a quit message to the hook thread created in `start`.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn event(key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send(events: &[INPUT]) -> Outcome<()> {
    // SAFETY: the slice is valid and the element size matches INPUT.
    let sent = unsafe { SendInput(events, size_of::<INPUT>() as i32) };
    if sent as usize == events.len() {
        Ok(())
    } else {
        Err("Windows blocked the input. The window may be running as administrator".to_owned())
    }
}

fn chord(keys: &[VIRTUAL_KEY]) -> Vec<INPUT> {
    let down = keys.iter().map(|k| event(*k, 0, KEYBD_EVENT_FLAGS(0)));
    let up = keys.iter().rev().map(|k| event(*k, 0, KEYEVENTF_KEYUP));
    down.chain(up).collect()
}

pub fn press(key: Key) -> Outcome<()> {
    let letter = |c: u8| VIRTUAL_KEY(u16::from(c));
    let keys: &[VIRTUAL_KEY] = match key {
        Key::Enter => &[VK_RETURN],
        Key::Tab => &[VK_TAB],
        Key::Escape => &[VK_ESCAPE],
        Key::Back => &[VK_MENU, VK_LEFT],
        Key::PageDown => &[VK_NEXT],
        Key::Undo => &[VK_CONTROL, letter(b'Z')],
        Key::SelectAll => &[VK_CONTROL, letter(b'A')],
        Key::Copy => &[VK_CONTROL, letter(b'C')],
        Key::Paste => &[VK_CONTROL, letter(b'V')],
    };
    send(&chord(keys))
}

pub fn claim_input() -> Outcome<()> {
    send(&[INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: MOUSEEVENTF_MOVE,
                ..Default::default()
            },
        },
    }])
}

fn pace(characters: usize) -> Duration {
    TYPING.min(MAX_TYPING / u32::try_from(characters.max(1)).unwrap_or(u32::MAX))
}

pub fn type_text(text: &str, watch: &Watch) -> Outcome<()> {
    let pause = pace(text.chars().count());
    for character in text.chars() {
        thread::sleep(pause);
        watch.check()?;
        if character == '\n' {
            send(&chord(&[VK_RETURN]))?;
            continue;
        }
        let mut units = [0u16; 2];
        for unit in character.encode_utf16(&mut units) {
            send(&[
                event(VIRTUAL_KEY(0), *unit, KEYEVENTF_UNICODE),
                event(VIRTUAL_KEY(0), *unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
            ])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chord_releases_keys_in_reverse_order() {
        let events = chord(&[VK_CONTROL, VK_TAB]);
        // SAFETY: every event built by `chord` is a keyboard event.
        let order: Vec<u16> = events
            .iter()
            .map(|e| unsafe { e.Anonymous.ki.wVk.0 })
            .collect();
        assert_eq!(order, [VK_CONTROL.0, VK_TAB.0, VK_TAB.0, VK_CONTROL.0]);
    }

    #[test]
    fn long_text_is_typed_faster_to_finish_in_time() {
        assert_eq!(pace(10), TYPING);
        assert!(pace(5000) * 5000 <= MAX_TYPING);
    }

    #[test]
    fn the_watch_starts_and_stops() {
        let watch = Watch::start().unwrap();
        drop(watch);
    }
}
