//! The window and what happens in it.
//!
//! The state lives in a thread-local `App`. It is borrowed for short steps
//! only: calls that run a message loop of their own or send messages back
//! to the window (menus, dialogs, moving the window) are made outside.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

use crate::animation::Player;
use crate::canvas::{Canvas, Font, Fonts, LINE};
use crate::clipboard;
use crate::decode::Loaded;
use crate::folder;
use crate::keys::{Action, Chord, DOUBLE_CLICK, is_modifier};
use crate::lang::{self, fill, t};
use crate::loader::{LOADER, Ready, WM_READY, discard};
use crate::menu;
use crate::meta::{Row, dimensions_text, size_text};
use crate::overlay::{self, Ground, Hot, News, Overlay};
use crate::place;
use crate::render::{self, Pyramid};
use crate::settings::{Backdrop, Placement, Settings, Show, Wheel};
use crate::style::{self, BACKGROUND, DIM, PANEL, TEXT, first_chord, inside};
use crate::update::{self, Status, Version, WM_CHECKED};
use crate::view::{Size, Turn, View};

/// One notch of the wheel or one press of a key.
const ZOOM_STEP: f64 = 1.25;

/// Drives the overlay's coming and going.
const FADE_TIMER: usize = 1;
/// Fires when the next frame of an animation is due.
const FRAME_TIMER: usize = 2;
/// Fires when a short message has been read.
const TOAST_TIMER: usize = 3;
/// Fires when a picture has been loading for `PATIENCE`, then turns the
/// spinner.
const WAIT_TIMER: usize = 4;
/// Fires once, when the start is long over, to look for a new version.
const UPDATE_TIMER: usize = 5;

/// How long the picture before stays while the next one is loading. Most are
/// there sooner, and a spinner would only flicker.
const PATIENCE: Duration = Duration::from_millis(150);

/// Where paging goes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Jump {
    /// Forward or back, from the last picture on to the first.
    By(isize),
    First,
    Last,
}

/// The left button held down.
#[derive(Debug, Clone, Copy)]
struct Press {
    on: Hot,
    start: (i32, i32),
    last: (i32, i32),
    /// Far enough to move the picture instead of clicking.
    moved: bool,
}

struct App {
    window: HWND,
    settings: Settings,
    size: (usize, usize),
    dpi: u32,
    fonts: Fonts,
    /// Of the information overlay.
    look_font: Font,
    canvas: Option<Canvas>,
    /// The picture as drawn last, to put the overlay on without scaling
    /// it again. Kept while the overlay is seen.
    under: Vec<u32>,
    under_valid: bool,
    overlay: Overlay,

    file: Option<PathBuf>,
    /// Waiting for `file`; the previous picture is still shown.
    loading: bool,
    /// When the one loading was asked for.
    asked: Instant,
    /// Since when the spinner is shown instead of a picture.
    spinning: Option<Instant>,
    shown: Option<Arc<Loaded>>,
    /// Set while the picture shown is a moving one.
    player: Option<Player>,
    /// Its current frame; `None` for the one in `shown`.
    frame: Option<Pyramid>,
    /// When the next one is due.
    due: Instant,
    paused: bool,
    /// A short message over the picture.
    toast: Option<&'static str>,
    /// A new version to tell about, and where the note about it is drawn.
    news: Option<Version>,
    news_parts: Vec<(News, RECT)>,
    /// The picture shown and its neighbours.
    cache: Vec<Arc<Loaded>>,
    /// The folder's pictures; `None` until they are listed.
    files: Option<Vec<PathBuf>>,
    /// Steps asked for before the folder was listed.
    pending: Option<Jump>,
    /// Quarter turns made by hand, kept until the program closes.
    turns: HashMap<PathBuf, u8>,

    view: View,
    info: bool,
    info_scroll: i32,
    info_height: i32,
    press: Option<Press>,
    /// Parts of a notch from smooth wheels and touchpads.
    wheel_rest: i32,
    /// The place to return to from the full screen.
    windowed: Option<WINDOWPLACEMENT>,
    bench: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs a step on the state; `None` before it exists or inside another step.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

impl App {
    fn px(&self, v: i32) -> i32 {
        v * self.dpi as i32 / 96
    }

    fn panel_width(&self) -> usize {
        if self.info {
            (self.px(340) as usize).min(self.size.0 / 2)
        } else {
            0
        }
    }

    /// The part of the window for the picture.
    fn area(&self) -> Size {
        let w = (self.size.0 - self.panel_width()).max(1);
        (w as f64, self.size.1.max(1) as f64)
    }

    /// The pixels shown, how they are turned and their size after that.
    fn picture(&self) -> Option<(&Pyramid, Turn, Size)> {
        let shown = self.shown.as_deref()?;
        let picture = shown.picture.as_ref().ok()?;
        let turn = picture
            .turn
            .right_times(self.turns.get(&shown.path).copied().unwrap_or(0));
        let pixels = self.frame.as_ref().unwrap_or(&picture.pixels);
        let (w, h) = turn.size(pixels.size());
        Some((pixels, turn, (w as f64, h as f64)))
    }

    fn redraw(&mut self) {
        self.under_valid = false;
        self.invalidate();
    }

    fn invalidate(&self) {
        // SAFETY: the window is alive while the state is.
        unsafe {
            let _ = InvalidateRect(Some(self.window), None, false);
        }
    }

    // The overlay

    fn ground(&self) -> Ground {
        let area = self.area();
        Ground {
            w: area.0 as i32,
            h: area.1 as i32,
            dpi: self.dpi as i32,
            paging: self.files.as_ref().is_some_and(|f| f.len() > 1),
            named: self.tells(Show::Bar),
        }
    }

    /// Whether the information about the picture is for this state of the
    /// window.
    fn tells(&self, how: Show) -> bool {
        let here = self.windowed.is_some() || !self.settings.only_fullscreen;
        self.settings.show == how && here && self.file.is_some()
    }

    /// What is known about the picture on the screen, or about the one on
    /// its way when there is none.
    fn about(&self) -> overlay::Info {
        let shown = self.shown.as_deref();
        let Some(path) = shown.map(|s| &s.path).or(self.file.as_ref()) else {
            return overlay::Info::default();
        };
        let size = self.picture().map(|(_, _, size)| size);
        let mut details = Vec::new();
        details.extend(size.map(|(w, h)| dimensions_text(w as usize, h as usize)));
        details.extend(shown.and_then(|s| s.bytes).map(size_text));
        details.extend(
            self.number(path)
                .map(|(i, n)| fill(t().number_of, &[&i, &n])),
        );
        details.extend(size.map(|size| self.percent(size)));
        overlay::Info {
            name: file_name(path),
            details,
        }
    }

    fn percent(&self, size: Size) -> String {
        let percent = self.view.scale(size, self.area()) * 100.0;
        let digits = usize::from(percent < 10.0);
        format!("{percent:.digits$} %")
    }

    /// The number of a picture in the folder, from 1, and how many there are.
    fn number(&self, path: &Path) -> Option<(usize, usize)> {
        let files = self.files.as_ref()?;
        let i = files.iter().position(|f| folder::same(f, path))?;
        Some((i + 1, files.len()))
    }

    /// What is at a place of the window.
    fn hit(&self, p: POINT) -> Hot {
        let part = self.news_parts.iter().find(|(_, r)| inside(r, p));
        part.map_or_else(|| self.ground().hit(p), |(part, _)| Hot::News(*part))
    }

    fn set_hot(&mut self, hot: Hot) {
        if self.overlay.hot == hot {
            return;
        }
        self.overlay.hot = hot;
        if self.overlay.moving() {
            // SAFETY: a timer of a live window, without a callback.
            unsafe { SetTimer(Some(self.window), FADE_TIMER, 15, None) };
        }
        self.invalidate();
    }

    fn fade(&mut self) {
        self.overlay.step();
        if !self.overlay.moving() {
            // SAFETY: as above.
            unsafe {
                let _ = KillTimer(Some(self.window), FADE_TIMER);
            }
        }
        self.invalidate();
    }

    fn mouse_down(&mut self, p: POINT) {
        let ground = self.ground();
        self.press = (p.x < ground.w).then_some(Press {
            on: self.hit(p),
            start: (p.x, p.y),
            last: (p.x, p.y),
            moved: false,
        });
    }

    fn mouse_move(&mut self, p: POINT) {
        let least = self.px(4);
        let Some(press) = &mut self.press else {
            let hot = self.hit(p);
            self.set_hot(hot);
            return;
        };
        let (x, y) = press.start;
        press.moved |= (p.x - x).abs().max((p.y - y).abs()) >= least;
        // A slip on a button does not move the picture.
        if press.moved && !press.on.is_button() {
            let (x, y) = std::mem::replace(&mut press.last, (p.x, p.y));
            let (dx, dy) = (f64::from(p.x - x), f64::from(p.y - y));
            self.change_view(|v, s, area| v.pan(dx, dy, s, area));
        }
    }

    /// The button let go; what was clicked, if anything.
    fn mouse_up(&mut self, p: POINT) -> Option<Hot> {
        let press = self.press.take()?;
        let hot = self.hit(p);
        self.set_hot(hot);
        let slipped = press.moved && !press.on.is_button();
        (!slipped && press.on == hot).then_some(hot)
    }

    // Files

    fn open(&mut self, path: PathBuf) {
        self.pending = None;
        discard(std::mem::take(&mut self.cache));
        if path.is_dir() {
            let files = folder::list(&path, None);
            match files.first().cloned() {
                Some(first) => {
                    self.files = Some(files);
                    self.go(first);
                }
                None => {
                    self.files = Some(files);
                    self.show(Arc::new(Loaded {
                        path,
                        bytes: None,
                        picture: Err(t().empty_folder.to_string()),
                        rows: Vec::new(),
                    }));
                }
            }
        } else {
            self.files = None;
            LOADER.list_folder(path.clone());
            self.go(path);
        }
    }

    fn go(&mut self, path: PathBuf) {
        let ready = self.cache.iter().find(|l| l.path == path).cloned();
        self.file = Some(path.clone());
        match ready {
            Some(l) => self.show(l),
            None => {
                self.wait();
                LOADER.want(path, self.neighbours());
                self.set_title();
            }
        }
    }

    /// Starts waiting for a picture.
    fn wait(&mut self) {
        self.asked = Instant::now();
        if self.spinning.is_some() {
            // It has another name to show now.
            self.redraw();
        } else if !self.loading {
            let ms = PATIENCE.as_millis() as u32;
            // SAFETY: a timer of a live window, without a callback.
            unsafe { SetTimer(Some(self.window), WAIT_TIMER, ms, None) };
        }
        self.loading = true;
    }

    /// Takes the old picture away and turns the spinner.
    fn spin(&mut self) {
        if !self.loading {
            return;
        }
        if self.spinning.is_none() {
            self.spinning = Some(Instant::now());
            discard(self.shown.take().into_iter().collect());
            self.player = None;
            self.frame = None;
            self.time_frame();
            // SAFETY: as in `wait`.
            unsafe { SetTimer(Some(self.window), WAIT_TIMER, 30, None) };
        }
        self.redraw();
    }

    /// Whether the picture asked for last still has its chance to come
    /// before a key held down goes on.
    fn has_time(&self) -> bool {
        self.loading && self.asked.elapsed() < PATIENCE
    }

    fn show(&mut self, loaded: Arc<Loaded>) {
        self.file = Some(loaded.path.clone());
        let animation = loaded
            .picture
            .as_ref()
            .ok()
            .and_then(|p| p.animation.clone());
        discard(self.shown.replace(loaded).into_iter().collect());
        self.loading = false;
        self.spinning = None;
        // SAFETY: as in `wait`.
        unsafe {
            let _ = KillTimer(Some(self.window), WAIT_TIMER);
        }
        self.frame = None;
        self.paused = false;
        self.player = animation.filter(|_| !self.bench).map(Player::start);
        self.due = Instant::now();
        self.time_frame();
        self.view = View::FIT;
        self.info_scroll = 0;
        self.read_ahead();
        self.set_title();
        self.redraw();
    }

    // Animation

    /// Sets the timer for the next frame, or stops it.
    fn time_frame(&self) {
        // SAFETY: timers of a live window, without a callback.
        unsafe {
            if self.player.is_none() || self.paused {
                let _ = KillTimer(Some(self.window), FRAME_TIMER);
            } else {
                // A frame that is late is looked for again soon.
                let left = self.due.saturating_duration_since(Instant::now());
                let ms = left.as_millis().clamp(10, 60_000) as u32;
                SetTimer(Some(self.window), FRAME_TIMER, ms, None);
            }
        }
    }

    fn next_frame(&mut self) {
        let now = Instant::now();
        let Some(player) = &self.player else {
            self.time_frame();
            return;
        };
        if self.size.0 == 0 {
            // Minimized: nobody is watching.
            self.due = now + Duration::from_millis(250);
        } else if now >= self.due {
            match player.next() {
                Ok(Some(frame)) => {
                    // Keeping to the plan evens out the timer's lateness, but
                    // a long delay is not caught up with.
                    self.due = (self.due + frame.delay).max(now);
                    self.frame = Some(frame.pixels);
                    self.redraw();
                }
                Ok(None) => {}
                // One frame only.
                Err(()) => self.player = None,
            }
        }
        self.time_frame();
    }

    fn pause(&mut self) {
        if self.player.is_some() {
            self.paused = !self.paused;
            self.due = Instant::now();
            self.time_frame();
            self.say(if self.paused { t().paused } else { t().resumed });
        }
    }

    // Copying

    /// Shows a message for a moment.
    fn say(&mut self, text: &'static str) {
        self.toast = Some(text);
        // SAFETY: as in `time_frame`.
        unsafe { SetTimer(Some(self.window), TOAST_TIMER, 1500, None) };
        self.invalidate();
    }

    // New versions

    /// Takes the outcome of a check. The settings window shows what was asked
    /// for there; only the daily check tells of it here, once for a version.
    fn checked(&mut self, unasked: bool) {
        let status = update::status();
        if status == Status::Failed {
            return;
        }
        self.settings.checked = update::now();
        if let Status::Newer(version) = status
            && self.settings.told != Some(version)
        {
            if unasked {
                self.news = Some(version);
                self.redraw();
            } else {
                self.settings.told = Some(version);
            }
        }
        self.note_updates();
    }

    /// Not worth a message: it is only looked for sooner again.
    fn note_updates(&self) {
        let _ = self.settings.save_updates();
    }

    /// Takes the note away for good.
    fn end_news(&mut self) -> Option<Version> {
        let version = self.news.take();
        self.news_parts.clear();
        self.settings.told = version.or(self.settings.told);
        self.overlay.hot = Hot::Nothing;
        self.redraw();
        version
    }

    fn end_toast(&mut self) {
        self.toast = None;
        // SAFETY: as in `time_frame`.
        unsafe {
            let _ = KillTimer(Some(self.window), TOAST_TIMER);
        }
        self.redraw();
    }

    /// What is shown, not a file still being read.
    fn shown_file(&self) -> Option<PathBuf> {
        let path = &self.shown.as_ref()?.path;
        path.is_file().then(|| path.clone())
    }

    fn index(&self) -> Option<usize> {
        let file = self.file.as_deref()?;
        self.files
            .as_ref()?
            .iter()
            .position(|f| folder::same(f, file))
    }

    /// The pictures before and after the current one, round the ends.
    fn neighbours(&self) -> Vec<PathBuf> {
        let (Some(i), Some(files)) = (self.index(), &self.files) else {
            return Vec::new();
        };
        let n = files.len();
        // The last one is read first: the next picture.
        let mut near = vec![files[(i + n - 1) % n].clone(), files[(i + 1) % n].clone()];
        near.dedup();
        near.retain(|p| *p != files[i]);
        near
    }

    /// Keeps the neighbours in memory and nothing else.
    fn read_ahead(&mut self) {
        let mut near = self.neighbours();
        self.trim(&near);
        if !self.loading && self.files.is_some() && !self.bench {
            near.retain(|p| !self.cache.iter().any(|l| l.path == *p));
            LOADER.read_ahead(near);
        }
    }

    /// Drops what is not near.
    fn trim(&mut self, near: &[PathBuf]) {
        let (kept, rest) = std::mem::take(&mut self.cache)
            .into_iter()
            .partition(|l| Some(&l.path) == self.file.as_ref() || near.contains(&l.path));
        self.cache = kept;
        discard(rest);
    }

    fn navigate(&mut self, jump: Jump) {
        let Some(files) = &self.files else {
            if self.file.is_some() {
                self.pending = Some(match (self.pending, jump) {
                    (Some(Jump::By(a)), Jump::By(b)) => Jump::By(a + b),
                    _ => jump,
                });
            }
            return;
        };
        let n = files.len();
        if n == 0 {
            return;
        }
        let target = match (jump, self.index()) {
            (Jump::First, _) => 0,
            (Jump::Last, _) => n - 1,
            (Jump::By(steps), Some(i)) => (i as isize + steps).rem_euclid(n as isize) as usize,
            // The file is gone from the folder.
            (Jump::By(_), None) => 0,
        };
        if self.index() != Some(target) {
            self.go(files[target].clone());
        }
    }

    fn reload(&mut self) {
        let Some(file) = self.file.clone() else {
            return;
        };
        discard(std::mem::take(&mut self.cache));
        if file.is_dir() {
            self.open(file);
        } else {
            LOADER.list_folder(file.clone());
            self.go(file);
        }
    }

    fn receive(&mut self) {
        for ready in LOADER.take() {
            match ready {
                Ready::Picture(loaded) => {
                    let loaded = Arc::new(loaded);
                    self.cache.retain(|l| l.path != loaded.path);
                    self.cache.push(loaded.clone());
                    if self.loading && self.file.as_ref() == Some(&loaded.path) {
                        self.show(loaded);
                    } else {
                        let near = self.neighbours();
                        self.trim(&near);
                    }
                }
                Ready::Folder(of, files) => {
                    // Another folder may have been opened meanwhile.
                    if self.file.as_deref().and_then(Path::parent) != of.parent() {
                        continue;
                    }
                    self.files = Some(files);
                    self.set_title();
                    match self.pending.take() {
                        Some(jump) => self.navigate(jump),
                        None => self.read_ahead(),
                    }
                }
            }
        }
    }

    fn set_title(&self) {
        let mut title = String::new();
        if let Some(name) = self.file.as_deref().and_then(Path::file_name) {
            title.push_str(&name.to_string_lossy());
            if let Some((i, n)) = self.file.as_deref().and_then(|f| self.number(f)) {
                title.push_str(&format!(" [{i}/{n}]"));
            }
            if self.loading {
                title.push_str(" — ");
                title.push_str(t().loading);
            } else if let Some((_, _, size)) = self.picture() {
                let percent = self.percent(size);
                title.push_str(&format!(" — {} × {} — {percent}", size.0, size.1));
            }
            title.push_str(" — ");
        }
        title.push_str("OwlPicture");
        // SAFETY: the window is alive; WM_SETTEXT needs no state.
        unsafe {
            let _ = SetWindowTextW(self.window, &HSTRING::from(title));
        }
        // The same is written over the picture.
        if self.tells(Show::Overlay) || self.overlay.visible() {
            self.invalidate();
        }
    }

    // The view

    fn change_view(&mut self, f: impl FnOnce(&mut View, Size, Size)) {
        let area = self.area();
        if let Some((_, _, size)) = self.picture() {
            f(&mut self.view, size, area);
            self.set_title();
            self.redraw();
        }
    }

    fn zoom(&mut self, factor: f64, at: Option<(f64, f64)>) {
        self.change_view(|v, size, area| {
            v.zoom_by(
                factor,
                at.unwrap_or((area.0 / 2.0, area.1 / 2.0)),
                size,
                area,
            );
        });
    }

    fn rotate(&mut self, right: bool) {
        self.change_view(|v, size, _| v.turn(right, size));
        if self.picture().is_some()
            && let Some(shown) = &self.shown
        {
            let turns = self.turns.entry(shown.path.clone()).or_insert(0);
            *turns = (*turns + if right { 1 } else { 3 }) % 4;
        }
        self.set_title();
    }

    fn scroll_info(&mut self, by: i32) {
        let most = (self.info_height - self.size.1 as i32).max(0);
        self.info_scroll = (self.info_scroll + by).clamp(0, most);
        self.redraw();
    }

    fn wheel(&mut self, delta: i32, mode: usize, at: (i32, i32)) {
        let notches = f64::from(delta) / f64::from(WHEEL_DELTA);
        if self.info && at.0 as f64 >= self.area().0 {
            self.scroll_info((-notches * f64::from(self.px(60))) as i32);
            return;
        }
        let distance = notches * f64::from(self.px(100));
        match self.settings.wheel[mode] {
            Wheel::Zoom => {
                let at = (f64::from(at.0), f64::from(at.1));
                self.zoom(ZOOM_STEP.powf(notches), Some(at));
            }
            Wheel::Navigate => {
                // A turn the other way starts counting anew.
                if self.wheel_rest.signum() == -delta.signum() {
                    self.wheel_rest = 0;
                }
                self.wheel_rest += delta;
                let steps = self.wheel_rest / WHEEL_DELTA as i32;
                self.wheel_rest %= WHEEL_DELTA as i32;
                if steps != 0 {
                    self.navigate(Jump::By(-steps as isize));
                }
            }
            Wheel::ScrollVertical => self.change_view(|v, s, a| v.pan(0.0, distance, s, a)),
            Wheel::ScrollHorizontal => self.change_view(|v, s, a| v.pan(distance, 0.0, s, a)),
            Wheel::Nothing => {}
        }
    }

    // Drawing

    fn paint(&mut self) {
        let mut ps = PAINTSTRUCT::default();
        // SAFETY: called for WM_PAINT; every BeginPaint has its EndPaint.
        // Messages sent meanwhile (WM_ERASEBKGND) do not touch the state.
        unsafe {
            let dc = BeginPaint(self.window, &mut ps);
            if let Some(canvas) = self.draw() {
                let (w, h) = (canvas.w as i32, canvas.h as i32);
                let _ = BitBlt(dc, 0, 0, w, h, Some(canvas.dc), 0, 0, SRCCOPY);
            }
            let _ = EndPaint(self.window, &ps);
        }
        if self.bench && self.shown.is_some() {
            std::process::exit(0);
        }
    }

    fn draw(&mut self) -> Option<&Canvas> {
        let (w, h) = self.size;
        if w == 0 || h == 0 {
            return None;
        }
        let mut canvas = match self.canvas.take() {
            Some(c) if (c.w, c.h) == (w, h) => c,
            _ => Canvas::new(w, h)?,
        };
        if self.under_valid && self.under.len() == w * h {
            canvas.pixels().copy_from_slice(&self.under);
        } else {
            self.draw_picture(&mut canvas);
            self.under_valid =
                self.overlay.visible() || self.toast.is_some() || self.news.is_some();
            if self.under_valid {
                self.under.clear();
                self.under.extend_from_slice(canvas.pixels());
            }
        }
        let mut lift = 0;
        // The note about a new version keeps clear of the information.
        let mut news_lift = 0;
        if self.tells(Show::Overlay) {
            let area = RECT {
                right: self.area().0 as i32,
                bottom: h as i32,
                ..Default::default()
            };
            let (look, font) = (&self.settings.look, self.look_font.0);
            let about = self.about();
            let r = overlay::draw_overlay(&mut canvas, area, self.dpi as i32, look, font, &about);
            if look.position.is_low() {
                lift = r.bottom - r.top;
                news_lift = h as i32 - r.top;
            }
        }
        if self.overlay.visible() {
            let on = (self.info, self.windowed.is_some());
            let ground = self.ground();
            if ground.named {
                news_lift = self.px(54);
            }
            let about = self.about();
            self.overlay
                .draw(&mut canvas, &self.fonts, ground, &self.settings, on, &about);
        }
        if let Some(text) = self.toast {
            let ground = self.ground();
            if ground.named {
                lift = self.px(38);
            }
            overlay::draw_toast(&mut canvas, &self.fonts, ground, lift, text);
        }
        if let Some(version) = self.news {
            let area = RECT {
                right: self.area().0 as i32,
                bottom: h as i32 - news_lift,
                ..Default::default()
            };
            let title = format!("OwlPicture: {}", fill(t().update_found, &[&version]));
            let (dpi, hot) = (self.dpi as i32, self.overlay.hot);
            self.news_parts = overlay::draw_news(
                &mut canvas,
                &self.fonts,
                area,
                dpi,
                &title,
                place::winget_command(),
                hot,
            );
        }
        self.canvas = Some(canvas);
        self.canvas.as_ref()
    }

    fn draw_picture(&mut self, canvas: &mut Canvas) {
        let (w, h) = self.size;
        let area = self.area();
        let background = BACKGROUND | 0xFF00_0000;
        match self.picture() {
            Some((pixels, turn, size)) => render::draw(
                canvas.pixels(),
                w,
                (area.0 as usize, h),
                pixels,
                turn,
                self.view.place(size, area),
                render::Ground {
                    color: background,
                    board: self.settings.backdrop == Backdrop::Checkerboard,
                },
            ),
            None => {
                canvas.pixels().fill(background);
                self.draw_message(canvas, area);
            }
        }
        if self.info {
            self.draw_info(canvas, area.0 as i32);
        }
    }

    /// The spinner with the name of the picture on its way.
    fn draw_spinner(&self, canvas: &mut Canvas, area: Size, since: Instant) {
        let (x, y) = (area.0 as i32 / 2, area.1 as i32 / 2);
        let radius = self.px(22);
        let turn = since.elapsed().as_secs_f32().fract();
        canvas.spinner((x, y), radius, turn, TEXT);
        let file = self.file.as_deref();
        let name = file.map(file_name).unwrap_or_default();
        let number = file.and_then(|f| self.number(f));
        let number = number.map_or(String::new(), |(i, n)| fill(t().number_of, &[&i, &n]));
        let margin = self.px(24);
        let mut r = RECT {
            left: margin,
            top: y + radius + self.px(16),
            right: area.0 as i32 - margin,
            bottom: y + radius + self.px(46),
        };
        for text in [name, number] {
            canvas.text(&text, r, self.fonts.large, DIM, LINE | DT_CENTER);
            r.top += self.px(30);
            r.bottom += self.px(30);
        }
    }

    fn draw_message(&self, canvas: &mut Canvas, area: Size) {
        if let Some(since) = self.spinning {
            self.draw_spinner(canvas, area, since);
            return;
        }
        let text = match self.shown.as_deref() {
            Some(Loaded {
                picture: Err(e),
                path,
                ..
            }) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                format!("{name}\n\n{e}")
            }
            // On its way: usually it is here before a text could be read.
            _ if self.loading => return,
            _ => {
                let keys = first_chord(&self.settings, Action::Open);
                let keys = if keys.is_empty() {
                    keys
                } else {
                    format!(" ({keys})")
                };
                fill(t().welcome, &[&keys])
            }
        };
        let format = DT_CENTER | DT_WORDBREAK;
        let margin = self.px(24);
        let width = (area.0 as i32 - 2 * margin).max(1);
        let high = canvas.text_height(&text, width, self.fonts.large, format);
        let top = ((area.1 as i32 - high) / 2).max(0);
        let r = RECT {
            left: margin,
            top,
            right: margin + width,
            bottom: top + high,
        };
        canvas.text(&text, r, self.fonts.large, DIM, format);
    }

    fn draw_info(&mut self, canvas: &mut Canvas, left: i32) {
        let (right, bottom) = (self.size.0 as i32, self.size.1 as i32);
        let all = RECT {
            left,
            top: 0,
            right,
            bottom,
        };
        canvas.fill(all, PANEL);
        let none: &[Row] = &[];
        let rows = self.shown.as_ref().map_or(none, |s| &s.rows);
        let pad = self.px(12);
        let (x0, x2) = (left + pad, right - pad);
        let x1 = x0 + (x2 - x0) * 2 / 5;
        // Long values without spaces (file names) break anywhere.
        let format = DT_WORDBREAK | DT_EDITCONTROL;
        let mut y = pad - self.info_scroll;
        for (i, (name, value)) in rows.iter().enumerate() {
            let heading = value.is_empty();
            let font = if heading {
                self.fonts.bold
            } else {
                self.fonts.plain
            };
            if heading && i > 0 {
                y += pad;
            }
            let name_right = if heading { x2 } else { x1 - pad / 2 };
            let mut high = canvas.text_height(name, name_right - x0, font, format);
            if !heading {
                high = high.max(canvas.text_height(value, x2 - x1, font, format));
            }
            if y + high > 0 && y < bottom {
                let cell = |left, right| RECT {
                    left,
                    top: y,
                    right,
                    bottom: y + high,
                };
                let color = if heading { TEXT } else { DIM };
                canvas.text(name, cell(x0, name_right), font, color, format);
                if !heading {
                    canvas.text(value, cell(x1, x2), font, TEXT, format);
                }
            }
            y += high + self.px(4);
        }
        self.info_height = y + self.info_scroll + pad;
    }
}

// Commands

/// Does what a key or a menu item asks for. Called without a borrow.
fn perform(window: HWND, action: Action) {
    match action {
        Action::Next => with(|a| a.navigate(Jump::By(1))),
        Action::Previous => with(|a| a.navigate(Jump::By(-1))),
        Action::First => with(|a| a.navigate(Jump::First)),
        Action::Last => with(|a| a.navigate(Jump::Last)),
        Action::RotateRight => with(|a| a.rotate(true)),
        Action::RotateLeft => with(|a| a.rotate(false)),
        Action::ZoomIn => with(|a| a.zoom(ZOOM_STEP, None)),
        Action::ZoomOut => with(|a| a.zoom(1.0 / ZOOM_STEP, None)),
        Action::ZoomFit => with(|a| a.change_view(|v, _, _| *v = View::FIT)),
        Action::ZoomActual => with(|a| {
            a.change_view(|v, size, area| {
                v.zoom_to(1.0, (area.0 / 2.0, area.1 / 2.0), size, area);
            });
        }),
        Action::Info => with(|a| {
            a.info = !a.info;
            a.info_scroll = 0;
            a.set_title();
            a.redraw();
        }),
        Action::Fullscreen => {
            toggle_fullscreen(window);
            Some(())
        }
        Action::Pause => with(App::pause),
        Action::CopyFile => with(|a| a.shown_file())
            .flatten()
            .map(|p| copied(window, clipboard::copy_file(window, &p), t().file_copied)),
        Action::CopyPicture => with(|a| {
            a.picture()
                .map(|(pixels, turn, _)| pixels.levels[0].turned(turn))
        })
        .flatten()
        .map(|p| {
            let done = clipboard::copy_picture(window, &p);
            copied(window, done, t().picture_copied);
        }),
        Action::Open => {
            let from = with(|a| a.file.clone()).flatten();
            choose_file(window, from.as_deref()).and_then(|p| with(|a| a.open(p)))
        }
        Action::Reload => with(App::reload),
        Action::Settings => change_settings(window),
        Action::Close => {
            close(window);
            Some(())
        }
    };
}

/// Does what a click on the note about a new version asks for.
fn answer(window: HWND, part: News) {
    let version = match part {
        News::Ground => return,
        News::Open | News::Never | News::Close => with(App::end_news).flatten(),
    };
    if part == News::Open && version.is_some() {
        match place::winget_command() {
            Some(c) => copied(window, clipboard::copy_text(window, c), t().update_copied),
            None => update::open_page(version),
        }
    }
    with(|a| {
        if part == News::Never {
            a.settings.check_updates = false;
            a.say(t().update_off);
        }
        a.note_updates();
    });
}

/// Tells how copying went. The clipboard sends messages to the window, so
/// this is done outside of a borrow.
fn copied(window: HWND, done: Result<()>, text: &'static str) {
    match done {
        Ok(()) => {
            with(|a| a.say(text));
        }
        Err(e) => message(Some(window), &fill(t().copy_failed, &[&e])),
    }
}

fn look_font(settings: &Settings, dpi: u32) -> Font {
    Font::new(&settings.look.font, settings.look.size, dpi)
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

fn change_settings(window: HWND) -> Option<()> {
    let settings = with(|a| a.settings.clone())?;
    let mut changed = crate::dialog::edit(window, &settings)?;
    if let Err(e) = changed.save() {
        message(Some(window), &fill(t().save_failed, &[&e]));
    }
    with(|a| {
        // These may have changed behind the settings window.
        (changed.checked, changed.told) = (a.settings.checked, a.settings.told);
        a.settings = changed;
        if lang::set(a.settings.language) {
            // The rows of the information panel were written while loading.
            a.reload();
            a.set_title();
        }
        a.look_font = look_font(&a.settings, a.dpi);
        a.redraw();
    })
}

fn close(window: HWND) {
    let state = with(|a| (a.windowed, a.settings.clone()));
    // SAFETY: plain calls on a live window.
    unsafe {
        let mut now = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let known = GetWindowPlacement(window, &mut now).is_ok();
        // Gone from the screen first, the rest is not seen.
        let _ = ShowWindow(window, SW_HIDE);
        if let Some((windowed, settings)) = state
            && known
        {
            let p = windowed.unwrap_or(now);
            let r = p.rcNormalPosition;
            let minimized = p.showCmd == SW_SHOWMINIMIZED.0 as u32;
            let place = Placement {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
                maximized: p.showCmd == SW_SHOWMAXIMIZED.0 as u32
                    || minimized && p.flags.contains(WPF_RESTORETOMAXIMIZED),
            };
            // Not worth a message: the window only opens elsewhere.
            let _ = settings.save_window(place, windowed.is_some());
        }
    }
    // The system frees the memory at once, faster than the program would.
    std::process::exit(0);
}

fn toggle_fullscreen(window: HWND) {
    let Some(windowed) = with(|a| a.windowed.take()) else {
        return;
    };
    // SAFETY: plain calls on a live window; the state is not borrowed while
    // they send messages.
    unsafe {
        if let Some(place) = windowed {
            // The window may have no place for this.
            with(|a| {
                if a.overlay.hot == Hot::Bottom {
                    a.set_hot(Hot::Nothing);
                }
            });
            let style = GetWindowLongPtrW(window, GWL_STYLE);
            SetWindowLongPtrW(window, GWL_STYLE, style | WS_OVERLAPPEDWINDOW.0 as isize);
            let _ = SetWindowPlacement(window, &place);
            let flags = SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED;
            let _ = SetWindowPos(window, None, 0, 0, 0, 0, flags | SWP_NOMOVE | SWP_NOSIZE);
        } else {
            let mut place = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(window, &mut place).is_ok() {
                fill_screen(window, place);
            }
        }
    }
}

/// Shows the window over the whole monitor it is on; `place` is where it
/// returns to.
fn fill_screen(window: HWND, place: WINDOWPLACEMENT) -> bool {
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: as in `toggle_fullscreen`.
    unsafe {
        let on = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        if !GetMonitorInfoW(on, &mut monitor).as_bool() {
            return false;
        }
        with(|a| a.windowed = Some(place));
        let style = GetWindowLongPtrW(window, GWL_STYLE);
        // The rest of the style stays: a window that was first shown without
        // a system menu would never get its icon in the title.
        let frame = (WS_CAPTION | WS_THICKFRAME).0 as isize;
        SetWindowLongPtrW(window, GWL_STYLE, style & !frame);
        let r = monitor.rcMonitor;
        let _ = SetWindowPos(
            window,
            Some(HWND_TOP),
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOOWNERZORDER | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
    }
    true
}

fn show_menu(window: HWND, at: LPARAM) {
    let Some((settings, info, full, moving, paused)) = with(|a| {
        (
            a.settings.clone(),
            a.info,
            a.windowed.is_some(),
            a.player.is_some(),
            a.paused,
        )
    }) else {
        return;
    };
    let actions: Vec<Action> = Action::ALL
        .iter()
        .copied()
        .filter(|a| *a != Action::Pause || moving)
        .collect();
    let items = actions
        .iter()
        .map(|action| {
            use Action::*;
            let leaving = *action == Fullscreen && full;
            menu::Item {
                icon: Some(if leaving {
                    style::FROM_FULLSCREEN
                } else if *action == Pause && paused {
                    style::PLAY
                } else {
                    style::icon(*action)
                }),
                text: match action {
                    Pause if paused => t().resume,
                    Pause => t().pause,
                    _ => action.title(),
                }
                .to_string(),
                keys: first_chord(&settings, *action),
                checked: (*action == Info && info) || leaving,
                apart: matches!(
                    action,
                    RotateRight | ZoomIn | Info | CopyFile | Open | Settings | Close
                ),
            }
        })
        .collect();
    let mut p = point(at);
    if at.0 == -1 {
        // Opened from the keyboard.
        p = POINT { x: 8, y: 8 };
        // SAFETY: a live window and point.
        unsafe {
            let _ = ClientToScreen(window, &mut p);
        }
    }
    with(|a| a.set_hot(Hot::Nothing));
    let chosen = menu::show(window, p, 0, items);
    if let Some(action) = chosen.and_then(|i| actions.get(i)) {
        perform(window, *action);
    }
}

fn choose_file(window: HWND, from: Option<&Path>) -> Option<PathBuf> {
    let masks: Vec<String> = folder::EXTENSIONS
        .iter()
        .map(|e| format!("*.{e}"))
        .collect();
    let filter = format!(
        "{}\0{}\0{}\0*.*\0\0",
        t().pictures,
        masks.join(";"),
        t().all_files
    );
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let dir = from
        .and_then(Path::parent)
        .map(HSTRING::from)
        .unwrap_or_default();
    let mut name = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(name.as_mut_ptr()),
        nMaxFile: name.len() as u32,
        lpstrInitialDir: PCWSTR(dir.as_ptr()),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: the buffers outlive the call; the dialog needs COM.
    let ok = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        GetOpenFileNameW(&mut dialog)
    };
    let end = name.iter().position(|&c| c == 0)?;
    ok.as_bool().then(|| wide_path(&name[..end]))
}

fn wide_path(name: &[u16]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_wide(name))
}

fn dropped(drop: HDROP) -> Option<PathBuf> {
    // SAFETY: the handle comes with WM_DROPFILES and is freed here.
    unsafe {
        let mut name = vec![0u16; DragQueryFileW(drop, 0, None) as usize + 1];
        let n = DragQueryFileW(drop, 0, Some(&mut name)) as usize;
        DragFinish(drop);
        (n > 0).then(|| wide_path(&name[..n]))
    }
}

pub fn message(owner: Option<HWND>, text: &str) {
    // SAFETY: both strings outlive the call.
    unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(text),
            w!("OwlPicture"),
            MB_ICONWARNING,
        );
    }
}

/// The key with the modifiers held now.
pub fn chord_now(key: u16) -> Chord {
    // SAFETY: no arguments to get wrong.
    let held = |k: i32| unsafe { GetKeyState(k) } < 0;
    Chord {
        ctrl: held(0x11),
        shift: held(0x10),
        alt: held(0x12),
        key,
    }
}

/// The virtual key of the button in a WM_XBUTTON* message.
pub fn x_button(wparam: WPARAM) -> u16 {
    if (wparam.0 >> 16) as u16 == XBUTTON1 {
        5
    } else {
        6
    }
}

pub fn point(l: LPARAM) -> POINT {
    POINT {
        x: i32::from(l.0 as i16),
        y: i32::from((l.0 >> 16) as i16),
    }
}

/// Asks for WM_MOUSELEAVE; to be repeated while the mouse moves.
pub fn track_leave(window: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: window,
        dwHoverTime: 0,
    };
    // SAFETY: the structure is live and tells its own size.
    unsafe {
        let _ = TrackMouseEvent(&mut track);
    }
}

/// Starts the action bound to a key; `false` if there is none.
fn press(window: HWND, key: u16, repeated: bool) -> bool {
    if is_modifier(key) {
        return false;
    }
    let chord = chord_now(key);
    let Some((Some(action), has_time)) = with(|a| (a.settings.action(chord), a.has_time())) else {
        return false;
    };
    use Action::*;
    let skip = match action {
        // Holding the key shows every picture that loads soon and passes
        // over the others.
        Next | Previous => has_time,
        ZoomIn | ZoomOut => false,
        _ => true,
    };
    if !(repeated && skip) {
        perform(window, action);
    }
    true
}

extern "system" fn window_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let done = LRESULT(0);
    match msg {
        WM_PAINT => {
            if with(App::paint).is_some() {
                return done;
            }
        }
        // Everything is drawn in WM_PAINT; erasing before it would flicker.
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            with(|a| {
                a.size = (lparam.0 as u16 as usize, (lparam.0 >> 16) as u16 as usize);
                a.scroll_info(0);
                a.set_title();
                a.redraw();
            });
            return done;
        }
        WM_READY => {
            with(App::receive);
            return done;
        }
        WM_CHECKED => {
            with(|a| a.checked(wparam.0 != 0));
            crate::dialog::refresh();
            return done;
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if press(window, wparam.0 as u16, lparam.0 & (1 << 30) != 0) {
                return done;
            }
        }
        // Without this Alt combinations would beep.
        WM_SYSCHAR if wparam.0 != 0x20 => return done,
        WM_MOUSEWHEEL => {
            let mut p = point(lparam);
            // SAFETY: a live window and point.
            unsafe {
                let _ = ScreenToClient(window, &mut p);
            }
            let keys = wparam.0 as u32;
            let mode = if keys & 0x8 != 0 {
                1
            } else if keys & 0x4 != 0 {
                2
            } else {
                0
            };
            let delta = i32::from((wparam.0 >> 16) as i16);
            with(|a| a.wheel(delta, mode, (p.x, p.y)));
            return done;
        }
        WM_MOUSEHWHEEL => {
            let delta = f64::from((wparam.0 >> 16) as i16) / f64::from(WHEEL_DELTA);
            with(|a| {
                let distance = -delta * f64::from(a.px(100));
                a.change_view(|v, s, area| v.pan(distance, 0.0, s, area));
            });
            return done;
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let p = point(lparam);
            // Two quick clicks on a button are two clicks.
            let free = with(|a| {
                let hot = a.hit(p);
                hot.action().is_none() && !hot.is_button()
            }) == Some(true);
            if msg == WM_LBUTTONDBLCLK && free {
                press(window, DOUBLE_CLICK, false);
                return done;
            }
            with(|a| a.mouse_down(p));
            // SAFETY: a live window of this thread.
            unsafe { SetCapture(window) };
            return done;
        }
        WM_MOUSEMOVE => {
            with(|a| a.mouse_move(point(lparam)));
            track_leave(window);
            return done;
        }
        WM_MOUSELEAVE => {
            with(|a| a.set_hot(Hot::Nothing));
            return done;
        }
        WM_LBUTTONUP => {
            let clicked = with(|a| a.mouse_up(point(lparam))).flatten();
            // SAFETY: no arguments.
            unsafe {
                let _ = ReleaseCapture();
            }
            match clicked {
                Some(Hot::News(part)) => answer(window, part),
                Some(hot) => {
                    if let Some(action) = hot.action() {
                        perform(window, action);
                    }
                }
                None => {}
            }
            return done;
        }
        WM_CAPTURECHANGED => {
            with(|a| a.press = None);
            return done;
        }
        WM_TIMER if wparam.0 == FADE_TIMER => {
            with(App::fade);
            return done;
        }
        WM_TIMER if wparam.0 == FRAME_TIMER => {
            with(App::next_frame);
            return done;
        }
        WM_TIMER if wparam.0 == WAIT_TIMER => {
            with(App::spin);
            return done;
        }
        WM_TIMER if wparam.0 == UPDATE_TIMER => {
            // SAFETY: a timer of this window.
            unsafe {
                let _ = KillTimer(Some(window), UPDATE_TIMER);
            }
            if with(|a| a.settings.check_updates) == Some(true) {
                update::check(window, true);
            }
            return done;
        }
        WM_TIMER if wparam.0 == TOAST_TIMER => {
            with(App::end_toast);
            return done;
        }
        // Another program came to the front: Windows sends 0 here.
        WM_ACTIVATE if wparam.0 & 0xFFFF == 0 => menu::cancel(),
        WM_MBUTTONDOWN => {
            press(window, 4, false);
            return done;
        }
        WM_XBUTTONDOWN => {
            press(window, x_button(wparam), false);
            return LRESULT(1);
        }
        WM_CONTEXTMENU => {
            show_menu(window, lparam);
            return done;
        }
        WM_DROPFILES => {
            if let Some(p) = dropped(HDROP(wparam.0 as *mut _)) {
                with(|a| a.open(p));
            }
            return done;
        }
        WM_DPICHANGED => {
            with(|a| {
                a.dpi = wparam.0 as u16 as u32;
                a.fonts = Fonts::new(a.dpi);
                a.look_font = look_font(&a.settings, a.dpi);
            });
            // SAFETY: the message carries a pointer to the suggested place.
            unsafe {
                let r = *(lparam.0 as *const RECT);
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                let _ = SetWindowPos(window, None, r.left, r.top, w, h, flags);
            }
            return done;
        }
        WM_CLOSE | WM_ENDSESSION => {
            if msg == WM_CLOSE || wparam.0 != 0 {
                close(window);
            }
            return done;
        }
        _ => {}
    }
    // SAFETY: the message as it came.
    unsafe { DefWindowProcW(window, msg, wparam, lparam) }
}

pub fn run(path: Option<PathBuf>, bench: bool, settings: Settings) -> Result<()> {
    // SAFETY: the class and the window belong to this thread; the strings
    // and structures outlive the calls.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            // The icon's number in assets/owlpicture.rc.
            hIcon: LoadIconW(Some(instance), PCWSTR(std::ptr::without_provenance(1)))
                .unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("OwlPicture"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let (x, y) = (CW_USEDEFAULT, CW_USEDEFAULT);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class.lpszClassName,
            w!("OwlPicture"),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            x,
            y,
            None,
            None,
            Some(instance),
            None,
        )?;
        style::dark_frame(window);
        DragAcceptFiles(window, true);
        let dpi = GetDpiForWindow(window);
        let place = settings.placement.filter(|_| settings.remember_placement);
        let fullscreen = settings.fullscreen && settings.remember_fullscreen;
        let look_font = look_font(&settings, dpi);
        let look_for_updates =
            settings.check_updates && update::is_due(update::now(), settings.checked);
        let mut app = App {
            window,
            settings,
            size: (0, 0),
            dpi,
            fonts: Fonts::new(dpi),
            look_font,
            canvas: None,
            under: Vec::new(),
            under_valid: false,
            overlay: Overlay::default(),
            file: None,
            loading: false,
            asked: Instant::now(),
            spinning: None,
            shown: None,
            player: None,
            frame: None,
            due: Instant::now(),
            paused: false,
            toast: None,
            news: None,
            news_parts: Vec::new(),
            cache: Vec::new(),
            files: None,
            pending: None,
            turns: HashMap::new(),
            view: View::FIT,
            info: false,
            info_scroll: 0,
            info_height: 0,
            press: None,
            wheel_rest: 0,
            windowed: None,
            bench,
        };
        match path {
            // `main` has asked for it already.
            Some(p) if !p.is_dir() => {
                app.file = Some(p.clone());
                app.wait();
                app.set_title();
                LOADER.list_folder(p);
            }
            Some(p) => app.open(p),
            None => {}
        }
        APP.with(|a| *a.borrow_mut() = Some(app));
        LOADER.set_window(window);

        let mut start = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        GetWindowPlacement(window, &mut start)?;
        let mut show = SW_SHOWNORMAL;
        if let Some(p) = place {
            start.rcNormalPosition = RECT {
                left: p.left,
                top: p.top,
                right: p.right,
                bottom: p.bottom,
            };
            if p.maximized {
                show = SW_SHOWMAXIMIZED;
            }
        }
        if fullscreen {
            // On the right monitor first, still unseen.
            start.showCmd = SW_HIDE.0 as u32;
            SetWindowPlacement(window, &start)?;
        }
        start.showCmd = show.0 as u32;
        if !fullscreen || !fill_screen(window, start) {
            SetWindowPlacement(window, &start)?;
        }

        if !bench && look_for_updates {
            SetTimer(Some(window), UPDATE_TIMER, 3000, None);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            // No text is typed in this window: TranslateMessage is not needed.
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
