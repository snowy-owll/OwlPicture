//! Where the picture is on the screen: turning, zooming and moving. Only
//! numbers here, no drawing.

/// How a stored picture is turned to be shown. A shown pixel (x, y) is the
/// stored pixel (x, y), or (y, x) with `swap`; the flips then count the
/// stored column or row from the other end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Turn {
    pub swap: bool,
    pub flip_x: bool,
    pub flip_y: bool,
}

impl Turn {
    /// From the EXIF orientation tag (1 to 8).
    pub fn from_exif(orientation: u32) -> Turn {
        let (swap, flip_x, flip_y) = match orientation {
            2 => (false, true, false),
            3 => (false, true, true),
            4 => (false, false, true),
            5 => (true, false, false),
            6 => (true, false, true),
            7 => (true, true, true),
            8 => (true, true, false),
            _ => (false, false, false),
        };
        Turn {
            swap,
            flip_x,
            flip_y,
        }
    }

    /// Turned further by a quarter clockwise.
    pub fn right(self) -> Turn {
        Turn {
            swap: !self.swap,
            flip_x: self.flip_x ^ self.swap,
            flip_y: self.flip_y ^ !self.swap,
        }
    }

    pub fn right_times(self, quarters: u8) -> Turn {
        (0..quarters % 4).fold(self, |t, _| t.right())
    }

    /// The size shown of a picture stored with this size.
    pub fn size(self, (w, h): (usize, usize)) -> (usize, usize) {
        if self.swap { (h, w) } else { (w, h) }
    }
}

const MAX_SCALE: f64 = 64.0;
const MIN_SCALE: f64 = 0.01;

/// Scale and position. Sizes are of the picture as shown and of the window
/// area, both in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// `None`: fitted into the window, small pictures at their own size.
    scale: Option<f64>,
    /// The picture's point in the middle of the window.
    center: (f64, f64),
}

/// The picture's rectangle in the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f64,
}

pub type Size = (f64, f64);

impl View {
    pub const FIT: View = View {
        scale: None,
        center: (0.0, 0.0),
    };

    pub fn scale(&self, picture: Size, window: Size) -> f64 {
        self.scale.unwrap_or_else(|| {
            (window.0 / picture.0)
                .min(window.1 / picture.1)
                .clamp(1e-6, 1.0)
        })
    }

    pub fn place(&self, picture: Size, window: Size) -> Place {
        let scale = self.scale(picture, window);
        let axis = |picture: f64, window: f64, center: f64| {
            let len = (picture * scale).round().max(1.0);
            let start = if self.scale.is_none() || len <= window {
                (window - len) / 2.0
            } else {
                (window / 2.0 - center * scale).clamp(window - len, 0.0)
            };
            (start.round() as i32, len as i32)
        };
        let (x, w) = axis(picture.0, window.0, self.center.0);
        let (y, h) = axis(picture.1, window.1, self.center.1);
        Place { x, y, w, h, scale }
    }

    /// Changes the scale so that the point under `at` stays there.
    pub fn zoom_to(&mut self, scale: f64, at: (f64, f64), picture: Size, window: Size) {
        let old = self.place(picture, window);
        // A picture smaller than the limit allows can still be fitted.
        let lowest = MIN_SCALE.min(old.scale);
        let scale = scale.clamp(lowest, MAX_SCALE);
        let axis = |at: f64, start: i32, picture: f64, window: f64| {
            let point = ((at - f64::from(start)) / old.scale).clamp(0.0, picture);
            point + (window / 2.0 - at) / scale
        };
        self.center = (
            axis(at.0, old.x, picture.0, window.0),
            axis(at.1, old.y, picture.1, window.1),
        );
        self.scale = Some(scale);
        self.settle(picture, window);
    }

    /// Zooms by a factor, stopping at 100 % on the way past it.
    pub fn zoom_by(&mut self, factor: f64, at: (f64, f64), picture: Size, window: Size) {
        let old = self.scale(picture, window);
        let mut new = old * factor;
        let near = |v: f64| (v - 1.0).abs() < 1e-6;
        if near(new) || (!near(old) && (old < 1.0) != (new < 1.0)) {
            new = 1.0;
        }
        self.zoom_to(new, at, picture, window);
    }

    /// Moves the picture by screen pixels.
    pub fn pan(&mut self, dx: f64, dy: f64, picture: Size, window: Size) {
        if let Some(scale) = self.scale {
            self.center.0 -= dx / scale;
            self.center.1 -= dy / scale;
            self.settle(picture, window);
        }
    }

    /// Follows a quarter turn of the picture, whose size before it is given.
    pub fn turn(&mut self, right: bool, picture: Size) {
        let (x, y) = self.center;
        self.center = if right {
            (picture.1 - y, x)
        } else {
            (y, picture.0 - x)
        };
    }

    /// Takes the middle back from beyond the picture's edges, so that
    /// moving the other way answers at once.
    fn settle(&mut self, picture: Size, window: Size) {
        let Some(scale) = self.scale else { return };
        let axis = |center: f64, picture: f64, window: f64| {
            let half = window / 2.0 / scale;
            if picture <= 2.0 * half {
                picture / 2.0
            } else {
                center.clamp(half, picture - half)
            }
        };
        self.center = (
            axis(self.center.0, picture.0, window.0),
            axis(self.center.1, picture.1, window.1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns() {
        // Orientations 1, 6, 3, 8 are quarter turns; 2, 7, 4, 5 mirrored ones.
        for cycle in [[1, 6, 3, 8], [2, 7, 4, 5]] {
            for i in 0..4 {
                assert_eq!(
                    Turn::from_exif(cycle[i]).right(),
                    Turn::from_exif(cycle[(i + 1) % 4])
                );
            }
        }
        assert_eq!(Turn::default().right_times(5), Turn::from_exif(6));
        assert_eq!(Turn::from_exif(6).size((4, 3)), (3, 4));
    }

    #[test]
    fn fitting() {
        let p = View::FIT.place((4000.0, 2000.0), (1000.0, 1000.0));
        assert_eq!((p.x, p.y, p.w, p.h), (0, 250, 1000, 500));
        // Small pictures are not blown up.
        let p = View::FIT.place((100.0, 50.0), (1000.0, 1000.0));
        assert_eq!((p.x, p.y, p.w, p.h), (450, 475, 100, 50));
        // Extreme proportions keep at least a pixel.
        assert_eq!(View::FIT.place((9000.0, 1.0), (300.0, 300.0)).h, 1);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor() {
        let (picture, window) = ((4000.0, 3000.0), (800.0, 600.0));
        let mut v = View::FIT;
        v.zoom_to(1.0, (400.0, 300.0), picture, window);
        let at = (500.0, 200.0);
        let point = |v: &View| {
            let p = v.place(picture, window);
            (
                (at.0 - f64::from(p.x)) / p.scale,
                (at.1 - f64::from(p.y)) / p.scale,
            )
        };
        let before = point(&v);
        v.zoom_by(1.25, at, picture, window);
        let after = point(&v);
        assert!((before.0 - after.0).abs() < 1.0 && (before.1 - after.1).abs() < 1.0);
    }

    #[test]
    fn zoom_stops_at_full_size_and_at_the_limits() {
        let (picture, window, at) = ((1000.0, 1000.0), (900.0, 900.0), (450.0, 450.0));
        let mut v = View::FIT;
        v.zoom_by(1.25, at, picture, window);
        assert_eq!(v.scale(picture, window), 1.0);
        v.zoom_by(1.25, at, picture, window);
        assert_eq!(v.scale(picture, window), 1.25);
        v.zoom_by(0.5, at, picture, window);
        assert_eq!(v.scale(picture, window), 1.0);
        v.zoom_by(1e9, at, picture, window);
        assert_eq!(v.scale(picture, window), 64.0);
        v.zoom_by(1e-9, at, picture, window);
        v.zoom_by(1e-9, at, picture, window);
        assert_eq!(v.scale(picture, window), 0.01);
    }

    #[test]
    fn panning_stops_at_the_edges() {
        let (picture, window) = ((1000.0, 100.0), (500.0, 500.0));
        let mut v = View::FIT;
        v.zoom_to(1.0, (250.0, 250.0), picture, window);
        v.pan(1e6, 1e6, picture, window);
        let p = v.place(picture, window);
        assert_eq!((p.x, p.y), (0, 200));
        v.pan(-10.0, 0.0, picture, window);
        assert_eq!(v.place(picture, window).x, -10);
        v.pan(-1e6, 0.0, picture, window);
        assert_eq!(v.place(picture, window).x, -500);
    }

    #[test]
    fn turning_keeps_the_middle() {
        let mut v = View {
            scale: Some(1.0),
            center: (10.0, 20.0),
        };
        v.turn(true, (100.0, 50.0));
        assert_eq!(v.center, (30.0, 10.0));
        v.turn(false, (50.0, 100.0));
        assert_eq!(v.center, (10.0, 20.0));
    }
}
