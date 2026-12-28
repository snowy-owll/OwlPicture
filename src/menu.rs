//! A popup menu drawn by the program: Windows' own cannot be dark or hold
//! icons in the same style.

use std::cell::RefCell;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::app::point;
use crate::canvas::{Canvas, Fonts, Icon, LINE as ONE_LINE};
use crate::style::{self, inside};

#[derive(Debug, Clone)]
pub struct Item {
    pub icon: Option<Icon>,
    pub text: String,
    /// The key combination, shown at the right.
    pub keys: String,
    pub checked: bool,
    /// A line above the item.
    pub apart: bool,
}

struct Menu {
    window: HWND,
    items: Vec<Item>,
    rows: Vec<RECT>,
    /// The height of all rows, and how far they are scrolled.
    content: i32,
    scroll: i32,
    canvas: Canvas,
    fonts: Fonts,
    dpi: i32,
    hot: Option<usize>,
    /// Whether `hot` was chosen from the keyboard.
    by_key: bool,
    /// A button pressed on the menu; its release chooses.
    pressed: bool,
    /// The outcome once the menu is to close.
    done: Option<Option<usize>>,
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Menu) -> R) -> Option<R> {
    MENU.with(|m| m.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Closes the menu, if one is open, without a choice.
pub fn cancel() {
    with(|m| m.finish(None));
}

impl Menu {
    fn finish(&mut self, choice: Option<usize>) {
        self.done.get_or_insert(choice);
        // The loop is to look at `done` even if nothing else happens.
        // SAFETY: a message without pointers.
        unsafe {
            let _ = PostMessageW(Some(self.window), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }

    fn at(&self, p: POINT) -> Option<usize> {
        let p = POINT {
            y: p.y + self.scroll,
            ..p
        };
        let seen = (self.scroll..self.scroll + self.canvas.h as i32).contains(&p.y);
        let mut rows = self.rows.iter();
        rows.position(|r| seen && inside(r, p))
    }

    fn scroll_to(&mut self, to: i32) {
        let to = to.clamp(0, (self.content - self.canvas.h as i32).max(0));
        if self.scroll != to {
            self.scroll = to;
            self.redraw();
        }
    }

    fn redraw(&self) {
        // SAFETY: the window is alive while the state is.
        unsafe {
            let _ = InvalidateRect(Some(self.window), None, false);
        }
    }

    /// Chooses a row from the keyboard and brings it into sight.
    fn go(&mut self, i: usize) {
        self.set_hot(Some(i));
        let edge = self.rows[0].top;
        let (r, high) = (self.rows[i], self.canvas.h as i32);
        let low = (r.bottom + edge - high).max(0);
        self.scroll_to(self.scroll.clamp(low, (r.top - edge).max(low)));
    }

    /// The next item whose name starts with this key's letter or digit.
    fn go_to_letter(&mut self, key: u16) {
        let n = self.items.len();
        let first = self.hot.map_or(0, |i| i + 1);
        let fits = |i: &usize| {
            let c = self.items[*i].text.chars().next();
            c.is_some_and(|c| u32::from(c.to_ascii_uppercase()) == u32::from(key))
        };
        if let Some(i) = (first..first + n).map(|i| i % n).find(fits) {
            self.go(i);
        }
    }

    fn set_hot(&mut self, hot: Option<usize>) {
        if self.hot != hot {
            self.hot = hot;
            self.redraw();
        }
    }

    fn key(&mut self, key: u16) {
        let n = self.items.len();
        self.by_key = true;
        match key {
            0x26 => self.go(self.hot.map_or(n - 1, |i| (i + n - 1) % n)),
            0x28 => self.go(self.hot.map_or(0, |i| (i + 1) % n)),
            0x21 => self.go(self.hot.map_or(0, |i| i.saturating_sub(10))),
            0x22 => self.go(self.hot.map_or(0, |i| (i + 10).min(n - 1))),
            0x24 => self.go(0),
            0x23 => self.go(n - 1),
            0x30..=0x39 | 0x41..=0x5A => self.go_to_letter(key),
            0x0D | 0x20 => {
                if self.hot.is_some() {
                    self.finish(self.hot);
                }
            }
            0x1B | 0x12 | 0x5D | 0x73 => self.finish(None),
            _ => {}
        }
    }

    fn draw(&mut self) {
        let px = |v: i32| v * self.dpi / 96;
        let (w, h) = (self.canvas.w as i32, self.canvas.h as i32);
        let all = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        self.canvas.fill(all, style::PANEL);
        let up = |r: &RECT| RECT {
            top: r.top - self.scroll,
            bottom: r.bottom - self.scroll,
            ..*r
        };
        for (i, (item, r)) in self.items.iter().zip(&self.rows).enumerate() {
            let r = &up(r);
            if r.bottom < 0 || r.top > h {
                continue;
            }
            if item.apart && i > 0 {
                let y = (up(&self.rows[i - 1]).bottom + r.top) / 2;
                let line = RECT {
                    left: px(12),
                    top: y,
                    right: w - px(12),
                    bottom: y + 1,
                };
                self.canvas.fill(line, style::LINE);
            }
            if self.hot == Some(i) {
                self.canvas.round(*r, px(5), style::HOVER, 1.0);
            }
            let icon = RECT {
                left: r.left + px(6),
                right: r.left + px(32),
                ..*r
            };
            let sign = item.icon.or(item.checked.then_some(style::CHECK));
            if let Some(sign) = sign {
                let color = if item.checked {
                    style::ACCENT_TEXT
                } else {
                    style::TEXT
                };
                self.canvas.icon(sign, icon, &self.fonts, false, color);
            }
            let mut text = RECT {
                left: r.left + px(42),
                right: r.right - px(12),
                ..*r
            };
            let body = self.fonts.body;
            self.canvas
                .text(&item.text, text, body, style::TEXT, ONE_LINE);
            text.right -= if item.checked && item.icon.is_some() {
                px(24)
            } else {
                0
            };
            self.canvas
                .text(&item.keys, text, body, style::DIM, ONE_LINE | DT_RIGHT);
            if item.checked && item.icon.is_some() {
                let mark = RECT {
                    left: r.right - px(32),
                    right: r.right - px(8),
                    ..*r
                };
                self.canvas
                    .icon(style::CHECK, mark, &self.fonts, false, style::ACCENT_TEXT);
            }
        }
        if self.content > h {
            let long = (h * h / self.content).max(px(30));
            let top = (h - long) * self.scroll / (self.content - h);
            let bar = RECT {
                left: w - px(6),
                top: top + px(3),
                right: w - px(2),
                bottom: top + long - px(3),
            };
            self.canvas.round(bar, px(2), 0x808080, 1.0);
        }
    }
}

extern "system" fn menu_proc(window: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            // SAFETY: as every WM_PAINT handler.
            unsafe {
                let dc = BeginPaint(window, &mut ps);
                with(|m| {
                    m.draw();
                    let (w, h) = (m.canvas.w as i32, m.canvas.h as i32);
                    let _ = BitBlt(dc, 0, 0, w, h, Some(m.canvas.dc), 0, 0, SRCCOPY);
                });
                let _ = EndPaint(window, &ps);
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        // The keyboard stays with the window the menu belongs to.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            with(|m| {
                let at = m.at(point(lparam));
                // The mouse beside the menu does not undo a choice by key.
                if at.is_some() || !m.by_key {
                    m.by_key = false;
                    m.set_hot(at);
                }
            });
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            with(|m| {
                let p = point(lparam);
                let (w, h) = (m.canvas.w as i32, m.canvas.h as i32);
                if (0..w).contains(&p.x) && (0..h).contains(&p.y) {
                    m.pressed = true;
                } else {
                    m.finish(None);
                }
            });
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            with(|m| {
                let at = m.at(point(lparam));
                if m.pressed && at.is_some() {
                    m.finish(at);
                }
                m.pressed = false;
            });
        }
        WM_CAPTURECHANGED => cancel(),
        // SAFETY: the message as it came.
        _ => return unsafe { DefWindowProcW(window, msg, wparam, lparam) },
    }
    LRESULT(0)
}

/// Shows a menu and waits for a choice. `at` is its corner on the screen;
/// it goes to the other side where there is no room. A list opened under a
/// control as wide as `least_width` scrolls when it is long.
pub fn show(owner: HWND, at: POINT, least_width: i32, items: Vec<Item>) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    // SAFETY: the window belongs to this thread and is destroyed below; the
    // state is not borrowed during calls that send messages.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        // A second registration fails and changes nothing.
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(menu_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).ok()?,
            lpszClassName: w!("OwlPictureMenu"),
            ..Default::default()
        });
        let dpi = GetDpiForWindow(owner) as i32;
        let px = |v: i32| v * dpi / 96;
        let fonts = Fonts::new(dpi as u32);
        let measure = Canvas::new(1, 1)?;
        let width = |i: &Item| {
            let gap = if i.keys.is_empty() { 0 } else { px(40) };
            let mark = if i.checked && i.icon.is_some() {
                px(24)
            } else {
                0
            };
            let texts =
                measure.text_width(&i.text, fonts.body) + measure.text_width(&i.keys, fonts.body);
            texts + gap + mark + px(42 + 12 + 10)
        };
        let w = items.iter().map(width).max().unwrap_or(0).max(least_width);
        let (edge, row) = (px(5), px(32));
        let mut y = edge;
        let mut rows = Vec::new();
        for (i, item) in items.iter().enumerate() {
            if item.apart && i > 0 {
                y += px(9);
            }
            rows.push(RECT {
                left: edge,
                top: y,
                right: w - edge,
                bottom: y + row,
            });
            y += row;
        }
        let content = y + edge;

        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut monitor);
        let room = monitor.rcMonitor;
        let most = if least_width > 0 { px(400) } else { i32::MAX };
        let h = content.min(most).min(room.bottom - room.top);
        let fit = |at: i32, len: i32, low: i32, high: i32| {
            let start = if at + len > high { at - len } else { at };
            start.clamp(low, (high - len).max(low))
        };
        let (x, y) = (
            fit(at.x, w, room.left, room.right),
            fit(at.y, h, room.top, room.bottom),
        );
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("OwlPictureMenu"),
            None,
            WS_POPUP,
            x,
            y,
            w,
            h,
            Some(owner),
            None,
            Some(instance),
            None,
        )
        .ok()?;
        style::round_corners(window);
        let checked = items.iter().position(|i| i.checked);
        let middle = checked.map_or(0, |i| (rows[i].top + rows[i].bottom - h) / 2);
        let menu = Menu {
            content,
            scroll: middle.clamp(0, content - h),
            window,
            hot: None,
            by_key: false,
            items,
            rows,
            canvas: Canvas::new(w as usize, h as usize)?,
            fonts,
            dpi,
            pressed: false,
            done: None,
        };
        MENU.with(|m| *m.borrow_mut() = Some(menu));
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        SetCapture(window);

        let mut msg = MSG::default();
        while with(|m| m.done.is_none()) == Some(true) && GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            match msg.message {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    with(|m| m.key(msg.wParam.0 as u16));
                }
                WM_MOUSEWHEEL => {
                    let notches = i32::from((msg.wParam.0 >> 16) as i16) / WHEEL_DELTA as i32;
                    with(|m| {
                        // Another row is under the mouse now.
                        m.by_key = false;
                        m.set_hot(None);
                        m.scroll_to(m.scroll - notches * 96 * m.dpi / 96);
                    });
                }
                WM_KEYUP | WM_SYSKEYUP => {}
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
        let menu = MENU.with(|m| m.borrow_mut().take());
        let _ = ReleaseCapture();
        let _ = DestroyWindow(window);
        menu?.done?
    }
}
