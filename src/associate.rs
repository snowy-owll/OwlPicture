//! Offers the program to Windows for opening pictures. Which formats it opens
//! is chosen by the user in the settings of Windows: programs are not let to
//! do that. Everything is written for the current user only.

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HWND, WIN32_ERROR};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::folder::EXTENSIONS;
use crate::lang::t;

/// Where the entries go; the tests have a place of their own.
const ROOT: &str = "Software";
const NAME: &str = "OwlPicture";
/// What the formats are tied to.
const KIND: &str = "OwlPicture.Picture";

/// How Windows starts this very file.
fn command() -> Option<String> {
    let exe = crate::place::program()?;
    Some(format!("\"{}\" \"%1\"", exe.display()))
}

fn write(key: &str, name: &str, value: &str) -> Result<()> {
    let text = HSTRING::from(value);
    // With the NUL at the end.
    let bytes = (text.len() as u32 + 1) * 2;
    // SAFETY: the strings outlive the call, `bytes` is the size of `text`.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(text.as_ptr().cast()),
            bytes,
        )
    }
    .ok()
}

fn read(key: &str, name: &str) -> Option<String> {
    let mut buffer = vec![0u16; 2048];
    let mut bytes = buffer.len() as u32 * 2;
    // SAFETY: `bytes` is the size of the buffer.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    }
    .ok()
    .ok()?;
    let end = buffer.iter().position(|&c| c == 0)?;
    Some(String::from_utf16_lossy(&buffer[..end]))
}

/// What is not there needs no removing.
fn gone(result: WIN32_ERROR) -> Result<()> {
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    result.ok()
}

fn add_to(root: &str, command: &str) -> Result<()> {
    let kind = format!(r"{root}\Classes\{KIND}");
    write(&kind, "", t().pictures)?;
    let program = command.split('"').nth(1).unwrap_or_default();
    write(&format!(r"{kind}\DefaultIcon"), "", &format!("{program},0"))?;
    write(&format!(r"{kind}\shell\open\command"), "", command)?;
    let about = format!(r"{root}\{NAME}\Capabilities");
    write(&about, "ApplicationName", NAME)?;
    write(&about, "ApplicationDescription", t().about)?;
    for e in EXTENSIONS {
        write(
            &format!(r"{about}\FileAssociations"),
            &format!(".{e}"),
            KIND,
        )?;
    }
    // Last, so that Windows never meets half of it.
    write(&format!(r"{root}\RegisteredApplications"), NAME, &about)
}

fn remove_from(root: &str) -> Result<()> {
    let list = HSTRING::from(format!(r"{root}\RegisteredApplications"));
    // SAFETY: the strings outlive the calls. Only keys named after this
    // program are deleted.
    unsafe {
        gone(RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            &list,
            &HSTRING::from(NAME),
        ))?;
        for key in [format!(r"{root}\{NAME}"), format!(r"{root}\Classes\{KIND}")] {
            gone(RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)))?;
        }
    }
    Ok(())
}

fn is_in(root: &str, command: &str) -> bool {
    read(&format!(r"{root}\RegisteredApplications"), NAME).is_some()
        && read(&format!(r"{root}\Classes\{KIND}\shell\open\command"), "")
            .is_some_and(|c| c.eq_ignore_ascii_case(command))
}

fn tell_windows() {
    // SAFETY: this event has no arguments.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

/// Whether Windows is offered this file, not a copy that was elsewhere.
pub fn is_registered() -> bool {
    command().is_some_and(|c| is_in(ROOT, &c))
}

pub fn register() -> Result<()> {
    let command = command().ok_or_else(windows::core::Error::from_thread)?;
    add_to(ROOT, &command)?;
    tell_windows();
    Ok(())
}

pub fn unregister() -> Result<()> {
    remove_from(ROOT)?;
    tell_windows();
    Ok(())
}

/// Opens the page of Windows' settings with the formats of this program;
/// Windows 10 shows the page of all programs.
pub fn choose_in_windows(owner: HWND) {
    // SAFETY: the strings are constants.
    unsafe {
        ShellExecuteW(
            Some(owner),
            w!("open"),
            w!("ms-settings:defaultapps?registeredAppUser=OwlPicture"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_come_and_go() {
        let root = format!(r"Software\OwlPictureTest-{}", std::process::id());
        let command = r#""C:\Мои программы\OwlPicture.exe" "%1""#;
        assert!(!is_in(&root, command));
        // Nothing to remove yet.
        remove_from(&root).unwrap();

        add_to(&root, command).unwrap();
        // Another program in the same list is to stay.
        let list = format!(r"{root}\RegisteredApplications");
        write(&list, "Other", "theirs").unwrap();
        assert!(is_in(&root, command));
        assert!(!is_in(&root, r#""D:\OwlPicture.exe" "%1""#));
        let icon = read(&format!(r"{root}\Classes\{KIND}\DefaultIcon"), "");
        assert_eq!(icon.unwrap(), r"C:\Мои программы\OwlPicture.exe,0");
        let about = read(&list, NAME).unwrap();
        let formats = format!(r"{about}\FileAssociations");
        assert_eq!(read(&formats, ".jpg").as_deref(), Some(KIND));

        remove_from(&root).unwrap();
        assert!(!is_in(&root, command));
        assert_eq!(read(&formats, ".jpg"), None);
        assert_eq!(read(&list, "Other").as_deref(), Some("theirs"));
        // SAFETY: the key is this test's own.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(root)) }
            .ok()
            .unwrap();
    }
}
