//! Damaged pictures. Samples are made here, spoiled in memory and read the
//! way files are; nothing is written and no picture of the user is touched.
//!
//! `cargo test` goes through a few hundred. For a long run set
//! `OWLPICTURE_FUZZ` to `first,count`, `OWLPICTURE_SAMPLES` to a folder with
//! more samples and `OWLPICTURE_AT` to a file that is to hold the number of
//! the case being read, should the process die of it.

use std::io::{Cursor, Seek, SeekFrom, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::time::{Duration, Instant};

use image::{Delay, Frame, ImageFormat, Rgba, RgbaImage};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use crate::animation;
use crate::decode::{Stop, read};

/// A small generator: a case is to be the same in every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn samples() -> Vec<(String, Vec<u8>)> {
    let image = RgbaImage::from_fn(40, 30, |x, y| {
        Rgba([x as u8 * 6, y as u8 * 8, (x * y) as u8, 255 - x as u8])
    });
    let mut out = Vec::new();
    for (name, format) in [
        ("a.png", ImageFormat::Png),
        ("a.webp", ImageFormat::WebP),
        ("a.qoi", ImageFormat::Qoi),
        ("a.tga", ImageFormat::Tga),
        ("a.pam", ImageFormat::Pnm),
    ] {
        let mut data = Cursor::new(Vec::new());
        image.write_to(&mut data, format).unwrap();
        out.push((name.to_string(), data.into_inner()));
    }
    let mut gif = Vec::new();
    let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
    for _ in 0..3 {
        let delay = Delay::from_numer_denom_ms(50, 1);
        let frame = Frame::from_parts(image.clone(), 0, 0, delay);
        encoder.encode_frame(frame).unwrap();
    }
    drop(encoder);
    out.push(("a.gif".to_string(), gif));
    if let Ok(dir) = std::env::var("OWLPICTURE_SAMPLES") {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        for f in files {
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            out.push((name, std::fs::read(&f).unwrap()));
        }
    }
    out
}

fn spoil(data: &mut Vec<u8>, other: &[u8], random: &mut Random) {
    for _ in 0..=random.below(4) {
        if data.is_empty() {
            return;
        }
        // The headers are where most of the decisions are made.
        let room = if random.below(2) == 0 { 64 } else { data.len() };
        let at = random.below(room.min(data.len()));
        match random.below(8) {
            0 => data[at] ^= 1 << random.below(8),
            1 => data[at] = [0, 1, 0x7F, 0x80, 0xFF][random.below(5)],
            2 => data[at] = random.next() as u8,
            3 => {
                let value = random.next().to_le_bytes();
                let end = (at + 4).min(data.len());
                data[at..end].copy_from_slice(&value[..end - at]);
            }
            4 => {
                let end = (at + 4).min(data.len());
                data[at..end].fill([0, 0xFF][random.below(2)]);
            }
            5 => data.truncate(at),
            6 => {
                let end = (at + random.below(64)).min(data.len());
                let part = data[at..end].to_vec();
                data.splice(at..at, part);
            }
            _ => {
                let from = random.below(other.len());
                let end = (from + random.below(256)).min(other.len());
                let until = (at + end - from).min(data.len());
                data.splice(at..until, other[from..end].iter().copied());
            }
        }
    }
}

fn open(name: &str, data: Vec<u8>) {
    let frames = animation::may_move(&data).then(|| data.clone());
    let loaded = read(Path::new(name), data, &Stop::default()).unwrap();
    if let Ok(p) = loaded.picture {
        for level in &p.pixels.levels {
            assert_eq!(level.px.len(), level.w * level.h);
            assert!(!level.px.is_empty());
        }
    }
    if let Some(data) = frames {
        for f in animation::round(&data).take(8) {
            assert!(f.pixels.size().0 > 0);
        }
    }
}

#[test]
fn damaged_files_do_no_harm() {
    // SAFETY: no pointers are passed; repeated calls are allowed.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let samples = samples();
    for (name, data) in &samples {
        open(name, data.clone());
    }
    let range = std::env::var("OWLPICTURE_FUZZ").ok();
    let (first, count) = range
        .as_deref()
        .and_then(|r| r.split_once(','))
        .map_or((0, 400), |(a, b)| (a.parse().unwrap(), b.parse().unwrap()));
    let mut at = std::env::var("OWLPICTURE_AT")
        .ok()
        .map(|p| std::fs::File::create(p).unwrap());
    let mut failed = Vec::new();
    let mut slowest = (Duration::ZERO, String::new());
    for case in first..first + count {
        let mut random = Random(case);
        let (name, sample) = &samples[random.below(samples.len())];
        let (_, other) = &samples[random.below(samples.len())];
        let mut data = sample.clone();
        spoil(&mut data, other, &mut random);
        if let Some(f) = &mut at {
            f.seek(SeekFrom::Start(0)).unwrap();
            write!(f, "{case:020} {name:<40}").unwrap();
        }
        let start = Instant::now();
        if catch_unwind(AssertUnwindSafe(|| open(name, data))).is_err() {
            failed.push(format!("{case} {name}"));
        }
        if start.elapsed() > slowest.0 {
            slowest = (start.elapsed(), format!("{case} {name}"));
        }
    }
    println!("{count} cases, the slowest: {slowest:?}");
    assert!(failed.is_empty(), "{failed:?}");
}
