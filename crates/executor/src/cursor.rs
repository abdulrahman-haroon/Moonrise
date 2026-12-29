use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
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
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowPos, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WM_TIMER, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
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
const TRAVEL: Duration = Duration::from_millis(550);
const FRAME: Duration = Duration::from_millis(10);
const LINGER_MS: u64 = 4000;
const SHAPE: [(f32, f32); 4] = [(0.0, 0.0), (17.0, 6.5), (9.5, 9.5), (6.5, 17.0)];
const TOP: [f32; 3] = [92.0, 170.0, 255.0];
const BOTTOM: [f32; 3] = [42.0, 98.0, 232.0];

static WINDOW: OnceLock<Option<isize>> = OnceLock::new();
static MOVED: AtomicU64 = AtomicU64::new(0);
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

fn create() -> Option<isize> {
    let (ready, created) = mpsc::channel();
    thread::spawn(move || {
        // SAFETY: the window is created, painted and pumped on this thread only.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Ishara cursor"),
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
        };
        let window = window.ok().filter(|w| paint(*w));
        let _ = ready.send(window.map(|w| w.0 as isize));
        let Some(window) = window else {
            return;
        };
        let mut message = MSG::default();
        // SAFETY: `window` belongs to this thread and `message` is a valid out-pointer.
        unsafe {
            SetTimer(Some(window), 1, 500, None);
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                if message.message == WM_TIMER && now() > MOVED.load(Ordering::SeqCst) + LINGER_MS {
                    let _ = ShowWindow(window, SW_HIDE);
                }
                DispatchMessageW(&message);
            }
        }
    });
    created.recv().ok().flatten()
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

pub fn glide(x: i32, y: i32, watch: &Watch) -> Outcome<()> {
    let window = WINDOW
        .get_or_init(create)
        .ok_or("I could not draw my cursor, so I did not act")?;
    let window = HWND(window as *mut _);
    let mut from = POINT::default();
    // SAFETY: `from` is a valid out-pointer.
    let _ = unsafe { GetCursorPos(&mut from) };
    static LAST: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().map_err(|_| "The cursor is unavailable")?;
    let (from_x, from_y) = last.unwrap_or((from.x, from.y));
    let started = Instant::now();
    loop {
        watch.check()?;
        let t = (started.elapsed().as_secs_f32() / TRAVEL.as_secs_f32()).min(1.0);
        let at = |a: i32, b: i32| a + ((b - a) as f32 * ease(t)) as i32;
        MOVED.store(now(), Ordering::SeqCst);
        // SAFETY: the window lives as long as the process.
        unsafe {
            SetWindowPos(
                window,
                Some(HWND_TOPMOST),
                at(from_x, x) - TIP,
                at(from_y, y) - TIP,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW,
            )
        }
        .map_err(crate::win::fail)?;
        if t >= 1.0 {
            break;
        }
        thread::sleep(FRAME);
    }
    *last = Some((x, y));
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
