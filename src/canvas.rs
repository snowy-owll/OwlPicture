//! The off-screen bitmap the window is drawn into, and text on it.

use windows::Win32::Foundation::{COLORREF, LPARAM, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::LoadIconWithScaleDown;
use windows::Win32::UI::HiDpi::SystemParametersInfoForDpi;
use windows::Win32::UI::WindowsAndMessaging::{
    DI_NORMAL, DestroyIcon, DrawIconEx, NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS,
};
use windows::core::PCWSTR;

/// The system's message font and the icon font for a screen density.
#[derive(Debug)]
pub struct Fonts {
    pub plain: HFONT,
    pub bold: HFONT,
    /// For the menu and the settings window, larger than `plain`.
    pub body: HFONT,
    pub title: HFONT,
    /// For what stands in the window instead of a picture.
    pub large: HFONT,
    icons: HFONT,
    big_icons: HFONT,
    dpi: i32,
}

/// A sign from the icon font Windows draws its own interface with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Glyph(char),
    /// Drawn as in a mirror: the font turns things only one way.
    Mirrored(char),
    Text(&'static str),
}

/// A font of the user's choice.
#[derive(Debug)]
pub struct Font(pub HFONT);

impl Font {
    /// `size` is in points.
    pub fn new(name: &str, size: i32, dpi: u32) -> Font {
        let mut font = LOGFONTW {
            lfHeight: -(size * dpi as i32 / 72),
            lfCharSet: DEFAULT_CHARSET,
            lfQuality: CLEARTYPE_QUALITY,
            ..Default::default()
        };
        // The last place is for the NUL.
        let room = font.lfFaceName.len() - 1;
        for (to, from) in font.lfFaceName[..room].iter_mut().zip(name.encode_utf16()) {
            *to = from;
        }
        // SAFETY: a complete description; freed in `drop`.
        Font(unsafe { CreateFontIndirectW(&font) })
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: created in `new` and not selected into a DC any more.
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

/// The names of the fonts for text there are, in alphabetical order.
pub fn font_names() -> Vec<String> {
    unsafe extern "system" fn add(
        font: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        names: LPARAM,
    ) -> i32 {
        // SAFETY: the description comes from the system, the list from below.
        let (font, names) = unsafe { (&*font, &mut *(names.0 as *mut Vec<String>)) };
        let name = &font.lfFaceName;
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let name = String::from_utf16_lossy(&name[..end]);
        // Those with @ are for writing downwards.
        if font.lfCharSet != SYMBOL_CHARSET && !name.is_empty() && !name.starts_with('@') {
            names.push(name);
        }
        1
    }
    let mut names: Vec<String> = Vec::new();
    let any = LOGFONTW {
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    // SAFETY: the list outlives the call, which is over when it returns.
    unsafe {
        let dc = CreateCompatibleDC(None);
        EnumFontFamiliesExW(dc, &any, Some(add), LPARAM(&raw mut names as isize), 0);
        let _ = DeleteDC(dc);
    }
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

impl Fonts {
    pub fn new(dpi: u32) -> Fonts {
        let mut m = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure is live and tells its own size. If the call
        // fails, the zeroed font description means the default font.
        unsafe {
            let _ = SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS.0,
                m.cbSize,
                Some((&raw mut m).cast()),
                0,
                dpi,
            );
            let mut font = m.lfMessageFont;
            let plain = CreateFontIndirectW(&font);
            font.lfWeight = 600;
            let bold = CreateFontIndirectW(&font);
            font.lfHeight = -(14 * dpi as i32 / 96);
            let title = CreateFontIndirectW(&font);
            font.lfWeight = 400;
            let body = CreateFontIndirectW(&font);
            font.lfHeight = -(18 * dpi as i32 / 96);
            let large = CreateFontIndirectW(&font);
            let face = icon_face();
            let icon = |size: i32| {
                let mut font = LOGFONTW {
                    lfHeight: -(size * dpi as i32 / 96),
                    lfCharSet: DEFAULT_CHARSET,
                    lfQuality: ANTIALIASED_QUALITY,
                    ..Default::default()
                };
                for (to, from) in font.lfFaceName.iter_mut().zip(face.encode_utf16()) {
                    *to = from;
                }
                CreateFontIndirectW(&font)
            };
            Fonts {
                plain,
                bold,
                body,
                title,
                large,
                icons: icon(16),
                big_icons: icon(24),
                dpi: dpi as i32,
            }
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: created in `new` and not selected into a DC any more.
        unsafe {
            for font in [
                self.plain,
                self.bold,
                self.body,
                self.title,
                self.large,
                self.icons,
                self.big_icons,
            ] {
                let _ = DeleteObject(font.into());
            }
        }
    }
}

/// Windows 11 has a newer icon font than Windows 10; the codes are the same.
fn icon_face() -> &'static str {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let new = std::path::Path::new(&windows).join("Fonts\\SegoeIcons.ttf");
    if new.exists() {
        "Segoe Fluent Icons"
    } else {
        "Segoe MDL2 Assets"
    }
}

/// `color` over `under`, `alpha` of 256 parts of it.
fn mix(under: u32, color: u32, alpha: u32) -> u32 {
    let part = |shift: u32| {
        let (a, b) = ((under >> shift) & 0xFF, (color >> shift) & 0xFF);
        ((a * (256 - alpha) + b * alpha) >> 8) << shift
    };
    0xFF00_0000 | part(16) | part(8) | part(0)
}

/// One line in the middle of its rectangle.
pub const MIDDLE: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0);
/// One line at the left, cut with dots when it does not fit.
pub const LINE: DRAW_TEXT_FORMAT =
    DRAW_TEXT_FORMAT(DT_VCENTER.0 | DT_SINGLELINE.0 | DT_END_ELLIPSIS.0);

#[derive(Debug)]
pub struct Canvas {
    pub dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: *mut u32,
    pub w: usize,
    pub h: usize,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Option<Canvas> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                // Negative: the first row is the top one.
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: `info` describes a 32-bit bitmap without a palette; the
        // DC and the bitmap are freed in `drop`.
        unsafe {
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let dc = CreateCompatibleDC(None);
            let before = SelectObject(dc, bitmap.into());
            SetBkMode(dc, TRANSPARENT);
            Some(Canvas {
                dc,
                bitmap,
                before,
                bits: bits.cast(),
                w,
                h,
            })
        }
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: the bitmap owns w * h pixels for as long as `self` lives,
        // and GDI is told to finish its own drawing first.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.w * self.h)
        }
    }

    /// Fills a rectangle; `color` is 0xRRGGBB.
    pub fn fill(&mut self, r: RECT, color: u32) {
        let w = self.w;
        let (left, right) = (r.left.max(0) as usize, (r.right.max(0) as usize).min(w));
        let (top, bottom) = (
            r.top.max(0) as usize,
            (r.bottom.max(0) as usize).min(self.h),
        );
        if left >= right || top >= bottom {
            return;
        }
        for row in self.pixels()[top * w..bottom * w].chunks_exact_mut(w) {
            row[left..right].fill(color | 0xFF00_0000);
        }
    }

    /// A rectangle with smooth round corners; `alpha` from 0 to 1.
    pub fn round(&mut self, r: RECT, radius: i32, color: u32, alpha: f32) {
        let (w, h) = (self.w as i32, self.h as i32);
        let radius = (radius
            .min((r.right - r.left) / 2)
            .min((r.bottom - r.top) / 2)) as f32;
        let (left, right) = (r.left as f32 + radius, r.right as f32 - radius);
        let (top, bottom) = (r.top as f32 + radius, r.bottom as f32 - radius);
        let px = self.pixels();
        for y in r.top.max(0)..r.bottom.min(h) {
            let cy = y as f32 + 0.5;
            let dy = (top - cy).max(cy - bottom).max(0.0);
            for x in r.left.max(0)..r.right.min(w) {
                let cx = x as f32 + 0.5;
                let dx = (left - cx).max(cx - right).max(0.0);
                let cover = if dx > 0.0 && dy > 0.0 {
                    (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let p = &mut px[(y * w + x) as usize];
                *p = mix(*p, color, (cover * alpha * 256.0) as u32);
            }
        }
    }

    /// A ring with a tail that fades out; `turn` from 0 to 1 is where its
    /// head is.
    pub fn spinner(&mut self, (cx, cy): (i32, i32), radius: i32, turn: f32, color: u32) {
        let (w, h) = (self.w as i32, self.h as i32);
        let (size, thick) = (radius as f32, radius as f32 * 0.16);
        let px = self.pixels();
        for y in (cy - radius).max(0)..(cy + radius).min(h) {
            for x in (cx - radius).max(0)..(cx + radius).min(w) {
                let (dx, dy) = ((x - cx) as f32 + 0.5, (y - cy) as f32 + 0.5);
                // How far from the middle of the ring's line.
                let off = (dx.hypot(dy) - (size - thick / 2.0 - 1.0)).abs();
                let cover = (thick / 2.0 + 0.5 - off).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let angle = dy.atan2(dx) / std::f32::consts::TAU;
                    let tail = 1.0 - (turn - angle).rem_euclid(1.0);
                    let p = &mut px[(y * w + x) as usize];
                    *p = mix(*p, color, (cover * (0.1 + 0.9 * tail) * 256.0) as u32);
                }
            }
        }
    }

    /// The program's own icon.
    pub fn program_icon(&self, x: i32, y: i32, size: i32) {
        // SAFETY: the icon is a resource of this executable and is freed.
        unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return;
            };
            let name = PCWSTR(std::ptr::without_provenance(1));
            if let Ok(icon) = LoadIconWithScaleDown(Some(module.into()), name, size, size) {
                let _ = DrawIconEx(self.dc, x, y, icon, size, size, 0, None, DI_NORMAL);
                let _ = DestroyIcon(icon);
            }
        }
    }

    /// Darkens a rectangle from `alpha` at one side to nothing at the other.
    pub fn shade(&mut self, r: RECT, alpha: f32, from_right: bool) {
        let (w, h) = (self.w as i32, self.h as i32);
        let width = (r.right - r.left).max(1) as f32;
        let px = self.pixels();
        for y in r.top.max(0)..r.bottom.min(h) {
            for x in r.left.max(0)..r.right.min(w) {
                let far = (x - r.left) as f32 / width;
                let part = if from_right { far } else { 1.0 - far };
                let p = &mut px[(y * w + x) as usize];
                *p = mix(*p, 0, (part * alpha * 256.0) as u32);
            }
        }
    }

    pub fn icon(&self, icon: Icon, r: RECT, fonts: &Fonts, big: bool, color: u32) {
        let font = if big { fonts.big_icons } else { fonts.icons };
        // The font sets its signs a little above the middle of the line.
        let mut r = r;
        if !matches!(icon, Icon::Text(_)) {
            r.top += 2 * fonts.dpi / 96;
        }
        match icon {
            Icon::Glyph(c) => self.text(&c.to_string(), r, font, color, MIDDLE),
            Icon::Text(t) => self.text(t, r, fonts.bold, color, MIDDLE),
            // SAFETY: a live DC, which is given its plain state back.
            Icon::Mirrored(c) => unsafe {
                SetGraphicsMode(self.dc, GM_ADVANCED);
                let mirror = XFORM {
                    eM11: -1.0,
                    eM22: 1.0,
                    eDx: (r.left + r.right) as f32,
                    ..Default::default()
                };
                let _ = SetWorldTransform(self.dc, &mirror);
                self.text(&c.to_string(), r, font, color, MIDDLE);
                let _ = ModifyWorldTransform(self.dc, None, MWT_IDENTITY);
                SetGraphicsMode(self.dc, GM_COMPATIBLE);
            },
        }
    }

    pub fn text_width(&self, text: &str, font: HFONT) -> i32 {
        if text.is_empty() {
            return 0;
        }
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut size = SIZE::default();
        // SAFETY: as in `text`.
        unsafe {
            let before = SelectObject(self.dc, font.into());
            let _ = GetTextExtentPoint32W(self.dc, &text, &mut size);
            SelectObject(self.dc, before);
        }
        size.cx
    }

    pub fn text(&self, text: &str, mut r: RECT, font: HFONT, color: u32, format: DRAW_TEXT_FORMAT) {
        // DrawText reads the buffer of an empty text when it is to cut it
        // with dots, and an empty Vec has none.
        if text.is_empty() {
            return;
        }
        let mut text: Vec<u16> = text.encode_utf16().collect();
        let bgr = (color & 0xFF) << 16 | (color & 0xFF00) | (color >> 16) & 0xFF;
        // SAFETY: live handles and buffers; the text is not modified
        // without DT_MODIFYSTRING.
        unsafe {
            let before = SelectObject(self.dc, font.into());
            SetTextColor(self.dc, COLORREF(bgr));
            DrawTextW(self.dc, &mut text, &mut r, format | DT_NOPREFIX);
            SelectObject(self.dc, before);
        }
    }

    /// The height of `text` broken into lines `width` pixels long.
    pub fn text_height(
        &self,
        text: &str,
        width: i32,
        font: HFONT,
        format: DRAW_TEXT_FORMAT,
    ) -> i32 {
        // An empty line is as high as any other.
        let text = if text.is_empty() { " " } else { text };
        let mut text: Vec<u16> = text.encode_utf16().collect();
        let mut r = RECT {
            right: width,
            ..Default::default()
        };
        // SAFETY: as in `text`.
        unsafe {
            let before = SelectObject(self.dc, font.into());
            DrawTextW(
                self.dc,
                &mut text,
                &mut r,
                format | DT_NOPREFIX | DT_CALCRECT,
            );
            SelectObject(self.dc, before);
        }
        r.bottom
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: created in `new`; the bitmap is taken out of the DC first.
        unsafe {
            SelectObject(self.dc, self.before);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_texts() {
        let canvas = Canvas::new(50, 20).unwrap();
        let fonts = Fonts::new(96);
        let r = RECT {
            right: 50,
            bottom: 20,
            ..Default::default()
        };
        for format in [LINE, MIDDLE, LINE | DT_RIGHT, DT_WORDBREAK] {
            canvas.text("", r, fonts.body, 0, format);
        }
        assert_eq!(canvas.text_width("", fonts.body), 0);
        assert!(canvas.text_height("", 50, fonts.body, DT_WORDBREAK) > 0);
    }

    #[test]
    fn fonts_of_the_system() {
        let names = font_names();
        assert!(names.iter().any(|n| n == "Segoe UI"));
        assert!(names.is_sorted_by_key(|n| n.to_lowercase()));
        // Longer than a name can be.
        Font::new(&"x".repeat(100), 12, 96);
    }

    #[test]
    fn shapes_stay_inside_the_canvas() {
        let mut canvas = Canvas::new(20, 20).unwrap();
        let far = RECT {
            left: -30,
            top: -30,
            right: 50,
            bottom: 50,
        };
        canvas.fill(far, 0);
        canvas.round(far, 10, 0x80_4020, 1.0);
        assert!(canvas.pixels().iter().all(|p| *p == 0xFF80_4020));
        canvas.shade(far, 1.0, true);
        let inner = RECT {
            left: 0,
            top: 0,
            right: 20,
            bottom: 20,
        };
        canvas.fill(inner, 0);
        canvas.round(inner, 10, 0xFF_FFFF, 1.0);
        let px = canvas.pixels();
        assert_eq!((px[0], px[10 * 20 + 10]), (0xFF00_0000, 0xFFFF_FFFF));
    }
}
