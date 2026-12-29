//! The settings window: categories at the left, the settings of the chosen
//! one at the right. Drawn by the program like the rest of it.

use std::cell::RefCell;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

use crate::app::{chord_now, point, track_leave, x_button};
use crate::associate;
use crate::canvas::{Canvas, Font, Fonts, Icon, LINE, MIDDLE, font_names};
use crate::clipboard;
use crate::keys::{Action, Chord, DOUBLE_CLICK, is_modifier};
use crate::lang::{fill, t};
use crate::menu;
use crate::meta;
use crate::overlay::{self, Info};
use crate::place;
use crate::settings::{
    self, Backdrop, FONT_SIZES, Language, Position, Settings, Show, Wheel, color_text,
};
use crate::style::{self, inside};
use crate::update::{self, Status, Version};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    General,
    Info,
    Keys,
    About,
}

impl Page {
    const ALL: [(Page, Icon); 4] = [
        (Page::General, style::WINDOW),
        (Page::Info, style::icon(Action::Info)),
        (Page::Keys, style::KEYBOARD),
        (Page::About, style::HELP),
    ];

    fn title(self) -> &'static str {
        match self {
            Page::General => t().page_general,
            Page::Info => t().page_info,
            Page::Keys => t().page_keys,
            Page::About => t().page_about,
        }
    }
}

/// A setting chosen from a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    Language,
    Backdrop,
    Wheel(usize),
    Show,
    Position,
    Font,
    Size,
}

const SIZES: [i32; 14] = [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 36, 48, 72];

impl List {
    /// What there is to choose from.
    fn titles(self, now: &Settings) -> Vec<String> {
        let own = |t: &str| t.to_string();
        match self {
            List::Language => Language::ALL.iter().map(|v| own(v.title())).collect(),
            List::Backdrop => Backdrop::ALL.iter().map(|v| own(v.title())).collect(),
            List::Wheel(_) => Wheel::ALL.iter().map(|v| own(v.title())).collect(),
            List::Show => Show::ALL.iter().map(|v| own(v.title())).collect(),
            List::Position => Position::ALL.iter().map(|v| own(v.title())).collect(),
            List::Font => font_names(),
            List::Size => {
                // One written into the file by hand may be another.
                let mut sizes = SIZES.to_vec();
                sizes.push(now.look.size);
                sizes.sort_unstable();
                sizes.dedup();
                sizes.iter().map(i32::to_string).collect()
            }
        }
    }

    fn title(self, now: &Settings) -> String {
        match self {
            List::Language => now.language.title().to_string(),
            List::Backdrop => now.backdrop.title().to_string(),
            List::Wheel(i) => now.wheel[i].title().to_string(),
            List::Show => now.show.title().to_string(),
            List::Position => now.look.position.title().to_string(),
            List::Font => now.look.font.clone(),
            List::Size => now.look.size.to_string(),
        }
    }

    /// Takes the choice with this number and title.
    fn choose(self, to: &mut Settings, i: usize, title: &str) {
        match self {
            List::Language => to.language = Language::ALL[i],
            List::Backdrop => to.backdrop = Backdrop::ALL[i],
            List::Wheel(mode) => to.wheel[mode] = Wheel::ALL[i],
            List::Show => to.show = Show::ALL[i],
            List::Position => to.look.position = Position::ALL[i],
            List::Font => to.look.font = title.to_string(),
            List::Size => {
                let size = title.parse().ok().filter(|n| FONT_SIZES.contains(n));
                to.look.size = size.unwrap_or(to.look.size);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Paint {
    Text,
    Background,
}

impl Paint {
    /// Colours to be had with one click.
    fn ready(self) -> [u32; 7] {
        match self {
            Paint::Text => [
                0xFFFFFF, 0xC8C8C8, 0xFFE066, 0x00FF40, 0x6FB1FF, 0xFF8A65, 0x000000,
            ],
            Paint::Background => [
                0x000000, 0x1E1E1E, 0x505050, 0x1F3A5F, 0x1F4D2B, 0x5A1F1F, 0xFFFFFF,
            ],
        }
    }

    fn of(self, settings: &mut Settings) -> &mut u32 {
        match self {
            Paint::Text => &mut settings.look.color,
            Paint::Background => &mut settings.look.background,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slider {
    Transparency,
    /// Hue, saturation or value of the colour being mixed.
    Mix(usize),
}

/// Something that can be clicked or chosen with Tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Page(Page),
    List(List),
    Placement,
    Fullscreen,
    /// Offers the program to Windows for opening pictures.
    Register,
    Unregister,
    /// Looks for a new version, or opens the page of the one found.
    Update,
    CheckUpdates,
    ProjectPage,
    OnlyFullscreen,
    /// One of the ready colours.
    Swatch(Paint, usize),
    /// Opens the sliders for any colour.
    Mixer(Paint),
    Slider(Slider),
    /// A combination of an action, by its number.
    Chord(Action, usize),
    Add(Action),
    Scrollbar,
    Reset,
    Save,
    Cancel,
}

/// Something outside of the program.
#[derive(Debug, Clone, Copy)]
enum Opened {
    /// The settings of Windows.
    Windows,
    /// The page of a version, or of the project.
    Page(Option<Version>),
}

struct Dialog {
    window: HWND,
    owner: HWND,
    settings: Settings,
    fonts: Fonts,
    dpi: i32,
    canvas: Canvas,
    page: Page,
    /// The colour being mixed, and as the sliders have it: grey would forget
    /// its hue.
    mixing: Option<(Paint, [f32; 3])>,
    /// Of the part above the buttons.
    scroll: i32,
    content: i32,
    targets: Vec<(Target, RECT)>,
    hot: Option<Target>,
    pressed: Option<Target>,
    /// Chosen from the keyboard.
    focus: Option<Target>,
    /// Where the scroll bar was taken: the mouse and the scroll position.
    grip: (i32, i32),
    /// The next key pressed is taken for this action.
    capturing: Option<Action>,
    note: String,
    /// Whether Windows knows of the program.
    registered: bool,
    /// What is to be opened, outside a borrow.
    to_open: Option<Opened>,
    /// The outcome once the window is to close.
    done: Option<bool>,
}

thread_local! {
    static DIALOG: RefCell<Option<Dialog>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Dialog) -> R) -> Option<R> {
    DIALOG.with(|d| d.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Draws the window again if it is there: something it shows has changed.
pub fn refresh() {
    with(|d| d.redraw());
}

const WIDTH: i32 = 920;
const HEIGHT: i32 = 760;
/// The width of the categories.
const SIDE: i32 = 200;
const FOOTER: i32 = 96;
/// Half the width of a slider's knob.
const KNOB: i32 = 9;

impl Dialog {
    fn px(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }

    /// The height of the part that scrolls.
    fn view(&self) -> i32 {
        self.canvas.h as i32 - self.px(FOOTER)
    }

    fn redraw(&self) {
        // SAFETY: the window is alive while the state is.
        unsafe {
            let _ = InvalidateRect(Some(self.window), None, false);
        }
    }

    fn scroll_to(&mut self, to: i32) {
        self.scroll = to.clamp(0, (self.content - self.view()).max(0));
        self.redraw();
    }

    fn is_fixed(target: Target) -> bool {
        matches!(
            target,
            Target::Page(_) | Target::Reset | Target::Save | Target::Cancel | Target::Scrollbar
        )
    }

    fn at(&self, p: POINT) -> Option<Target> {
        let below = p.y >= self.view();
        let hit = |(t, r): &&(Target, RECT)| inside(r, p) && (Self::is_fixed(*t) || !below);
        self.targets.iter().find(hit).map(|(t, _)| *t)
    }

    // Drawing

    fn draw(&mut self) {
        let mut targets = Vec::new();
        let w = self.canvas.w as i32;
        let h = self.canvas.h as i32;
        let all = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        self.canvas.fill(all, style::BACKGROUND);
        let mut y = self.px(4) - self.scroll;
        match self.page {
            Page::General => self.general(&mut y, &mut targets),
            Page::Info => self.information(&mut y, &mut targets),
            Page::Keys => {
                self.heading(t().keys_heading, &mut y);
                for action in Action::ALL {
                    self.chords(*action, &mut y, &mut targets);
                }
            }
            Page::About => {
                self.program(&mut y);
                self.updates(&mut y, &mut targets);
            }
        }
        y += self.px(12);
        self.content = y + self.scroll;
        // With the keyboard the categories come first.
        let mut all = Vec::new();
        self.side(&mut all);
        all.append(&mut targets);
        self.footer(&mut all);
        self.targets = all;
    }

    fn side(&mut self, targets: &mut Vec<(Target, RECT)>) {
        let ground = RECT {
            left: 0,
            top: 0,
            right: self.px(SIDE),
            bottom: self.view(),
        };
        self.canvas.fill(ground, 0x252525);
        let mut top = self.px(12);
        for (page, icon) in Page::ALL {
            let r = RECT {
                left: self.px(8),
                top,
                right: self.px(SIDE - 8),
                bottom: top + self.px(40),
            };
            top = r.bottom + self.px(4);
            let target = Target::Page(page);
            let here = self.page == page;
            self.control(r, target, if here { style::CONTROL } else { 0x252525 });
            if here {
                let mark = RECT {
                    left: r.left,
                    top: r.top + self.px(11),
                    right: r.left + self.px(3),
                    bottom: r.bottom - self.px(11),
                };
                self.canvas.round(mark, self.px(2), style::ACCENT_TEXT, 1.0);
            }
            let sign = RECT {
                left: r.left + self.px(8),
                right: r.left + self.px(40),
                ..r
            };
            self.canvas
                .icon(icon, sign, &self.fonts, false, style::TEXT);
            let name = RECT {
                left: r.left + self.px(46),
                ..r
            };
            self.canvas
                .text(page.title(), name, self.fonts.body, style::TEXT, LINE);
            targets.push((target, r));
        }
    }

    fn general(&mut self, y: &mut i32, targets: &mut Vec<(Target, RECT)>) {
        self.heading(t().interface, y);
        self.list(style::GLOBE, t().language, List::Language, y, targets);
        self.list(style::DROP, t().transparent, List::Backdrop, y, targets);
        self.heading(t().wheel_heading, y);
        for (i, title) in t().wheel_modes.iter().enumerate() {
            self.list(style::MOUSE, title, List::Wheel(i), y, targets);
        }
        self.heading(t().start_heading, y);
        let (place, full) = (
            self.settings.remember_placement,
            self.settings.remember_fullscreen,
        );
        self.flag(
            style::WINDOW,
            t().remember_placement,
            Target::Placement,
            place,
            y,
            targets,
        );
        self.flag(
            style::icon(Action::Fullscreen),
            t().remember_fullscreen,
            Target::Fullscreen,
            full,
            y,
            targets,
        );
        self.heading(t().files_heading, y);
        let card = self.card(style::icon(Action::Open), t().open_with, 52, y);
        let mut right = card.right - self.px(12);
        let mut buttons = vec![(Target::Register, t().register)];
        if self.registered {
            buttons.insert(0, (Target::Unregister, t().unregister));
        }
        for (target, text) in buttons {
            right = self.button(card, right, target, text, targets) - self.px(8);
        }
    }

    fn information(&mut self, y: &mut i32, targets: &mut Vec<(Target, RECT)>) {
        self.heading(t().info_heading, y);
        let info = style::icon(Action::Info);
        self.list(info, t().show, List::Show, y, targets);
        if self.settings.show == Show::Nothing {
            return;
        }
        let only = self.settings.only_fullscreen;
        self.flag(
            style::icon(Action::Fullscreen),
            t().only_fullscreen,
            Target::OnlyFullscreen,
            only,
            y,
            targets,
        );
        if self.settings.show == Show::Bar {
            return;
        }
        self.heading(t().look_heading, y);
        self.sample(y);
        self.list(style::PLACE, t().position, List::Position, y, targets);
        self.list(style::FONT, t().font, List::Font, y, targets);
        self.list(style::FONT_SIZE, t().font_size, List::Size, y, targets);
        self.color(style::COLOR, t().text_color, Paint::Text, y, targets);
        self.color(style::FILL, t().back_color, Paint::Background, y, targets);
        let card = self.card(style::DROP, t().transparency, 52, y);
        let title = format!("{} %", self.settings.look.transparency);
        self.slider(card, Slider::Transparency, &title, targets);
    }

    /// The overlay as it is going to be, over something like a photo.
    fn sample(&mut self, y: &mut i32) {
        let r = RECT {
            left: self.px(SIDE + 20),
            top: *y,
            right: self.canvas.w as i32 - self.px(24),
            bottom: *y + self.px(120),
        };
        *y = r.bottom + self.px(4);
        let high = r.bottom - r.top;
        for i in 0..high {
            let far = i as f32 / high as f32;
            let color = if far < 0.7 {
                style::from_hsv([0.58, 0.65 - far * 0.75, 0.72 + far * 0.3])
            } else {
                style::from_hsv([0.27, 0.55, 0.62 - far * 0.35])
            };
            let line = RECT {
                top: r.top + i,
                bottom: r.top + i + 1,
                ..r
            };
            self.canvas.fill(line, color);
        }
        let about = Info {
            name: t().sample_name.to_string(),
            details: vec![
                meta::dimensions_text(6000, 4000),
                meta::size_text(11_200_000),
                fill(t().number_of, &[&14, &27]),
                "14 %".to_string(),
            ],
        };
        let look = &self.settings.look;
        let font = Font::new(&look.font, look.size, self.dpi as u32);
        overlay::draw_overlay(&mut self.canvas, r, self.dpi, look, font.0, &about);
    }

    fn program(&mut self, y: &mut i32) {
        let left = self.px(SIDE + 20);
        let size = self.px(96);
        let top = *y + self.px(20);
        self.canvas.program_icon(left, top, size);
        let mut r = RECT {
            left: left + size + self.px(20),
            top: top + self.px(10),
            right: self.canvas.w as i32 - self.px(24),
            bottom: top + self.px(34),
        };
        let version = fill(t().version, &[&env!("CARGO_PKG_VERSION")]);
        for (text, font, color) in [
            ("OwlPicture", self.fonts.title, style::WHITE),
            (version.as_str(), self.fonts.body, style::TEXT),
            (t().about, self.fonts.body, style::DIM),
        ] {
            self.canvas.text(text, r, font, color, LINE);
            r.top += self.px(26);
            r.bottom += self.px(26);
        }
        *y = top + size + self.px(16);
        let program = place::program().map_or(String::new(), |p| p.display().to_string());
        let file =
            settings::path().map_or_else(|| t().not_saved.to_string(), |p| p.display().to_string());
        for (icon, title, value) in [
            (style::HELP, t().author, env!("CARGO_PKG_AUTHORS")),
            (style::WINDOW, t().program, &program),
            (style::icon(Action::Settings), t().settings, &file),
            (
                style::icon(Action::CopyPicture),
                t().reading,
                t().reading_by,
            ),
            (style::icon(Action::Info), t().metadata, t().metadata_by),
            (style::FONT, t().made_with, t().made_of),
        ] {
            let card = self.card(icon, title, 44, y);
            let r = RECT {
                left: card.left + self.px(230),
                right: card.right - self.px(12),
                ..card
            };
            let format = LINE | DT_PATH_ELLIPSIS;
            self.canvas
                .text(value, r, self.fonts.body, style::DIM, format);
        }
    }

    fn updates(&mut self, y: &mut i32, targets: &mut Vec<(Target, RECT)>) {
        self.heading(t().updates, y);
        let daily = self.settings.check_updates;
        self.flag(
            style::GLOBE,
            t().update_daily,
            Target::CheckUpdates,
            daily,
            y,
            targets,
        );
        let version = fill(t().version, &[&Version::here()]);
        let (text, button) = match update::status() {
            Status::Unknown => (version, t().update_check),
            Status::Checking => (t().update_checking.to_string(), t().update_check),
            Status::Latest => (
                format!("{version} — {}", t().update_latest),
                t().update_check,
            ),
            Status::Newer(v) => (
                fill(t().update_found, &[&v]),
                place::winget_command().map_or(t().update_open, |_| t().update_copy),
            ),
            Status::Failed => (t().update_failed.to_string(), t().update_check),
        };
        for (icon, text, target, button) in [
            (style::UPDATE, text.as_str(), Target::Update, button),
            (style::PAGE, t().page, Target::ProjectPage, t().page_open),
        ] {
            let card = self.card(icon, text, 52, y);
            self.button(card, card.right - self.px(12), target, button, targets);
        }
    }

    /// A button in a card that ends at `right`; returns its left edge.
    fn button(
        &mut self,
        card: RECT,
        right: i32,
        target: Target,
        text: &str,
        targets: &mut Vec<(Target, RECT)>,
    ) -> i32 {
        let wide = self.canvas.text_width(text, self.fonts.body) + self.px(28);
        let r = RECT {
            left: right - wide,
            top: card.top + self.px(9),
            right,
            bottom: card.bottom - self.px(9),
        };
        self.control(r, target, style::CONTROL);
        self.canvas
            .text(text, r, self.fonts.body, style::TEXT, MIDDLE);
        targets.push((target, r));
        r.left
    }

    /// A setting chosen from a list.
    fn list(
        &mut self,
        icon: Icon,
        title: &str,
        list: List,
        y: &mut i32,
        targets: &mut Vec<(Target, RECT)>,
    ) {
        let r = self.card(icon, title, 52, y);
        let button = RECT {
            left: r.right - self.px(272),
            top: r.top + self.px(9),
            right: r.right - self.px(12),
            bottom: r.bottom - self.px(9),
        };
        let target = Target::List(list);
        self.control(button, target, style::CONTROL);
        let inner = RECT {
            left: button.left + self.px(12),
            right: button.right - self.px(34),
            ..button
        };
        let value = list.title(&self.settings);
        self.canvas
            .text(&value, inner, self.fonts.body, style::TEXT, LINE);
        let arrow = RECT {
            left: button.right - self.px(34),
            ..button
        };
        self.canvas
            .icon(style::DOWN, arrow, &self.fonts, false, style::DIM);
        targets.push((target, button));
    }

    fn flag(
        &mut self,
        icon: Icon,
        title: &str,
        target: Target,
        on: bool,
        y: &mut i32,
        targets: &mut Vec<(Target, RECT)>,
    ) {
        let r = self.card(icon, title, 52, y);
        self.switch(r, target, on);
        targets.push((target, r));
    }

    /// Ready colours and a button that opens sliders for any other.
    fn color(
        &mut self,
        icon: Icon,
        title: &str,
        paint: Paint,
        y: &mut i32,
        targets: &mut Vec<(Target, RECT)>,
    ) {
        let now = *paint.of(&mut self.settings);
        let open = self.mixing.is_some_and(|(p, _)| p == paint);
        let card = self.card(icon, title, if open { 52 + 3 * 40 + 6 } else { 52 }, y);
        let (size, gap) = (self.px(26), self.px(8));
        let mut r = RECT {
            left: card.right - self.px(12) - 8 * size - 7 * gap,
            top: card.top + self.px(13),
            right: 0,
            bottom: card.top + self.px(13) + size,
        };
        let ready = paint.ready();
        let code = RECT {
            left: r.left - self.px(90),
            right: r.left - self.px(12),
            ..r
        };
        let text = color_text(now);
        self.canvas
            .text(&text, code, self.fonts.body, style::DIM, LINE | DT_RIGHT);
        let swatches = ready
            .iter()
            .enumerate()
            .map(|(i, c)| (Target::Swatch(paint, i), *c, *c == now));
        let own = !ready.contains(&now);
        let last = (
            Target::Mixer(paint),
            if own { now } else { style::CONTROL },
            own,
        );
        for (target, color, chosen) in swatches.chain([last]).collect::<Vec<_>>() {
            r.right = r.left + size;
            let radius = self.px(6);
            let edge = match () {
                () if chosen || self.focus == Some(target) => Some((3, style::WHITE)),
                () if self.hot == Some(target) => Some((3, 0x808080)),
                () => None,
            };
            if let Some((d, edge)) = edge {
                let d = self.px(d);
                self.canvas.round(grow(r, d), radius + d, edge, 1.0);
                let inner = grow(r, d - self.px(1).max(1));
                self.canvas.round(inner, radius + d, style::CARD, 1.0);
            }
            // Dark ones would not be seen on the card.
            self.canvas.round(r, radius, 0x707070, 1.0);
            self.canvas.round(grow(r, -1), radius - 1, color, 1.0);
            if matches!(target, Target::Mixer(_)) {
                let [_, _, bright] = style::to_hsv(color);
                let sign = if own && bright > 0.6 { 0 } else { style::WHITE };
                self.canvas.icon(style::COLOR, r, &self.fonts, false, sign);
            }
            targets.push((target, r));
            r.left = r.right + gap;
        }
        if open {
            for (i, title) in t().mix.iter().enumerate() {
                let top = card.top + self.px(52 + 40 * i as i32);
                let line = RECT {
                    left: card.left + self.px(52),
                    top,
                    bottom: top + self.px(40),
                    ..card
                };
                self.canvas
                    .text(title, line, self.fonts.body, style::DIM, LINE);
                let at = self.slid(Slider::Mix(i));
                let value = if i == 0 {
                    format!("{:.0}°", at * 360.0)
                } else {
                    format!("{:.0} %", at * 100.0)
                };
                self.slider(line, Slider::Mix(i), &value, targets);
            }
        }
    }

    /// A slider at the right end of a line, with its value beside it.
    fn slider(
        &mut self,
        line: RECT,
        slider: Slider,
        value: &str,
        targets: &mut Vec<(Target, RECT)>,
    ) {
        let half = self.px(KNOB);
        let middle = (line.top + line.bottom) / 2;
        let r = RECT {
            left: line.right - self.px(272),
            top: middle - self.px(14),
            right: line.right - self.px(12),
            bottom: middle + self.px(14),
        };
        let text = RECT {
            left: r.left - self.px(70),
            right: r.left - self.px(10),
            ..line
        };
        self.canvas
            .text(value, text, self.fonts.body, style::TEXT, LINE | DT_RIGHT);
        let track = RECT {
            left: r.left + half,
            top: middle - self.px(2),
            right: r.right - half,
            bottom: middle + self.px(2),
        };
        let long = track.right - track.left;
        let x = track.left + (self.slid(slider) * long as f32).round() as i32;
        if let (Slider::Mix(i), Some((_, hsv))) = (slider, self.mixing) {
            // What every place on the track would give.
            for step in 0..long {
                let mut hsv = if i == 0 { [0.0, 1.0, 1.0] } else { hsv };
                hsv[i] = step as f32 / long as f32;
                let column = RECT {
                    left: track.left + step,
                    right: track.left + step + 1,
                    top: middle - self.px(4),
                    bottom: middle + self.px(4),
                };
                self.canvas.fill(column, style::from_hsv(hsv));
            }
        } else {
            self.canvas.round(track, self.px(2), 0x707070, 1.0);
            let part = RECT { right: x, ..track };
            self.canvas.round(part, self.px(2), style::ACCENT, 1.0);
        }
        let target = Target::Slider(slider);
        let knob = RECT {
            left: x - half,
            top: middle - half,
            right: x + half,
            bottom: middle + half,
        };
        if self.focus == Some(target) {
            let around = grow(knob, self.px(3));
            self.canvas.round(around, half * 2, style::ACCENT, 1.0);
        }
        self.canvas.round(knob, half, 0x303030, 1.0);
        let active = self.hot == Some(target) || self.pressed == Some(target);
        let inner = grow(knob, -self.px(if active { 1 } else { 2 }));
        self.canvas.round(inner, half, style::WHITE, 1.0);
        targets.push((target, r));
    }

    fn heading(&mut self, text: &str, y: &mut i32) {
        let r = RECT {
            left: self.px(SIDE + 20),
            top: *y + self.px(12),
            right: self.canvas.w as i32,
            bottom: *y + self.px(40),
        };
        self.canvas
            .text(text, r, self.fonts.title, style::TEXT, LINE);
        *y = r.bottom + self.px(4);
    }

    /// The ground of one setting with its icon and name.
    fn card(&mut self, icon: Icon, title: &str, height: i32, y: &mut i32) -> RECT {
        let r = RECT {
            left: self.px(SIDE + 20),
            top: *y,
            right: self.canvas.w as i32 - self.px(24),
            bottom: *y + self.px(height),
        };
        *y = r.bottom + self.px(4);
        self.canvas.round(r, self.px(6), style::CARD, 1.0);
        // On the first line, however many the card has.
        let line = RECT {
            bottom: r.top + self.px(52).min(self.px(height)),
            ..r
        };
        let sign = RECT {
            left: r.left + self.px(8),
            right: r.left + self.px(44),
            ..line
        };
        self.canvas
            .icon(icon, sign, &self.fonts, false, style::TEXT);
        let name = RECT {
            left: r.left + self.px(52),
            ..line
        };
        self.canvas
            .text(title, name, self.fonts.body, style::TEXT, LINE);
        r
    }

    /// The ground of a button, lighter under the mouse, with a frame when
    /// chosen from the keyboard.
    fn control(&mut self, r: RECT, target: Target, color: u32) {
        let radius = self.px(5);
        if self.focus == Some(target) {
            let d = self.px(2);
            let around = RECT {
                left: r.left - d,
                top: r.top - d,
                right: r.right + d,
                bottom: r.bottom + d,
            };
            self.canvas.round(around, radius + d, style::WHITE, 1.0);
        }
        self.canvas.round(r, radius, color, 1.0);
        if self.hot == Some(target) {
            self.canvas.round(r, radius, style::WHITE, 0.08);
        }
    }

    fn switch(&mut self, card: RECT, target: Target, on: bool) {
        if self.hot == Some(target) {
            self.canvas.round(card, self.px(6), style::WHITE, 0.03);
        }
        let middle = (card.top + card.bottom) / 2;
        let half = self.px(10);
        let r = RECT {
            left: card.right - self.px(56),
            top: middle - half,
            right: card.right - self.px(16),
            bottom: middle + half,
        };
        if self.focus == Some(target) {
            let d = self.px(3);
            let around = RECT {
                left: r.left - d,
                top: r.top - d,
                right: r.right + d,
                bottom: r.bottom + d,
            };
            self.canvas.round(around, half + d, style::WHITE, 1.0);
            self.canvas
                .round(grow(around, -self.px(2)), half + 1, style::CARD, 1.0);
        }
        let (ground, knob) = if on {
            (style::ACCENT, style::WHITE)
        } else {
            (0x5A5A5A, 0xC8C8C8)
        };
        self.canvas.round(r, half, ground, 1.0);
        let d = self.px(4);
        let left = if on {
            r.right - 2 * half + d
        } else {
            r.left + d
        };
        let dot = RECT {
            left,
            top: r.top + d,
            right: left + 2 * (half - d),
            bottom: r.bottom - d,
        };
        self.canvas.round(dot, half, knob, 1.0);
    }

    /// An action with its combinations, on as many lines as they take.
    fn chords(&mut self, action: Action, y: &mut i32, targets: &mut Vec<(Target, RECT)>) {
        let capturing = self.capturing == Some(action);
        let mut chips: Vec<(Target, String)> = self
            .settings
            .chords(action)
            .iter()
            .enumerate()
            .map(|(i, c)| (Target::Chord(action, i), c.pretty()))
            .collect();
        let add = if capturing { t().press_keys } else { "" };
        chips.push((Target::Add(action), add.to_string()));

        let (high, gap) = (self.px(28), self.px(6));
        let left = self.px(SIDE + 20 + 300);
        let right = self.canvas.w as i32 - self.px(24 + 12);
        let mut places = Vec::new();
        let (mut x, mut line) = (left, 0);
        for (target, text) in &chips {
            let mut w = high;
            if !text.is_empty() {
                w = self.canvas.text_width(text, self.fonts.body) + self.px(20);
                if matches!(target, Target::Chord(..)) {
                    w += self.px(18);
                }
            }
            if x > left && x + w > right {
                (x, line) = (left, line + 1);
            }
            places.push((x, line, w));
            x += w + gap;
        }
        let height = 52 + 34 * line;
        let card = self.card(style::icon(action), action.title(), height, y);
        for ((target, text), (x, line, w)) in chips.into_iter().zip(places) {
            let top = card.top + self.px(12) + line * (high + gap);
            let r = RECT {
                left: x,
                top,
                right: x + w,
                bottom: top + high,
            };
            let hot = self.hot == Some(target);
            if matches!(target, Target::Add(_)) {
                let color = if capturing {
                    style::ACCENT
                } else {
                    style::CARD
                };
                self.control(r, target, color);
                if capturing {
                    self.canvas
                        .text(&text, r, self.fonts.body, style::WHITE, MIDDLE);
                } else {
                    let color = if hot { style::WHITE } else { style::DIM };
                    self.canvas.icon(style::ADD, r, &self.fonts, false, color);
                }
            } else {
                self.control(r, target, style::CONTROL);
                let inner = RECT {
                    left: r.left + self.px(10),
                    ..r
                };
                self.canvas
                    .text(&text, inner, self.fonts.body, style::TEXT, LINE);
                let cross = RECT {
                    left: r.right - self.px(24),
                    right: r.right - self.px(6),
                    ..r
                };
                let color = if hot { 0xFF8080 } else { 0x808080 };
                self.canvas
                    .text("×", cross, self.fonts.title, color, MIDDLE);
            }
            targets.push((target, r));
        }
    }

    fn footer(&mut self, targets: &mut Vec<(Target, RECT)>) {
        let (w, h, view) = (self.canvas.w as i32, self.canvas.h as i32, self.view());
        if self.content > view {
            let least = self.px(40);
            let long = (view * view / self.content).max(least);
            let top = (view - long) * self.scroll / (self.content - view).max(1);
            let track = RECT {
                left: w - self.px(14),
                top: 0,
                right: w,
                bottom: view,
            };
            let hot =
                self.hot == Some(Target::Scrollbar) || self.pressed == Some(Target::Scrollbar);
            let thick = if hot { self.px(8) } else { self.px(4) };
            let bar = RECT {
                left: w - self.px(4) - thick,
                top: top + self.px(2),
                right: w - self.px(4),
                bottom: top + long - self.px(2),
            };
            self.canvas.round(bar, thick, 0x808080, 1.0);
            targets.push((Target::Scrollbar, track));
        }
        let ground = RECT {
            left: 0,
            top: view,
            right: w,
            bottom: h,
        };
        self.canvas.fill(ground, 0x252525);
        self.canvas.fill(
            RECT {
                bottom: view + 1,
                ..ground
            },
            0x383838,
        );
        let note = RECT {
            left: self.px(20),
            top: view + self.px(8),
            right: w - self.px(20),
            bottom: view + self.px(36),
        };
        let (text, color) = if self.note.is_empty() {
            let place = settings::path().map_or_else(
                || {
                    let text = if place::is_installed() {
                        t().settings_roaming
                    } else {
                        t().settings_place
                    };
                    text.to_string()
                },
                |p| p.display().to_string(),
            );
            (place, style::DIM)
        } else {
            (self.note.clone(), style::ACCENT_TEXT)
        };
        self.canvas.text(
            &text,
            note,
            self.fonts.plain,
            color,
            LINE | DT_PATH_ELLIPSIS,
        );
        let dpi = self.dpi;
        let px = |v: i32| v * dpi / 96;
        let mut button = |target, text: &str, left: i32, width: i32, color| {
            let r = RECT {
                left,
                top: view + self.px(44),
                right: left + width,
                bottom: view + self.px(44 + 34),
            };
            self.control(r, target, color);
            self.canvas
                .text(text, r, self.fonts.body, style::WHITE, MIDDLE);
            targets.push((target, r));
        };
        let end = w - px(24);
        button(Target::Reset, t().reset, px(20), px(260), style::CONTROL);
        button(
            Target::Save,
            t().save,
            end - px(248),
            px(120),
            style::ACCENT,
        );
        button(
            Target::Cancel,
            t().cancel,
            end - px(120),
            px(120),
            style::CONTROL,
        );
    }

    // Input

    /// Does what a click on the target does; a list to open is returned, as that cannot be done inside a borrow.
    fn activate(&mut self, target: Target) -> Option<List> {
        let capturing = self.capturing.take();
        self.note.clear();
        self.redraw();
        match target {
            Target::List(list) => return Some(list),
            Target::Page(page) => {
                self.page = page;
                self.scroll = 0;
                self.mixing = None;
            }
            Target::Register | Target::Unregister => {
                let on = target == Target::Register;
                let done = if on {
                    associate::register()
                } else {
                    associate::unregister()
                };
                self.registered = associate::is_registered();
                self.note = match done {
                    Ok(()) if on => t().registered.to_string(),
                    Ok(()) => t().unregistered.to_string(),
                    Err(e) => fill(t().register_failed, &[&e]),
                };
                self.to_open = (on && self.registered).then_some(Opened::Windows);
                self.focus = self.focus.map(|_| Target::Register);
            }
            Target::Update => match update::status() {
                Status::Newer(v) => self.to_open = Some(Opened::Page(Some(v))),
                _ => update::check(self.owner, false),
            },
            Target::CheckUpdates => self.settings.check_updates ^= true,
            Target::ProjectPage => self.to_open = Some(Opened::Page(None)),
            Target::OnlyFullscreen => self.settings.only_fullscreen ^= true,
            Target::Swatch(paint, i) => {
                let color = paint.ready()[i];
                *paint.of(&mut self.settings) = color;
                if let Some((p, hsv)) = &mut self.mixing
                    && *p == paint
                {
                    *hsv = style::to_hsv(color);
                }
            }
            Target::Mixer(paint) => {
                let open = self.mixing.is_some_and(|(p, _)| p == paint);
                let color = *paint.of(&mut self.settings);
                self.mixing = (!open).then(|| (paint, style::to_hsv(color)));
            }
            Target::Placement => self.settings.remember_placement ^= true,
            Target::Fullscreen => self.settings.remember_fullscreen ^= true,
            Target::Chord(action, i) => self.settings.unbind(action, i),
            Target::Add(action) if capturing != Some(action) => {
                self.capturing = Some(action);
                self.note = fill(t().press_hint, &[&action.title()]);
            }
            Target::Add(_) | Target::Scrollbar | Target::Slider(_) => {}
            Target::Reset => {
                self.settings.reset();
                self.mixing = None;
            }
            Target::Save | Target::Cancel => self.done = Some(target == Target::Save),
        }
        None
    }

    fn capture(&mut self, chord: Chord) {
        let Some(action) = self.capturing.take() else {
            return;
        };
        let name = chord.pretty();
        self.note = match self.settings.bind(action, chord) {
            Some(b) => fill(t().rebound, &[&name, &action.title(), &b.title()]),
            None => fill(t().bound, &[&name, &action.title()]),
        };
        self.redraw();
    }

    fn key(&mut self, chord: Chord) -> Option<List> {
        let step = self.px(56);
        match chord.key {
            0x1B => self.done = Some(false),
            0x09 => self.move_focus(chord.shift),
            0x0D | 0x20 => {
                if let Some(t) = self.focus {
                    return self.activate(t);
                }
            }
            0x25 | 0x27 if let Some(Target::Slider(slider)) = self.focus => {
                let by = if chord.key == 0x25 { -0.05 } else { 0.05 };
                self.slide(slider, self.slid(slider) + by);
            }
            0x26 => self.scroll_to(self.scroll - step),
            0x28 => self.scroll_to(self.scroll + step),
            0x21 => self.scroll_to(self.scroll - self.view()),
            0x22 => self.scroll_to(self.scroll + self.view()),
            0x24 => self.scroll_to(0),
            0x23 => self.scroll_to(self.content),
            _ => {}
        }
        None
    }

    fn move_focus(&mut self, back: bool) {
        let order: Vec<(Target, RECT)> = self
            .targets
            .iter()
            .filter(|(t, _)| *t != Target::Scrollbar)
            .copied()
            .collect();
        let n = order.len();
        if n == 0 {
            return;
        }
        let now = self
            .focus
            .and_then(|f| order.iter().position(|(t, _)| *t == f));
        let next = match (now, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        let (target, r) = order[next];
        self.focus = Some(target);
        let margin = self.px(20);
        if !Self::is_fixed(target) {
            if r.top < margin {
                self.scroll_to(self.scroll + r.top - margin);
            } else if r.bottom > self.view() - margin {
                self.scroll_to(self.scroll + r.bottom - self.view() + margin);
            }
        }
        self.redraw();
    }

    /// Where a slider stands, from 0 to 1.
    fn slid(&self, slider: Slider) -> f32 {
        match slider {
            Slider::Transparency => self.settings.look.transparency as f32 / 100.0,
            Slider::Mix(i) => self.mixing.map_or(0.0, |(_, hsv)| hsv[i]),
        }
    }

    fn slide(&mut self, slider: Slider, to: f32) {
        let to = to.clamp(0.0, 1.0);
        match slider {
            Slider::Transparency => {
                self.settings.look.transparency = (to * 100.0).round() as i32;
            }
            Slider::Mix(i) => {
                if let Some((paint, hsv)) = &mut self.mixing {
                    hsv[i] = to;
                    *paint.of(&mut self.settings) = style::from_hsv(*hsv);
                }
            }
        }
        self.redraw();
    }

    /// Moves the slider taken to the mouse.
    fn drag(&mut self, x: i32) {
        if let Some(Target::Slider(slider)) = self.pressed
            && let Some((_, r)) = self.targets.iter().find(|(t, _)| Some(*t) == self.pressed)
        {
            let half = self.px(KNOB);
            let long = (r.right - r.left - 2 * half).max(1);
            self.slide(slider, (x - r.left - half) as f32 / long as f32);
        }
    }

    fn mouse_move(&mut self, p: POINT) {
        self.drag(p.x);
        if self.pressed == Some(Target::Scrollbar) {
            let (from, scroll) = self.grip;
            let view = self.view().max(1);
            self.scroll_to(scroll + (p.y - from) * self.content / view);
            return;
        }
        let hot = self.at(p);
        if self.hot != hot {
            self.hot = hot;
            self.redraw();
        }
    }
}

fn grow(r: RECT, d: i32) -> RECT {
    RECT {
        left: r.left - d,
        top: r.top - d,
        right: r.right + d,
        bottom: r.bottom + d,
    }
}

/// The combination a message stands for while one is being asked for.
fn captured(msg: &MSG) -> Option<Chord> {
    let key = match msg.message {
        WM_KEYDOWN | WM_SYSKEYDOWN => msg.wParam.0 as u16,
        WM_MBUTTONDOWN => 4,
        WM_XBUTTONDOWN => x_button(msg.wParam),
        // Beside the controls, or two quick clicks on them would count.
        WM_LBUTTONDBLCLK if with(|d| d.at(point(msg.lParam))) == Some(None) => DOUBLE_CLICK,
        _ => return None,
    };
    (!is_modifier(key)).then(|| chord_now(key))
}

/// Opens a list and takes what is chosen from it.
fn choose(window: HWND, list: List) {
    let Some(Some((r, now, titles))) = with(|d| {
        let (_, r) = d.targets.iter().find(|(t, _)| *t == Target::List(list))?;
        let now = list.title(&d.settings);
        Some((*r, now, list.titles(&d.settings)))
    }) else {
        return;
    };
    let items = titles
        .iter()
        .map(|title| menu::Item {
            icon: None,
            text: title.clone(),
            keys: String::new(),
            checked: *title == now,
            apart: false,
        })
        .collect();
    let mut at = POINT {
        x: r.left,
        y: r.bottom + 4,
    };
    // SAFETY: a live window and point.
    unsafe {
        let _ = ClientToScreen(window, &mut at);
    }
    let choice = menu::show(window, at, r.right - r.left, items);
    with(|d| {
        if let Some(i) = choice {
            list.choose(&mut d.settings, i, &titles[i]);
        }
        d.redraw();
    });
}

/// The clipboard sends messages to the window: not to be done in a borrow.
fn copy_command(window: HWND, command: &str) {
    let note = match clipboard::copy_text(window, command) {
        Ok(()) => format!("{} — {command}", t().update_copied),
        Err(e) => fill(t().copy_failed, &[&e]),
    };
    with(|d| {
        d.note = note;
        d.redraw();
    });
}

extern "system" fn dialog_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let mut open = None;
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: as every WM_PAINT handler.
            unsafe {
                let dc = BeginPaint(window, &mut ps);
                with(|d| {
                    d.draw();
                    let (w, h) = (d.canvas.w as i32, d.canvas.h as i32);
                    let _ = BitBlt(dc, 0, 0, w, h, Some(d.canvas.dc), 0, 0, SRCCOPY);
                });
                let _ = EndPaint(window, &ps);
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_KEYDOWN => open = with(|d| d.key(chord_now(wparam.0 as u16))).flatten(),
        WM_MOUSEMOVE => {
            with(|d| d.mouse_move(point(lparam)));
            track_leave(window);
        }
        WM_MOUSELEAVE => {
            with(|d| {
                d.hot = None;
                d.redraw();
            });
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let p = point(lparam);
            with(|d| {
                d.pressed = d.at(p);
                d.focus = None;
                d.grip = (p.y, d.scroll);
                d.drag(p.x);
                d.redraw();
            });
            // SAFETY: a live window of this thread.
            unsafe { SetCapture(window) };
        }
        WM_LBUTTONUP => {
            open = with(|d| {
                let target = d
                    .pressed
                    .take()
                    .filter(|t| d.at(point(lparam)) == Some(*t))?;
                d.activate(target)
            })
            .flatten();
            // SAFETY: no arguments.
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        WM_MOUSEWHEEL => {
            let notches = f64::from((wparam.0 >> 16) as i16) / f64::from(WHEEL_DELTA);
            with(|d| {
                let by = notches * f64::from(d.px(112));
                d.scroll_to(d.scroll - by as i32);
            });
        }
        WM_ACTIVATE if wparam.0 & 0xFFFF == 0 => menu::cancel(),
        WM_CLOSE => {
            with(|d| d.done = Some(false));
        }
        // SAFETY: the message as it came.
        _ => return unsafe { DefWindowProcW(window, msg, wparam, lparam) },
    }
    if let Some(list) = open {
        choose(window, list);
    }
    match with(|d| d.to_open.take()).flatten() {
        Some(Opened::Windows) => associate::choose_in_windows(window),
        Some(Opened::Page(version)) => match place::winget_command() {
            Some(command) if version.is_some() => copy_command(window, command),
            _ => update::open_page(version),
        },
        None => {}
    }
    LRESULT(0)
}

/// Shows the window over `owner` until it is closed; the changed settings
/// if they were accepted.
pub fn edit(owner: HWND, settings: &Settings) -> Option<Settings> {
    let window = build(owner, settings).ok()?;
    // SAFETY: windows of this thread; the owner is enabled again before the
    // dialog goes, or another program's window would come to the front.
    unsafe {
        let _ = EnableWindow(owner, false);
        let _ = ShowWindow(window, SW_SHOW);
        let mut msg = MSG::default();
        while with(|d| d.done).flatten().is_none() && GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if with(|d| d.capturing.is_some()) == Some(true)
                && let Some(chord) = captured(&msg)
            {
                with(|d| d.capture(chord));
                continue;
            }
            DispatchMessageW(&msg);
        }
        let _ = EnableWindow(owner, true);
        let _ = DestroyWindow(window);
    }
    let dialog = DIALOG.with(|d| d.borrow_mut().take())?;
    (dialog.done == Some(true)).then_some(dialog.settings)
}

fn build(owner: HWND, settings: &Settings) -> Result<HWND> {
    // SAFETY: the class and the window belong to this thread; structures
    // and strings outlive the calls.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        // A second registration fails and changes nothing.
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(dialog_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("OwlPictureSettings"),
            ..Default::default()
        });
        let dpi = GetDpiForWindow(owner);
        let px = |v: i32| v * dpi as i32 / 96;
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(
            MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        );
        let room = monitor.rcWork;
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let mut frame = RECT::default();
        AdjustWindowRectExForDpi(&mut frame, style, false, WS_EX_DLGMODALFRAME, dpi)?;
        let (fw, fh) = (frame.right - frame.left, frame.bottom - frame.top);
        // Never higher than the screen: the rest scrolls.
        let w = px(WIDTH).min(room.right - room.left - fw);
        let h = px(HEIGHT).min(room.bottom - room.top - fh - px(16));
        let (w, h) = (w.max(px(400)), h.max(px(240)));
        let mut over = RECT::default();
        GetWindowRect(owner, &mut over)?;
        let middle = |a: i32, b: i32, len: i32, low: i32, high: i32| {
            ((a + b - len) / 2).clamp(low, (high - len).max(low))
        };
        let window = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            w!("OwlPictureSettings"),
            &HSTRING::from(t().settings_title),
            style,
            middle(over.left, over.right, w + fw, room.left, room.right),
            middle(over.top, over.bottom, h + fh, room.top, room.bottom),
            w + fw,
            h + fh,
            Some(owner),
            None,
            Some(instance),
            None,
        )?;
        style::plain_caption(window);
        let Some(canvas) = Canvas::new(w as usize, h as usize) else {
            let error = windows::core::Error::from(E_OUTOFMEMORY);
            let _ = DestroyWindow(window);
            return Err(error);
        };
        let dialog = Dialog {
            window,
            owner,
            settings: settings.clone(),
            fonts: Fonts::new(dpi),
            dpi: dpi as i32,
            canvas,
            page: Page::General,
            mixing: None,
            scroll: 0,
            content: 0,
            targets: Vec::new(),
            hot: None,
            pressed: None,
            focus: None,
            grip: (0, 0),
            capturing: None,
            note: String::new(),
            registered: associate::is_registered(),
            to_open: None,
            done: None,
        };
        DIALOG.with(|d| *d.borrow_mut() = Some(dialog));
        Ok(window)
    }
}
