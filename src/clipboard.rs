//! Copying to the clipboard: the file, as Explorer does, or the picture as
//! it is shown. The system keeps the data after the program closes.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::Graphics::Gdi::BITMAPINFOHEADER;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
use windows::core::{Result, w};

use crate::render::{Level, over};

/// Replaces what the clipboard holds with one thing in several formats.
fn put(window: HWND, formats: &[(u32, Vec<u8>)]) -> Result<()> {
    // SAFETY: the clipboard is closed on every way out; memory given to it
    // is its own from then on, and freed here if it was not taken.
    unsafe {
        // Another program may be looking at it just now.
        let mut tries = 0;
        while let Err(e) = OpenClipboard(Some(window)) {
            tries += 1;
            if tries == 10 {
                return Err(e);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let fill = || {
            EmptyClipboard()?;
            for (format, data) in formats {
                let memory = GlobalAlloc(GMEM_MOVEABLE, data.len())?;
                let to = GlobalLock(memory).cast::<u8>();
                if to.is_null() {
                    let error = windows::core::Error::from_thread();
                    let _ = GlobalFree(Some(memory));
                    return Err(error);
                }
                to.copy_from_nonoverlapping(data.as_ptr(), data.len());
                // It reports an error of 0 when all is well.
                let _ = GlobalUnlock(memory);
                if let Err(e) = SetClipboardData(*format, Some(HANDLE(memory.0))) {
                    let _ = GlobalFree(Some(memory));
                    return Err(e);
                }
            }
            Ok(())
        };
        let done = fill();
        let _ = CloseClipboard();
        done
    }
}

pub fn copy_file(window: HWND, path: &Path) -> Result<()> {
    // SAFETY: a constant string.
    let effect = unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) };
    put(
        window,
        &[
            (u32::from(CF_HDROP.0), file_list(path)),
            // 1 is copying, not moving.
            (effect, 1u32.to_le_bytes().to_vec()),
        ],
    )
}

pub fn copy_text(window: HWND, text: &str) -> Result<()> {
    put(window, &[(u32::from(CF_UNICODETEXT.0), utf16(text))])
}

/// The text with a NUL at the end.
fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// A DROPFILES structure with the names after it.
fn file_list(path: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    // Where the names start; a point and a flag that are of no use here;
    // and that the names are UTF-16.
    for field in [20u32, 0, 0, 0, 1] {
        out.extend(field.to_le_bytes());
    }
    // One NUL ends the name, another the list.
    for unit in path.as_os_str().encode_wide().chain([0, 0]) {
        out.extend(unit.to_le_bytes());
    }
    out
}

pub fn copy_picture(window: HWND, picture: &Level) -> Result<()> {
    let mut formats = Vec::new();
    // Plain bitmaps have no transparency that programs agree on.
    if picture.px.iter().any(|p| p >> 24 != 0xFF)
        && let Some(data) = png(picture)
    {
        // SAFETY: a constant string.
        formats.push((unsafe { RegisterClipboardFormatW(w!("PNG")) }, data));
    }
    formats.push((u32::from(CF_DIB.0), bitmap(picture)));
    put(window, &formats)
}

/// A 24-bit bitmap without its file header, on white.
fn bitmap(picture: &Level) -> Vec<u8> {
    let (w, h) = (picture.w, picture.h);
    let stride = (w * 3).next_multiple_of(4);
    let size = size_of::<BITMAPINFOHEADER>();
    let mut out = Vec::with_capacity(size + stride * h);
    out.extend((size as u32).to_le_bytes());
    out.extend((w as i32).to_le_bytes());
    out.extend((h as i32).to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(24u16.to_le_bytes());
    out.resize(size, 0);
    // The last row comes first.
    for row in picture.px.chunks_exact(w).rev() {
        for p in row {
            out.extend(&over(*p, 0xFFFF_FFFF).to_le_bytes()[..3]);
        }
        out.resize(out.len() + stride - w * 3, 0);
    }
    out
}

fn png(picture: &Level) -> Option<Vec<u8>> {
    let mut rgba = Vec::with_capacity(picture.px.len() * 4);
    for p in &picture.px {
        let a = p >> 24;
        // Out of the premultiplied form.
        let part = |shift: u32| match a {
            0 => 0,
            _ => (((p >> shift & 0xFF) * 255 + a / 2) / a).min(255) as u8,
        };
        rgba.extend([part(16), part(8), part(0), a as u8]);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    let (w, h) = (picture.w as u32, picture.h as u32);
    image::RgbaImage::from_raw(w, h, rgba)?
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let list = file_list(Path::new("я.png"));
        assert_eq!(list[..4], [20, 0, 0, 0]);
        assert_eq!(list[16..20], [1, 0, 0, 0]);
        assert_eq!(list[20..], *b"\x4F\x04.\0p\0n\0g\0\0\0\0\0");
    }

    #[test]
    fn texts() {
        assert_eq!(utf16("aя"), *b"a\0\x4F\x04\0\0");
    }

    #[test]
    fn bitmaps_are_upside_down_and_padded() {
        let picture = Level {
            w: 1,
            h: 2,
            px: vec![0xFF01_0203, 0],
        };
        let b = bitmap(&picture);
        assert_eq!(b.len(), 40 + 8);
        assert_eq!(b[40..], [255, 255, 255, 0, 3, 2, 1, 0]);
    }

    #[test]
    fn png_keeps_transparency() {
        let picture = Level {
            w: 2,
            h: 1,
            px: vec![0x8080_0000, 0],
        };
        let back = image::load_from_memory(&png(&picture).unwrap()).unwrap();
        assert_eq!(back.into_rgba8().into_raw(), [255, 0, 0, 128, 0, 0, 0, 0]);
    }
}
