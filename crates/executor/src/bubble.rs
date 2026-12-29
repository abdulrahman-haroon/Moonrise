use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CLEARTYPE_QUALITY, CreateCompatibleDC, CreateDIBSection, CreateFontW, DIB_RGB_COLORS,
    DT_CALCRECT, DT_END_ELLIPSIS, DT_NOPREFIX, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW,
    FW_NORMAL, GetDC, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ULW_ALPHA,
    UpdateLayeredWindow,
};
use windows::core::w;

use crate::win::{Outcome, fail};

const MAX_TEXT_WIDTH: i32 = 260;
const LINE: i32 = 20;
const MAX_LINES: i32 = 5;
const PADDING: i32 = 12;
const RADIUS: f32 = 12.0;
const GAP: i32 = 12;
const POINTER: i32 = 24;

pub fn place(pointer: (i32, i32), size: (i32, i32), area: RECT) -> (i32, i32) {
    let (x, y) = pointer;
    let (width, height) = size;
    let below = y + POINTER + GAP;
    let top = if below + height <= area.bottom {
        below
    } else {
        y - GAP - height
    };
    let left = x.min(area.right - width).max(area.left);
    (left, top)
}

fn work_area(pointer: (i32, i32)) -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let point = POINT {
        x: pointer.0,
        y: pointer.1,
    };
    // SAFETY: `info` has its size set and is a valid out-pointer.
    let _ =
        unsafe { GetMonitorInfoW(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST), &mut info) };
    info.rcWork
}

fn coverage(x: i32, y: i32, width: i32, height: i32) -> (f32, f32) {
    let (half_w, half_h) = (width as f32 / 2.0, height as f32 / 2.0);
    let dx = (x as f32 + 0.5 - half_w).abs() - (half_w - RADIUS);
    let dy = (y as f32 + 0.5 - half_h).abs() - (half_h - RADIUS);
    let distance = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - RADIUS;
    (
        (0.5 - distance).clamp(0.0, 1.0),
        (0.5 - distance - 1.5).clamp(0.0, 1.0),
    )
}

fn background(x: i32, y: i32, width: i32, height: i32) -> u32 {
    let (body, inner) = coverage(x, y, width, height);
    let mix = |edge: f32, fill: f32| ((edge + (fill - edge) * inner) * body).round() as u32;
    ((body * 255.0).round() as u32) << 24
        | mix(150.0, 255.0) << 16
        | mix(185.0, 255.0) << 8
        | mix(245.0, 255.0)
}

pub fn show(window: HWND, text: &str, pointer: (i32, i32)) -> Outcome<(i32, i32)> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return Ok((0, 0));
    }
    // SAFETY: every GDI object is released here, and the DIB holds width * height pixels.
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let font = CreateFontW(
            -15,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let previous_font = SelectObject(memory, font.into());
        let format = DT_WORDBREAK | DT_NOPREFIX;
        let mut measured = RECT {
            right: MAX_TEXT_WIDTH,
            ..Default::default()
        };
        DrawTextW(memory, &mut wide, &mut measured, format | DT_CALCRECT);
        let text_width = measured.right.min(MAX_TEXT_WIDTH);
        let text_height = measured.bottom.min(LINE * MAX_LINES);
        let (width, height) = (text_width + PADDING * 2, text_height + PADDING * 2);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let painted = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            .and_then(|bitmap| {
                let canvas =
                    std::slice::from_raw_parts_mut(bits.cast::<u32>(), (width * height) as usize);
                for (at, pixel) in canvas.iter_mut().enumerate() {
                    *pixel = background(at as i32 % width, at as i32 / width, width, height);
                }
                let previous = SelectObject(memory, bitmap.into());
                SetBkMode(memory, TRANSPARENT);
                SetTextColor(memory, COLORREF(0x0040_2814));
                let mut area = RECT {
                    left: PADDING,
                    top: PADDING,
                    right: PADDING + text_width,
                    bottom: PADDING + text_height,
                };
                DrawTextW(memory, &mut wide, &mut area, format | DT_END_ELLIPSIS);
                for (at, pixel) in canvas.iter_mut().enumerate() {
                    if coverage(at as i32 % width, at as i32 / width, width, height).0 >= 1.0 {
                        *pixel |= 0xFF00_0000;
                    }
                }
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let updated = UpdateLayeredWindow(
                    window,
                    Some(screen),
                    None,
                    Some(&SIZE {
                        cx: width,
                        cy: height,
                    }),
                    Some(memory),
                    Some(&POINT::default()),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                SelectObject(memory, previous);
                let _ = DeleteObject(bitmap.into());
                updated
            });
        SelectObject(memory, previous_font);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        painted.map_err(fail)?;
        follow(window, pointer, (width, height))?;
        Ok((width, height))
    }
}

pub fn follow(window: HWND, pointer: (i32, i32), size: (i32, i32)) -> Outcome<()> {
    let (x, y) = place(pointer, size, work_area(pointer));
    // SAFETY: the window lives as long as the process.
    unsafe {
        SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            x,
            y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW,
        )
    }
    .map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RECT = RECT {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1400,
    };
    const SIDE: RECT = RECT {
        left: 2560,
        top: 0,
        right: 3640,
        bottom: 1920,
    };

    #[test]
    fn below_the_pointer_with_a_gap() {
        assert_eq!(place((100, 100), (200, 60), SCREEN), (100, 136));
    }

    #[test]
    fn above_the_pointer_at_the_bottom_edge() {
        assert_eq!(place((100, 1390), (200, 60), SCREEN), (100, 1318));
    }

    #[test]
    fn never_covers_the_pointer_or_leaves_the_monitor() {
        for area in [SCREEN, SIDE] {
            for x in [area.left, area.right - 1] {
                for y in [area.top, (area.bottom) / 2, area.bottom - 1] {
                    let (left, top) = place((x, y), (284, 124), area);
                    assert!(left >= area.left && left + 284 <= area.right);
                    assert!(top >= y + POINTER || top + 124 < y, "{x},{y}");
                }
            }
        }
    }

    #[test]
    fn the_corners_are_transparent() {
        assert_eq!(background(0, 0, 100, 44), 0);
        assert_eq!(background(50, 22, 100, 44), 0xFFFF_FFFF);
    }
}
