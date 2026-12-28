//! What the menu, the toolbar and the settings window have in common:
//! colours, icons and window frames.

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};

use crate::canvas::Icon;
use crate::keys::Action;
use crate::settings::Settings;

/// Colours are 0xRRGGBB.
pub const BACKGROUND: u32 = 0x1E1E1E;
pub const PANEL: u32 = 0x2A2A2A;
pub const CARD: u32 = 0x2D2D2D;
pub const CONTROL: u32 = 0x3C3C3C;
pub const HOVER: u32 = 0x4A4A4A;
pub const LINE: u32 = 0x454545;
pub const TEXT: u32 = 0xE6E6E6;
pub const DIM: u32 = 0x9A9A9A;
pub const ACCENT: u32 = 0x2F7DE1;
/// The accent for signs on a dark ground.
pub const ACCENT_TEXT: u32 = 0x6FB1FF;
pub const WHITE: u32 = 0xFFFFFF;

pub const ADD: Icon = Icon::Glyph('\u{E710}');
pub const REMOVE: Icon = Icon::Glyph('\u{E711}');
pub const CHECK: Icon = Icon::Glyph('\u{E73E}');
pub const DOWN: Icon = Icon::Glyph('\u{E70D}');
pub const LEFT: Icon = Icon::Glyph('\u{E76B}');
pub const RIGHT: Icon = Icon::Glyph('\u{E76C}');
pub const MOUSE: Icon = Icon::Glyph('\u{E962}');
pub const WINDOW: Icon = Icon::Glyph('\u{E737}');
pub const KEYBOARD: Icon = Icon::Glyph('\u{E765}');
pub const HELP: Icon = Icon::Glyph('\u{E897}');
pub const GLOBE: Icon = Icon::Glyph('\u{E774}');
pub const UPDATE: Icon = Icon::Glyph('\u{E895}');
pub const PAGE: Icon = Icon::Glyph('\u{E71B}');
pub const PLACE: Icon = Icon::Glyph('\u{E819}');
pub const FONT: Icon = Icon::Glyph('\u{E8D2}');
pub const FONT_SIZE: Icon = Icon::Glyph('\u{E8E9}');
pub const COLOR: Icon = Icon::Glyph('\u{E790}');
pub const FILL: Icon = Icon::Glyph('\u{E771}');
pub const DROP: Icon = Icon::Glyph('\u{EB42}');
pub const PLAY: Icon = Icon::Glyph('\u{E768}');
pub const FROM_FULLSCREEN: Icon = Icon::Glyph('\u{E73F}');

pub const fn icon(action: Action) -> Icon {
    match action {
        Action::Next => Icon::Glyph('\u{E72A}'),
        Action::Previous => Icon::Glyph('\u{E72B}'),
        Action::First => Icon::Glyph('\u{E892}'),
        Action::Last => Icon::Glyph('\u{E893}'),
        Action::RotateRight => Icon::Glyph('\u{E7AD}'),
        Action::RotateLeft => Icon::Mirrored('\u{E7AD}'),
        Action::ZoomIn => Icon::Glyph('\u{E8A3}'),
        Action::ZoomOut => Icon::Glyph('\u{E71F}'),
        Action::ZoomFit => Icon::Glyph('\u{E9A6}'),
        Action::ZoomActual => Icon::Text("1:1"),
        Action::Info => Icon::Glyph('\u{E946}'),
        Action::Fullscreen => Icon::Glyph('\u{E740}'),
        Action::Pause => Icon::Glyph('\u{E769}'),
        Action::CopyFile => Icon::Glyph('\u{E8C8}'),
        Action::CopyPicture => Icon::Glyph('\u{E8B9}'),
        Action::Open => Icon::Glyph('\u{E838}'),
        Action::Reload => Icon::Glyph('\u{E72C}'),
        Action::Settings => Icon::Glyph('\u{E713}'),
        Action::Close => REMOVE,
    }
}

/// The first combination of an action, as a reminder beside its name.
pub fn first_chord(settings: &Settings, action: Action) -> String {
    let first = settings.chords(action).first();
    first.map(|c| c.pretty()).unwrap_or_default()
}

pub fn inside(r: &RECT, p: POINT) -> bool {
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}

/// Hue, saturation and value of a colour, each from 0 to 1.
pub fn to_hsv(color: u32) -> [f32; 3] {
    let [r, g, b] = [16, 8, 0].map(|s| (color >> s & 0xFF) as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let sixths = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [sixths / 6.0, if max > 0.0 { d / max } else { 0.0 }, max]
}

pub fn from_hsv([h, s, v]: [f32; 3]) -> u32 {
    let part = |n: f32| {
        let k = (n + h * 6.0).rem_euclid(6.0);
        let c = v - v * s * k.min(4.0 - k).clamp(0.0, 1.0);
        (c * 255.0).round() as u32
    };
    part(5.0) << 16 | part(3.0) << 8 | part(1.0)
}

fn set_attribute(window: HWND, attribute: DWMWINDOWATTRIBUTE, value: u32) {
    // SAFETY: all attributes used here are 32 bits wide; older systems
    // return an error for those they do not know.
    unsafe {
        let _ = DwmSetWindowAttribute(window, attribute, (&raw const value).cast(), 4);
    }
}

pub fn dark_frame(window: HWND) {
    set_attribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
}

/// A title bar that is one with the window under it.
pub fn plain_caption(window: HWND) {
    dark_frame(window);
    set_attribute(window, DWMWA_CAPTION_COLOR, bgr(BACKGROUND));
}

pub fn round_corners(window: HWND) {
    set_attribute(
        window,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND.0 as u32,
    );
    set_attribute(window, DWMWA_BORDER_COLOR, bgr(LINE));
}

fn bgr(color: u32) -> u32 {
    (color & 0xFF) << 16 | (color & 0xFF00) | color >> 16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_survive_the_sliders() {
        assert_eq!(to_hsv(0x00FF00), [1.0 / 3.0, 1.0, 1.0]);
        for color in [
            0, 0xFFFFFF, 0x808080, 0x102030, 0xFF8001, 0x6FB1FF, 0xC01080,
        ] {
            assert_eq!(from_hsv(to_hsv(color)), color, "{color:06X}");
        }
        // Both ends of the hue are red.
        assert_eq!(from_hsv([1.0, 1.0, 1.0]), 0xFF0000);
    }
}
