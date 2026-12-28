//! OwlPicture: an image viewer that is on the screen at once and gone at
//! once. Plain Win32 without a GUI framework or a graphics device: starting
//! those takes longer than everything this program does.
//!
//! ```text
//! OwlPicture [picture or folder]
//! ```

#![windows_subsystem = "windows"]

mod animation;
mod app;
mod associate;
mod canvas;
mod clipboard;
mod decode;
mod dialog;
mod folder;
#[cfg(test)]
mod fuzz;
mod keys;
mod lang;
mod loader;
mod menu;
mod meta;
mod overlay;
mod place;
mod render;
mod settings;
mod style;
mod update;
mod view;

use std::path::PathBuf;

fn main() {
    let mut path = None;
    // Quit as soon as the first picture is on the screen: the process's
    // running time is then the time to open and close it.
    let mut bench = false;
    for arg in std::env::args_os().skip(1) {
        if arg == "--bench" {
            bench = true;
        } else if path.is_none() {
            path = std::path::absolute(PathBuf::from(arg)).ok();
        }
    }
    // The loader names what it finds in the file in this language.
    let settings = settings::load();
    lang::set(settings.language);
    loader::LOADER.start();
    // Reading starts before there is a window to show the picture in.
    if let Some(p) = path.as_ref().filter(|p| !p.is_dir()) {
        loader::LOADER.want(p.clone(), Vec::new());
    }
    if let Err(e) = app::run(path, bench, settings) {
        app::message(None, &lang::fill(lang::t().window_failed, &[&e]));
        std::process::exit(1);
    }
}
