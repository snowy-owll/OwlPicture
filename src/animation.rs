//! Moving pictures: GIF, WebP and APNG. A thread decodes a few frames ahead
//! of the window, so neither long animations nor slow ones cost much memory
//! or hold up the first frame.

use std::io::Cursor;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::time::Duration;

use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
use image::{AnimationDecoder, Frames, ImageDecoder, Limits};

use crate::decode::{has_memory, level_of};
use crate::render::Pyramid;

/// Decoded frames waiting to be shown.
const AHEAD: usize = 3;

/// Pixels in a frame. Every one of them takes 256 megabytes at this size, and
/// a damaged header can ask for much more. Fewer in the tests, for speed.
const MAX_CANVAS: u64 = if cfg!(test) { 1 << 20 } else { 1 << 26 };

#[derive(Debug)]
pub struct Frame {
    pub pixels: Pyramid,
    /// How long it stays.
    pub delay: Duration,
}

/// Whether a file may hold more than one frame, told by its first bytes.
/// For GIF only decoding tells.
pub fn may_move(data: &[u8]) -> bool {
    if data.starts_with(b"GIF8") {
        return true;
    }
    if data.starts_with(b"RIFF") && data.get(8..16) == Some(b"WEBPVP8X") {
        return data.get(20).is_some_and(|flags| flags & 2 != 0);
    }
    data.starts_with(b"\x89PNG") && has_animation_chunk(data)
}

/// APNG says so in a chunk before the picture's own data.
fn has_animation_chunk(data: &[u8]) -> bool {
    let mut rest = data.get(8..).unwrap_or_default();
    while let Some((head, tail)) = rest.split_first_chunk::<8>() {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        match &head[4..] {
            b"acTL" => return true,
            b"IDAT" => return false,
            _ => {}
        }
        // The body is followed by a checksum.
        rest = len
            .checked_add(4)
            .and_then(|n| tail.get(n..))
            .unwrap_or_default();
    }
    false
}

fn frames(data: &[u8]) -> Option<Frames<'_>> {
    let data = Cursor::new(data);
    match data.get_ref().first()? {
        b'G' => Some(limited(GifDecoder::new(data).ok()?)?.into_frames()),
        b'R' => Some(limited(WebPDecoder::new(data).ok()?)?.into_frames()),
        _ => Some(
            limited(PngDecoder::new(data).ok()?)?
                .apng()
                .ok()?
                .into_frames(),
        ),
    }
}

/// The decoder if its frames are of a size to be played.
fn limited<D: ImageDecoder>(mut decoder: D) -> Option<D> {
    let (w, h) = decoder.dimensions();
    let n = u64::from(w) * u64::from(h);
    // The frames ahead, the one shown and those the decoder keeps.
    if !(1..=MAX_CANVAS).contains(&n) || !has_memory(n as usize * (AHEAD + 5)) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_CANVAS * 4 * 3);
    decoder.set_limits(limits).ok()?;
    Some(decoder)
}

/// The frames of one round; it ends early where the file is damaged.
pub fn round(data: &[u8]) -> impl Iterator<Item = Frame> + '_ {
    frames(data)
        .into_iter()
        .flatten()
        .map_while(Result::ok)
        .map(|f| {
            let (ms, parts) = f.delay().numer_denom_ms();
            let ms = ms / parts.max(1);
            // Many files ask for no delay at all and rely on this, which is
            // what browsers do.
            let ms = if ms < 20 { 100 } else { ms };
            Frame {
                pixels: Pyramid::new(level_of(&f.into_buffer())),
                delay: Duration::from_millis(u64::from(ms)),
            }
        })
}

/// The frames of a file, round and round. Dropping it ends the thread.
#[derive(Debug)]
pub struct Player {
    frames: Receiver<Frame>,
}

impl Player {
    pub fn start(data: Arc<Vec<u8>>) -> Player {
        let (send, frames) = sync_channel(AHEAD);
        std::thread::spawn(move || {
            let mut first = round(&data);
            // A single frame is shown already.
            let (Some(a), Some(b)) = (first.next(), first.next()) else {
                return;
            };
            for frame in [a, b].into_iter().chain(first) {
                if send.send(frame).is_err() {
                    return;
                }
            }
            loop {
                for frame in round(&data) {
                    if send.send(frame).is_err() {
                        return;
                    }
                }
            }
        });
        Player { frames }
    }

    /// The next frame if it is ready; an error if there are none to come.
    pub fn next(&self) -> Result<Option<Frame>, ()> {
        match self.frames.try_recv() {
            Ok(f) => Ok(Some(f)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Rgba, RgbaImage};

    fn gif(frames: &[(u8, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = GifEncoder::new(&mut out);
        for (red, ms) in frames {
            let image = RgbaImage::from_pixel(4, 3, Rgba([*red, 0, 0, 255]));
            let delay = Delay::from_numer_denom_ms(*ms, 1);
            encoder
                .encode_frame(image::Frame::from_parts(image, 0, 0, delay))
                .unwrap();
        }
        drop(encoder);
        out
    }

    fn wait(player: &Player) -> Result<Frame, ()> {
        for _ in 0..500 {
            if let Some(f) = player.next()? {
                return Ok(f);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no frame came");
    }

    #[test]
    fn frames_go_round() {
        let data = gif(&[(255, 50), (0, 0)]);
        assert!(may_move(&data));
        let player = Player::start(Arc::new(data));
        for _ in 0..3 {
            for (red, ms) in [(255, 50), (0, 100)] {
                let f = wait(&player).unwrap();
                assert_eq!(f.pixels.size(), (4, 3));
                assert_eq!(f.pixels.levels[0].px[0] >> 16 & 0xFF, red);
                assert_eq!(f.delay, Duration::from_millis(ms));
            }
        }
    }

    #[test]
    fn canvases_of_no_sensible_size_do_not_play() {
        let good = gif(&[(255, 50), (0, 50)]);
        assert_eq!(round(&good).count(), 2);
        for size in [[0, 0, 3, 0], [4, 0, 0, 0], [0xFF; 4]] {
            let mut bad = good.clone();
            bad[6..10].copy_from_slice(&size);
            assert_eq!(round(&bad).count(), 0, "{size:?}");
        }
    }

    #[test]
    fn a_single_frame_does_not_play() {
        assert!(wait(&Player::start(Arc::new(gif(&[(9, 50)])))).is_err());
        assert!(wait(&Player::start(Arc::new(b"GIF89a".to_vec()))).is_err());
        // Cut in the middle of the second frame.
        let mut cut = gif(&[(255, 50), (0, 50)]);
        cut.truncate(cut.len() * 6 / 10);
        let player = Player::start(Arc::new(cut));
        assert!(wait(&player).is_err());
    }

    #[test]
    fn still_files_are_told_apart() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x01IHDRx0000".to_vec();
        assert!(!may_move(&png));
        let still = [&png[..], b"\0\0\0\0IDAT0000\0\0\0\0acTL0000"].concat();
        assert!(!may_move(&still));
        png.extend(b"\0\0\0\0acTL0000");
        assert!(may_move(&png));
        png.extend([0xFF; 8]);
        may_move(&png);
        assert!(may_move(b"RIFF0000WEBPVP8X\x0A\0\0\0\x02"));
        assert!(!may_move(b"RIFF0000WEBPVP8X\x0A\0\0\0\x10"));
        assert!(!may_move(b""));
    }
}
