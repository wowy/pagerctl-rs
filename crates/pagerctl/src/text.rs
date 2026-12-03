//! Text drawing with [`Font`] atlases, and pagerctl.py's built-in-font calls.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::backend::Backend;
use crate::color::Color;
use crate::font::{Font, atlas_path};
use crate::pager::Pager;

/// The built-in font's file name; its atlas is `Arial.fatlas` next to it.
const BUILTIN_FONT: &str = "Arial.ttf";

/// Where the built-in font comes from.
#[derive(Debug)]
pub(crate) enum DefaultFont {
    /// Not set: search [`builtin_font_candidates`] on each use until one is found, then keep it.
    /// A `OnceLock` lets the measuring calls take `&self` and keeps `Pager` `Sync`.
    Search(OnceLock<Font>),
    /// Set by [`Pager::set_default_font`].
    Fixed(Option<Font>),
}

impl Default for DefaultFont {
    fn default() -> Self {
        Self::Search(OnceLock::new())
    }
}

impl<B: Backend> Pager<B> {
    /// Draws `text` with its left edge at `x` and its top at `y`, returning how far the pen
    /// moved: the sum of the drawn glyphs' advances.
    ///
    /// The size is resolved as [`Font`] describes. Characters without a glyph, including
    /// anything above U+00FF, are skipped without moving the pen. Each native span of a glyph is
    /// dropped whole if it leaves the buffer, as [`fill_rect`](Self::fill_rect) drops rows.
    ///
    /// Only an atlas rendered for 270° follows the landscape mapping. A font drawn at another
    /// rotation uses the atlas's 0° (or lowest) glyphs at native coordinates, as pagerctl.py does.
    pub fn draw_ttf(
        &mut self,
        x: i32,
        y: i32,
        text: &str,
        color: Color,
        font: &Font,
        size: f64,
    ) -> i32 {
        let face = font.face(self.rotation(), size);
        let (x, y) = (i64::from(x), i64::from(y));
        let mut pen = 0i64;
        for ch in text.chars() {
            let Some((advance, rows, spans)) = face.glyph(ch) else {
                continue;
            };
            for (r, c, len) in spans {
                let (r, c) = (i64::from(r), i64::from(c));
                let (row, col) = if face.rot == 270 {
                    (480 - (x + pen) - i64::from(rows) + r, y + c)
                } else {
                    (y + r, x + pen + c)
                };
                self.fill_span(row, col, len.into(), color);
            }
            pen += i64::from(advance);
        }
        saturate(pen)
    }

    /// The width [`draw_ttf`](Self::draw_ttf) would advance for `text`.
    pub fn ttf_width(&self, text: &str, font: &Font, size: f64) -> i32 {
        let face = font.face(self.rotation(), size);
        saturate(
            text.chars()
                .filter_map(|ch| face.advance(ch))
                .map(i64::from)
                .sum(),
        )
    }

    /// The line height of `font` at `size`, from the atlas.
    pub fn ttf_height(&self, font: &Font, size: f64) -> i32 {
        font.face(self.rotation(), size).line_height().into()
    }

    /// Draws `text` centered across the screen, at `y`.
    pub fn draw_ttf_centered(&mut self, y: i32, text: &str, color: Color, font: &Font, size: f64) {
        let w = i64::from(self.ttf_width(text, font, size));
        // Python's // floors.
        let x = (i64::from(self.width()) - w).div_euclid(2);
        self.draw_ttf(saturate(x), y, text, color, font, size);
    }

    /// Draws `text` ending `padding` pixels from the right edge, at `y`.
    pub fn draw_ttf_right(
        &mut self,
        y: i32,
        text: &str,
        color: Color,
        font: &Font,
        size: f64,
        padding: i32,
    ) {
        let w = i64::from(self.ttf_width(text, font, size));
        let x = i64::from(self.width()) - w - i64::from(padding);
        self.draw_ttf(saturate(x), y, text, color, font, size);
    }

    /// Sets the font behind the built-in text calls ([`draw_text`](Self::draw_text) and the
    /// rest). `None` turns built-in text off: those calls draw nothing and
    /// [`text_width`](Self::text_width) assumes 6 pixels per character.
    ///
    /// Until this is called, the font is searched for on each use, as pagerctl.py does: an
    /// `Arial.ttf` whose `Arial.fatlas` exists, next to the executable, in the current
    /// directory, in the executable's parent's `resources/fonts` or `themes/loki/fonts`, or in
    /// `fonts` next to the executable. The first that loads is kept.
    pub fn set_default_font(&mut self, font: Option<Font>) {
        self.default_font = DefaultFont::Fixed(font);
    }

    /// Built-in text: `text` in the built-in font at size class `size` (see
    /// [`size_px`](Self::size_px)), returning the pen advance, or 0 without a built-in font.
    pub fn draw_text(&mut self, x: i32, y: i32, text: &str, color: Color, size: i32) -> i32 {
        match self.builtin_font() {
            Some(f) => self.draw_ttf(x, y, text, color, &f, size_px(size)),
            None => 0,
        }
    }

    /// [`draw_text`](Self::draw_text) for one character.
    pub fn draw_char(&mut self, x: i32, y: i32, ch: char, color: Color, size: i32) -> i32 {
        self.draw_text(x, y, ch.encode_utf8(&mut [0; 4]), color, size)
    }

    /// [`draw_text`](Self::draw_text), centered across the screen.
    pub fn draw_text_centered(&mut self, y: i32, text: &str, color: Color, size: i32) {
        if let Some(f) = self.builtin_font() {
            self.draw_ttf_centered(y, text, color, &f, size_px(size));
        }
    }

    /// The width [`draw_text`](Self::draw_text) would advance, or 6 pixels per character times
    /// `size` without a built-in font.
    pub fn text_width(&self, text: &str, size: i32) -> i32 {
        match self.builtin_font() {
            Some(f) => self.ttf_width(text, &f, size_px(size)),
            None => {
                let chars = i64::try_from(text.chars().count()).unwrap_or(i64::MAX);
                saturate(chars.saturating_mul(6).saturating_mul(size.into()))
            }
        }
    }

    /// [`draw_text`](Self::draw_text) of `num` in decimal.
    pub fn draw_number(&mut self, x: i32, y: i32, num: i64, color: Color, size: i32) -> i32 {
        self.draw_text(x, y, &num.to_string(), color, size)
    }

    /// The pixel size of built-in size class `size`: 1, 2 and 3 are 11, 20 and 30; any other
    /// is ten times the class, at least 8.
    pub fn size_px(size: i32) -> f64 {
        size_px(size)
    }

    fn builtin_font(&self) -> Option<Font> {
        let found = match &self.default_font {
            DefaultFont::Fixed(f) => return f.clone(),
            DefaultFont::Search(found) => found,
        };
        if let Some(f) = found.get() {
            return Some(f.clone());
        }
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let cwd = std::env::current_dir().ok();
        let font = find_builtin_font(&builtin_font_candidates(exe_dir.as_deref(), cwd.as_deref()))?;
        Some(found.get_or_init(|| font).clone())
    }
}

fn size_px(size: i32) -> f64 {
    match size {
        1 => 11.0,
        2 => 20.0,
        3 => 30.0,
        n => (i64::from(n) * 10).max(8) as f64,
    }
}

/// pagerctl.py's candidate list, with the executable's directory standing in for the module's.
pub(crate) fn builtin_font_candidates(exe_dir: Option<&Path>, cwd: Option<&Path>) -> Vec<PathBuf> {
    let up = exe_dir.and_then(Path::parent);
    [
        exe_dir.map(|d| d.join(BUILTIN_FONT)),
        cwd.map(|d| d.join(BUILTIN_FONT)),
        up.map(|d| d.join("resources/fonts").join(BUILTIN_FONT)),
        up.map(|d| d.join("themes/loki/fonts").join(BUILTIN_FONT)),
        exe_dir.map(|d| d.join("fonts").join(BUILTIN_FONT)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The first candidate whose atlas exists and loads. pagerctl.py stops at the first that exists;
/// a corrupt one there fails every draw, so skipping it here only differs for broken installs.
fn find_builtin_font(candidates: &[PathBuf]) -> Option<Font> {
    candidates
        .iter()
        .filter(|c| atlas_path(c).exists())
        .find_map(|c| Font::load(c).ok())
}

fn saturate(v: i64) -> i32 {
    v.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::tests::atlas;

    #[test]
    fn size_classes() {
        let got: Vec<f64> = [-1, 0, 1, 2, 3, 4, 7].map(size_px).to_vec();
        assert_eq!(got, [8.0, 8.0, 11.0, 20.0, 30.0, 40.0, 70.0]);
        assert_eq!(size_px(i32::MAX), f64::from(i32::MAX) * 10.0);
    }

    #[test]
    fn candidates_follow_pagerctl_py_order() {
        let c = builtin_font_candidates(Some(Path::new("/opt/app/bin")), Some(Path::new("/work")));
        let want = [
            "/opt/app/bin/Arial.ttf",
            "/work/Arial.ttf",
            "/opt/app/resources/fonts/Arial.ttf",
            "/opt/app/themes/loki/fonts/Arial.ttf",
            "/opt/app/bin/fonts/Arial.ttf",
        ];
        assert_eq!(c, want.map(PathBuf::from));
        assert_eq!(builtin_font_candidates(None, None), Vec::<PathBuf>::new());
    }

    #[test]
    fn search_skips_missing_and_corrupt_atlases() {
        let dir = std::env::temp_dir().join(format!("pagerctl-font-{}", std::process::id()));
        let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("c"));
        for d in [&a, &b, &c] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(b.join("Arial.fatlas"), b"FATL\x02").unwrap();
        fs::write(c.join("Arial.fatlas"), atlas(&[(0, &[(11, 13, &[])])])).unwrap();
        let cands = [&a, &b, &c].map(|d| d.join(BUILTIN_FONT));
        let found = find_builtin_font(&cands);
        fs::remove_dir_all(&dir).unwrap();
        let f = found.expect("c's atlas");
        assert_eq!(f.face(crate::Rotation::R0, 11.0).line_height(), 13);
    }

    use std::fs;
}
