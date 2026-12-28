//! Where the program is and who put it there.

use std::path::{Path, PathBuf};

/// The executable itself. WinGet starts programs through a link in a folder
/// of its own, and nothing is to be kept there or tied to it.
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

/// The command that updates the program if it was installed by WinGet.
pub fn winget_command() -> Option<String> {
    let id = package(&program()?)?;
    Some(format!("winget upgrade --id {id} --exact"))
}

/// The package a program belongs to, by the name of the folder WinGet makes
/// for it: `WinGet\Packages\Author.Program_Source_1234\`.
fn package(program: &Path) -> Option<String> {
    let parts: Vec<_> = program
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    let is = |i: usize, name: &str| parts[i].eq_ignore_ascii_case(name);
    let i = (1..parts.len()).find(|&i| is(i - 1, "WinGet") && is(i, "Packages"))?;
    // The program is in the folder, not the folder itself.
    parts.get(i + 2)?;
    let (id, _) = parts[i + 1].split_once('_')?;
    // It becomes a part of a command: nothing but what an identifier has.
    let plain = |c: char| c.is_ascii_alphanumeric() || ".-+".contains(c);
    let right = id.contains('.') && !id.starts_with('-') && id.chars().all(plain);
    right.then(|| id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages() {
        let of = |p: &str| package(Path::new(p));
        let owl = Some("SnowyOwl.OwlPicture".to_string());
        assert_eq!(
            of(
                r"C:\Users\я\AppData\Local\Microsoft\WinGet\Packages\SnowyOwl.OwlPicture_Microsoft.Winget.Source_8wekyb3d8bbwe\OwlPicture.exe"
            ),
            owl
        );
        assert_eq!(
            of(r"C:\Program Files\winget\packages\SnowyOwl.OwlPicture__x\sub\OwlPicture.exe"),
            owl
        );
        for other in [
            r"D:\Programs\OwlPicture\OwlPicture.exe",
            r"C:\WinGet\Packages\OwlPicture.exe",
            r"C:\WinGet\Links\A.B_c\OwlPicture.exe",
            r"C:\WinGet\Packages\A.B\OwlPicture.exe",
            r"C:\WinGet\Packages\A.B & calc_x\OwlPicture.exe",
            r"C:\WinGet\Packages\--a.b_x\OwlPicture.exe",
            "",
        ] {
            assert_eq!(of(other), None, "{other}");
        }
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
