//! What the information panel tells: the file, the picture and its EXIF
//! fields or PNG texts.

use std::io::Cursor;
use std::os::windows::fs::MetadataExt;
use std::path::Path;

use crate::lang::{fill, t};
use exif::{Exif, In, Tag, Value};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

/// A name and a value; a heading has no value.
pub type Row = (String, String);

/// The fields shown first, in this order and by the names in `Texts::exif`.
const KNOWN: [Tag; 20] = [
    Tag::DateTimeOriginal,
    Tag::Make,
    Tag::Model,
    Tag::LensModel,
    Tag::ExposureTime,
    Tag::FNumber,
    Tag::PhotographicSensitivity,
    Tag::FocalLength,
    Tag::FocalLengthIn35mmFilm,
    Tag::ExposureBiasValue,
    Tag::ExposureProgram,
    Tag::MeteringMode,
    Tag::Flash,
    Tag::WhiteBalance,
    Tag::Orientation,
    Tag::ImageDescription,
    Tag::Artist,
    Tag::Copyright,
    Tag::Software,
    Tag::DateTime,
];

const MAX_VALUE: usize = 1000;

pub fn read_exif(data: &[u8]) -> Option<Exif> {
    exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut Cursor::new(data))
        .or_else(|e| e.distill_partial_result(|_| {}))
        .ok()
}

pub fn orientation(exif: &Exif) -> u32 {
    exif.get_field(Tag::Orientation, In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .unwrap_or(1)
}

pub fn file_rows(path: &Path, size: Option<(usize, usize)>, format: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut add = |name: &str, value: String| rows.push((name.to_string(), value));
    add(t().file, String::new());
    if let Some(name) = path.file_name() {
        add(t().name, name.to_string_lossy().into_owned());
    }
    if let Some(dir) = path.parent() {
        add(t().folder, dir.display().to_string());
    }
    if let Ok(m) = std::fs::metadata(path) {
        add(t().size, size_text(m.len()));
        if let Some(time) = time_text(m.last_write_time()) {
            add(t().changed, time);
        }
    }
    if !format.is_empty() {
        add(t().format, format.to_string());
    }
    if let Some((w, h)) = size {
        add(t().dimensions_name, dimensions_text(w, h));
    }
    rows
}

pub fn dimensions_text(w: usize, h: usize) -> String {
    let mp = (w * h) as f64 / 1e6;
    fill(t().dimensions, &[&w, &h, &format!("{mp:.1}")])
}

pub fn exif_rows(exif: &Exif) -> Vec<Row> {
    let mut rows = Vec::new();
    for (tag, name) in KNOWN.into_iter().zip(t().exif) {
        if let Some(f) = exif.get_field(tag, In::PRIMARY) {
            rows.push((name.to_string(), text(&f.display_value().with_unit(exif))));
        }
    }
    if let Some(place) = coordinates(exif) {
        rows.push((t().coordinates.to_string(), place));
    }
    if !rows.is_empty() {
        rows.insert(0, (t().shot.to_string(), String::new()));
    }
    let known = |t: Tag| KNOWN.contains(&t);
    let mut rest: Vec<Row> = exif
        .fields()
        .filter(|f| f.ifd_num == In::PRIMARY && !known(f.tag))
        // Blocks of a maker's own data say nothing to a reader.
        .filter(|f| f.tag != Tag::MakerNote)
        .filter(|f| !matches!(&f.value, Value::Undefined(v, _) if v.len() > 64))
        .filter(|f| !matches!(&f.value, Value::Byte(v) if v.len() > 64))
        .map(|f| (f.tag.to_string(), text(&f.display_value().with_unit(exif))))
        .collect();
    if !rest.is_empty() {
        rest.insert(0, (t().other_exif.to_string(), String::new()));
    }
    rows.append(&mut rest);
    rows
}

fn text(value: &impl std::fmt::Display) -> String {
    clean(&value.to_string())
}

/// One line without control characters and not endless.
fn clean(value: &str) -> String {
    let value = value.trim().trim_matches('"').trim();
    let mut out: String = value
        .chars()
        .take(MAX_VALUE)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if value.chars().nth(MAX_VALUE).is_some() {
        out.push('…');
    }
    out
}

fn coordinates(exif: &Exif) -> Option<String> {
    let angle = |value: Tag, side: Tag, negative: u8| -> Option<f64> {
        let Value::Rational(v) = &exif.get_field(value, In::PRIMARY)?.value else {
            return None;
        };
        let [d, m, s] = v.as_slice() else { return None };
        let degrees = d.to_f64() + m.to_f64() / 60.0 + s.to_f64() / 3600.0;
        let minus = matches!(&exif.get_field(side, In::PRIMARY)?.value,
            Value::Ascii(v) if v.first().is_some_and(|s| s.first() == Some(&negative)));
        degrees
            .is_finite()
            .then_some(if minus { -degrees } else { degrees })
    };
    let lat = angle(Tag::GPSLatitude, Tag::GPSLatitudeRef, b'S')?;
    let lon = angle(Tag::GPSLongitude, Tag::GPSLongitudeRef, b'W')?;
    Some(format!("{lat:.6}, {lon:.6}"))
}

/// The uncompressed text chunks of a PNG file.
pub fn png_rows(data: &[u8]) -> Vec<Row> {
    let mut rows = Vec::new();
    let Some(mut rest) = data.strip_prefix(b"\x89PNG\r\n\x1a\n") else {
        return rows;
    };
    while let Some((head, tail)) = rest.split_at_checked(8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let Some(body) = tail.get(..len) else { break };
        match &head[4..] {
            b"tEXt" => rows.extend(latin_text(body)),
            b"iTXt" => rows.extend(unicode_text(body)),
            b"IEND" => break,
            _ => {}
        }
        // The body is followed by a checksum.
        rest = tail.get(len + 4..).unwrap_or_default();
    }
    if !rows.is_empty() {
        rows.insert(0, (t().png_texts.to_string(), String::new()));
    }
    rows
}

fn split_nul(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let i = data.iter().position(|&b| b == 0)?;
    Some((&data[..i], &data[i + 1..]))
}

fn latin_text(body: &[u8]) -> Option<Row> {
    let latin = |b: &[u8]| clean(&b.iter().map(|&b| char::from(b)).collect::<String>());
    let (key, value) = split_nul(body)?;
    Some((latin(key), latin(value)))
}

fn unicode_text(body: &[u8]) -> Option<Row> {
    let (key, rest) = split_nul(body)?;
    // Compression flag and method, language, translated key.
    let (&[compressed, _], rest) = rest.split_first_chunk::<2>()?;
    let (_, rest) = split_nul(rest)?;
    let (_, value) = split_nul(rest)?;
    let utf8 = |b: &[u8]| clean(&String::from_utf8_lossy(b));
    (compressed == 0).then(|| (utf8(key), utf8(value)))
}

pub fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..1024 => fill(t().bytes, &[&bytes]),
        1024..1_048_576 => fill(t().kilobytes, &[&format!("{:.1}", b / 1024.0)]),
        _ => fill(t().megabytes, &[&format!("{:.1}", b / 1_048_576.0)]),
    }
}

/// A file time in the local time zone.
fn time_text(time: u64) -> Option<String> {
    let file = FILETIME {
        dwLowDateTime: time as u32,
        dwHighDateTime: (time >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: the pointers are to live values of the right types.
    unsafe {
        FileTimeToSystemTime(&file, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(format!(
        "{} {:02}:{:02}:{:02}",
        (t().date)(local.wYear, local.wMonth, local.wDay),
        local.wHour,
        local.wMinute,
        local.wSecond
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32).to_be_bytes().to_vec();
        out.extend(kind);
        out.extend(body);
        out.extend([0; 4]);
        out
    }

    #[test]
    fn png_texts() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(chunk(b"tEXt", b"Author\0Ren\xE9"));
        png.extend(chunk(b"iTXt", "Title\0\0\0ru\0\0Сова\nдва".as_bytes()));
        png.extend(chunk(b"iTXt", b"Packed\0\x01\0\0\0xx"));
        png.extend(chunk(b"tEXt", b"no separator"));
        let rows = png_rows(&png);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1], ("Author".into(), "René".into()));
        assert_eq!(rows[2], ("Title".into(), "Сова два".into()));
        // Cut anywhere, it is still read without a panic.
        for n in 0..png.len() {
            png_rows(&png[..n]);
        }
        png.extend([0xFF; 8]);
        assert_eq!(png_rows(&png).len(), 3);
    }

    #[test]
    fn texts() {
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(size_text(5 << 20), "5.0 MB");
        assert_eq!(clean("\"Canon\""), "Canon");
        assert_eq!(clean(&"я".repeat(2000)).chars().count(), MAX_VALUE + 1);
    }
}
