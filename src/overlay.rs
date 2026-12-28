//! What appears over the picture under the mouse: the toolbar at the top,
//! the strips at the sides for paging and the information about the picture
//! at the bottom. Also that information as an overlay that stays.

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{DT_CENTER, DT_SINGLELINE, HFONT};

use crate::canvas::{Canvas, Fonts, LINE, MIDDLE};
use crate::keys::Action;
use crate::lang::t;
use crate::settings::{Look, Position, Settings};
use crate::style::{self, first_chord, inside};

/// What is told about the picture, by the bar as well as by the overlay.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub name: String,
    /// Dimensions, size and so on, the most important last.
    pub details: Vec<String>,
}

/// How many of the details fit into `room` with `gap` before each, and how
/// much is left for the name, which gives way first, down to `least`.
fn fit(widths: &[i32], gap: i32, name: i32, least: i32, room: i32) -> (usize, i32) {
    let mut kept = widths.len();
    loop {
        let taken: i32 = widths[widths.len() - kept..].iter().map(|w| w + gap).sum();
        if kept == 0 || taken + name.min(least) <= room {
            return (kept, name.min(room - taken).max(0));
        }
        kept -= 1;
    }
}

/// What the mouse is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hot {
    #[default]
    Nothing,
    /// The top of the window, where the toolbar shows.
    Top,
    /// The bottom, where the information shows.
    Bottom,
    Button(Action),
    Previous,
    Next,
    /// The note about a new version.
    News(News),
}

/// The parts of the note about a new version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    Ground,
    Open,
    Never,
    Close,
}

impl Hot {
    pub fn action(self) -> Option<Action> {
        match self {
            Hot::Nothing | Hot::Top | Hot::Bottom | Hot::News(_) => None,
            Hot::Button(a) => Some(a),
            Hot::Previous => Some(Action::Previous),
            Hot::Next => Some(Action::Next),
        }
    }

    /// Whether something of its own is there, which neither moves the
    /// picture nor takes a double click.
    pub fn is_button(self) -> bool {
        matches!(self, Hot::Button(_) | Hot::News(_))
    }
}

/// The groups of the toolbar. In a narrow window the first ones go first:
/// paging has the side strips.
const GROUPS: &[&[Action]] = &[
    &[Action::Previous, Action::Next],
    &[Action::RotateLeft, Action::RotateRight],
    &[
        Action::ZoomOut,
        Action::ZoomIn,
        Action::ZoomFit,
        Action::ZoomActual,
    ],
    &[Action::Info, Action::Fullscreen],
    &[Action::Open, Action::Settings],
];

/// How visible things are, from 0 to 1.
#[derive(Debug, Default)]
pub struct Overlay {
    pub hot: Hot,
    bar: f32,
    sides: [f32; 2],
}

/// The place for the picture and the screen density.
#[derive(Debug, Clone, Copy)]
pub struct Ground {
    pub w: i32,
    pub h: i32,
    pub dpi: i32,
    /// Whether there are other pictures to go to.
    pub paging: bool,
    /// Whether the information bar shows at the bottom.
    pub named: bool,
}

impl Ground {
    fn px(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }

    /// The toolbar and its buttons.
    fn bar(&self) -> (RECT, Vec<(Action, RECT)>) {
        let (size, gap, pad) = (self.px(40), self.px(13), self.px(4));
        let room = self.w - self.px(16);
        let width = |groups: &[&[Action]]| {
            let buttons: usize = groups.iter().map(|g| g.len()).sum();
            2 * pad + buttons as i32 * size + (groups.len() as i32 - 1) * gap
        };
        let mut groups = GROUPS;
        while groups.len() > 1 && width(groups) > room {
            groups = &groups[1..];
        }
        let w = width(groups);
        let left = (self.w - w) / 2;
        let bar = RECT {
            left,
            top: self.px(10),
            right: left + w,
            bottom: self.px(10) + size + 2 * pad,
        };
        let mut x = left + pad;
        let mut buttons = Vec::new();
        for group in groups {
            for action in *group {
                buttons.push((
                    *action,
                    RECT {
                        left: x,
                        top: bar.top + pad,
                        right: x + size,
                        bottom: bar.bottom - pad,
                    },
                ));
                x += size;
            }
            x += gap;
        }
        (bar, buttons)
    }

    /// How far the toolbar and the name are felt from their edges.
    fn reach(&self) -> i32 {
        self.px(84).min(self.h / 2)
    }

    fn side(&self, right: bool) -> RECT {
        let w = self.px(72).min(self.w / 4);
        let left = if right { self.w - w } else { 0 };
        RECT {
            left,
            top: 0,
            right: left + w,
            bottom: self.h,
        }
    }

    pub fn hit(&self, p: POINT) -> Hot {
        if !(0..self.w).contains(&p.x) || !(0..self.h).contains(&p.y) {
            return Hot::Nothing;
        }
        if p.y < self.reach() {
            let (_, buttons) = self.bar();
            let button = buttons.iter().find(|(_, r)| inside(r, p));
            return button.map_or(Hot::Top, |(a, _)| Hot::Button(*a));
        }
        match () {
            () if self.named && p.y >= self.h - self.reach() => Hot::Bottom,
            () if !self.paging => Hot::Nothing,
            () if inside(&self.side(false), p) => Hot::Previous,
            () if inside(&self.side(true), p) => Hot::Next,
            () => Hot::Nothing,
        }
    }
}

impl Overlay {
    fn parts(&mut self) -> [(&mut f32, bool); 3] {
        let hot = self.hot;
        let [left, right] = &mut self.sides;
        [
            (
                &mut self.bar,
                matches!(hot, Hot::Top | Hot::Bottom | Hot::Button(_)),
            ),
            (left, hot == Hot::Previous),
            (right, hot == Hot::Next),
        ]
    }

    /// Whether something is still coming or going.
    pub fn moving(&mut self) -> bool {
        self.parts()
            .iter()
            .any(|(v, on)| **v != f32::from(u8::from(*on)))
    }

    /// One frame of coming and going.
    pub fn step(&mut self) {
        for (v, on) in self.parts() {
            *v = (*v + if on { 0.2 } else { -0.2 }).clamp(0.0, 1.0);
        }
    }

    pub fn visible(&self) -> bool {
        self.bar > 0.0 || self.sides.iter().any(|v| *v > 0.0)
    }

    pub fn draw(
        &self,
        canvas: &mut Canvas,
        fonts: &Fonts,
        ground: Ground,
        settings: &Settings,
        (info, fullscreen): (bool, bool),
        about: &Info,
    ) {
        for (i, icon) in [style::LEFT, style::RIGHT].into_iter().enumerate() {
            let shown = self.sides[i];
            if shown == 0.0 {
                continue;
            }
            let r = ground.side(i == 1);
            canvas.shade(r, 0.45 * shown, i == 1);
            let half = ground.px(24);
            let (x, y) = ((r.left + r.right) / 2, ground.h / 2);
            let disc = RECT {
                left: x - half,
                top: y - half,
                right: x + half,
                bottom: y + half,
            };
            canvas.round(disc, half, style::BACKGROUND, 0.75 * shown);
            // Text cannot be half transparent: the sign comes last.
            if shown > 0.5 {
                canvas.icon(icon, disc, fonts, true, style::WHITE);
            }
        }
        if self.bar > 0.0 {
            self.draw_bar(canvas, fonts, ground, settings, (info, fullscreen));
            if ground.named {
                self.draw_about(canvas, fonts, ground, about);
            }
        }
    }

    /// The ground of the toolbar and the name.
    fn draw_plate(&self, canvas: &mut Canvas, ground: Ground, r: RECT) {
        let edge = RECT {
            left: r.left - 1,
            top: r.top - 1,
            right: r.right + 1,
            bottom: r.bottom + 1,
        };
        canvas.round(edge, ground.px(10) + 1, 0x707070, 0.35 * self.bar);
        canvas.round(r, ground.px(10), style::BACKGROUND, 0.88 * self.bar);
    }

    /// The name of the picture and what else is known about it.
    fn draw_about(&self, canvas: &mut Canvas, fonts: &Fonts, ground: Ground, about: &Info) {
        let (pad, gap) = (ground.px(18), ground.px(28));
        let widths: Vec<i32> = about
            .details
            .iter()
            .map(|d| canvas.text_width(d, fonts.body))
            .collect();
        // The spare pixel is for rounding, which would cut a name that fits.
        let name = canvas.text_width(&about.name, fonts.body) + 1;
        let room = (ground.w - ground.px(16) - 2 * pad).max(0);
        let (kept, name) = fit(&widths, gap, name, ground.px(80), room);
        let first = widths.len() - kept;
        let taken: i32 = widths[first..].iter().map(|w| w + gap).sum();
        let w = name + taken + 2 * pad;
        let left = (ground.w - w) / 2;
        let bottom = ground.h - ground.px(10);
        let plate = RECT {
            left,
            top: bottom - ground.px(44),
            right: left + w,
            bottom,
        };
        self.draw_plate(canvas, ground, plate);
        if self.bar <= 0.5 {
            return;
        }
        let mut r = RECT {
            left: left + pad,
            right: left + pad + name,
            ..plate
        };
        canvas.text(&about.name, r, fonts.body, style::WHITE, LINE);
        for (text, w) in about.details[first..].iter().zip(&widths[first..]) {
            let x = r.right + gap / 2;
            let line = RECT {
                left: x,
                top: plate.top + ground.px(12),
                right: x + 1,
                bottom: plate.bottom - ground.px(12),
            };
            canvas.fill(line, 0x5A5A5A);
            r.left = r.right + gap;
            r.right = r.left + w;
            canvas.text(text, r, fonts.body, style::DIM, MIDDLE);
        }
    }

    fn draw_bar(
        &self,
        canvas: &mut Canvas,
        fonts: &Fonts,
        ground: Ground,
        settings: &Settings,
        (info, fullscreen): (bool, bool),
    ) {
        let (bar, buttons) = ground.bar();
        self.draw_plate(canvas, ground, bar);
        if self.bar <= 0.5 {
            return;
        }
        let mut before: Option<RECT> = None;
        for (action, r) in buttons {
            if let Some(b) = before.filter(|b| b.right != r.left) {
                let x = (b.right + r.left) / 2;
                let line = RECT {
                    left: x,
                    top: r.top + ground.px(10),
                    right: x + 1,
                    bottom: r.bottom - ground.px(10),
                };
                canvas.fill(line, 0x5A5A5A);
            }
            before = Some(r);
            let hot = self.hot == Hot::Button(action);
            if hot {
                canvas.round(r, ground.px(6), style::WHITE, 0.16);
            }
            let on = action == Action::Info && info;
            let icon = if action == Action::Fullscreen && fullscreen {
                style::FROM_FULLSCREEN
            } else {
                style::icon(action)
            };
            let color = if on { style::ACCENT_TEXT } else { style::WHITE };
            canvas.icon(icon, r, fonts, false, color);
        }
        if let Hot::Button(action) = self.hot {
            self.draw_tip(canvas, fonts, ground, settings, action, bar);
        }
    }

    /// The name and the key of the button under the mouse.
    fn draw_tip(
        &self,
        canvas: &mut Canvas,
        fonts: &Fonts,
        ground: Ground,
        settings: &Settings,
        action: Action,
        bar: RECT,
    ) {
        let (_, buttons) = ground.bar();
        let Some((_, button)) = buttons.into_iter().find(|(a, _)| *a == action) else {
            return;
        };
        let keys = first_chord(settings, action);
        let mut text = action.title().to_string();
        if !keys.is_empty() {
            text.push_str(&format!("   {keys}"));
        }
        let w = canvas.text_width(&text, fonts.plain) + ground.px(20);
        let middle = (button.left + button.right) / 2;
        let left = (middle - w / 2).clamp(0, (ground.w - w).max(0));
        let top = bar.bottom + ground.px(6);
        let r = RECT {
            left,
            top,
            right: left + w,
            bottom: top + ground.px(26),
        };
        canvas.round(r, ground.px(6), style::BACKGROUND, 0.92);
        canvas.text(&text, r, fonts.plain, style::TEXT, LINE | DT_CENTER);
    }
}

/// Between the details in the overlay.
const DOT: &str = "  ·  ";

/// The information as an overlay in `area`; returns its place.
pub fn draw_overlay(
    canvas: &mut Canvas,
    area: RECT,
    dpi: i32,
    look: &Look,
    font: HFONT,
    about: &Info,
) -> RECT {
    let px = |v: i32| v * dpi / 96;
    let (pad, margin) = (px(10), px(10));
    let room = (area.right - area.left - 2 * (margin + pad)).max(0);
    let widths: Vec<i32> = about
        .details
        .iter()
        .map(|d| canvas.text_width(d, font))
        .collect();
    let dot = canvas.text_width(DOT, font);
    let name = canvas.text_width(&about.name, font) + 1;
    let (kept, name) = fit(&widths, dot, name, px(80), room);
    let mut rest = String::new();
    for d in &about.details[widths.len() - kept..] {
        rest.push_str(DOT);
        rest.push_str(d);
    }
    let w = (name + canvas.text_width(&rest, font)).min(room) + 2 * pad;
    // Centring would make the height come out too small.
    let h = canvas.text_height(" ", room, font, DT_SINGLELINE) + 2 * px(4);
    use Position::*;
    let left = match look.position {
        TopLeft | BottomLeft => area.left + margin,
        Top | Bottom => (area.left + area.right - w) / 2,
        TopRight | BottomRight => area.right - margin - w,
    };
    let top = match look.position {
        TopLeft | Top | TopRight => area.top + margin,
        BottomLeft | Bottom | BottomRight => area.bottom - margin - h,
    };
    let plate = RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    };
    let alpha = 1.0 - look.transparency as f32 / 100.0;
    if alpha > 0.0 {
        canvas.round(plate, px(6), look.background, alpha);
    }
    let r = RECT {
        left: left + pad,
        right: left + pad + name,
        ..plate
    };
    canvas.text(&about.name, r, font, look.color, LINE);
    let r = RECT {
        left: r.right,
        right: plate.right,
        ..plate
    };
    canvas.text(&rest, r, font, look.color, LINE);
    plate
}

/// A short message at the bottom, `lift` above its usual place.
pub fn draw_toast(canvas: &mut Canvas, fonts: &Fonts, ground: Ground, lift: i32, text: &str) {
    let w = canvas.text_width(text, fonts.body) + ground.px(36);
    let left = (ground.w - w) / 2;
    let bottom = ground.h - ground.px(28) - lift;
    let r = RECT {
        left,
        top: bottom - ground.px(38),
        right: left + w,
        bottom,
    };
    canvas.round(r, ground.px(8), style::BACKGROUND, 0.9);
    canvas.text(text, r, fonts.body, style::TEXT, LINE | DT_CENTER);
}

/// The note about a new version in the corner of `area`; returns the places
/// of its parts, the ground last. In a window too small there is none.
/// `command` is for a program updated by one instead of a download.
pub fn draw_news(
    canvas: &mut Canvas,
    fonts: &Fonts,
    area: RECT,
    dpi: i32,
    title: &str,
    command: Option<&str>,
    hot: Hot,
) -> Vec<(News, RECT)> {
    let px = |v: i32| v * dpi / 96;
    let (pad, high, margin) = (px(14), px(30), px(12));
    let buttons = [
        (
            News::Open,
            command.map_or(t().update_open, |_| t().update_copy),
        ),
        (News::Never, t().update_never),
    ];
    let widths = buttons.map(|(_, text)| canvas.text_width(text, fonts.body) + px(24));
    let row = widths[0] + px(8) + widths[1];
    let lines: Vec<(&str, u32)> = command
        .map(|c| [(c, style::TEXT), (t().update_later, style::DIM)])
        .into_iter()
        .flatten()
        .collect();
    let wide = lines
        .iter()
        .map(|(text, _)| canvas.text_width(text, fonts.body) + 1);
    let w = wide
        .chain([row, canvas.text_width(title, fonts.title) + px(36)])
        .max()
        .unwrap_or(0)
        + 2 * pad;
    let between = lines.len() as i32 * px(22) + px(12);
    let h = pad + px(24) + between + high + pad;
    if w + 2 * margin > area.right - area.left || h + 2 * margin > area.bottom - area.top {
        return Vec::new();
    }
    let ground = RECT {
        left: area.right - margin - w,
        top: area.bottom - margin - h,
        right: area.right - margin,
        bottom: area.bottom - margin,
    };
    let edge = RECT {
        left: ground.left - 1,
        top: ground.top - 1,
        right: ground.right + 1,
        bottom: ground.bottom + 1,
    };
    canvas.round(edge, px(8) + 1, 0x5A5A5A, 1.0);
    canvas.round(ground, px(8), style::CARD, 1.0);
    let line = RECT {
        left: ground.left + pad,
        top: ground.top + pad,
        right: ground.right - pad,
        bottom: ground.top + pad + px(24),
    };
    canvas.text(title, line, fonts.title, style::TEXT, LINE);
    let close = RECT {
        left: line.right - px(24),
        ..line
    };
    if hot == Hot::News(News::Close) {
        canvas.round(close, px(4), style::WHITE, 0.12);
    }
    canvas.text("×", close, fonts.title, style::DIM, MIDDLE);
    let mut r = RECT {
        top: line.bottom + px(2),
        bottom: line.bottom + px(24),
        ..line
    };
    for (text, color) in lines {
        canvas.text(text, r, fonts.body, color, LINE);
        r.top += px(22);
        r.bottom += px(22);
    }
    let mut parts = vec![(News::Close, close)];
    let mut left = line.left;
    for ((part, text), width) in buttons.into_iter().zip(widths) {
        let r = RECT {
            left,
            top: line.bottom + between,
            right: left + width,
            bottom: line.bottom + between + high,
        };
        let main = part == News::Open;
        let color = if main { style::ACCENT } else { style::CONTROL };
        canvas.round(r, px(5), color, 1.0);
        if hot == Hot::News(part) {
            canvas.round(r, px(5), style::WHITE, 0.08);
        }
        canvas.text(text, r, fonts.body, style::WHITE, MIDDLE);
        parts.push((part, r));
        left = r.right + px(8);
    }
    parts.push((News::Ground, ground));
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ground(w: i32, h: i32) -> Ground {
        Ground {
            w,
            h,
            dpi: 96,
            paging: true,
            named: false,
        }
    }

    fn at(x: i32, y: i32) -> POINT {
        POINT { x, y }
    }

    #[test]
    fn zones() {
        let g = ground(1000, 700);
        assert_eq!(g.hit(at(10, 400)), Hot::Previous);
        assert_eq!(g.hit(at(990, 400)), Hot::Next);
        assert_eq!(g.hit(at(500, 400)), Hot::Nothing);
        assert_eq!(g.hit(at(10, 10)), Hot::Top);
        assert_eq!(g.hit(at(1000, 400)), Hot::Nothing);
        assert_eq!(g.hit(at(-1, 400)), Hot::Nothing);
        assert_eq!(g.hit(at(500, 690)), Hot::Nothing);
        let full = Ground { named: true, ..g };
        assert_eq!(full.hit(at(500, 690)), Hot::Bottom);
        assert_eq!(full.hit(at(10, 690)), Hot::Bottom);
        assert_eq!(full.hit(at(10, 400)), Hot::Previous);
        assert_eq!(full.hit(at(500, 10)), Hot::Top);
        let alone = Ground { paging: false, ..g };
        assert_eq!(alone.hit(at(10, 400)), Hot::Nothing);
    }

    #[test]
    fn what_fits() {
        // Everything; a shorter name; fewer details; nothing at all.
        assert_eq!(fit(&[50, 30], 10, 200, 80, 400), (2, 200));
        assert_eq!(fit(&[50, 30], 10, 200, 80, 200), (2, 100));
        assert_eq!(fit(&[50, 30], 10, 200, 80, 150), (1, 110));
        assert_eq!(fit(&[50, 30], 10, 200, 80, 40), (0, 40));
        assert_eq!(fit(&[], 10, 20, 80, 0), (0, 0));
    }

    #[test]
    fn the_note_stays_in_its_area() {
        let mut canvas = Canvas::new(800, 500).unwrap();
        let fonts = Fonts::new(96);
        let area = RECT {
            left: 0,
            top: 0,
            right: 700,
            bottom: 460,
        };
        for command in [
            None,
            Some("winget upgrade --id SnowyOwl.OwlPicture --exact"),
        ] {
            let parts = draw_news(
                &mut canvas,
                &fonts,
                area,
                96,
                "Version 1.2.3",
                command,
                Hot::Nothing,
            );
            let &(News::Ground, ground) = parts.last().unwrap() else {
                panic!("{parts:?}");
            };
            assert_eq!((ground.right, ground.bottom), (688, 448));
            for (_, r) in &parts {
                assert!(r.left >= ground.left && r.right <= ground.right, "{r:?}");
                assert!(r.top >= ground.top && r.bottom <= ground.bottom, "{r:?}");
            }
        }
        let small = RECT { right: 90, ..area };
        assert!(
            draw_news(
                &mut canvas,
                &fonts,
                small,
                96,
                "Version",
                None,
                Hot::Nothing
            )
            .is_empty()
        );
    }

    #[test]
    fn the_overlay_stays_in_its_area() {
        let mut canvas = Canvas::new(400, 200).unwrap();
        let area = RECT {
            left: 50,
            top: 20,
            right: 350,
            bottom: 180,
        };
        let about = Info {
            name: "Очень длинное имя файла.jpg".repeat(4),
            details: vec!["17776 × 2839".to_string(), "14 %".to_string()],
        };
        for position in Position::ALL {
            let look = Look {
                position: *position,
                ..Look::default()
            };
            let font = crate::canvas::Font::new(&look.font, look.size, 96);
            let r = draw_overlay(&mut canvas, area, 96, &look, font.0, &about);
            assert!(r.left >= area.left && r.right <= area.right, "{r:?}");
            assert!(r.top >= area.top && r.bottom <= area.bottom, "{r:?}");
            // Higher than the letters: 11 points are 15 pixels.
            assert!(r.bottom - r.top >= 15 + 2 * 4, "{r:?}");
        }
    }

    #[test]
    fn every_button_can_be_hit() {
        for (w, first) in [(1000, Action::Previous), (420, Action::ZoomOut)] {
            let g = ground(w, 700);
            let (bar, buttons) = g.bar();
            assert!(bar.left >= 0 && bar.right <= w);
            assert_eq!(buttons[0].0, first);
            for (action, r) in buttons {
                let p = at((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                assert_eq!(g.hit(p), Hot::Button(action));
            }
        }
        // Too small for anything, but no panic.
        ground(1, 1).hit(at(0, 0));
    }

    #[test]
    fn coming_and_going() {
        let mut o = Overlay::default();
        assert!(!o.moving() && !o.visible());
        o.hot = Hot::Top;
        for _ in 0..6 {
            assert!(!o.visible() || o.bar > 0.0);
            o.step();
        }
        assert!(!o.moving() && o.visible());
        // From one bar to the other: nothing moves.
        o.hot = Hot::Bottom;
        assert!(!o.moving());
        o.hot = Hot::Next;
        for _ in 0..6 {
            o.step();
        }
        assert!(!o.moving() && o.bar == 0.0 && o.sides == [0.0, 1.0]);
    }
}
