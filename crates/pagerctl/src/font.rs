//! `.fatlas` glyph atlases, pre-rendered on a host by pagerctl.py's `tools/build_assets.py`.
//!
//! The format, little-endian:
//!
//! ```text
//! b"FATL" | u8 version = 2 | u8 nrot
//!   per rotation: u16 rot | u8 nsizes
//!     per size: u8 size | u16 ascent | u16 line_h | u8 nglyphs
//!       per glyph: u8 codepoint | u8 advance | u8 rows | u16 nspans
//!         per span: u8 row | u8 col | u8 len        (native-space runs of lit pixels)
//! ```
//!
//! A [`Font`] validates the whole file when it loads, so drawing never reads out of bounds, and
//! decodes each (rotation, size) glyph table on first use, as pagerctl.py does.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::{fmt, fs, io};

use crate::geom::Rotation;

const MAGIC: &[u8; 4] = b"FATL";
const VERSION: u8 = 2;

/// A loaded glyph atlas. Cloning is cheap: clones share the atlas and its decoded glyph tables.
#[derive(Clone)]
pub struct Font(Arc<Atlas>);

struct Atlas {
    data: Vec<u8>,
    /// One entry per distinct rotation; a repeated rotation replaces the earlier entry, as
    /// pagerctl.py's dict assignment does.
    rotations: Vec<RotEntry>,
}

struct RotEntry {
    rot: u16,
    /// In file order, never empty. A repeated size keeps the first one's place but takes the
    /// last one's data (dict semantics), which matters for nearest-size ties.
    sizes: Vec<SizeEntry>,
}

struct SizeEntry {
    size: u8,
    line_h: u16,
    /// Byte offset of this size's first glyph record.
    glyphs_at: usize,
    nglyphs: u8,
    table: OnceLock<Box<GlyphTable>>,
}

/// Glyphs by codepoint; a repeated codepoint keeps the last record.
type GlyphTable = [Option<Glyph>; 256];

#[derive(Debug, Clone, Copy)]
struct Glyph {
    advance: u8,
    rows: u8,
    /// Byte offset of the first span; `nspans` 3-byte spans follow.
    spans_at: usize,
    nspans: u16,
}

/// A resolved (rotation, size) of a font: what one draw call uses.
pub(crate) struct Face<'a> {
    font: &'a Font,
    /// The atlas rotation the glyphs were rendered for. Only 270 draws along the landscape
    /// mapping; every other value draws with native coordinates, as in pagerctl.py.
    pub rot: u16,
    entry: &'a SizeEntry,
}

impl Font {
    /// Loads the atlas for `font_path`: the same path with its extension replaced by `.fatlas`
    /// (`Roboto-Regular.ttf` → `Roboto-Regular.fatlas`), so callers can pass the TTF's path as
    /// they do to pagerctl.py.
    pub fn load(font_path: impl AsRef<Path>) -> io::Result<Self> {
        let path = atlas_path(font_path.as_ref());
        let data = fs::read(&path)?;
        Self::from_bytes(data)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
    }

    /// Parses an atlas from memory.
    ///
    /// Stricter than pagerctl.py, which checks nothing until it draws: the magic and version must
    /// match, there must be at least one rotation, every rotation needs at least one size, and
    /// every record must lie inside the data. Trailing bytes are ignored, as there.
    pub fn from_bytes(data: Vec<u8>) -> io::Result<Self> {
        let mut r = Reader { data: &data, at: 0 };
        if r.take(4)? != MAGIC {
            return Err(invalid("not a .fatlas file (bad magic)"));
        }
        let version = r.u8()?;
        if version != VERSION {
            return Err(invalid(format!("unsupported .fatlas version {version}")));
        }
        let nrot = r.u8()?;
        if nrot == 0 {
            return Err(invalid("atlas has no rotations"));
        }
        let mut rotations: Vec<RotEntry> = Vec::new();
        for _ in 0..nrot {
            let rot = r.u16()?;
            let nsizes = r.u8()?;
            if nsizes == 0 {
                return Err(invalid(format!("rotation {rot} has no sizes")));
            }
            let mut sizes: Vec<SizeEntry> = Vec::new();
            for _ in 0..nsizes {
                let size = r.u8()?;
                let _ascent = r.u16()?;
                let line_h = r.u16()?;
                let nglyphs = r.u8()?;
                let entry = SizeEntry {
                    size,
                    line_h,
                    glyphs_at: r.at,
                    nglyphs,
                    table: OnceLock::new(),
                };
                for _ in 0..nglyphs {
                    r.take(3)?;
                    let nspans = r.u16()?;
                    r.take(usize::from(nspans) * 3)?;
                }
                match sizes.iter_mut().find(|e| e.size == size) {
                    Some(slot) => *slot = entry,
                    None => sizes.push(entry),
                }
            }
            let entry = RotEntry { rot, sizes };
            match rotations.iter_mut().find(|e| e.rot == rot) {
                Some(slot) => *slot = entry,
                None => rotations.push(entry),
            }
        }
        Ok(Self(Arc::new(Atlas { data, rotations })))
    }

    /// The width [`Pager::draw_ttf`](crate::Pager::draw_ttf) would advance for `text` at `size`,
    /// in a `Pager` at `rotation`: the sum of the advances of the characters the atlas has glyphs
    /// for. Characters without one, including anything above U+00FF, add nothing.
    ///
    /// [`Pager::ttf_width`](crate::Pager::ttf_width) is this at the pager's rotation. pagerctl.py
    /// measures only through a Pager; this lets layout code measure without one.
    ///
    /// The size is `size` rounded half to even, or the atlas's nearest size, the first in file
    /// order on a tie (a NaN size counts as 0). A rotation the atlas lacks uses its lowest one.
    pub fn text_width(&self, text: &str, size: f64, rotation: Rotation) -> i32 {
        let face = self.face(rotation, size);
        saturate(
            text.chars()
                .filter_map(|ch| face.advance(ch))
                .map(i64::from)
                .sum(),
        )
    }

    /// The line height of this font at `size`, from the atlas, in a `Pager` at `rotation`.
    ///
    /// [`Pager::ttf_height`](crate::Pager::ttf_height) is this at the pager's rotation. The size
    /// and rotation resolve as in [`text_width`](Self::text_width).
    pub fn line_height(&self, size: f64, rotation: Rotation) -> i32 {
        self.face(rotation, size).line_height().into()
    }

    /// Picks the glyphs for drawing at `rotation` and `size` (pagerctl.py's `_resolve`).
    ///
    /// The atlas's own rotation if it has one, else its lowest-numbered rotation. The size is
    /// `size` rounded half to even, as Python's `round`; if the atlas lacks it, the nearest size,
    /// the first in file order on a tie. A NaN size counts as 0.
    pub(crate) fn face(&self, rotation: Rotation, size: f64) -> Face<'_> {
        let rots = &self.0.rotations;
        let rot = rots
            .iter()
            .find(|e| e.rot == rotation.degrees())
            .or_else(|| rots.iter().min_by_key(|e| e.rot))
            .expect("validated: at least one rotation");
        // Clamped well beyond the u8 sizes, so the distances below cannot overflow; NaN casts to 0.
        let want = size.round_ties_even().clamp(-1e9, 1e9) as i64;
        let mut best = &rot.sizes[0];
        for e in &rot.sizes {
            if i64::from(e.size) == want {
                best = e;
                break;
            }
            if (i64::from(e.size) - want).abs() < (i64::from(best.size) - want).abs() {
                best = e;
            }
        }
        Face {
            font: self,
            rot: rot.rot,
            entry: best,
        }
    }
}

impl<'a> Face<'a> {
    /// The line height for this size, from the atlas.
    pub fn line_height(&self) -> u16 {
        self.entry.line_h
    }

    /// Advance and native row count of `ch`'s glyph, with its spans; `None` if the atlas has no
    /// glyph for it (including anything above U+00FF).
    pub fn glyph(&self, ch: char) -> Option<(u8, u8, impl Iterator<Item = (u8, u8, u8)> + 'a)> {
        let cp = u8::try_from(u32::from(ch)).ok()?;
        let g = self.table()[usize::from(cp)]?;
        let bytes = &self.font.0.data[g.spans_at..g.spans_at + usize::from(g.nspans) * 3];
        let spans = bytes
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[r, c, len]| (r, c, len));
        Some((g.advance, g.rows, spans))
    }

    /// Advance of `ch`, or `None` without a glyph.
    pub fn advance(&self, ch: char) -> Option<u8> {
        let cp = u8::try_from(u32::from(ch)).ok()?;
        self.table()[usize::from(cp)].map(|g| g.advance)
    }

    fn table(&self) -> &'a GlyphTable {
        let data = &self.font.0.data;
        let e = self.entry;
        e.table.get_or_init(|| {
            let mut table = Box::new([None; 256]);
            let mut at = e.glyphs_at;
            for _ in 0..e.nglyphs {
                // Bounds were checked when the atlas loaded.
                let nspans = u16::from_le_bytes([data[at + 3], data[at + 4]]);
                table[usize::from(data[at])] = Some(Glyph {
                    advance: data[at + 1],
                    rows: data[at + 2],
                    spans_at: at + 5,
                    nspans,
                });
                at += 5 + usize::from(nspans) * 3;
            }
            table
        })
    }
}

impl fmt::Debug for Font {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rots: Vec<_> = self.0.rotations.iter().map(|e| e.rot).collect();
        f.debug_struct("Font")
            .field("bytes", &self.0.data.len())
            .field("rotations", &rots)
            .finish()
    }
}

/// `<stem>.fatlas` for a font path, as Python's `os.path.splitext(p)[0] + ".fatlas"`.
pub(crate) fn atlas_path(font_path: &Path) -> PathBuf {
    font_path.with_extension("fatlas")
}

/// `v` clamped into `i32`, for pen advances and widths.
pub(crate) fn saturate(v: i64) -> i32 {
    v.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| {
                invalid(format!(
                    "truncated: a {n}-byte field at offset {} runs past the end ({} bytes)",
                    self.at,
                    self.data.len()
                ))
            })?;
        let bytes = &self.data[self.at..end];
        self.at = end;
        Ok(bytes)
    }

    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> io::Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A glyph spec: codepoint, advance, rows, spans of (row, col, len).
    pub(crate) type GlyphSpec<'a> = (u8, u8, u8, &'a [(u8, u8, u8)]);
    /// A size spec: size, line height, glyphs.
    pub(crate) type SizeSpec<'a> = (u8, u16, &'a [GlyphSpec<'a>]);

    /// Writes an atlas from (rotation, sizes) specs.
    pub(crate) fn atlas(rots: &[(u16, &[SizeSpec<'_>])]) -> Vec<u8> {
        let mut d = MAGIC.to_vec();
        d.extend([VERSION, rots.len() as u8]);
        for &(rot, sizes) in rots {
            d.extend(rot.to_le_bytes());
            d.push(sizes.len() as u8);
            for &(size, line_h, glyphs) in sizes {
                d.push(size);
                d.extend(0u16.to_le_bytes());
                d.extend(line_h.to_le_bytes());
                d.push(glyphs.len() as u8);
                for &(cp, adv, rows, spans) in glyphs {
                    d.extend([cp, adv, rows]);
                    d.extend((spans.len() as u16).to_le_bytes());
                    for &(r, c, len) in spans {
                        d.extend([r, c, len]);
                    }
                }
            }
        }
        d
    }

    fn sample() -> Vec<u8> {
        atlas(&[
            (0, &[(10, 12, &[(b'A', 6, 3, &[(0, 0, 2), (1, 1, 3)])])]),
            (
                270,
                &[(10, 12, &[(b'A', 6, 6, &[(2, 0, 1)])]), (14, 16, &[])],
            ),
        ])
    }

    #[test]
    fn parses_and_resolves() {
        let f = Font::from_bytes(sample()).unwrap();
        let face = f.face(Rotation::R270, 10.0);
        assert_eq!((face.rot, face.line_height()), (270, 12));
        let (adv, rows, spans) = face.glyph('A').unwrap();
        assert_eq!(
            (adv, rows, spans.collect::<Vec<_>>()),
            (6, 6, vec![(2, 0, 1)])
        );
        assert!(face.glyph('B').is_none());
        assert!(face.glyph('€').is_none());
        assert_eq!(f.face(Rotation::R270, 13.0).line_height(), 16);
    }

    #[test]
    fn every_truncation_is_an_error() {
        let data = sample();
        for len in 0..data.len() {
            let err = Font::from_bytes(data[..len].to_vec()).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData, "len {len}");
        }
        let err = Font::from_bytes(data[..data.len() - 1].to_vec()).unwrap_err();
        // The sample ends with the last size's one-byte glyph count.
        let end = data.len() - 1;
        let want = format!("a 1-byte field at offset {end} runs past the end ({end} bytes)");
        assert!(err.to_string().contains(&want), "{err}");
        let mut long = data.clone();
        long.extend([0xAA; 5]);
        assert!(Font::from_bytes(long).is_ok(), "trailing bytes are ignored");
    }

    #[test]
    fn rejects_bad_headers_and_empty_tables() {
        let mut bad_magic = sample();
        bad_magic[0] = b'X';
        let mut bad_version = sample();
        bad_version[4] = 1;
        for data in [bad_magic, bad_version, atlas(&[]), atlas(&[(0, &[])])] {
            assert!(Font::from_bytes(data).is_err());
        }
    }

    #[test]
    fn nearest_size_ties_go_to_the_first_in_file_order() {
        let up = Font::from_bytes(atlas(&[(0, &[(10, 1, &[]), (14, 2, &[])])])).unwrap();
        let down = Font::from_bytes(atlas(&[(0, &[(14, 2, &[]), (10, 1, &[])])])).unwrap();
        assert_eq!(up.face(Rotation::R0, 12.0).line_height(), 1);
        assert_eq!(down.face(Rotation::R0, 12.0).line_height(), 2);
        // 12.5 rounds to 12 (half to even): still a tie. 12.6 rounds to 13: nearer 14.
        assert_eq!(up.face(Rotation::R0, 12.5).line_height(), 1);
        assert_eq!(up.face(Rotation::R0, 12.6).line_height(), 2);
        assert_eq!(up.face(Rotation::R0, f64::NAN).line_height(), 1);
        assert_eq!(up.face(Rotation::R0, f64::INFINITY).line_height(), 2);
    }

    #[test]
    fn repeated_entries_keep_the_first_place_and_the_last_data() {
        // Sizes 10, 14, 10 again: the second 10 replaces the first's data, in the first's place,
        // so a 12 (a tie) still resolves to size 10, with the second 10's line height.
        let f =
            Font::from_bytes(atlas(&[(0, &[(10, 1, &[]), (14, 2, &[]), (10, 3, &[])])])).unwrap();
        assert_eq!(f.face(Rotation::R0, 12.0).line_height(), 3);
        // A repeated codepoint: the last record wins.
        let g: &[GlyphSpec<'_>] = &[(b'A', 5, 1, &[]), (b'A', 7, 1, &[])];
        let f = Font::from_bytes(atlas(&[(0, &[(10, 1, g)])])).unwrap();
        assert_eq!(f.face(Rotation::R0, 10.0).advance('A'), Some(7));
        // A repeated rotation replaces the earlier one.
        let f = Font::from_bytes(atlas(&[(0, &[(10, 1, &[])]), (0, &[(20, 2, &[])])])).unwrap();
        assert_eq!(f.face(Rotation::R0, 10.0).line_height(), 2);
    }

    #[test]
    fn missing_rotation_falls_back_to_the_lowest() {
        let f = Font::from_bytes(atlas(&[(180, &[(10, 1, &[])]), (90, &[(10, 2, &[])])])).unwrap();
        let face = f.face(Rotation::R270, 10.0);
        assert_eq!((face.rot, face.line_height()), (90, 2));
    }

    /// Rotations 0 and 270, sizes 10 and 14, with different advances and line heights in each, and
    /// `é` only at 0°.
    fn measured() -> Font {
        Font::from_bytes(atlas(&[
            (
                0,
                &[
                    (10, 12, &[(b'A', 6, 1, &[]), (0xE9, 5, 1, &[])]),
                    (14, 16, &[(b'A', 9, 1, &[])]),
                ],
            ),
            (
                270,
                &[
                    (10, 13, &[(b'A', 7, 1, &[])]),
                    (14, 17, &[(b'A', 11, 1, &[])]),
                ],
            ),
        ]))
        .unwrap()
    }

    #[test]
    fn text_width_sums_the_advances_of_glyphs_the_atlas_has() {
        let f = measured();
        assert_eq!(f.text_width("", 10.0, Rotation::R0), 0);
        assert_eq!(f.text_width("AA", 10.0, Rotation::R0), 12);
        assert_eq!(f.text_width("AA", 10.0, Rotation::R270), 14);
        // No 90° or 180° glyphs: the lowest rotation, 0°, stands in.
        assert_eq!(f.text_width("AA", 10.0, Rotation::R90), 12);
        assert_eq!(f.text_width("AA", 10.0, Rotation::R180), 12);
        // Characters without a glyph add nothing: B, and anything above U+00FF.
        assert_eq!(f.text_width("AéB€😀\t", 10.0, Rotation::R0), 11);
        assert_eq!(f.text_width("AéB€😀\t", 10.0, Rotation::R270), 7);
        // 12 is a tie between 10 and 14 (the first in file order wins), 12.6 rounds to 13.
        assert_eq!(f.text_width("A", 12.0, Rotation::R270), 7);
        assert_eq!(f.text_width("A", 12.6, Rotation::R270), 11);
        assert_eq!(f.text_width("A", 14.0, Rotation::R0), 9);
        assert_eq!(f.text_width("A", f64::NAN, Rotation::R0), 6);
        assert_eq!(f.text_width("A", f64::INFINITY, Rotation::R0), 9);
    }

    #[test]
    fn text_width_saturates() {
        let f = Font::from_bytes(atlas(&[(0, &[(10, 1, &[(b'A', 255, 1, &[])])])])).unwrap();
        let n = i32::MAX as usize / 255 + 1;
        assert_eq!(f.text_width(&"A".repeat(n), 10.0, Rotation::R0), i32::MAX);
    }

    #[test]
    fn line_height_follows_rotation_and_size() {
        let f = measured();
        assert_eq!(f.line_height(10.0, Rotation::R0), 12);
        assert_eq!(f.line_height(10.0, Rotation::R270), 13);
        assert_eq!(f.line_height(10.0, Rotation::R90), 12);
        assert_eq!(f.line_height(10.0, Rotation::R180), 12);
        assert_eq!(f.line_height(14.0, Rotation::R0), 16);
        assert_eq!(f.line_height(14.0, Rotation::R270), 17);
        assert_eq!(f.line_height(12.0, Rotation::R0), 12);
        assert_eq!(f.line_height(12.6, Rotation::R0), 16);
        assert_eq!(f.line_height(f64::NAN, Rotation::R270), 13);
        assert_eq!(f.line_height(f64::INFINITY, Rotation::R270), 17);
    }

    #[test]
    fn atlas_path_replaces_the_extension_like_splitext() {
        for (font, atlas) in [
            ("fonts/Roboto.ttf", "fonts/Roboto.fatlas"),
            ("fonts/Roboto", "fonts/Roboto.fatlas"),
            ("a.b/font.tar.ttf", "a.b/font.tar.fatlas"),
            ("Roboto.fatlas", "Roboto.fatlas"),
        ] {
            assert_eq!(atlas_path(Path::new(font)), Path::new(atlas));
        }
    }
}
