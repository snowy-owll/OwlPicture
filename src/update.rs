//! Finds out from GitHub whether there is a newer version. Nothing is
//! downloaded or installed: the page of the release is opened in the browser
//! when the user asks for it. Windows makes the request (WinHTTP), with its
//! own proxy settings and certificates.

use std::ffi::c_void;
use std::fmt;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL, WM_APP};
use windows::core::{HSTRING, PCWSTR, w};

/// Posted when a check is over; `wparam` is 1 if nobody asked for it.
pub const WM_CHECKED: u32 = WM_APP + 2;

/// The page of the project.
pub const PAGE: &str = env!("CARGO_PKG_REPOSITORY");

/// Seconds between two checks nobody asked for.
const DAY: u64 = 24 * 60 * 60;

/// Far above the size of any answer.
const MAX_ANSWER: usize = 4 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    /// `v1.2.3` or `1.2.3`. Anything else, a preview as well, is no version
    /// to be told about.
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
        let mut number = || {
            let part = parts.next()?;
            let digits = part.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| part.parse().ok())?
        };
        let version = Version([number()?, number()?, number()?]);
        parts.next().is_none().then_some(version)
    }

    pub fn here() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version([0; 3]))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c] = self.0;
        write!(f, "{a}.{b}.{c}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Unknown,
    Checking,
    /// This is the latest one.
    Latest,
    Newer(Version),
    Failed,
}

static STATUS: Mutex<Status> = Mutex::new(Status::Unknown);

pub fn status() -> Status {
    *STATUS.lock().unwrap()
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether a day has passed since the last check, or the clock was changed.
pub fn is_due(now: u64, checked: u64) -> bool {
    checked > now || now - checked >= DAY
}

/// Asks in the background; `window` gets `WM_CHECKED`.
pub fn check(window: HWND, unasked: bool) {
    let mut status = STATUS.lock().unwrap();
    if *status == Status::Checking {
        return;
    }
    *status = Status::Checking;
    drop(status);
    let window = window.0 as usize;
    std::thread::spawn(move || {
        let found = latest();
        *STATUS.lock().unwrap() = found;
        // SAFETY: a posted message reaches a live window or nobody.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(window as *mut _)),
                WM_CHECKED,
                WPARAM(usize::from(unasked)),
                LPARAM(0),
            )
        };
    });
}

fn latest() -> Status {
    let Some(project) = PAGE.strip_prefix("https://github.com/") else {
        return Status::Failed;
    };
    let path = format!("/repos/{project}/releases/latest");
    #[cfg(debug_assertions)]
    if let Some(port) = std::env::var("OWLPICTURE_UPDATES")
        .ok()
        .and_then(|p| p.parse().ok())
    {
        // For trying it out with a server of one's own.
        return judge(get("127.0.0.1", port, &path, false), Version::here());
    }
    judge(get("api.github.com", 443, &path, true), Version::here())
}

fn judge(answer: Option<(u32, Vec<u8>)>, here: Version) -> Status {
    match answer {
        Some((200, body)) => match tag(&String::from_utf8_lossy(&body)).and_then(Version::parse) {
            Some(v) if v > here => Status::Newer(v),
            Some(_) => Status::Latest,
            None => Status::Failed,
        },
        // Nothing has been released yet.
        Some((404, _)) => Status::Latest,
        _ => Status::Failed,
    }
}

/// The name of the release in GitHub's answer. Quotes inside of other texts
/// are written as `\"`, so this cannot be found in one of them.
fn tag(json: &str) -> Option<&str> {
    let (_, rest) = json.split_once("\"tag_name\"")?;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    Some(rest.strip_prefix('"')?.split_once('"')?.0)
}

/// A handle of WinHTTP, closed at the end.
struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Option<Handle> {
        (!raw.is_null()).then_some(Handle(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a valid handle, closed once.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// The status and the body of an answer.
fn get(host: &str, port: u16, path: &str, secure: bool) -> Option<(u32, Vec<u8>)> {
    // SAFETY: the handles are valid and closed in the order opposite to
    // opening; buffers are passed with their sizes and strings outlive the
    // calls.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("OwlPicture"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000).ok()?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
        let flags = if secure {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let (mut status, mut size) = (0u32, size_of::<u32>() as u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .ok()?;
        let mut body = Vec::new();
        let mut part = vec![0u8; 16 << 10];
        loop {
            let mut read = 0;
            WinHttpReadData(
                request.0,
                part.as_mut_ptr().cast(),
                part.len() as u32,
                &mut read,
            )
            .ok()?;
            if read == 0 {
                return Some((status, body));
            }
            body.extend_from_slice(&part[..read as usize]);
            if body.len() > MAX_ANSWER {
                return None;
            }
        }
    }
}

/// Opens the page of a release, or of the project, in the browser.
pub fn open_page(release: Option<Version>) {
    // Made here, not taken from the answer: that could lead anywhere.
    let url = match release {
        Some(v) => format!("{PAGE}/releases/tag/v{v}"),
        None => PAGE.to_string(),
    };
    // SAFETY: the strings outlive the call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn versions() {
        let v = |t: &str| Version::parse(t).unwrap();
        assert!(v("v0.10.0") > v("0.9.12"));
        assert!(v("1.0.0") > v("0.99.99"));
        assert_eq!(v("v1.2.3").to_string(), "1.2.3");
        for bad in [
            "",
            "v",
            "1.2",
            "1.2.3.4",
            "1.2.3-rc1",
            "1..3",
            "+1.2.3",
            "a.b.c",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert_ne!(Version::here(), Version([0; 3]));
    }

    #[test]
    fn the_file_tells_the_same_version() {
        let resource = include_str!("../assets/owlpicture.rc");
        let version = env!("CARGO_PKG_VERSION");
        let numbers = format!("VERSION {},0", version.replace('.', ","));
        assert_eq!(resource.matches(&numbers).count(), 2, "FILE, PRODUCT");
        let text = format!("Version\", \"{version}\"");
        assert_eq!(resource.matches(&text).count(), 2, "{text}");
    }

    #[test]
    fn answers() {
        let here = Version([0, 2, 0]);
        let ok = |body: &str| judge(Some((200, body.as_bytes().to_vec())), here);
        let newer = Status::Newer(Version([0, 3, 0]));
        assert_eq!(ok(r#"{"a":1,"tag_name":"v0.3.0","body":"x"}"#), newer);
        assert_eq!(
            ok(r#"{"body":"\"tag_name\":\"v9.0.0\"", "tag_name" : "0.3.0"}"#),
            newer
        );
        assert_eq!(ok(r#"{"tag_name":"v0.2.0"}"#), Status::Latest);
        assert_eq!(ok(r#"{"tag_name":"v0.1.9"}"#), Status::Latest);
        for bad in [
            "",
            "{}",
            r#"{"tag_name":null}"#,
            r#"{"tag_name":"nightly"}"#,
        ] {
            assert_eq!(ok(bad), Status::Failed, "{bad}");
        }
        assert_eq!(judge(Some((404, Vec::new())), here), Status::Latest);
        assert_eq!(judge(Some((403, Vec::new())), here), Status::Failed);
        assert_eq!(judge(None, here), Status::Failed);
    }

    #[test]
    fn once_a_day() {
        assert!(is_due(DAY, 0));
        assert!(!is_due(DAY + 5, 6));
        assert!(is_due(5, 6));
    }

    /// Needs the network: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn github_answers() {
        let path = "/repos/rust-lang/rust/releases/latest";
        let answer = get("api.github.com", 443, path, true);
        assert!(matches!(
            judge(answer, Version([0, 0, 1])),
            Status::Newer(_)
        ));
    }

    #[test]
    fn a_request_is_made() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let asked = std::thread::spawn(move || {
            let (mut to, _) = server.accept().unwrap();
            let mut text = vec![0; 4096];
            let n = to.read(&mut text).unwrap();
            to.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello")
                .unwrap();
            String::from_utf8_lossy(&text[..n]).into_owned()
        });
        let answer = get("127.0.0.1", port, "/repos/x", false);
        assert_eq!(answer, Some((200, b"hello".to_vec())));
        let asked = asked.join().unwrap();
        assert!(asked.starts_with("GET /repos/x HTTP/1.1"), "{asked}");
        assert!(asked.contains("User-Agent: OwlPicture"), "{asked}");
    }
}
