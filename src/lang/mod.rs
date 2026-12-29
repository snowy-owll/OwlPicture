//! The texts of the interface. Every language is a file with all of them:
//! one left out does not compile. To add a language, copy `en.rs`, list it in
//! `Language` in `settings.rs` and in `texts_of` below.

mod en;
mod ru;

use std::sync::atomic::{AtomicU8, Ordering};

use windows::Win32::Globalization::GetUserDefaultUILanguage;

use crate::keys::Action;
use crate::settings::{Backdrop, Language, Position, Show, Wheel};

/// `{}` in a text is a place for `fill`.
#[derive(Debug)]
pub struct Texts {
    // Files and messages
    pub open_failed: &'static str,
    pub read_failed: &'static str,
    pub damaged: &'static str,
    pub empty_picture: &'static str,
    pub huge_picture: &'static str,
    pub error_code: &'static str,
    pub no_memory: &'static str,
    pub window_failed: &'static str,
    pub copy_failed: &'static str,
    pub save_failed: &'static str,
    pub empty_folder: &'static str,
    pub file_copied: &'static str,
    pub picture_copied: &'static str,
    pub paused: &'static str,
    pub resumed: &'static str,
    pub loading: &'static str,
    pub number_of: &'static str,
    pub welcome: &'static str,
    pub pictures: &'static str,
    pub all_files: &'static str,
    pub pause: &'static str,
    pub resume: &'static str,
    pub update_found: &'static str,
    pub update_open: &'static str,
    pub update_copy: &'static str,
    pub update_copied: &'static str,
    pub update_later: &'static str,
    pub update_never: &'static str,
    pub update_off: &'static str,
    // Units and metadata
    pub bytes: &'static str,
    pub kilobytes: &'static str,
    pub megabytes: &'static str,
    pub dimensions: &'static str,
    pub file: &'static str,
    pub name: &'static str,
    pub folder: &'static str,
    pub size: &'static str,
    pub changed: &'static str,
    pub format: &'static str,
    pub dimensions_name: &'static str,
    pub shot: &'static str,
    pub coordinates: &'static str,
    pub other_exif: &'static str,
    pub png_texts: &'static str,
    // Keys
    pub space: &'static str,
    pub mouse_middle: &'static str,
    pub mouse_back: &'static str,
    pub mouse_forward: &'static str,
    pub double_click: &'static str,
    // The settings window
    pub settings_title: &'static str,
    pub page_general: &'static str,
    pub page_info: &'static str,
    pub page_keys: &'static str,
    pub page_about: &'static str,
    pub interface: &'static str,
    pub language: &'static str,
    pub transparent: &'static str,
    pub as_in_windows: &'static str,
    pub wheel_heading: &'static str,
    pub start_heading: &'static str,
    pub remember_placement: &'static str,
    pub remember_fullscreen: &'static str,
    pub files_heading: &'static str,
    pub open_with: &'static str,
    pub register: &'static str,
    pub unregister: &'static str,
    pub registered: &'static str,
    pub unregistered: &'static str,
    pub register_failed: &'static str,
    pub info_heading: &'static str,
    pub show: &'static str,
    pub only_fullscreen: &'static str,
    pub look_heading: &'static str,
    pub position: &'static str,
    pub font: &'static str,
    pub font_size: &'static str,
    pub text_color: &'static str,
    pub back_color: &'static str,
    pub transparency: &'static str,
    pub sample_name: &'static str,
    pub keys_heading: &'static str,
    pub press_keys: &'static str,
    pub press_hint: &'static str,
    pub bound: &'static str,
    pub rebound: &'static str,
    pub settings_place: &'static str,
    pub settings_roaming: &'static str,
    pub reset: &'static str,
    pub save: &'static str,
    pub cancel: &'static str,
    pub version: &'static str,
    pub about: &'static str,
    pub author: &'static str,
    pub program: &'static str,
    pub settings: &'static str,
    pub not_saved: &'static str,
    pub reading: &'static str,
    pub reading_by: &'static str,
    pub metadata: &'static str,
    pub metadata_by: &'static str,
    pub made_with: &'static str,
    pub made_of: &'static str,
    pub updates: &'static str,
    pub update_daily: &'static str,
    pub update_check: &'static str,
    pub update_checking: &'static str,
    pub update_latest: &'static str,
    pub update_failed: &'static str,
    pub page: &'static str,
    pub page_open: &'static str,
    // By number
    pub wheel_modes: [&'static str; 3],
    pub mix: [&'static str; 3],
    pub exif: [&'static str; 20],
    // By value
    pub action: fn(Action) -> &'static str,
    pub wheel: fn(Wheel) -> &'static str,
    pub backdrop: fn(Backdrop) -> &'static str,
    pub show_as: fn(Show) -> &'static str,
    pub place: fn(Position) -> &'static str,
    /// The languages call themselves the same everywhere.
    pub language_name: fn(Language) -> &'static str,
    /// Year, month, day.
    pub date: fn(u16, u16, u16) -> String,
}

/// The language in use, as its number in `Language::ALL`.
static NOW: AtomicU8 = AtomicU8::new(0);

/// Turns the interface to a language; tells whether that changed it.
pub fn set(language: Language) -> bool {
    let language = match language {
        Language::System => system(),
        other => other,
    };
    let new = language as u8;
    NOW.swap(new, Ordering::Relaxed) != new
}

/// The language of Windows, or English for those there are no texts in.
fn system() -> Language {
    const RUSSIAN: u16 = 0x19;
    // SAFETY: no arguments. The low bits are the language, the others its
    // variety.
    match unsafe { GetUserDefaultUILanguage() } & 0x3FF {
        RUSSIAN => Language::Russian,
        _ => Language::English,
    }
}

fn language_name(language: Language) -> &'static str {
    match language {
        Language::System => t().as_in_windows,
        Language::English => "English",
        Language::Russian => "Русский",
    }
}

fn texts_of(language: Language) -> &'static Texts {
    match language {
        // Not to be met here: `set` finds out what it stands for.
        Language::System | Language::English => &en::TEXTS,
        Language::Russian => &ru::TEXTS,
    }
}

/// The texts in the language in use.
pub fn t() -> &'static Texts {
    let now = usize::from(NOW.load(Ordering::Relaxed));
    texts_of(Language::ALL[now])
}

/// Puts the values where the text has `{}`, in this order.
pub fn fill(text: &str, values: &[&dyn std::fmt::Display]) -> String {
    let mut parts = text.split("{}");
    let mut out = parts.next().unwrap_or_default().to_string();
    let mut values = values.iter();
    for part in parts {
        if let Some(v) = values.next() {
            out.push_str(&v.to_string());
        }
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filling() {
        assert_eq!(fill("{} of {}", &[&1, &"{}"]), "1 of {}");
        assert_eq!(fill("none", &[&1]), "none");
        assert_eq!(fill("{}{}", &[&1]), "1");
    }

    /// Reads both files: a text with another number of places would lose a
    /// value.
    #[test]
    fn languages_have_the_same_places() {
        let places = |source: &str| -> Vec<(String, usize)> {
            let lines = source.lines().filter_map(|l| l.trim().split_once(": "));
            lines
                .filter(|(_, text)| text.starts_with('"'))
                .map(|(name, text)| (name.to_string(), text.matches("{}").count()))
                .collect()
        };
        let english = places(include_str!("en.rs"));
        assert!(english.len() > 50);
        assert_eq!(english, places(include_str!("ru.rs")));
    }
}
