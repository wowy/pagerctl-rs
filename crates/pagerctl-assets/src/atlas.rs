//! `.fatlas` glyph atlases, rendered as `build_assets.py` renders them with Pillow.
//!
//! For each size, Pillow's `ImageFont.truetype(path, size)` asks FreeType for a nominal size of
//! `size` pixels. Each glyph of ASCII 32–126 and U+00B0 is then drawn alone with
//! `ImageDraw.text((0, 0), ch, fill=255)` into a cell `advance + 4` wide and one line tall,
//! turned native for the rotation, and kept as its runs of coverage above 127. What that means
//! in FreeType terms:
//!
//! - ascent and descent are the size's metrics rounded to whole pixels, and the line height is
//!   their sum;
//! - the advance is the glyph's hinted advance, as Pillow's basic layout takes it, rounded
//!   half to even;
//! - the coverage is FreeType's hinted rendering, placed with its baseline at the ascent and
//!   cut to Pillow's bounding box and then to the cell.
//!
//! Pillow lays text out with raqm (HarfBuzz) when it can load libfribidi at run time, and
//! otherwise with its basic layout. The two give different advances: HarfBuzz's are unhinted.
//! The atlases upstream ships were built with the basic layout, so this follows it.

use std::path::Path;

use freetype::face::LoadFlag;
use freetype::freetype_sys as ft;
use freetype::{Face, Library};
use pagerctl::formats::{AtlasGlyph, AtlasRotation, AtlasSize, Plane, Span, mask_spans};

use crate::Error;

/// The oldest FreeType whose TrueType hinting matches what upstream's atlases were built with.
/// 2.13 hints some fonts differently (PressStart2P, for one); upstream used Pillow 13's 2.14.3.
pub const MIN_FREETYPE: (i32, i32, i32) = (2, 14, 0);

unsafe extern "C" {
    // In freetype.h, but not bound by freetype-sys.
    fn FT_Library_Version(
        library: ft::FT_Library,
        major: *mut ft::FT_Int,
        minor: *mut ft::FT_Int,
        patch: *mut ft::FT_Int,
    );
}

/// The FreeType linked in, as (major, minor, patch).
pub fn freetype_version(lib: &Library) -> (i32, i32, i32) {
    let (mut major, mut minor, mut patch) = (0, 0, 0);
    // SAFETY: a live library; FreeType writes three integers.
    unsafe { FT_Library_Version(lib.raw(), &mut major, &mut minor, &mut patch) };
    (major, minor, patch)
}

/// Fails unless the FreeType linked in is [`MIN_FREETYPE`] or newer.
pub fn check_freetype(lib: &Library) -> Result<(), Error> {
    check_version(freetype_version(lib))
}

fn check_version(v: (i32, i32, i32)) -> Result<(), Error> {
    if v >= MIN_FREETYPE {
        return Ok(());
    }
    let (a, b, c) = MIN_FREETYPE;
    Err(Error(format!(
        "FreeType {}.{}.{} is too old: atlases need {a}.{b}.{c} or newer, whose hinting matches \
         the atlases pagerctl.py ships",
        v.0, v.1, v.2
    )))
}

/// The glyphs every atlas holds, in this order.
pub fn charset() -> impl Iterator<Item = u8> {
    (32..127).chain([0xB0])
}

/// FreeType's 26.6 to whole pixels, rounding half up (Pillow's `PIXEL`).
fn pixel(x: i64) -> i64 {
    ((x + 32) & -64) >> 6
}

/// Python's `round()` of a 26.6 value in pixels: to the nearest, ties to even.
fn round_half_even_26_6(x: i64) -> i64 {
    (x as f64 / 64.0).round_ties_even() as i64
}

/// One size of a face, set up as Pillow's `ImageFont.truetype(path, size)` does.
struct SizedFace {
    face: Face,
    ascent: i64,
    descent: i64,
}

fn open_size(lib: &Library, path: &Path, size: i64) -> Option<SizedFace> {
    // Pillow refuses sizes below 1, and build_assets.py skips a size that fails to open.
    if size < 1 {
        return None;
    }
    let mut face = lib.new_face(path, 0).ok()?;
    let mut req = ft::FT_Size_RequestRec {
        size_request_type: ft::FT_SIZE_REQUEST_TYPE_NOMINAL,
        width: size * 64,
        height: size * 64,
        horiResolution: 0,
        vertResolution: 0,
    };
    // SAFETY: a live face and a valid request.
    if unsafe { ft::FT_Request_Size(face.raw_mut(), &mut req) } != 0 {
        return None;
    }
    let m = face.size_metrics()?;
    Some(SizedFace {
        face,
        ascent: pixel(m.ascender),
        descent: -pixel(m.descender),
    })
}

/// A glyph as Pillow's basic layout loads it (hinted): its advance in 26.6, and its control
/// box in whole pixels.
struct Layout {
    advance: i64,
    cbox: ft::FT_BBox,
}

fn layout(face: &Face, index: u32) -> Option<Layout> {
    face.load_glyph(index, LoadFlag::DEFAULT).ok()?;
    let slot = face.glyph();
    Some(Layout {
        advance: slot.metrics().horiAdvance,
        cbox: slot.get_glyph().ok()?.get_cbox(ft::FT_GLYPH_BBOX_PIXELS),
    })
}

/// The glyph's coverage in a `cell_w` × `line_h` cell, as Pillow's `ImageDraw.text` leaves it.
fn render(
    sf: &SizedFace,
    index: u32,
    lay: &Layout,
    cell_w: usize,
    line_h: usize,
) -> Option<Plane<u8>> {
    let face = &sf.face;
    // Pillow's bounding box: the pen line from 0 to the advance, and the glyph's control box.
    let cbox = lay.cbox;
    let (cx_min, cx_max) = (cbox.xMin, cbox.xMax);
    let (cy_min, cy_max) = (cbox.yMin, cbox.yMax);
    let x_min = cx_min.min(0);
    let x_max = pixel(lay.advance).max(0).max(cx_max);
    let y_min = cy_min.min(0);
    let y_max = cy_max.max(0);
    let (mask_w, mask_h) = (x_max - x_min, y_max - y_min);
    // Anchor "la": the mask's top-left lands at (x_min, ascent - y_max) in the cell.
    let (off_x, off_y) = (x_min, sf.ascent - y_max);

    face.load_glyph(index, LoadFlag::DEFAULT | LoadFlag::RENDER)
        .ok()?;
    let slot = face.glyph();
    let (left, top) = (i64::from(slot.bitmap_left()), i64::from(slot.bitmap_top()));
    let bitmap = slot.bitmap();
    let raw = bitmap.raw();
    // Pillow's render pass puts the pen so that the leftmost and topmost ink starts at 0.
    let xx = left - left.min(0);
    let yy = top.max(0) - top;
    let (bw, rows, pitch) = (raw.width as i64, raw.rows as i64, raw.pitch as i64);
    let buf = bitmap.buffer();
    let coverage = |i: i64, j: i64| -> u8 {
        match raw.pixel_mode as u32 {
            ft::FT_PIXEL_MODE_GRAY => buf[(j * pitch + i) as usize],
            // An embedded 1-bit strike: Pillow converts it to 0 or 1, then scales by 255.
            ft::FT_PIXEL_MODE_MONO => {
                let byte = buf[(j * pitch + i / 8) as usize];
                if byte & (0x80 >> (i % 8)) != 0 {
                    255
                } else {
                    0
                }
            }
            _ => 0,
        }
    };

    let mut cell = vec![0u8; cell_w * line_h];
    for j in 0..rows {
        let my = yy + j;
        if !(0..mask_h).contains(&my) {
            continue;
        }
        for i in 0..bw {
            let mx = xx + i;
            if !(0..mask_w).contains(&mx) {
                continue;
            }
            let (cx, cy) = (off_x + mx, off_y + my);
            if (0..cell_w as i64).contains(&cx) && (0..line_h as i64).contains(&cy) {
                cell[cy as usize * cell_w + cx as usize] = coverage(i, j);
            }
        }
    }
    Some(Plane::new(cell_w, line_h, cell))
}

fn byte(n: usize, what: &str) -> Result<u8, Error> {
    u8::try_from(n).map_err(|_| Error(format!("{what} {n} does not fit in a byte")))
}

fn glyph(sf: &SizedFace, cp: u8, line_h: usize, rot: u16) -> Result<Option<AtlasGlyph>, Error> {
    // Through the cmap; a missing character is .notdef, glyph 0.
    let index = sf.face.get_char_index(usize::from(cp)).unwrap_or(0);
    // build_assets.py skips a glyph that fails to load or render.
    let Some(lay) = layout(&sf.face, index) else {
        return Ok(None);
    };
    let adv = round_half_even_26_6(lay.advance);
    let cell_w = adv.max(1) as usize + 4;
    let Some(mask) = render(sf, index, &lay, cell_w, line_h) else {
        return Ok(None);
    };
    let native = mask.to_native(rot);
    let spans = mask_spans(&native)
        .into_iter()
        .map(|(r, c, len)| {
            Ok(Span {
                row: byte(r, "glyph row")?,
                col: byte(c, "glyph column")?,
                len: len as u8, // at most 255, by mask_spans
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok(Some(AtlasGlyph {
        codepoint: cp,
        advance: adv.clamp(0, 255) as u8,
        rows: native.height().min(255) as u8,
        spans,
    }))
}

/// Builds the atlas for `font` at each of `sizes` (pixels) and `rotations`, as
/// `build_assets.py`'s `build_atlas`. A size the font can't be opened at is left out.
pub fn build(
    lib: &Library,
    font: &Path,
    sizes: &[i64],
    rotations: &[u16],
) -> Result<Vec<u8>, Error> {
    let mut atlas = Vec::new();
    for &rot in rotations {
        let mut out_sizes = Vec::new();
        for &size in sizes {
            let Some(sf) = open_size(lib, font, size) else {
                continue;
            };
            let size_byte = byte(size as usize, "font size")?;
            let line_h = sf.ascent + sf.descent;
            let line_h_u16 = u16::try_from(line_h)
                .map_err(|_| Error(format!("line height {line_h} does not fit the atlas")))?;
            let ascent = u16::try_from(sf.ascent)
                .map_err(|_| Error(format!("ascent {} does not fit the atlas", sf.ascent)))?;
            let mut glyphs = Vec::new();
            for cp in charset() {
                if let Some(g) = glyph(&sf, cp, usize::from(line_h_u16), rot)? {
                    glyphs.push(g);
                }
            }
            out_sizes.push(AtlasSize {
                size: size_byte,
                ascent,
                line_height: line_h_u16,
                glyphs,
            });
        }
        atlas.push(AtlasRotation {
            rot,
            sizes: out_sizes,
        });
    }
    pagerctl::formats::encode_fatlas(&atlas).map_err(|e| Error(format!("{}: {e}", font.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_rounds_half_up_like_pillow() {
        assert_eq!(
            [0, 31, 32, 63, 64, 96, -31, -32, -33].map(pixel),
            [0, 0, 1, 1, 1, 2, 0, 0, -1]
        );
    }

    #[test]
    fn advances_round_half_to_even() {
        // 6.5 px and 7.5 px, in 26.6.
        assert_eq!(round_half_even_26_6(416), 6);
        assert_eq!(round_half_even_26_6(480), 8);
        assert_eq!(round_half_even_26_6(417), 7);
    }

    #[test]
    fn freetype_must_be_2_14_or_newer() {
        assert!(check_version((2, 13, 3)).is_err());
        assert!(check_version((1, 99, 99)).is_err());
        assert!(check_version((2, 14, 0)).is_ok());
        assert!(check_version((2, 15, 0)).is_ok());
        assert!(check_version((3, 0, 0)).is_ok());
    }

    #[test]
    fn charset_is_printable_ascii_and_degree() {
        let cs: Vec<u8> = charset().collect();
        assert_eq!(cs.len(), 96);
        assert_eq!((cs[0], cs[94], cs[95]), (b' ', b'~', 0xB0));
    }
}
