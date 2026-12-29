//! Scaling pictures into the window on the CPU. Starting up a graphics
//! device takes longer than all of the program's own start, and a
//! window-sized area takes a few milliseconds this way.
//!
//! Pixels are premultiplied BGRA in a `u32`, as Windows bitmaps hold them.

use std::ops::Range;

use crate::view::{Place, Turn};

/// A picture at one size.
#[derive(Debug)]
pub struct Level {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

/// A picture together with its halves, quarters and so on: shrinking starts
/// from the nearest larger one, so every source pixel counts at any scale.
#[derive(Debug)]
pub struct Pyramid {
    pub levels: Vec<Level>,
    pub opaque: bool,
}

impl Level {
    /// A copy turned as it is shown.
    pub fn turned(&self, turn: Turn) -> Level {
        let (w, h) = turn.size((self.w, self.h));
        let mut px = vec![0; w * h];
        by_rows(&mut px, w, |first, part| {
            for (i, row) in part.chunks_exact_mut(w).enumerate() {
                for (x, out) in row.iter_mut().enumerate() {
                    let (mut sx, mut sy) = (x, first + i);
                    if turn.swap {
                        (sx, sy) = (sy, sx);
                    }
                    if turn.flip_x {
                        sx = self.w - 1 - sx;
                    }
                    if turn.flip_y {
                        sy = self.h - 1 - sy;
                    }
                    *out = self.px[sy * self.w + sx];
                }
            }
        });
        Level { w, h, px }
    }
}

/// Rows per thread below which more threads do not pay off.
const MIN_PIXELS: usize = 1 << 16;

/// Runs `job(first_row, rows)` over `px` split between threads.
fn by_rows(px: &mut [u32], w: usize, job: impl Fn(usize, &mut [u32]) + Sync) {
    let h = px.len() / w.max(1);
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get().min(8))
        .min(px.len() / MIN_PIXELS + 1);
    if threads == 1 || h < threads {
        job(0, px);
        return;
    }
    let rows = h.div_ceil(threads);
    std::thread::scope(|s| {
        for (i, part) in px.chunks_mut(rows * w).enumerate() {
            let job = &job;
            s.spawn(move || job(i * rows, part));
        }
    });
}

/// Channels spread to 16 bits each, to be added and multiplied at once.
fn spread(p: u32) -> u64 {
    let p = u64::from(p);
    (p | (p << 24)) & 0x00FF_00FF_00FF_00FF
}

fn unspread(p: u64) -> u32 {
    let p = p & 0x00FF_00FF_00FF_00FF;
    (p | (p >> 24)) as u32
}

const HALF: u64 = 0x0080_0080_0080_0080;

impl Pyramid {
    pub fn new(base: Level) -> Pyramid {
        let opaque = base.px.iter().all(|p| p >> 24 == 0xFF);
        let mut levels = vec![base];
        while let Some(last) = levels.last()
            && last.w.max(last.h) > 256
        {
            let next = half(last);
            levels.push(next);
        }
        Pyramid { levels, opaque }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.levels[0].w, self.levels[0].h)
    }
}

fn half(from: &Level) -> Level {
    let (w, h) = (from.w.div_ceil(2), from.h.div_ceil(2));
    let mut px = vec![0; w * h];
    by_rows(&mut px, w, |first, part| {
        for (i, out) in part.chunks_exact_mut(w).enumerate() {
            let y = (first + i) * 2;
            let row = |y: usize| &from.px[y * from.w..][..from.w];
            let (a, b) = (row(y), row((y + 1).min(from.h - 1)));
            for (x, out) in out.iter_mut().enumerate() {
                let (l, r) = (2 * x, (2 * x + 1).min(from.w - 1));
                let sum = spread(a[l]) + spread(a[r]) + spread(b[l]) + spread(b[r]);
                *out = unspread((sum + 0x0002_0002_0002_0002) >> 2);
            }
        }
    });
    Level { w, h, px }
}

/// The source pixels along one axis that make up one window pixel, as
/// offsets into the level, and their weights out of 256.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tap {
    at: [usize; 3],
    weight: [u64; 3],
}

/// Taps for the window pixels `range` of a picture's side `len` pixels long
/// on the screen and `n` in the level.
fn taps(range: Range<i32>, len: i32, n: usize, flip: bool, step: usize, smooth: bool) -> Vec<Tap> {
    let ratio = n as f64 / f64::from(len);
    let last = n - 1;
    range
        .map(|i| {
            let mut w = [0.0f64; 3];
            let start;
            if smooth && ratio < 1.0 {
                // Enlarging: between the two nearest pixel centres.
                let c = ((f64::from(i) + 0.5) * ratio - 0.5).clamp(0.0, last as f64);
                start = c as usize;
                w[1] = c - start as f64;
                w[0] = 1.0 - w[1];
            } else {
                // Shrinking, or showing the pixels as squares: by the
                // covered area.
                let a = f64::from(i) * ratio;
                let b = a + ratio;
                start = (a as usize).min(last);
                for (k, w) in w.iter_mut().enumerate() {
                    let cell = (start + k) as f64;
                    *w = (b.min(cell + 1.0) - a.max(cell)).max(0.0);
                }
            }
            let sum: f64 = w.iter().sum();
            let mut weight = w.map(|w| (w / sum * 256.0).round() as u64);
            // Rounding must not change the brightness.
            let big = (0..3).max_by_key(|&k| weight[k]).unwrap_or(0);
            weight[big] = weight[big] + 256 - weight.iter().sum::<u64>();
            let at = [0, 1, 2].map(|k| {
                let p = (start + k).min(last);
                step * if flip { last - p } else { p }
            });
            Tap { at, weight }
        })
        .collect()
}

/// What is seen where the picture is not.
#[derive(Debug, Clone, Copy)]
pub struct Ground {
    pub color: u32,
    /// Whether a transparent picture has a checkerboard behind it instead of
    /// the colour.
    pub board: bool,
}

/// Draws `picture` at `place` into the left `area` (width, height) of `out`,
/// whose rows are `stride` pixels long, over `ground`.
pub fn draw(
    out: &mut [u32],
    stride: usize,
    area: (usize, usize),
    picture: &Pyramid,
    turn: Turn,
    place: Place,
    ground: Ground,
) {
    let (aw, ah) = area;
    let clip = |start: i32, len: i32, area: usize| {
        let area = area as i32;
        start.clamp(0, area)..(start + len).clamp(0, area)
    };
    let (xs, ys) = (clip(place.x, place.w, aw), clip(place.y, place.h, ah));

    let mut level = 0;
    let mut scale = place.scale;
    while scale <= 0.5 && level + 1 < picture.levels.len() {
        scale *= 2.0;
        level += 1;
    }
    let level = &picture.levels[level];
    // Enlarged this much, single pixels are what one wants to see.
    let smooth = place.scale < 4.0;
    let (cols, rows) = ((level.w, turn.flip_x, 1), (level.h, turn.flip_y, level.w));
    let (across, down) = if turn.swap {
        (rows, cols)
    } else {
        (cols, rows)
    };
    let axis = |r: &Range<i32>, start: i32, len: i32, (n, flip, step): (usize, bool, usize)| {
        taps(r.start - start..r.end - start, len, n, flip, step, smooth)
    };
    let tx = axis(&xs, place.x, place.w, across);
    let ty = axis(&ys, place.y, place.h, down);
    // One to one: nothing to mix.
    let plain = across.0 as i32 == place.w && down.0 as i32 == place.h;
    let px = &level.px;
    let opaque = picture.opaque;

    by_rows(&mut out[..stride * ah], stride, |first, part| {
        for (i, line) in part.chunks_exact_mut(stride).enumerate() {
            let y = (first + i) as i32;
            let line = &mut line[..aw];
            if !ys.contains(&y) || xs.is_empty() {
                line.fill(ground.color);
                continue;
            }
            line[..xs.start as usize].fill(ground.color);
            line[xs.end as usize..].fill(ground.color);
            let v = &ty[(y - ys.start) as usize];
            let line = &mut line[xs.start as usize..xs.end as usize];
            if plain {
                for (out, t) in line.iter_mut().zip(&tx) {
                    *out = px[v.at[0] + t.at[0]];
                }
            } else {
                for (out, t) in line.iter_mut().zip(&tx) {
                    let mut sum = HALF;
                    for k in 0..3 {
                        if v.weight[k] == 0 {
                            continue;
                        }
                        let row = v.at[k];
                        let across = spread(px[row + t.at[0]]) * t.weight[0]
                            + spread(px[row + t.at[1]]) * t.weight[1]
                            + spread(px[row + t.at[2]]) * t.weight[2]
                            + HALF;
                        sum += ((across >> 8) & 0x00FF_00FF_00FF_00FF) * v.weight[k];
                    }
                    *out = unspread(sum >> 8);
                }
            }
            if !opaque {
                for (x, out) in line.iter_mut().enumerate() {
                    let x = x as i32 + xs.start;
                    let behind = if ground.board {
                        checker(x, y)
                    } else {
                        ground.color
                    };
                    *out = over(*out, behind);
                }
            }
        }
    });
}

/// The board seen through transparent pictures.
fn checker(x: i32, y: i32) -> u32 {
    if ((x >> 3) ^ (y >> 3)) & 1 == 0 {
        0xFFFF_FFFF
    } else {
        0xFFCC_CCCC
    }
}

pub fn over(top: u32, bottom: u32) -> u32 {
    let rest = u64::from(255 - (top >> 24));
    if rest == 0 {
        return top;
    }
    // Exact division by 255 for products of two bytes.
    let b = spread(bottom) * rest + HALF;
    let b = (b + ((b >> 8) & 0x00FF_00FF_00FF_00FF)) >> 8;
    // Codecs that round colour above alpha must not spill into a neighbour.
    let sum = spread(top) + (b & 0x00FF_00FF_00FF_00FF);
    let spill = (sum >> 8) & 0x0001_0001_0001_0001;
    unspread(sum | (spill * 0xFF))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::View;

    fn gray(v: u32) -> u32 {
        0xFF00_0000 | (v << 16) | (v << 8) | v
    }

    fn picture(w: usize, h: usize, f: impl Fn(usize, usize) -> u32) -> Pyramid {
        let px = (0..w * h).map(|i| f(i % w, i / w)).collect();
        Pyramid::new(Level { w, h, px })
    }

    fn show(p: &Pyramid, turn: Turn, place: Place, area: (usize, usize)) -> Vec<u32> {
        let mut out = vec![1; area.0 * area.1];
        let ground = Ground {
            color: 7,
            board: true,
        };
        draw(&mut out, area.0, area, p, turn, place, ground);
        out
    }

    #[test]
    fn transparent_pictures_show_the_board_or_the_ground() {
        // Nothing, half of white, and black.
        let p = picture(3, 1, |x, _| [0, 0x8080_8080, 0xFF00_0000][x]);
        let place = Place {
            x: 0,
            y: 0,
            w: 3,
            h: 1,
            scale: 1.0,
        };
        for (board, expect) in [
            (true, [0xFFFF_FFFF, 0xFFFF_FFFF, 0xFF00_0000]),
            (false, [0xFF1E_1E1E, 0xFF8F_8F8F, 0xFF00_0000]),
        ] {
            let ground = Ground {
                color: 0xFF1E_1E1E,
                board,
            };
            let mut out = [0; 3];
            draw(&mut out, 3, (3, 1), &p, Turn::from_exif(1), place, ground);
            assert_eq!(out, expect, "{board}");
        }
    }

    #[test]
    fn full_size_is_exact_in_every_turn() {
        // a b c
        // d e f
        let p = picture(3, 2, |x, y| gray((y * 3 + x) as u32));
        let expect: [[u32; 6]; 8] = [
            [0, 1, 2, 3, 4, 5],
            [2, 1, 0, 5, 4, 3],
            [5, 4, 3, 2, 1, 0],
            [3, 4, 5, 0, 1, 2],
            [0, 3, 1, 4, 2, 5],
            [3, 0, 4, 1, 5, 2],
            [5, 2, 4, 1, 3, 0],
            [2, 5, 1, 4, 0, 3],
        ];
        for (i, expect) in expect.iter().enumerate() {
            let turn = Turn::from_exif(i as u32 + 1);
            let (w, h) = turn.size((3, 2));
            let place = Place {
                x: 0,
                y: 0,
                w: w as i32,
                h: h as i32,
                scale: 1.0,
            };
            assert_eq!(show(&p, turn, place, (w, h)), expect.map(gray), "{}", i + 1);
            let turned = p.levels[0].turned(turn);
            assert_eq!((turned.w, turned.h), (w, h));
            assert_eq!(turned.px, expect.map(gray), "{}", i + 1);
        }
    }

    #[test]
    fn background_around_and_clipping() {
        let p = picture(2, 2, |x, _| gray(x as u32 * 9));
        let place = Place {
            x: 1,
            y: -1,
            w: 2,
            h: 2,
            scale: 1.0,
        };
        let out = show(&p, Turn::default(), place, (4, 2));
        assert_eq!(out, [7, gray(0), gray(9), 7, 7, 7, 7, 7]);
    }

    #[test]
    fn flat_colour_stays_at_any_scale_and_turn() {
        let p = picture(1237, 811, |_, _| 0xFF12_80FE);
        for scale in [0.013, 0.1, 0.33, 0.5, 0.77, 1.0, 1.5, 3.9, 4.0, 17.3] {
            for exif in [1, 6] {
                let turn = Turn::from_exif(exif);
                let (w, h) = turn.size(p.size());
                let (picture, window) = ((w as f64, h as f64), (200.0, 150.0));
                let mut view = View::FIT;
                view.zoom_to(scale, (30.0, 40.0), picture, window);
                let place = view.place(picture, window);
                let out = show(&p, turn, place, (200, 150));
                assert!(out.iter().all(|&c| c == 0xFF12_80FE || c == 7), "{scale}");
            }
        }
    }

    #[test]
    fn shrinking_averages() {
        // One-pixel stripes turn gray instead of flickering.
        let p = picture(2048, 2048, |x, _| gray(if x % 2 == 0 { 0 } else { 255 }));
        let place = Place {
            x: 0,
            y: 0,
            w: 512,
            h: 512,
            scale: 0.25,
        };
        let out = show(&p, Turn::default(), place, (512, 512));
        assert!(out.iter().all(|&c| (c & 0xFF).abs_diff(128) <= 1));
    }

    #[test]
    fn enlarged_pixels_are_squares() {
        let p = picture(2, 1, |x, _| gray(x as u32 * 255));
        let place = Place {
            x: 0,
            y: 0,
            w: 16,
            h: 8,
            scale: 8.0,
        };
        let out = show(&p, Turn::default(), place, (16, 8));
        assert!(out[..8].iter().all(|&c| c == gray(0)));
        assert!(out[8..16].iter().all(|&c| c == gray(255)));
    }

    #[test]
    fn transparency() {
        assert_eq!(over(0, 0xFFCC_CCCC), 0xFFCC_CCCC);
        assert_eq!(over(0xFF01_0203, 0xFFFF_FFFF), 0xFF01_0203);
        assert_eq!(over(0x8000_0000, 0xFFFF_FFFF), 0xFF7F_7F7F);
        // Colour above alpha saturates.
        assert_eq!(over(0x80FF_0000, 0xFFFF_FFFF), 0xFFFF_7F7F);
    }

    #[test]
    fn tiny_pictures() {
        for (w, h) in [(1, 1), (1, 5000), (5000, 1)] {
            let p = picture(w, h, |_, _| gray(50));
            let size = (w as f64, h as f64);
            let place = View::FIT.place(size, (300.0, 200.0));
            let out = show(&p, Turn::default(), place, (300, 200));
            assert!(out.contains(&gray(50)));
        }
    }
}
