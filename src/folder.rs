//! The pictures of a folder, in the order Explorer shows names.

use std::path::{Path, PathBuf};

use windows::Win32::UI::Shell::StrCmpLogicalW;
use windows::core::HSTRING;

/// What counts as a picture while paging. Whether HEIC, AVIF, JPEG XL and
/// camera raw files open depends on the codecs installed in Windows.
pub const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "apng", "gif", "bmp", "dib", "webp", "tif", "tiff", "ico",
    "heic", "heif", "hif", "avif", "jxl", "jxr", "wdp", "hdp", "dds", "tga", "qoi", "pbm", "pgm",
    "ppm", "pnm", "pam", "dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "orf", "rw2",
    "raf", "pef", "srw", "3fr", "erf", "kdc", "mrw", "raw",
];

pub fn is_picture(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// The pictures in `dir`, together with `include` whatever its extension.
pub fn list(dir: &Path, include: Option<&Path>) -> Vec<PathBuf> {
    let mut names: Vec<(HSTRING, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|p| is_picture(p) || include.is_some_and(|i| same(p, i)))
        .map(|p| (HSTRING::from(p.file_name().unwrap_or_default()), p))
        .collect();
    // SAFETY: both arguments are NUL-terminated strings.
    names.sort_by(|a, b| unsafe { StrCmpLogicalW(&a.0, &b.0) }.cmp(&0));
    names.into_iter().map(|(_, p)| p).collect()
}

/// Whether two paths in one folder name the same file.
pub fn same(a: &Path, b: &Path) -> bool {
    match (a.file_name(), b.file_name()) {
        (Some(a), Some(b)) => {
            a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_without_strangers() {
        let dir = std::env::temp_dir().join(format!("owlpicture-list-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder.png")).unwrap();
        for name in [
            "img10.png",
            "IMG2.JPG",
            "img1.webp",
            "notes.txt",
            "odd.xyz",
            "фото.heic",
        ] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let names = |include: Option<&Path>| -> Vec<String> {
            list(&dir, include)
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(
            names(None),
            ["img1.webp", "IMG2.JPG", "img10.png", "фото.heic"]
        );
        let odd = dir.join("ODD.xyz");
        assert_eq!(names(Some(&odd))[3], "odd.xyz");
        assert!(list(&dir.join("missing"), None).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
