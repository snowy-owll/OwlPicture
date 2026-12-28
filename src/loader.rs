//! Background work: reading pictures and folders. The first picture starts
//! loading before the window exists, and the neighbours are read ahead so
//! that paging is instant. What is not needed any more is stopped halfway.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::decode::{Loaded, Stop, load};
use crate::folder;

/// Posted to the window when `Loader::take` has something.
pub const WM_READY: u32 = WM_APP + 1;

#[derive(Debug)]
pub enum Ready {
    Picture(Loaded),
    /// The pictures of the folder of the given file.
    Folder(PathBuf, Vec<PathBuf>),
}

#[derive(Debug)]
struct State {
    /// The picture to show; a newer request replaces an older one.
    wanted: Option<PathBuf>,
    ahead: Vec<PathBuf>,
    /// Being read now. Those stopped are not here.
    busy: Vec<(PathBuf, Stop)>,
    ready: Vec<Ready>,
    /// The window to tell, as a number: handles are not `Send`.
    window: isize,
}

#[derive(Debug)]
pub struct Loader {
    state: Mutex<State>,
    work: Condvar,
}

impl State {
    fn is_busy(&self, path: &PathBuf) -> bool {
        self.busy.iter().any(|(p, _)| p == path)
    }

    /// Stops reading everything but these.
    fn stop_but(&mut self, keep: &[PathBuf]) {
        self.busy.retain(|(path, stop)| {
            let kept = keep.contains(path);
            if !kept {
                stop.set();
            }
            kept
        });
    }
}

pub static LOADER: Loader = Loader {
    state: Mutex::new(State {
        wanted: None,
        ahead: Vec::new(),
        busy: Vec::new(),
        ready: Vec::new(),
        window: 0,
    }),
    work: Condvar::new(),
};

impl Loader {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts the threads. Reading ahead has its own, so that a page turn
    /// never waits behind it. There are two for the picture to show, because
    /// some codecs do their work in one go and cannot be stopped.
    pub fn start(&'static self) {
        for ahead in [false, false, true] {
            std::thread::spawn(move || {
                // SAFETY: once per thread, before any COM call.
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                loop {
                    self.step(ahead);
                }
            });
        }
    }

    fn step(&self, ahead: bool) {
        let mut state = self.lock();
        let path = loop {
            let next = if ahead {
                state.ahead.pop()
            } else {
                state.wanted.take()
            };
            match next {
                // The other thread is at it already.
                Some(p) if state.is_busy(&p) => {}
                Some(p) => break p,
                None => {
                    state = self
                        .work
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        };
        let stop = Stop::default();
        state.busy.push((path.clone(), stop.clone()));
        drop(state);
        let loaded = load(&path, &stop);
        let mut state = self.lock();
        // It may have been stopped after the last look at it. By now the
        // same file may be read anew: only this job is over.
        if let Some(loaded) = loaded.filter(|_| !stop.is_set()) {
            state.busy.retain(|(_, s)| !s.same(&stop));
            state.ready.push(Ready::Picture(loaded));
            notify(state.window);
        }
    }

    /// The window that gets `WM_READY` from now on.
    pub fn set_window(&self, window: HWND) {
        let mut state = self.lock();
        state.window = window.0 as isize;
        if !state.ready.is_empty() {
            notify(state.window);
        }
    }

    /// Reads a picture to show it. Reading its neighbours `near` goes on,
    /// anything else is given up.
    pub fn want(&self, path: PathBuf, mut near: Vec<PathBuf>) {
        let mut state = self.lock();
        near.push(path.clone());
        state.stop_but(&near);
        state.wanted = Some(path);
        state.ahead.clear();
        self.work.notify_all();
    }

    /// Reads these, the last one first, and nothing else: the picture to
    /// show is there.
    pub fn read_ahead(&self, paths: Vec<PathBuf>) {
        let mut state = self.lock();
        state.stop_but(&paths);
        state.wanted = None;
        state.ahead = paths;
        drop(state);
        self.work.notify_all();
    }

    pub fn list_folder(&'static self, of: PathBuf) {
        std::thread::spawn(move || {
            let files = of
                .parent()
                .map(|dir| folder::list(dir, Some(&of)))
                .unwrap_or_default();
            let mut state = self.lock();
            state.ready.push(Ready::Folder(of, files));
            notify(state.window);
        });
    }

    pub fn take(&self) -> Vec<Ready> {
        std::mem::take(&mut self.lock().ready)
    }
}

/// Frees pictures. Giving back hundreds of megabytes takes long enough to be
/// felt in the window's thread.
pub fn discard(pictures: Vec<Arc<Loaded>>) {
    if !pictures.is_empty() {
        std::thread::spawn(move || drop(pictures));
    }
}

fn notify(window: isize) {
    if window != 0 {
        // SAFETY: a message without pointers; a closed window is an error
        // that does not matter.
        let _ =
            unsafe { PostMessageW(Some(HWND(window as *mut _)), WM_READY, WPARAM(0), LPARAM(0)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_what_is_not_needed() {
        let job = |name: &str| (PathBuf::from(name), Stop::default());
        let (a, b) = (job("a"), job("b"));
        let mut state = State {
            wanted: None,
            ahead: Vec::new(),
            busy: vec![a.clone(), b.clone()],
            ready: Vec::new(),
            window: 0,
        };
        state.stop_but(&[b.0.clone(), PathBuf::from("c")]);
        assert!(a.1.is_set() && !b.1.is_set());
        // Going back to it starts it again.
        assert!(!state.is_busy(&a.0) && state.is_busy(&b.0));
    }
}
