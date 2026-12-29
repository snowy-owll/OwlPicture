//! The settings and their file, `OwlPicture.ini`: next to the program when
//! it can be written there, otherwise in `%APPDATA%\OwlPicture`.
//!
//! Only the changed values are replaced in the file, so comments, unknown
//! keys and mistyped values survive a save.

use std::io;
use std::path::{Path, PathBuf};

use crate::keys::{Action, Chord, list_text, parse_list};
use crate::lang::t;
use crate::place;
use crate::update::Version;

const FILE: &str = "OwlPicture.ini";

const HEADER: &str = "\
; OwlPicture settings.
;
; [interface] language: system, en, ru
; [wheel] what the mouse wheel does alone and with Ctrl or Shift held:
;   zoom, navigate, scroll-vertical, scroll-horizontal, none
; [keys]  combinations separated by commas, for example: Right, Ctrl+N, MouseForward
;   An empty value turns the action's keys off. Without a line the default applies.
; [picture] transparent: what is seen through transparent pictures:
;   checkerboard, window (its own colour)
; [window] remember-placement, remember-fullscreen: yes or no
; [info] show: the name, size and so on of the picture over it:
;     bar (at the bottom under the mouse), overlay (always), none
;   only-fullscreen: yes or no
; [updates] check: look for a new version once a day, yes or no
; [overlay] position: top-left, top, top-right, bottom-left, bottom, bottom-right
;   font: a name; size: in points; color, background: #RRGGBB
;   transparency: of the background, from 0 to 100
";

/// Values chosen from a list, each with its name in the file. The titles
/// come from the given field of the texts.
macro_rules! choices {
    ($(#[$doc:meta])* $name:ident $texts:ident { $($id:ident $key:literal;)* }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($id),* }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$id),*];

            pub fn key(self) -> &'static str {
                match self { $($name::$id => $key),* }
            }

            pub fn title(self) -> &'static str {
                (t().$texts)(self)
            }

            fn parse(text: &str) -> Option<$name> {
                let mut all = $name::ALL.iter();
                all.find(|v| text.eq_ignore_ascii_case(v.key())).copied()
            }
        }
    };
}

choices! {
    Wheel wheel {
        Zoom "zoom";
        Navigate "navigate";
        ScrollVertical "scroll-vertical";
        ScrollHorizontal "scroll-horizontal";
        Nothing "none";
    }
}

choices! {
    /// What is seen through transparent pictures.
    Backdrop backdrop {
        Checkerboard "checkerboard";
        Window "window";
    }
}

choices! {
    /// How the name, size and so on of the picture are shown over it.
    Show show_as {
        Bar "bar";
        Overlay "overlay";
        Nothing "none";
    }
}

choices! {
    Position place {
        TopLeft "top-left";
        Top "top";
        TopRight "top-right";
        BottomLeft "bottom-left";
        Bottom "bottom";
        BottomRight "bottom-right";
    }
}

choices! {
    /// Of the interface.
    Language language_name {
        System "system";
        English "en";
        Russian "ru";
    }
}

impl Position {
    pub fn is_low(self) -> bool {
        use Position::*;
        matches!(self, BottomLeft | Bottom | BottomRight)
    }
}

/// What the overlay looks like. Colours are 0xRRGGBB.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub position: Position,
    pub font: String,
    /// In points.
    pub size: i32,
    pub color: u32,
    pub background: u32,
    /// Of the background, in percent: 100 is none at all.
    pub transparency: i32,
}

pub const FONT_SIZES: std::ops::RangeInclusive<i32> = 6..=72;

impl Default for Look {
    fn default() -> Look {
        Look {
            position: Position::TopLeft,
            font: "Segoe UI".to_string(),
            size: 11,
            color: 0xFFFFFF,
            background: 0x000000,
            transparency: 40,
        }
    }
}

impl Look {
    fn parse(text: &str) -> Look {
        let value = |key: &str| get(text, "overlay", key).filter(|v| !v.is_empty());
        let number = |key: &str| value(key).and_then(|v| v.parse::<i32>().ok());
        let color = |key: &str| value(key).and_then(parse_color);
        let usual = Look::default();
        Look {
            position: value("position")
                .and_then(Position::parse)
                .unwrap_or(usual.position),
            font: value("font").map_or(usual.font, str::to_string),
            size: number("size")
                .filter(|n| FONT_SIZES.contains(n))
                .unwrap_or(usual.size),
            color: color("color").unwrap_or(usual.color),
            background: color("background").unwrap_or(usual.background),
            transparency: number("transparency")
                .filter(|n| (0..=100).contains(n))
                .unwrap_or(usual.transparency),
        }
    }
}

fn parse_color(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    let right = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    right.then(|| u32::from_str_radix(digits, 16).ok())?
}

pub fn color_text(color: u32) -> String {
    format!("#{color:06X}")
}

/// The window's place in its restored state, in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub maximized: bool,
}

impl Placement {
    fn parse(text: &str) -> Option<Placement> {
        let n: Vec<i32> = text
            .split_whitespace()
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        let &[left, top, right, bottom, maximized] = n.as_slice() else {
            return None;
        };
        let sane = |a: i32, b: i32| b.checked_sub(a).is_some_and(|d| d >= 100);
        (sane(left, right) && sane(top, bottom)).then_some(Placement {
            left,
            top,
            right,
            bottom,
            maximized: maximized != 0,
        })
    }

    fn text(self) -> String {
        format!(
            "{} {} {} {} {}",
            self.left,
            self.top,
            self.right,
            self.bottom,
            i32::from(self.maximized)
        )
    }
}

/// The modifiers `Settings::wheel` is indexed by, as the file names them.
const WHEEL_MODES: [&str; 3] = ["plain", "ctrl", "shift"];

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub language: Language,
    pub backdrop: Backdrop,
    /// Alone, with Ctrl, with Shift.
    pub wheel: [Wheel; 3],
    /// In the order of `Action::ALL`.
    chords: Vec<Vec<Chord>>,
    /// Whether the window opens where it was closed, and in full screen if
    /// it was closed so.
    pub remember_placement: bool,
    pub remember_fullscreen: bool,
    pub show: Show,
    /// Whether that is for the full screen only: a window has its title.
    pub only_fullscreen: bool,
    pub look: Look,
    /// Whether to look for a new version once a day.
    pub check_updates: bool,
    /// When that was done last, in seconds since 1970.
    pub checked: u64,
    /// The version the user has been told about and need not be again.
    pub told: Option<Version>,
    /// How the window was closed last time.
    pub placement: Option<Placement>,
    pub fullscreen: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            language: Language::System,
            backdrop: Backdrop::Checkerboard,
            wheel: [Wheel::Zoom, Wheel::Navigate, Wheel::ScrollHorizontal],
            chords: Action::ALL.iter().map(|a| a.default_chords()).collect(),
            remember_placement: true,
            remember_fullscreen: true,
            show: Show::Bar,
            only_fullscreen: true,
            look: Look::default(),
            check_updates: true,
            checked: 0,
            told: None,
            placement: None,
            fullscreen: false,
        }
    }
}

impl Settings {
    fn parse(text: &str) -> Settings {
        let mut out = Settings::default();
        out.language = get(text, "interface", "language")
            .and_then(Language::parse)
            .unwrap_or(out.language);
        out.backdrop = get(text, "picture", "transparent")
            .and_then(Backdrop::parse)
            .unwrap_or(out.backdrop);
        for (i, key) in WHEEL_MODES.iter().enumerate() {
            if let Some(w) = get(text, "wheel", key).and_then(Wheel::parse) {
                out.wheel[i] = w;
            }
        }
        let written: Vec<Option<Vec<Chord>>> = Action::ALL
            .iter()
            .map(|a| {
                let value = get(text, "keys", a.key())?;
                let chords = parse_list(value);
                // Nothing but typing errors: better the default than no keys.
                (value.is_empty() || !chords.is_empty()).then_some(chords)
            })
            .collect();
        // A combination written for one action is taken from another's defaults.
        let taken: Vec<Chord> = written.iter().flatten().flatten().copied().collect();
        for (chords, written) in out.chords.iter_mut().zip(written) {
            match written {
                Some(w) => *chords = w,
                None => chords.retain(|c| !taken.contains(c)),
            }
        }
        let flag = |key: &str| get(text, "window", key).and_then(parse_flag);
        out.remember_placement = flag("remember-placement").unwrap_or(true);
        out.remember_fullscreen = flag("remember-fullscreen").unwrap_or(true);
        out.placement = get(text, "window", "placement").and_then(Placement::parse);
        out.fullscreen = flag("fullscreen").unwrap_or(false);
        out.show = get(text, "info", "show")
            .and_then(Show::parse)
            .unwrap_or(out.show);
        out.only_fullscreen = get(text, "info", "only-fullscreen")
            .and_then(parse_flag)
            .unwrap_or(true);
        out.look = Look::parse(text);
        let updates = |key: &str| get(text, "updates", key);
        out.check_updates = updates("check").and_then(parse_flag).unwrap_or(true);
        out.checked = updates("checked").and_then(|v| v.parse().ok()).unwrap_or(0);
        out.told = updates("told").and_then(Version::parse);
        out
    }

    pub fn action(&self, chord: Chord) -> Option<Action> {
        let i = self.chords.iter().position(|c| c.contains(&chord))?;
        Some(Action::ALL[i])
    }

    pub fn chords(&self, action: Action) -> &[Chord] {
        &self.chords[action as usize]
    }

    /// Takes away the action's combination with this number.
    pub fn unbind(&mut self, action: Action, number: usize) {
        let chords = &mut self.chords[action as usize];
        if number < chords.len() {
            chords.remove(number);
        }
    }

    /// Binds `chord` to `action` and returns the action that had it before.
    pub fn bind(&mut self, action: Action, chord: Chord) -> Option<Action> {
        let before = self.action(chord).filter(|a| *a != action);
        for chords in &mut self.chords {
            chords.retain(|c| *c != chord);
        }
        self.chords[action as usize].push(chord);
        before
    }

    /// Everything but the program's own notes as after installation.
    pub fn reset(&mut self) {
        *self = Settings {
            placement: self.placement,
            fullscreen: self.fullscreen,
            checked: self.checked,
            told: self.told,
            ..Settings::default()
        };
    }

    /// Writes what the settings window changes; returns the file's path.
    pub fn save(&self) -> io::Result<PathBuf> {
        let mut values = vec![("interface", "language", self.language.key().to_string())];
        let backdrop = self.backdrop.key().to_string();
        values.push(("picture", "transparent", backdrop));
        for (key, wheel) in WHEEL_MODES.iter().zip(self.wheel) {
            values.push(("wheel", *key, wheel.key().to_string()));
        }
        for action in Action::ALL {
            values.push(("keys", action.key(), list_text(self.chords(*action))));
        }
        for (key, on) in [
            ("remember-placement", self.remember_placement),
            ("remember-fullscreen", self.remember_fullscreen),
        ] {
            values.push(("window", key, flag_text(on)));
        }
        values.push(("info", "show", self.show.key().to_string()));
        values.push(("info", "only-fullscreen", flag_text(self.only_fullscreen)));
        let look = &self.look;
        for (key, value) in [
            ("position", look.position.key().to_string()),
            ("font", look.font.clone()),
            ("size", look.size.to_string()),
            ("color", color_text(look.color)),
            ("background", color_text(look.background)),
            ("transparency", look.transparency.to_string()),
        ] {
            values.push(("overlay", key, value));
        }
        values.push(("updates", "check", flag_text(self.check_updates)));
        store(&values)
    }

    /// Writes what is known about new versions.
    pub fn save_updates(&self) -> io::Result<()> {
        let mut values = vec![
            ("updates", "check", flag_text(self.check_updates)),
            ("updates", "checked", self.checked.to_string()),
        ];
        values.extend(self.told.map(|v| ("updates", "told", v.to_string())));
        store(&values).map(|_| ())
    }

    /// Writes how the window is being closed, as far as that is to be
    /// remembered and has changed.
    pub fn save_window(&self, placement: Placement, fullscreen: bool) -> io::Result<()> {
        let mut values = Vec::new();
        if self.remember_placement && self.placement != Some(placement) {
            values.push(("window", "placement", placement.text()));
        }
        if self.remember_fullscreen && self.fullscreen != fullscreen {
            values.push(("window", "fullscreen", flag_text(fullscreen)));
        }
        if !values.is_empty() {
            store(&values)?;
        }
        Ok(())
    }
}

fn parse_flag(text: &str) -> Option<bool> {
    match text.to_ascii_lowercase().as_str() {
        "yes" | "true" | "on" | "1" => Some(true),
        "no" | "false" | "off" | "0" => Some(false),
        _ => None,
    }
}

fn flag_text(on: bool) -> String {
    if on { "yes" } else { "no" }.to_string()
}

pub fn load() -> Settings {
    current(beside().as_deref(), roaming().as_deref())
        .and_then(|p| read(&p).ok())
        .map_or_else(Settings::default, |text| Settings::parse(&text))
}

/// The file the settings are read from now, if there is one.
pub fn path() -> Option<PathBuf> {
    current(beside().as_deref(), roaming().as_deref())
}

/// Not for a program put in its place by the installer: its folder is only for
/// what the installer brings.
fn beside() -> Option<PathBuf> {
    if place::is_installed() {
        return None;
    }
    Some(place::program()?.with_file_name(FILE))
}

fn roaming() -> Option<PathBuf> {
    let dir = std::env::var_os("APPDATA").filter(|d| !d.is_empty())?;
    Some(Path::new(&dir).join("OwlPicture").join(FILE))
}

/// The user's own file wins over one beside the program that only an
/// administrator can change; that one then holds the defaults.
fn current(beside: Option<&Path>, roaming: Option<&Path>) -> Option<PathBuf> {
    let beside = beside.filter(|p| p.is_file());
    let writable = |p: &&Path| std::fs::OpenOptions::new().write(true).open(p).is_ok();
    beside
        .filter(writable)
        .or(roaming.filter(|p| p.is_file()))
        .or(beside)
        .map(Path::to_path_buf)
}

fn read(path: &Path) -> io::Result<String> {
    let text = std::fs::read_to_string(path)?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

fn store(values: &[(&str, &str, String)]) -> io::Result<PathBuf> {
    store_in(beside().as_deref(), roaming().as_deref(), values)
}

/// Changes `values` in the current file. Where to write is found out by
/// writing: folder permissions say too little on Windows.
fn store_in(
    beside: Option<&Path>,
    roaming: Option<&Path>,
    values: &[(&str, &str, String)],
) -> io::Result<PathBuf> {
    // A file that is there but cannot be read is not overwritten.
    let mut text = match current(beside, roaming) {
        Some(p) => read(&p)?,
        None => HEADER.replace('\n', "\r\n"),
    };
    for (section, key, value) in values {
        text = set(&text, section, key, value);
    }
    if let Some(p) = beside
        && std::fs::write(p, &text).is_ok()
    {
        return Ok(p.to_path_buf());
    }
    let p = roaming.ok_or_else(|| io::Error::other("APPDATA is not set"))?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(p, &text)?;
    Ok(p.to_path_buf())
}

fn section_name(line: &str) -> Option<&str> {
    Some(line.trim().strip_prefix('[')?.strip_suffix(']')?.trim())
}

fn key_value(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with([';', '#']) {
        return None;
    }
    let (k, v) = line.split_once('=')?;
    Some((k.trim(), v.trim()))
}

fn get<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    for line in text.lines() {
        if let Some(name) = section_name(line) {
            inside = name.eq_ignore_ascii_case(section);
        } else if inside
            && let Some((k, v)) = key_value(line)
            && k.eq_ignore_ascii_case(key)
        {
            return Some(v);
        }
    }
    None
}

/// `text` with one value replaced or added; the rest stays as it is.
fn set(text: &str, section: &str, key: &str, value: &str) -> String {
    let new = format!("{key} = {value}");
    let mut lines: Vec<&str> = text.lines().collect();
    let mut inside = false;
    // Where a new line goes: after the last filled line of the section.
    let mut end = None;
    let mut found = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(name) = section_name(line) {
            inside = name.eq_ignore_ascii_case(section);
        } else if inside && key_value(line).is_some_and(|(k, _)| k.eq_ignore_ascii_case(key)) {
            found = Some(i);
            break;
        }
        if inside && !line.trim().is_empty() {
            end = Some(i + 1);
        }
    }
    let head = format!("[{section}]");
    match (found, end) {
        (Some(i), _) => lines[i] = &new,
        (None, Some(i)) => lines.insert(i, &new),
        (None, None) => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push("");
            }
            lines.push(&head);
            lines.push(&new);
        }
    }
    let mut out = lines.join("\r\n");
    out.push_str("\r\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).unwrap()
    }

    #[test]
    fn missing_and_wrong_values_fall_back() {
        assert_eq!(Settings::parse(""), Settings::default());
        let s = Settings::parse("[wheel]\nplain = spin\n[keys]\nnext = Foo, Bar\n");
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn values_are_read() {
        let s = Settings::parse(
            "[picture]\ntransparent = Window\n[updates]\ncheck = no\nchecked = 77\ntold = 1.2.3\n[interface]\nlanguage = RU\n[Wheel]\nPlain = Navigate\nctrl=none\n; next = Q\n[keys]\nnext = N, Escape\nclose=\nfirst = R\n",
        );
        assert_eq!(s.language, Language::Russian);
        assert_eq!(s.backdrop, Backdrop::Window);
        assert_eq!((s.check_updates, s.checked), (false, 77));
        assert_eq!(s.told, Version::parse("1.2.3"));
        assert_eq!(
            s.wheel,
            [Wheel::Navigate, Wheel::Nothing, Wheel::ScrollHorizontal]
        );
        assert_eq!(s.action(chord("N")), Some(Action::Next));
        assert_eq!(s.action(chord("Right")), None);
        assert_eq!(s.action(chord("Escape")), Some(Action::Next));
        assert_eq!(s.action(chord("Ctrl+W")), None);
        // Taken from the defaults of another action.
        assert_eq!(s.action(chord("R")), Some(Action::First));
        assert_eq!(s.chords(Action::RotateRight), [chord("Ctrl+Right")]);
    }

    #[test]
    fn close_is_on_escape() {
        let s = Settings::default();
        assert_eq!(s.action(chord("Escape")), Some(Action::Close));
    }

    #[test]
    fn binding_moves_a_combination() {
        let mut s = Settings::default();
        assert_eq!(s.bind(Action::Info, chord("Space")), Some(Action::Next));
        assert_eq!(s.action(chord("Space")), Some(Action::Info));
        assert_eq!(s.bind(Action::Info, chord("Space")), None);
        // After the two default ones.
        s.unbind(Action::Info, 2);
        assert_eq!(s.action(chord("Space")), None);
        s.unbind(Action::Info, 2);
        assert_eq!(s.chords(Action::Info).len(), 2);
    }

    #[test]
    fn a_change_keeps_the_rest_of_the_file() {
        let text = "; mine\n[keys]\nnext = Rigth\n\n[other]\nx = 1\n";
        let text = set(text, "keys", "next", "N");
        let text = set(&text, "keys", "close", "Q");
        let text = set(&text, "wheel", "plain", "zoom");
        assert_eq!(
            text.replace("\r\n", "\n"),
            "; mine\n[keys]\nnext = N\nclose = Q\n\n[other]\nx = 1\n\n[wheel]\nplain = zoom\n"
        );
    }

    #[test]
    fn overlay_values() {
        let s = Settings::parse(
            "[info]\nshow = Overlay\nonly-fullscreen = no\n[overlay]\nposition = bottom-right\n\
             font = Verdana\nsize = 20\ncolor = #00ff40\nbackground = 102030\ntransparency = 100\n",
        );
        assert_eq!((s.show, s.only_fullscreen), (Show::Overlay, false));
        let look = Look {
            position: Position::BottomRight,
            font: "Verdana".to_string(),
            size: 20,
            color: 0x00FF40,
            background: 0x102030,
            transparency: 100,
        };
        assert_eq!(s.look, look);
        assert_eq!(parse_color(&color_text(0x00FF40)), Some(0x00FF40));
        let s = Settings::parse(
            "[overlay]\nposition = left\nfont =\nsize = 500\ncolor = #+12345\n\
             background = red\ntransparency = -1\n",
        );
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn window_flags() {
        let s = Settings::parse("[window]\nremember-placement = No\nfullscreen = yes\n");
        assert!(!s.remember_placement && s.remember_fullscreen && s.fullscreen);
        let s = Settings::parse("[window]\nremember-fullscreen = maybe\n");
        assert!(s.remember_fullscreen && !s.fullscreen);
    }

    #[test]
    fn reset_keeps_the_window() {
        let mut s = Settings::parse(
            "[wheel]\nplain = none\n[window]\nremember-placement = no\nfullscreen = yes\n",
        );
        s.reset();
        let fresh = Settings::default();
        assert_eq!(
            s,
            Settings {
                fullscreen: true,
                ..fresh
            }
        );
    }

    #[test]
    fn placement_round_trip() {
        let p = Placement {
            left: -1500,
            top: 20,
            right: 100,
            bottom: 800,
            maximized: true,
        };
        assert_eq!(Placement::parse(&p.text()), Some(p));
        for bad in ["", "1 2 3", "0 0 10 10 0", "a b c d e"] {
            assert_eq!(Placement::parse(bad), None);
        }
    }

    #[test]
    fn beside_the_program_or_in_appdata() {
        let root = std::env::temp_dir().join(format!("owlpicture-test-{}", std::process::id()));
        let app = root.join("app");
        std::fs::create_dir_all(&app).unwrap();
        let beside = app.join(FILE);
        let roaming = root.join("roaming").join("OwlPicture").join(FILE);
        let value = |v: &str| [("wheel", "plain", v.to_string())];

        let p = store_in(Some(&beside), Some(&roaming), &value("navigate")).unwrap();
        assert_eq!(p, beside);
        assert!(!roaming.exists());

        // The file beside turns read-only: the user's copy goes to APPDATA,
        // starts from what was there and is read from then on.
        let set_readonly = |on: bool| {
            let mut perm = std::fs::metadata(&beside).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(on);
            std::fs::set_permissions(&beside, perm).unwrap();
        };
        set_readonly(true);
        let p = store_in(
            Some(&beside),
            Some(&roaming),
            &[("wheel", "ctrl", "none".to_string())],
        )
        .unwrap();
        assert_eq!(p, roaming);
        assert_eq!(
            current(Some(&beside), Some(&roaming)),
            Some(roaming.clone())
        );
        let s = Settings::parse(&read(&roaming).unwrap());
        assert_eq!(s.language, Language::System);
        assert_eq!(s.wheel[..2], [Wheel::Navigate, Wheel::Nothing]);

        set_readonly(false);
        assert_eq!(current(Some(&beside), Some(&roaming)), Some(beside.clone()));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
