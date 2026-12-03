//! Drawing primitives, ported from pagerctl.py's.
//!
//! Everything is built on [`Pager::fill_rect`], which follows pagerctl.py exactly, including its
//! lack of clipping: a native row whose column span does not fit in the buffer is dropped whole,
//! and rows outside the buffer are skipped. Arithmetic is done in i64, so no i32 input overflows.
//!
//! As in pagerctl.py, [`line`](Pager::line), [`circle`](Pager::circle) and
//! [`fill_circle`](Pager::fill_circle) take one step per pixel of length or radius, on screen or
//! not: their run time grows with the size asked for, up to billions of steps near `i32::MAX`.

use crate::backend::Backend;
use crate::color::Color;
use crate::pager::Pager;
use crate::{NATIVE_HEIGHT, NATIVE_WIDTH};

const NW: i64 = NATIVE_WIDTH as i64;
const NH: i64 = NATIVE_HEIGHT as i64;

impl<B: Backend> Pager<B> {
    /// Fills a `w`×`h` box at logical (`x`, `y`). Nothing is drawn if `w` or `h` is not positive.
    ///
    /// No clipping, as in pagerctl.py: in native space (portrait, 222 wide) a row that runs past
    /// the left or right edge is dropped whole, and rows above or below the buffer are skipped.
    /// So a box crossing a native side edge draws nothing at all.
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color) {
        self.fill_box(x.into(), y.into(), w.into(), h.into(), color);
    }

    /// A one-pixel outline: four lines, drawn exactly as pagerctl.py's `rect` draws them, so a
    /// zero or negative width or height still draws the two lines along the other dimension.
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color) {
        let (x, y, w, h) = (i64::from(x), i64::from(y), i64::from(w), i64::from(h));
        self.fill_box(x, y, w, 1, color);
        self.fill_box(x, y + h - 1, w, 1, color);
        self.fill_box(x, y, 1, h, color);
        self.fill_box(x + w - 1, y, 1, h, color);
    }

    pub fn hline(&mut self, x: i32, y: i32, w: i32, color: Color) {
        self.fill_rect(x, y, w, 1, color);
    }

    pub fn vline(&mut self, x: i32, y: i32, h: i32, color: Color) {
        self.fill_rect(x, y, 1, h, color);
    }

    pub fn pixel(&mut self, x: i32, y: i32, color: Color) {
        self.fill_rect(x, y, 1, 1, color);
    }

    /// A Bresenham line from (`x0`, `y0`) to (`x1`, `y1`), both ends included.
    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: Color) {
        let (mut x0, mut y0, x1, y1) = (i64::from(x0), i64::from(y0), i64::from(x1), i64::from(y1));
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            self.fill_box(x0, y0, 1, 1, color);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    /// A filled circle of radius `r`, one horizontal line per row. Nothing for a negative `r`.
    pub fn fill_circle(&mut self, cx: i32, cy: i32, r: i32, color: Color) {
        let (cx, cy, r) = (i64::from(cx), i64::from(cy), i64::from(r));
        for dy in -r..=r {
            let dx = half_width(r, dy);
            self.fill_box(cx - dx, cy + dy, 2 * dx + 1, 1, color);
        }
    }

    /// A midpoint circle outline of radius `r`. Nothing for a negative `r`; radius 0 is a pixel.
    pub fn circle(&mut self, cx: i32, cy: i32, r: i32, color: Color) {
        let (cx, cy) = (i64::from(cx), i64::from(cy));
        let (mut x, mut y, mut err) = (i64::from(r), 0, 1 - i64::from(r));
        while x >= y {
            for (px, py) in [
                (x, y),
                (y, x),
                (-x, y),
                (-y, x),
                (x, -y),
                (y, -x),
                (-x, -y),
                (-y, -x),
            ] {
                self.fill_box(cx + px, cy + py, 1, 1, color);
            }
            y += 1;
            if err < 0 {
                err += 2 * y + 1;
            } else {
                x -= 1;
                err += 2 * (y - x) + 1;
            }
        }
    }

    /// Fills `len` native pixels from (`row`, `col`), or nothing if any of them would fall outside
    /// the buffer: how pagerctl.py writes glyph spans.
    pub(crate) fn fill_span(&mut self, row: i64, col: i64, len: i64, color: Color) {
        if (0..NH).contains(&row) && col >= 0 && col + len <= NW {
            let start = row as usize * NATIVE_WIDTH + col as usize;
            self.back[start..start + len as usize].fill(color.0);
        }
    }

    /// pagerctl.py's `fill_rect`, on unbounded coordinates.
    fn fill_box(&mut self, x: i64, y: i64, w: i64, h: i64, color: Color) {
        if w <= 0 || h <= 0 {
            return;
        }
        let b = self.rotation().box_native(x, y, w, h);
        // The column span is the same for every row of the box, so the whole-row drop is all or
        // nothing.
        if b.col < 0 || b.col + b.cols > NW {
            return;
        }
        let (col, cols) = (b.col as usize, b.cols as usize);
        for row in b.row.max(0)..(b.row + b.rows).min(NH) {
            let start = row as usize * NATIVE_WIDTH + col;
            self.back[start..start + cols].fill(color.0);
        }
    }
}

/// Half the width of a filled circle's row `dy` (|dy| <= r): pagerctl.py's
/// `int((r*r - dy*dy) ** 0.5)`.
///
/// The exact integer square root gives the same answer whenever the float one truncates
/// correctly, and it always does below r ≈ 4.7e7: the root of a non-square m below an integer n
/// is at least 1/(2n) short of n, which is more than an ulp of n until n² exceeds 2^51. A perfect
/// square's root is exact in both. Staying in integers also spares the Pager, which has no FPU, a
/// software square root per row.
fn half_width(r: i64, dy: i64) -> i64 {
    (r * r - dy * dy).isqrt()
}

#[cfg(test)]
mod tests {
    use super::half_width;
    use crate::{Color, Config, FakeBackend, Pager, Rotation};

    #[test]
    fn half_width_matches_truncated_float_sqrt() {
        let check = |r: i64, dy: i64| {
            let float = ((r * r - dy * dy) as f64).sqrt() as i64;
            assert_eq!(half_width(r, dy), float, "r={r} dy={dy}");
        };
        // Every row of every radius a screen could show, and then some.
        for r in 0..=1200 {
            for dy in -r..=r {
                check(r, dy);
            }
        }
        // Large radii, rows near the center and near the ends, where roots sit closest to and
        // farthest from whole numbers.
        for r in [46_340, 1_000_003, 10_000_019, 47_000_000] {
            for dy in (0..=64).chain(r - 64..=r) {
                check(r, dy);
            }
        }
    }

    fn pager(rot: Rotation) -> Pager<FakeBackend> {
        let mut p = Pager::with_backend(FakeBackend::new(), Config::default()).unwrap();
        p.set_rotation(rot);
        p
    }

    fn lit(p: &Pager<FakeBackend>) -> usize {
        p.back.iter().filter(|&&px| px != 0).count()
    }

    #[test]
    fn fill_rect_skips_rows_off_the_top_and_bottom() {
        // At 0°, native rows are logical rows: 3 of the 5 rows are on screen.
        let mut p = pager(Rotation::R0);
        p.fill_rect(10, 477, 4, 5, Color::WHITE);
        assert_eq!(lit(&p), 3 * 4);
    }

    #[test]
    fn fill_rect_crossing_a_native_side_draws_nothing() {
        let mut p = pager(Rotation::R0);
        p.fill_rect(-1, 10, 4, 5, Color::WHITE);
        p.fill_rect(220, 10, 4, 5, Color::WHITE);
        assert_eq!(lit(&p), 0);
        // At 270° native columns are logical y, so the bottom edge is the dropping one.
        let mut p = pager(Rotation::R270);
        p.fill_rect(10, 220, 4, 5, Color::WHITE);
        assert_eq!(lit(&p), 0);
        p.fill_rect(478, 10, 4, 5, Color::WHITE);
        assert_eq!(lit(&p), 2 * 5);
    }

    #[test]
    fn extreme_coordinates_do_not_overflow() {
        let mut p = pager(Rotation::R180);
        p.fill_rect(i32::MAX, i32::MAX, i32::MAX, i32::MAX, Color::WHITE);
        p.fill_rect(i32::MIN, i32::MIN, i32::MAX, i32::MAX, Color::WHITE);
        p.rect(i32::MIN, i32::MAX, i32::MAX, i32::MIN, Color::WHITE);
        assert_eq!(lit(&p), 0);
    }

    #[test]
    fn rect_with_zero_width_still_draws_its_sides() {
        let mut p = pager(Rotation::R0);
        p.rect(50, 50, 0, 10, Color::WHITE);
        // Two vertical lines, at x = 50 and x = 49.
        assert_eq!(lit(&p), 2 * 10);
    }

    #[test]
    fn radius_zero_and_negative() {
        let mut p = pager(Rotation::R0);
        p.circle(10, 10, -1, Color::WHITE);
        p.fill_circle(10, 10, -1, Color::WHITE);
        assert_eq!(lit(&p), 0);
        p.circle(10, 10, 0, Color::WHITE);
        assert_eq!(lit(&p), 1);
    }
}
