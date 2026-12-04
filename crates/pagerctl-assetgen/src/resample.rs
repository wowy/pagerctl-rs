//! Pillow's bilinear resize, exactly: `Image.resize(size, Image.BILINEAR)` for 8-bit images,
//! from `libImaging/Resample.c`.
//!
//! Each output pixel is a weighted sum of the input pixels under a triangle filter that widens
//! with the downscale factor, in 22-bit fixed point. The two passes (rows, then columns, unless
//! the height shrinks by more than twice what the width does) round in between, so their order
//! is part of the result.

use pagerctl::formats::Plane;

/// Fixed-point fraction bits for the filter weights (Pillow's `PRECISION_BITS`).
const PRECISION_BITS: u32 = 32 - 8 - 2;

/// The weights for one output pixel: the first input index and the weights from there.
struct Tap {
    start: usize,
    weights: Vec<i32>,
}

/// Pillow's `precompute_coeffs` and `normalize_coeffs_8bpc` for scaling `in_size` to
/// `out_size` along one axis.
fn taps(in_size: usize, out_size: usize) -> Vec<Tap> {
    // The box is (0, in_size), held as a float in Pillow.
    let in1 = in_size as f32;
    let scale = f64::from(in1) / out_size as f64;
    let filterscale = scale.max(1.0);
    let support = filterscale; // the bilinear filter's support is 1
    let inv_filterscale = 1.0 / filterscale;
    (0..out_size)
        .map(|xx| {
            let center = (xx as f64 + 0.5) * scale;
            // C's (int) cast truncates toward zero, as `as` does.
            let xmin = ((center - support + 0.5) as i64).max(0);
            let xmax = ((center + support + 0.5) as i64).min(in_size as i64);
            let n = (xmax - xmin).max(0);
            let raw: Vec<f64> = (0..n)
                .map(|x| bilinear(((x + xmin) as f64 - center + 0.5) * inv_filterscale))
                .collect();
            let total: f64 = raw.iter().sum();
            let weights = raw
                .iter()
                .map(|&w| if total != 0.0 { w / total } else { w })
                .map(|w| {
                    let w = w * f64::from(1u32 << PRECISION_BITS);
                    (if w < 0.0 { w - 0.5 } else { w + 0.5 }) as i32
                })
                .collect();
            Tap {
                start: xmin as usize,
                weights,
            }
        })
        .collect()
}

fn bilinear(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 { 1.0 - x } else { 0.0 }
}

/// Pillow's `clip8`: the fixed-point sum back to a byte.
fn clip8(sum: i32) -> u8 {
    (sum >> PRECISION_BITS).clamp(0, 255) as u8
}

fn apply<const N: usize>(tap: &Tap, pixel: impl Fn(usize) -> [u8; N]) -> [u8; N] {
    let mut sums = [1i32 << (PRECISION_BITS - 1); N];
    for (i, &w) in tap.weights.iter().enumerate() {
        let px = pixel(tap.start + i);
        for (s, &v) in sums.iter_mut().zip(&px) {
            *s += i32::from(v) * w;
        }
    }
    sums.map(clip8)
}

fn horizontal<const N: usize>(src: &Plane<[u8; N]>, out_w: usize) -> Plane<[u8; N]> {
    let taps = taps(src.width(), out_w);
    let data = (0..src.height())
        .flat_map(|r| {
            let row = src.row(r);
            taps.iter()
                .map(move |t| apply(t, |c| row[c]))
                .collect::<Vec<_>>()
        })
        .collect();
    Plane::new(out_w, src.height(), data)
}

fn vertical<const N: usize>(src: &Plane<[u8; N]>, out_h: usize) -> Plane<[u8; N]> {
    let taps = taps(src.height(), out_h);
    let data = taps
        .iter()
        .flat_map(|t| (0..src.width()).map(move |c| apply(t, |r| src.get(r, c))))
        .collect();
    Plane::new(src.width(), out_h, data)
}

/// Resizes `src` to `out_w` × `out_h` with Pillow's bilinear filter, each of the `N` channels
/// on its own. The same size gives a copy, as `Image.resize` does.
pub fn resize<const N: usize>(src: &Plane<[u8; N]>, out_w: usize, out_h: usize) -> Plane<[u8; N]> {
    let (w, h) = (src.width() as i64, src.height() as i64);
    let need_horizontal = out_w as i64 != w;
    let need_vertical = out_h as i64 != h;
    let horizontal_first = !(h - out_h as i64 > 0 && h - out_h as i64 > (w - out_w as i64) * 2);
    match (need_horizontal, need_vertical) {
        (false, false) => src.clone(),
        (true, false) => horizontal(src, out_w),
        (false, true) => vertical(src, out_h),
        (true, true) if horizontal_first => vertical(&horizontal(src, out_w), out_h),
        (true, true) => horizontal(&vertical(src, out_h), out_w),
    }
}

/// Pillow's `MULDIV255`: `a * b / 255`, rounded.
fn muldiv255(a: u8, b: u8) -> u8 {
    let t = u32::from(a) * u32::from(b) + 128;
    (((t >> 8) + t) >> 8) as u8
}

/// RGBA to premultiplied RGBa, as Pillow's `rgbA2rgba`.
pub fn premultiply(px: [u8; 4]) -> [u8; 4] {
    let a = px[3];
    [
        muldiv255(px[0], a),
        muldiv255(px[1], a),
        muldiv255(px[2], a),
        a,
    ]
}

/// RGBa back to RGBA, as Pillow's `rgba2rgbA`.
pub fn unpremultiply(px: [u8; 4]) -> [u8; 4] {
    let a = px[3];
    if a == 0 || a == 255 {
        return px;
    }
    let un = |c: u8| (255 * u32::from(c) / u32::from(a)).min(255) as u8;
    [un(px[0]), un(px[1]), un(px[2]), a]
}

/// Resizes RGBA as Pillow does: premultiplied, unless the size is unchanged.
pub fn resize_rgba(src: &Plane<[u8; 4]>, out_w: usize, out_h: usize) -> Plane<[u8; 4]> {
    if (src.width(), src.height()) == (out_w, out_h) {
        return src.clone();
    }
    resize(&src.map(premultiply), out_w, out_h).map(unpremultiply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Plane<[u8; 1]> {
        Plane::new(
            w,
            h,
            (0..h)
                .flat_map(|r| (0..w).map(move |c| (r, c)))
                .map(|(r, c)| [f(r, c)])
                .collect(),
        )
    }

    #[test]
    fn weights_sum_to_one_in_fixed_point() {
        for (i, o) in [(10, 3), (3, 10), (480, 222), (7, 7), (1, 5), (5, 1)] {
            for t in taps(i, o) {
                let sum: i32 = t.weights.iter().sum();
                assert!(
                    (sum - (1 << PRECISION_BITS)).abs() <= t.weights.len() as i32,
                    "{i}->{o}: {sum}"
                );
                assert!(t.start + t.weights.len() <= i);
            }
        }
    }

    #[test]
    fn a_flat_image_stays_flat_and_same_size_copies() {
        let img = gray(13, 7, |_, _| 77);
        for (w, h) in [(5, 3), (26, 14), (13, 2), (1, 1)] {
            assert!(resize(&img, w, h).data().iter().all(|&[v]| v == 77));
        }
        let ramp = gray(4, 3, |r, c| (r * 10 + c) as u8);
        assert_eq!(resize(&ramp, 4, 3), ramp);
    }

    #[test]
    fn halving_weighs_three_inputs_at_the_edges() {
        // Scale 2: the filter spans four inputs at 1:3:3:1, but at either edge one falls off
        // and the other three are renormalized to 3:3:1 (or 1:3:3).
        let img = gray(4, 1, |_, c| [0, 100, 200, 40][c]);
        // (0*3 + 100*3 + 200) / 7 = 71.4; (100 + 200*3 + 40*3) / 7 = 117.1
        assert_eq!(resize(&img, 2, 1).data(), [[71], [117]]);
    }

    #[test]
    fn premultiply_round_trip_follows_pillow() {
        assert_eq!(premultiply([255, 128, 0, 128]), [128, 64, 0, 128]);
        assert_eq!(unpremultiply([128, 64, 0, 128]), [255, 127, 0, 128]);
        assert_eq!(unpremultiply([9, 9, 9, 0]), [9, 9, 9, 0]);
        assert_eq!(unpremultiply([200, 0, 0, 100]), [255, 0, 0, 100]);
    }
}
