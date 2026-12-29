//! Where the program is and who put it there.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The uninstaller that `installer/owlpicture.iss` leaves beside the program.
const UNINSTALLER: &str = "unins000.exe";
/// Written by the installer when WinGet runs it: the name of the package.
const PACKAGE: &str = "winget.txt";

/// The executable itself, not a link it was started through.
pub fn program() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if !exe.is_symlink() {
        return Some(exe);
    }
    let real = std::fs::canonicalize(&exe).unwrap_or(exe);
    Some(plain(&real))
}

/// The path without the `\\?\` in front, which is of no use to other
/// programs.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

/// Whether this copy was put here by the installer, not unpacked.
pub fn is_installed() -> bool {
    program().is_some_and(|p| p.with_file_name(UNINSTALLER).exists())
}

/// The command that updates the program if it was installed by WinGet.
pub fn winget_command() -> Option<&'static str> {
    static COMMAND: OnceLock<Option<String>> = OnceLock::new();
    COMMAND
        .get_or_init(|| {
            let file = program()?.with_file_name(PACKAGE);
            let text = std::fs::read_to_string(file).ok()?;
            Some(format!("winget upgrade --id {} --exact", package(&text)?))
        })
        .as_deref()
}

/// The name of a package. It becomes a part of a command: nothing is let
/// through but what a name has.
fn package(text: &str) -> Option<&str> {
    let id = text.trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || ".-+".contains(c);
    let right = id.contains('.') && !id.starts_with('-') && id.chars().all(plain);
    right.then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages() {
        let owl = Some("SnowyOwl.OwlPicture");
        assert_eq!(package("SnowyOwl.OwlPicture"), owl);
        assert_eq!(package("SnowyOwl.OwlPicture\r\n"), owl);
        for other in ["", "OwlPicture", "A.B & calc", "--a.b", "A.B\nC.D"] {
            assert_eq!(package(other), None, "{other}");
        }
    }

    /// The installer and the program agree on the names.
    #[test]
    fn the_installer_leaves_these_files() {
        let script = include_str!("../installer/owlpicture.iss");
        assert!(script.contains(&format!(r"{{app}}\{PACKAGE}")));
        // Inno Setup names the uninstaller itself, in the program's folder.
        assert!(!script.contains("UninstallFilesDir"));
    }

    #[test]
    fn plain_paths() {
        for (from, to) in [
            (r"\\?\C:\a\b.exe", r"C:\a\b.exe"),
            (r"C:\a\b.exe", r"C:\a\b.exe"),
            (r"\\?\UNC\server\a.exe", r"\\?\UNC\server\a.exe"),
        ] {
            assert_eq!(plain(Path::new(from)), Path::new(to));
        }
    }
}
