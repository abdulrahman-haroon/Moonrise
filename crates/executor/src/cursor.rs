use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetCursorPos, GetMessageW, HWND_TOPMOST, MSG, SW_HIDE,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowDisplayAffinity, SetWindowPos,
    ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WM_TIMER, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use crate::input::Watch;
use crate::win::Outcome;

const SIZE_PX: i32 = 34;
const ROUND: f32 = 3.0;
const RIM: f32 = 1.8;
const SHADOW: f32 = 5.0;
const PAD: f32 = 8.0;
const TIP: i32 = 6;
const TRAVEL: Duration = Duration::from_millis(280);
const FRAME: Duration = Duration::from_millis(10);
const LINGER_MS: u64 = 4000;
const SHAPE: [(f32, f32); 4] = [(0.0, 0.0), (17.0, 6.5), (9.5, 9.5), (6.5, 17.0)];
const TOP: [f32; 3] = [92.0, 170.0, 255.0];
const BOTTOM: [f32; 3] = [42.0, 98.0, 232.0];

static WINDOWS: OnceLock<Option<(isize, isize)>> = OnceLock::new();
static HIDE_AT: AtomicU64 = AtomicU64::new(0);
static STATE: Mutex<State> = Mutex::new(State {
    at: None,
    bubble: (0, 0),
});

struct State {
    at: Option<(i32, i32)>,
    bubble: (i32, i32),
}
static BORN: OnceLock<Instant> = OnceLock::new();

fn now() -> u64 {
    BORN.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn distance(x: f32, y: f32) -> f32 {
    let mut nearest = f32::MAX;
    let mut inside = false;
    let mut last = SHAPE[SHAPE.len() - 1];
    for point in SHAPE {
        let (ex, ey) = (last.0 - point.0, last.1 - point.1);
        let (px, py) = (x - point.0, y - point.1);
        let along = ((px * ex + py * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
        nearest = nearest.min((px - ex * along).hypot(py - ey * along));
        if (point.1 > y) != (last.1 > y) && x < ex * (y - point.1) / ey + point.0 {
            inside = !inside;
        }
        last = point;
    }
    if inside {
        -nearest - ROUND
    } else {
        nearest - ROUND
    }
}

fn pixel(column: i32, row: i32) -> u32 {
    let (x, y) = (column as f32 + 0.5 - PAD, row as f32 + 0.5 - PAD);
    let edge = distance(x, y);
    let body = (0.5 - edge).clamp(0.0, 1.0);
    let fill = (0.5 - edge - RIM).clamp(0.0, 1.0);
    let fade = (1.0 - (distance(x - 0.5, y - 2.0).max(0.0) / SHADOW)).max(0.0);
    let shadow = 0.28 * fade * fade * (1.0 - body);
    let down = (y / 17.0).clamp(0.0, 1.0);
    let alpha = body + shadow;
    let channel = |i: usize| {
        let blue = TOP[i] + (BOTTOM[i] - TOP[i]) * down;
        let ink = [8.0, 30.0, 80.0][i];
        ((255.0 + (blue - 255.0) * fill) * body + ink * shadow).round() as u32
    };
    ((alpha * 255.0).round() as u32) << 24 | channel(0) << 16 | channel(1) << 8 | channel(2)
}

fn paint(window: HWND) -> bool {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE_PX,
            biHeight: -SIZE_PX,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the DIB holds SIZE_PX * SIZE_PX pixels, and every GDI object is released here.
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
            return false;
        };
        let canvas =
            std::slice::from_raw_parts_mut(bits.cast::<u32>(), (SIZE_PX * SIZE_PX) as usize);
        for (at, target) in canvas.iter_mut().enumerate() {
            *target = pixel(at as i32 % SIZE_PX, at as i32 / SIZE_PX);
        }
        let previous = SelectObject(memory, bitmap.into());
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let painted = UpdateLayeredWindow(
            window,
            Some(screen),
            None,
            Some(&SIZE {
                cx: SIZE_PX,
                cy: SIZE_PX,
            }),
            Some(memory),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        SelectObject(memory, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        painted.is_ok()
    }
}

fn layered() -> Option<HWND> {
    // SAFETY: a static window with no parent or state, pumped by the calling thread.
    unsafe {
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Moonrise cursor"),
            WS_POPUP,
            0,
            0,
            SIZE_PX,
            SIZE_PX,
            None,
            None,
            None,
            None,
        )
        .ok()?;
        let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
        Some(window)
    }
}

fn create() -> Option<(isize, isize)> {
    let (ready, created) = mpsc::channel();
    thread::spawn(move || {
        let windows = layered().filter(|w| paint(*w)).zip(layered());
        let _ = ready.send(windows.map(|(p, b)| (p.0 as isize, b.0 as isize)));
        let Some((pointer, bubble)) = windows else {
            return;
        };
        let mut message = MSG::default();
        // SAFETY: both windows belong to this thread and `message` is a valid out-pointer.
        unsafe {
            SetTimer(Some(pointer), 1, 500, None);
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                if message.message == WM_TIMER && now() > HIDE_AT.load(Ordering::SeqCst) {
                    let _ = ShowWindow(pointer, SW_HIDE);
                    let _ = ShowWindow(bubble, SW_HIDE);
                    if let Ok(mut state) = STATE.lock() {
                        state.bubble = (0, 0);
                    }
                }
                DispatchMessageW(&message);
            }
        }
    });
    created.recv().ok().flatten()
}

fn windows() -> Outcome<(HWND, HWND)> {
    let (pointer, bubble) = WINDOWS
        .get_or_init(create)
        .ok_or("I could not draw my cursor, so I did not act")?;
    Ok((HWND(pointer as *mut _), HWND(bubble as *mut _)))
}

fn mouse() -> (i32, i32) {
    let mut point = POINT::default();
    // SAFETY: `point` is a valid out-pointer.
    let _ = unsafe { GetCursorPos(&mut point) };
    (point.x, point.y)
}

fn linger(milliseconds: u64) {
    HIDE_AT.fetch_max(now() + milliseconds, Ordering::SeqCst);
}

fn move_to(pointer: HWND, x: i32, y: i32) -> Outcome<()> {
    // SAFETY: the window lives as long as the process.
    unsafe {
        SetWindowPos(
            pointer,
            Some(HWND_TOPMOST),
            x - TIP,
            y - TIP,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW,
        )
    }
    .map_err(crate::win::fail)
}

pub fn say(text: &str) -> Outcome<()> {
    let (pointer, bubble) = windows()?;
    let mut state = STATE.lock().map_err(|_| "The cursor is unavailable")?;
    let at = state.at.unwrap_or_else(|| {
        let (x, y) = mouse();
        (x + SIZE_PX, y)
    });
    linger(LINGER_MS + text.len() as u64 * 60);
    move_to(pointer, at.0, at.1)?;
    state.bubble = crate::bubble::show(bubble, text, at)?;
    Ok(())
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

pub fn glide(x: i32, y: i32, watch: &Watch) -> Outcome<()> {
    let (pointer, bubble) = windows()?;
    let mut state = STATE.lock().map_err(|_| "The cursor is unavailable")?;
    let (from_x, from_y) = state.at.unwrap_or_else(mouse);
    let started = Instant::now();
    loop {
        watch.check()?;
        let t = (started.elapsed().as_secs_f32() / TRAVEL.as_secs_f32()).min(1.0);
        let at = |a: i32, b: i32| a + ((b - a) as f32 * ease(t)) as i32;
        let now_at = (at(from_x, x), at(from_y, y));
        linger(LINGER_MS);
        move_to(pointer, now_at.0, now_at.1)?;
        if state.bubble != (0, 0) {
            crate::bubble::follow(bubble, now_at, state.bubble)?;
        }
        if t >= 1.0 {
            break;
        }
        thread::sleep(FRAME);
    }
    state.at = Some((x, y));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_is_soft_and_its_tip_is_the_hotspot() {
        assert_eq!(pixel(SIZE_PX - 1, 0), 0);
        assert!(pixel(TIP, TIP) >> 24 > 100);
        assert_eq!(pixel(14, 14) >> 24, 255);
        let partial = (0..SIZE_PX * SIZE_PX)
            .map(|at| pixel(at % SIZE_PX, at / SIZE_PX) >> 24)
            .filter(|alpha| (1..255).contains(alpha))
            .count();
        assert!(partial > 60);
    }
}
