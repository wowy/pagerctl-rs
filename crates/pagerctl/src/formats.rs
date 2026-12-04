//! Writers for the asset formats the library reads, for host-side builders such as
//! `pagerctl-assetgen`. Behind the `encode` feature, so the device binary leaves them out.
//!
//! The formats, all little-endian, as pagerctl.py's `tools/build_assets.py` writes them:
//!
//! ```text
//! .fatlas  "FATL" u8 version=2 | u8 nrot
//!            per rotation: u16 rot | u8 nsizes
//!              per size: u8 size | u16 ascent | u16 line_h | u8 nglyphs
//!                per glyph: u8 codepoint | u8 advance | u8 rows | u16 nspans
//!                  per span: u8 row | u8 col | u8 len
//! .r565    "R565" u8 version=1 | u16 w | u16 h | w*h RGB565
//! .nbg     "NBG1" u16 rot | u16 nrows | u16 ncols | nrows*ncols RGB565
//! .nspr    "NSPR" u16 rot | u16 nrows | u16 ncols
//!            per row: u16 nruns | per run: u16 col | u16 len | len RGB565
//! ```
//!
//! Glyphs, `.nbg` and `.nspr` are stored native: already turned for their rotation, with
//! [`Plane::to_native`].

use std::fmt;

/// A row-major grid of values: pixels, coverage or alpha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plane<T> {
    width: usize,
    height: usize,
    data: Vec<T>,
}

impl<T: Copy> Plane<T> {
    /// # Panics
    ///
    /// If `data` does not hold `width * height` values.
    pub fn new(width: usize, height: usize, data: Vec<T>) -> Self {
        assert_eq!(
            data.len(),
            width * height,
            "plane data does not match its size"
        );
        Self {
            width,
            height,
            data,
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn data(&self) -> &[T] {
        &self.data
    }

    pub fn row(&self, r: usize) -> &[T] {
        &self.data[r * self.width..(r + 1) * self.width]
    }

    pub fn get(&self, r: usize, c: usize) -> T {
        self.data[r * self.width + c]
    }

    /// The same values with `f` applied to each.
    pub fn map<U: Copy>(&self, f: impl FnMut(T) -> U) -> Plane<U> {
        Plane::new(
            self.width,
            self.height,
            self.data.iter().copied().map(f).collect(),
        )
    }

    /// Turns a plane drawn for rotation `rot` into native orientation, as `build_assets.py`'s
    /// `to_native_u16`: counter-clockwise by 90° for 270 (numpy's `rot90(k=1)`), by 270° for 90,
    /// by 180° for 180. Any other rotation is stored as drawn.
    pub fn to_native(&self, rot: u16) -> Plane<T> {
        let (w, h) = (self.width, self.height);
        match rot {
            // out[i][j] = in[j][w-1-i]
            270 => Plane::new(
                h,
                w,
                (0..w)
                    .flat_map(|i| (0..h).map(move |j| (i, j)))
                    .map(|(i, j)| self.get(j, w - 1 - i))
                    .collect(),
            ),
            // out[i][j] = in[h-1-j][i]
            90 => Plane::new(
                h,
                w,
                (0..w)
                    .flat_map(|i| (0..h).map(move |j| (i, j)))
                    .map(|(i, j)| self.get(h - 1 - j, i))
                    .collect(),
            ),
            180 => Plane::new(w, h, self.data.iter().rev().copied().collect()),
            _ => self.clone(),
        }
    }
}

/// A value that does not fit its field in the format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeError(String);

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EncodeError {}

fn fits<T: TryFrom<usize>>(n: usize, what: &str) -> Result<T, EncodeError> {
    T::try_from(n).map_err(|_| EncodeError(format!("{what} is {n}, too many for the format")))
}

/// One rotation of a `.fatlas`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtlasRotation {
    pub rot: u16,
    pub sizes: Vec<AtlasSize>,
}

/// One pixel size of a font, at one rotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtlasSize {
    pub size: u8,
    pub ascent: u16,
    pub line_height: u16,
    pub glyphs: Vec<AtlasGlyph>,
}

/// One glyph: its pen advance, its height in native rows, and its opaque spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtlasGlyph {
    pub codepoint: u8,
    pub advance: u8,
    pub rows: u8,
    pub spans: Vec<Span>,
}

/// A horizontal run of opaque pixels in a glyph, in native rows and columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub row: u8,
    pub col: u8,
    pub len: u8,
}

/// Writes a `.fatlas`. Fails if a count outgrows its field: more than 255 rotations, sizes or
/// glyphs, or 65535 spans in a glyph.
pub fn encode_fatlas(rotations: &[AtlasRotation]) -> Result<Vec<u8>, EncodeError> {
    let mut out = b"FATL".to_vec();
    out.push(2);
    out.push(fits(rotations.len(), "the number of rotations")?);
    for rot in rotations {
        out.extend(rot.rot.to_le_bytes());
        out.push(fits(rot.sizes.len(), "the number of sizes")?);
        for size in &rot.sizes {
            out.push(size.size);
            out.extend(size.ascent.to_le_bytes());
            out.extend(size.line_height.to_le_bytes());
            out.push(fits(size.glyphs.len(), "the number of glyphs")?);
            for g in &size.glyphs {
                out.extend([g.codepoint, g.advance, g.rows]);
                let n: u16 = fits(g.spans.len(), "the number of spans in a glyph")?;
                out.extend(n.to_le_bytes());
                for s in &g.spans {
                    out.extend([s.row, s.col, s.len]);
                }
            }
        }
    }
    Ok(out)
}

/// The opaque spans of a coverage mask: runs of values above 127 along each row, cut into
/// pieces of at most 255, as `(row, col, len)`.
pub fn mask_spans(mask: &Plane<u8>) -> Vec<(usize, usize, usize)> {
    let mut spans = Vec::new();
    for r in 0..mask.height() {
        for (start, len) in runs(mask.row(r), |&v| v > 127) {
            let mut s = start;
            let mut left = len;
            while left > 0 {
                let piece = left.min(255);
                spans.push((r, s, piece));
                s += piece;
                left -= piece;
            }
        }
    }
    spans
}

/// The `(start, len)` of each run of values matching `pred`.
fn runs<T>(line: &[T], pred: impl Fn(&T) -> bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut c = 0;
    while c < line.len() {
        if pred(&line[c]) {
            let s = c;
            while c < line.len() && pred(&line[c]) {
                c += 1;
            }
            out.push((s, c - s));
        } else {
            c += 1;
        }
    }
    out
}

fn dim(n: usize, what: &str) -> Result<u16, EncodeError> {
    fits(n, what)
}

/// Writes an `.r565`: an image's full-size pixels, as drawn (not native).
pub fn encode_r565(image: &Plane<u16>) -> Result<Vec<u8>, EncodeError> {
    let mut out = b"R565".to_vec();
    out.push(1);
    out.extend(dim(image.width(), "the width")?.to_le_bytes());
    out.extend(dim(image.height(), "the height")?.to_le_bytes());
    out.extend(image.data().iter().flat_map(|px| px.to_le_bytes()));
    Ok(out)
}

fn native_header(magic: &[u8], rot: u16, native: &Plane<u16>) -> Result<Vec<u8>, EncodeError> {
    let mut out = magic.to_vec();
    out.extend(rot.to_le_bytes());
    out.extend(dim(native.height(), "the row count")?.to_le_bytes());
    out.extend(dim(native.width(), "the column count")?.to_le_bytes());
    Ok(out)
}

/// Writes an `.nbg`: an opaque image, native, for rotation `rot`.
pub fn encode_nbg(rot: u16, native: &Plane<u16>) -> Result<Vec<u8>, EncodeError> {
    let mut out = native_header(b"NBG1", rot, native)?;
    out.extend(native.data().iter().flat_map(|px| px.to_le_bytes()));
    Ok(out)
}

/// Writes an `.nspr`: a sprite, native, for rotation `rot`, keeping the pixels whose alpha is
/// above 127.
///
/// # Panics
///
/// If `alpha` is not the same size as `native`.
pub fn encode_nspr(
    rot: u16,
    native: &Plane<u16>,
    alpha: &Plane<u8>,
) -> Result<Vec<u8>, EncodeError> {
    assert_eq!(
        (native.width(), native.height()),
        (alpha.width(), alpha.height()),
        "alpha does not match the pixels"
    );
    let mut out = native_header(b"NSPR", rot, native)?;
    for r in 0..native.height() {
        let runs = runs(alpha.row(r), |&a| a > 127);
        out.extend(fits::<u16>(runs.len(), "the number of runs in a row")?.to_le_bytes());
        for (col, len) in runs {
            out.extend(dim(col, "a run's column")?.to_le_bytes());
            out.extend(dim(len, "a run's length")?.to_le_bytes());
            out.extend(
                native.row(r)[col..col + len]
                    .iter()
                    .flat_map(|px| px.to_le_bytes()),
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, FakeBackend, Font, Image, Pager, Rotation};

    fn plane(w: usize, h: usize) -> Plane<u16> {
        Plane::new(w, h, (0..(w * h) as u16).collect())
    }

    #[test]
    fn to_native_matches_numpy_rot90() {
        // [[0,1,2],[3,4,5]]
        let p = plane(3, 2);
        // rot90(k=1): [[2,5],[1,4],[0,3]]
        assert_eq!(p.to_native(270), Plane::new(2, 3, vec![2, 5, 1, 4, 0, 3]));
        // rot90(k=3): [[3,0],[4,1],[5,2]]
        assert_eq!(p.to_native(90), Plane::new(2, 3, vec![3, 0, 4, 1, 5, 2]));
        // rot90(k=2): [[5,4,3],[2,1,0]]
        assert_eq!(p.to_native(180), Plane::new(3, 2, vec![5, 4, 3, 2, 1, 0]));
        assert_eq!(p.to_native(0), p);
        assert_eq!(p.to_native(45), p);
    }

    #[test]
    fn spans_split_at_255_and_need_more_than_127() {
        let mut row = vec![0u8; 600];
        row[1] = 127;
        row[2..5].fill(128);
        row[10..600].fill(255);
        let mask = Plane::new(600, 2, [vec![0; 600], row].concat());
        assert_eq!(
            mask_spans(&mask),
            [(1, 2, 3), (1, 10, 255), (1, 265, 255), (1, 520, 80)]
        );
    }

    #[test]
    fn fatlas_round_trips_through_font() {
        let glyph = AtlasGlyph {
            codepoint: b'A',
            advance: 7,
            rows: 3,
            spans: vec![Span {
                row: 1,
                col: 2,
                len: 3,
            }],
        };
        let atlas = [AtlasRotation {
            rot: 0,
            sizes: vec![AtlasSize {
                size: 10,
                ascent: 8,
                line_height: 12,
                glyphs: vec![glyph],
            }],
        }];
        let font = Font::from_bytes(encode_fatlas(&atlas).unwrap()).unwrap();
        let face = font.face(Rotation::R0, 10.0);
        assert_eq!(face.line_height(), 12);
        let (adv, rows, spans) = face.glyph('A').unwrap();
        assert_eq!(
            (adv, rows, spans.collect::<Vec<_>>()),
            (7, 3, vec![(1, 2, 3)])
        );
    }

    #[test]
    fn fatlas_counts_must_fit() {
        let rot = AtlasRotation {
            rot: 0,
            sizes: vec![],
        };
        assert!(encode_fatlas(&vec![rot; 256]).is_err());
    }

    /// Writes `blob` as the prewarm file of a 4x2 image and draws it at 0°.
    fn draw_prewarmed(name: &str, blob: &[u8], ext: &str) -> Vec<u16> {
        let dir =
            std::env::temp_dir().join(format!("pagerctl-formats-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("prewarm")).unwrap();
        std::fs::write(dir.join(format!("prewarm/img.png.4x2.r0.{ext}")), blob).unwrap();
        let config = Config {
            external_takeover: true,
            ..Config::default()
        };
        let mut p = Pager::with_backend(FakeBackend::new(), config).unwrap();
        p.set_rotation(Rotation::R0);
        p.clear(crate::Color(0x1111));
        let drawn = p.draw_image_scaled(0, 0, 4, 2, &Image::new(dir.join("img.png")));
        std::fs::remove_dir_all(&dir).unwrap();
        drawn.unwrap();
        let w = crate::NATIVE_WIDTH;
        [&p.back[..4], &p.back[w..w + 4]].concat()
    }

    #[test]
    fn nbg_and_nspr_round_trip_through_image() {
        let px = plane(4, 2);
        let nbg = encode_nbg(0, &px).unwrap();
        assert_eq!(draw_prewarmed("nbg", &nbg, "nbg"), px.data());

        let alpha = Plane::new(4, 2, vec![255, 0, 128, 127, 0, 0, 200, 200]);
        let nspr = encode_nspr(0, &px, &alpha).unwrap();
        let bg = 0x1111;
        assert_eq!(
            draw_prewarmed("nspr", &nspr, "nspr"),
            [0, bg, 2, bg, bg, bg, 6, 7]
        );
    }

    #[test]
    fn r565_header() {
        let img = encode_r565(&plane(3, 2)).unwrap();
        assert_eq!(&img[..9], b"R565\x01\x03\x00\x02\x00");
        assert_eq!(img.len(), 9 + 12);
    }
}
