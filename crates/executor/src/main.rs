mod act;
mod apps;
mod bubble;
mod coding;
mod cursor;
mod input;
mod screen;
mod ui;
mod win;

use std::io::{BufRead, Write};
use std::thread;

use ishara_domain::policy::Window;
use ishara_domain::wire::{Request, Response};
use uiautomation::UIAutomation;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, RegisterHotKey, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG};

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

fn probe() -> Window {
    let mut window = win::describe(win::foreground());
    window.password_focused = ui::password_focused();
    window
}

fn handle(request: Request) -> Response {
    match request {
        Request::Probe => Response::Window { window: probe() },
        Request::Say { text } => match cursor::say(&text) {
            Ok(()) => Response::Done {
                summary: String::new(),
            },
            Err(reason) => Response::Failed { reason },
        },
        Request::Observe { window } => {
            act::observe(&window).unwrap_or_else(|reason| Response::Failed { reason })
        }
        Request::Look { window } => {
            act::look(&window).unwrap_or_else(|reason| Response::Failed { reason })
        }
        Request::Run {
            action,
            window,
            folder,
            stage,
        } => action
            .validate()
            .map_err(|e| e.to_string())
            .and_then(|()| act::run(&action, window.as_ref(), folder.as_deref(), stage))
            .unwrap_or_else(|reason| Response::Failed { reason }),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // SAFETY: takes a constant and runs before any window or thread exists.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }?;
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
    use ishara_domain::action::Action;

    #[test]
    fn invalid_actions_are_refused_again_here() {
        let response = handle(Request::Run {
            action: Action::OpenUrl {
                url: "file:///c:/".to_owned(),
            },
            window: None,
            folder: None,
            stage: 0,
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
            stage: 0,
        });
        assert!(matches!(response, Response::Failed { .. }));
    }
}
