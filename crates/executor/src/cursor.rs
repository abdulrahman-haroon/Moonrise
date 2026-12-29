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

const WIDTH: i32 = 34;
const HEIGHT: i32 = 52;
const SCALE: f32 = 1.6;
const OUTLINE: f32 = 2.0;
const TRAVEL: Duration = Duration::from_millis(550);
const FRAME: Duration = Duration::from_millis(10);
const LINGER_MS: u64 = 4000;
const ARROW: [(f32, f32); 7] = [
    (0.0, 0.0),
    (0.0, 26.0),
    (6.0, 20.5),
    (10.0, 30.0),
    (15.0, 28.0),
    (11.0, 19.0),
    (19.0, 19.0),
];

static WINDOW: OnceLock<Option<isize>> = OnceLock::new();
static MOVED: AtomicU64 = AtomicU64::new(0);
static BORN: OnceLock<Instant> = OnceLock::new();

fn now() -> u64 {
    BORN.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn inside(x: f32, y: f32) -> bool {
    let mut hit = false;
    let mut last = ARROW[ARROW.len() - 1];
    for point in ARROW {
        let (ax, ay, bx, by) = (
            point.0 * SCALE,
            point.1 * SCALE,
            last.0 * SCALE,
            last.1 * SCALE,
        );
        if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
            hit = !hit;
        }
        last = point;
    }
    hit
}

fn pixel(x: i32, y: i32) -> u32 {
    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
    if !inside(x, y) {
        return 0;
    }
    let edge = [
        (OUTLINE, 0.0),
        (-OUTLINE, 0.0),
        (0.0, OUTLINE),
        (0.0, -OUTLINE),
    ]
    .iter()
    .any(|(dx, dy)| !inside(x + dx, y + dy));
    if edge { 0xFFFF_FFFF } else { 0xFF1A_5CE6 }
}

fn paint(window: HWND) -> bool {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: WIDTH,
            biHeight: -HEIGHT,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: the DIB holds WIDTH * HEIGHT pixels, and every GDI object is released here.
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
        let canvas = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (WIDTH * HEIGHT) as usize);
        for (at, target) in canvas.iter_mut().enumerate() {
            *target = pixel(at as i32 % WIDTH, at as i32 / WIDTH);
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
                cx: WIDTH,
                cy: HEIGHT,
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
                WIDTH,
                HEIGHT,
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
                at(from_x, x),
                at(from_y, y),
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
    fn the_arrow_is_outlined_and_transparent_outside() {
        assert_eq!(pixel(WIDTH - 1, 0), 0);
        assert_eq!(pixel(0, 4), 0xFFFF_FFFF);
        assert_eq!(pixel(8, 20), 0xFF1A_5CE6);
    }
}
