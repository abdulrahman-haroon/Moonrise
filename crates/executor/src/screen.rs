use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use crate::win::{Outcome, fail};

const MAX_WIDTH: usize = 1280;

fn pixels(area: RECT) -> Outcome<(Vec<u8>, usize, usize)> {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    if width <= 0 || height <= 0 {
        return Err("There is no window to look at".to_owned());
    }
    let mut buffer = vec![0u8; width as usize * height as usize * 4];
    let mut info = BITMAPINFO {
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
    // SAFETY: every GDI object is released here, and the buffer holds width * height BGRA pixels.
    let lines = unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(memory, bitmap.into());
        let copied = BitBlt(
            memory,
            0,
            0,
            width,
            height,
            Some(screen),
            area.left,
            area.top,
            SRCCOPY,
        );
        SelectObject(memory, previous);
        let lines = copied.map(|()| {
            GetDIBits(
                memory,
                bitmap,
                0,
                height as u32,
                Some(buffer.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            )
        });
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        lines
    };
    if lines.map_err(fail)? != height {
        return Err("I could not capture the screen".to_owned());
    }
    Ok((buffer, width as usize, height as usize))
}

fn shrink(bgra: &[u8], width: usize, height: usize) -> (Vec<u8>, usize, usize) {
    let factor = width.div_ceil(MAX_WIDTH).max(1);
    let (w, h) = (width / factor, height / factor);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0usize; 3];
            for dy in 0..factor {
                for dx in 0..factor {
                    let at = ((y * factor + dy) * width + x * factor + dx) * 4;
                    for (total, channel) in sum.iter_mut().zip([at + 2, at + 1, at]) {
                        *total += usize::from(bgra[channel]);
                    }
                }
            }
            rgb.extend(sum.map(|s| (s / (factor * factor)) as u8));
        }
    }
    (rgb, w, h)
}

pub fn capture(window: HWND) -> Outcome<String> {
    let mut area = RECT::default();
    // SAFETY: `area` is a valid out-pointer, and a stale handle only makes the call fail.
    unsafe { GetWindowRect(window, &mut area) }.map_err(fail)?;
    let (bgra, width, height) = pixels(area)?;
    let (rgb, width, height) = shrink(&bgra, width, height);
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&rgb))
        .map_err(fail)?;
    Ok(STANDARD.encode(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_captures_are_shrunk_and_reordered_to_rgb() {
        let (width, height) = (2560, 2);
        let bgra: Vec<u8> = [10u8, 20, 30, 255].repeat(width * height);
        let (rgb, w, h) = shrink(&bgra, width, height);
        assert_eq!((w, h), (1280, 1));
        assert_eq!(rgb[..3], [30, 20, 10]);
    }
}
