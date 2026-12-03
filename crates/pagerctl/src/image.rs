//! Images: pre-scaled, pre-rotated native blobs built on a host by pagerctl.py's
//! `tools/build_assets.py`, and the `.r565` file that gives an image's size.
//!
//! Formats, little-endian:
//!
//! ```text
//! <image>.r565                              b"R565" | u8 version | u16 w | u16 h | w*h RGB565
//! prewarm/<image>.<w>x<h>.r<rot>.nbg        b"NBG1" | u16 rot | u16 rows | u16 cols | rows*cols RGB565
//! prewarm/<image>.<w>x<h>.r<rot>.nspr       b"NSPR" | u16 rot | u16 rows | u16 cols
//!                                             per row: u16 nruns | per run: u16 col | u16 len | len RGB565
//! ```
//!
//! `.nbg` is an opaque background, `.nspr` a sprite of opaque runs. Both are already in native
//! orientation for the rotation in their name, so drawing is a copy.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::backend::Backend;
use crate::geom::Rotation;
use crate::pager::Pager;
use crate::{NATIVE_HEIGHT, NATIVE_WIDTH};

const NW: i64 = NATIVE_WIDTH as i64;
const NH: i64 = NATIVE_HEIGHT as i64;

/// An image by its source path (such as `images/logo.png`), with its blobs loaded on first use.
///
/// Creating one does no I/O. Blobs are cached per (size, rotation) for the handle's lifetime,
/// missing ones included, as pagerctl.py caches them per `Pager`. Cloning is cheap: clones
/// share the cache.
///
/// So create each `Image` once and keep it, like a [`Font`](crate::Font): an `Image::new` per
/// frame starts from an empty cache and reads the files from flash every frame, where
/// pagerctl.py's `draw_image_file(path)` would hit its cache.
#[derive(Debug, Clone)]
pub struct Image(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    path: PathBuf,
    size: OnceLock<SizeInfo>,
    blobs: Mutex<HashMap<BlobKey, Loaded>>,
}

/// What `<path>.r565` held.
#[derive(Debug, Clone, Copy)]
enum SizeInfo {
    Size(u16, u16),
    /// Missing or unreadable.
    Missing,
    /// Present but too short, or not an `.r565`.
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct BlobKey {
    kind: Kind,
    w: i32,
    h: i32,
    rot: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Nbg,
    Nspr,
}

impl Kind {
    fn ext(self) -> &'static str {
        match self {
            Self::Nbg => "nbg",
            Self::Nspr => "nspr",
        }
    }

    fn magic(self) -> &'static [u8; 4] {
        match self {
            Self::Nbg => b"NBG1",
            Self::Nspr => b"NSPR",
        }
    }
}

#[derive(Debug, Clone)]
enum Loaded {
    /// Missing, unreadable, empty or another format: try the next kind, as pagerctl.py does.
    Absent,
    /// The right magic but not a well-formed blob.
    Corrupt(String),
    Blob(Arc<Blob>),
}

/// A validated blob. `data` is the whole file; every record in it lies within bounds.
#[derive(Debug)]
struct Blob {
    kind: Kind,
    rows: u16,
    cols: u16,
    data: Vec<u8>,
}

const HEADER: usize = 10;

impl Image {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(Arc::new(Inner {
            path: path.into(),
            size: OnceLock::new(),
            blobs: Mutex::new(HashMap::new()),
        }))
    }

    pub fn path(&self) -> &Path {
        &self.0.path
    }

    /// The source image's size from `<path>.r565` (the suffix is appended, not substituted), or
    /// `None` if that file is missing, unreadable, too short or not an `.r565`. Read once.
    pub fn size(&self) -> Option<(u16, u16)> {
        match self.size_info() {
            SizeInfo::Size(w, h) => Some((w, h)),
            SizeInfo::Missing | SizeInfo::Invalid => None,
        }
    }

    fn r565_path(&self) -> PathBuf {
        let mut path = OsString::from(self.0.path.as_os_str());
        path.push(".r565");
        path.into()
    }

    fn size_info(&self) -> SizeInfo {
        *self.0.size.get_or_init(|| {
            let Ok(mut file) = fs::File::open(self.r565_path()) else {
                return SizeInfo::Missing;
            };
            let mut head = [0u8; 9];
            match file.read_exact(&mut head) {
                Ok(()) if &head[..4] == b"R565" => SizeInfo::Size(
                    u16::from_le_bytes([head[5], head[6]]),
                    u16::from_le_bytes([head[7], head[8]]),
                ),
                Ok(()) => SizeInfo::Invalid,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => SizeInfo::Invalid,
                Err(_) => SizeInfo::Missing,
            }
        })
    }

    /// `<dir>/prewarm/<name>.<w>x<h>.r<rot>.<ext>`, as pagerctl.py's `_prewarm_path`.
    fn prewarm_path(&self, key: BlobKey) -> PathBuf {
        let path = &self.0.path;
        let mut name = path.file_name().map(OsString::from).unwrap_or_default();
        name.push(format!(
            ".{}x{}.r{}.{}",
            key.w,
            key.h,
            key.rot,
            key.kind.ext()
        ));
        let dir = path.parent().unwrap_or(Path::new(""));
        dir.join("prewarm").join(name)
    }

    fn blob(&self, key: BlobKey) -> Loaded {
        let cache = || self.0.blobs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(loaded) = cache().get(&key) {
            return loaded.clone();
        }
        // Read without the lock, so draws from other threads don't wait on flash. If two threads
        // race, the first to insert wins and both use its result.
        let loaded = load_blob(&self.prewarm_path(key), key.kind);
        cache().entry(key).or_insert(loaded).clone()
    }
}

fn load_blob(path: &Path, kind: Kind) -> Loaded {
    let Ok(data) = fs::read(path) else {
        return Loaded::Absent;
    };
    if !data.starts_with(kind.magic()) {
        return Loaded::Absent;
    }
    match Blob::parse(kind, data) {
        Ok(blob) => Loaded::Blob(Arc::new(blob)),
        Err(e) => Loaded::Corrupt(format!("{}: {e}", path.display())),
    }
}

impl Blob {
    /// Checks a blob whose magic matched. Stricter than pagerctl.py, which reads past the end of
    /// a short blob mid-draw; trailing bytes are ignored, as there.
    fn parse(kind: Kind, data: Vec<u8>) -> Result<Self, String> {
        let u16_at = |at: usize| -> Result<u16, String> {
            data.get(at..at + 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .ok_or_else(|| format!("truncated at offset {at} ({} bytes)", data.len()))
        };
        let (rows, cols) = (u16_at(6)?, u16_at(8)?);
        match kind {
            Kind::Nbg => {
                // u64: on the 32-bit Pager, 65535 * 65535 * 2 overflows usize.
                let need = HEADER as u64 + u64::from(rows) * u64::from(cols) * 2;
                if (data.len() as u64) < need {
                    return Err(format!(
                        "{rows}x{cols} pixels need {need} bytes, file is {}",
                        data.len()
                    ));
                }
            }
            Kind::Nspr => {
                // Every run's header is read before its pixels are skipped, so `at` stays within
                // a run's length of the end and cannot overflow.
                let mut at = HEADER;
                for _ in 0..rows {
                    let nruns = u16_at(at)?;
                    at += 2;
                    for _ in 0..nruns {
                        let len = u16_at(at + 2)?;
                        at += 4 + usize::from(len) * 2;
                    }
                }
                if data.len() < at {
                    return Err(format!("runs need {at} bytes, file is {}", data.len()));
                }
            }
        }
        Ok(Self {
            kind,
            rows,
            cols,
            data,
        })
    }
}

impl<B: Backend> Pager<B> {
    /// Draws `image` scaled to `w`×`h` at (`x`, `y`), from its prewarm blob for that size and the
    /// current rotation: the `.nbg` background if there is one, else the `.nspr` sprite.
    ///
    /// Nothing is scaled or rotated here; without a blob for exactly this size and rotation the
    /// call fails with [`io::ErrorKind::NotFound`]. A blob with the right magic that is not well
    /// formed is skipped like a missing one, and if nothing else draws, the call fails with
    /// [`io::ErrorKind::InvalidData`] for it.
    ///
    /// Placement follows pagerctl.py, without clipping: the box `w`×`h` gives the native corner
    /// and the blob's own rows and columns are copied from there. A background row that crosses
    /// a native side is dropped whole; a sprite drops each such run.
    pub fn draw_image_scaled(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        image: &Image,
    ) -> io::Result<()> {
        let rot = self.rotation().degrees();
        let mut corrupt = None;
        for kind in [Kind::Nbg, Kind::Nspr] {
            match image.blob(BlobKey { kind, w, h, rot }) {
                Loaded::Absent => {}
                Loaded::Corrupt(why) => {
                    corrupt.get_or_insert(why);
                }
                Loaded::Blob(blob) => {
                    self.blit(&blob, x, y, w, h);
                    return Ok(());
                }
            }
        }
        if let Some(why) = corrupt {
            return Err(io::Error::new(io::ErrorKind::InvalidData, why));
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "no prewarm blob for {} at {w}x{h}, {rot}°",
                image.path().display()
            ),
        ))
    }

    /// Draws `image` at its own size ([`Image::size`]), as
    /// [`draw_image_scaled`](Self::draw_image_scaled) does. Fails with
    /// [`io::ErrorKind::NotFound`] if the `.r565` is missing and
    /// [`io::ErrorKind::InvalidData`] if it is not a valid `.r565`.
    pub fn draw_image(&mut self, x: i32, y: i32, image: &Image) -> io::Result<()> {
        let (w, h) = match image.size_info() {
            SizeInfo::Size(w, h) => (w, h),
            SizeInfo::Missing => {
                let msg = format!("{}: missing or unreadable", image.r565_path().display());
                return Err(io::Error::new(io::ErrorKind::NotFound, msg));
            }
            SizeInfo::Invalid => {
                let msg = format!("{}: not a valid .r565", image.r565_path().display());
                return Err(io::Error::new(io::ErrorKind::InvalidData, msg));
            }
        };
        self.draw_image_scaled(x, y, w.into(), h.into(), image)
    }

    fn blit(&mut self, blob: &Blob, x: i32, y: i32, w: i32, h: i32) {
        let corner = Rotation::box_native(self.rotation(), x.into(), y.into(), w.into(), h.into());
        let (row0, col0) = (corner.row, corner.col);
        let d = &blob.data;
        match blob.kind {
            Kind::Nbg => {
                let cols = usize::from(blob.cols);
                if col0 < 0 || col0 + i64::from(blob.cols) > NW {
                    return;
                }
                for r in 0..usize::from(blob.rows) {
                    let row = row0 + r as i64;
                    if (0..NH).contains(&row) {
                        let src = HEADER + r * cols * 2;
                        self.copy_pixels(row, col0, &d[src..src + cols * 2]);
                    }
                }
            }
            Kind::Nspr => {
                let u16_at = |at: usize| u16::from_le_bytes([d[at], d[at + 1]]);
                let mut at = HEADER;
                for r in 0..i64::from(blob.rows) {
                    let row = row0 + r;
                    let nruns = u16_at(at);
                    at += 2;
                    for _ in 0..nruns {
                        let (col, len) = (u16_at(at), usize::from(u16_at(at + 2)));
                        let px = &d[at + 4..at + 4 + len * 2];
                        at += 4 + len * 2;
                        let col = col0 + i64::from(col);
                        if (0..NH).contains(&row) && col >= 0 && col + len as i64 <= NW {
                            self.copy_pixels(row, col, px);
                        }
                    }
                }
            }
        }
    }

    /// Copies little-endian RGB565 `px` into native `row` from `col`; the caller checked bounds.
    fn copy_pixels(&mut self, row: i64, col: i64, px: &[u8]) {
        let start = row as usize * NATIVE_WIDTH + col as usize;
        let src = px.as_chunks::<2>().0;
        for (dst, &p) in self.back[start..start + src.len()].iter_mut().zip(src) {
            *dst = u16::from_le_bytes(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nbg(rows: u16, cols: u16, fill: u16) -> Vec<u8> {
        let mut d = b"NBG1".to_vec();
        for v in [270u16, rows, cols] {
            d.extend(v.to_le_bytes());
        }
        for _ in 0..usize::from(rows) * usize::from(cols) {
            d.extend(fill.to_le_bytes());
        }
        d
    }

    fn nspr(cols: u16, rows: &[&[(u16, u16)]]) -> Vec<u8> {
        let mut d = b"NSPR".to_vec();
        for v in [0u16, rows.len() as u16, cols] {
            d.extend(v.to_le_bytes());
        }
        for runs in rows {
            d.extend((runs.len() as u16).to_le_bytes());
            for &(col, len) in *runs {
                d.extend(col.to_le_bytes());
                d.extend(len.to_le_bytes());
                for _ in 0..len {
                    d.extend(0xFFFFu16.to_le_bytes());
                }
            }
        }
        d
    }

    #[test]
    fn every_truncation_is_corrupt() {
        for data in [nbg(3, 4, 7), nspr(9, &[&[(0, 2), (5, 3)], &[], &[(1, 1)]])] {
            let kind = if data.starts_with(b"NBG1") {
                Kind::Nbg
            } else {
                Kind::Nspr
            };
            assert!(Blob::parse(kind, data.clone()).is_ok());
            for len in 4..data.len() {
                assert!(
                    Blob::parse(kind, data[..len].to_vec()).is_err(),
                    "len {len}"
                );
            }
        }
    }

    #[test]
    fn prewarm_path_matches_pagerctl_py() {
        let key = |w, h, rot| BlobKey {
            kind: Kind::Nspr,
            w,
            h,
            rot,
        };
        let img = Image::new("themes/loki/images/status/happy.png");
        assert_eq!(
            img.prewarm_path(key(170, 170, 270)),
            Path::new("themes/loki/images/status/prewarm/happy.png.170x170.r270.nspr")
        );
        let img = Image::new("bare.jpg");
        assert_eq!(
            img.prewarm_path(key(-3, 0, 0)),
            Path::new("prewarm/bare.jpg.-3x0.r0.nspr")
        );
    }

    #[test]
    fn corrupt_background_falls_back_to_sprite_and_bad_r565_is_invalid() {
        use crate::{Config, FakeBackend};
        let dir = std::env::temp_dir().join(format!("pagerctl-image-{}", std::process::id()));
        fs::create_dir_all(dir.join("prewarm")).unwrap();
        let blob = |kind: &str| dir.join(format!("prewarm/x.png.2x1.r270.{kind}"));
        let mut cut = nbg(2, 1, 7);
        cut.pop();
        fs::write(blob("nbg"), &cut).unwrap();
        fs::write(dir.join("x.png.r565"), b"R566\x01\x02\x00\x01\x00").unwrap();
        let img = Image::new(dir.join("x.png"));
        let mut p = Pager::with_backend(FakeBackend::new(), Config::default()).unwrap();

        // Only the cut background: its corruption is the error.
        let err = p.draw_image_scaled(0, 0, 2, 1, &img).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        // With a sprite too (a fresh handle, so a fresh cache), the sprite draws.
        fs::write(blob("nspr"), nspr(1, &[&[(0, 1)], &[]])).unwrap();
        let img = Image::new(dir.join("x.png"));
        p.draw_image_scaled(0, 0, 2, 1, &img).unwrap();
        // A .r565 with the wrong magic is invalid, not missing.
        assert_eq!(img.size(), None);
        let err = p.draw_image(0, 0, &img).unwrap_err();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn missing_files_are_not_found() {
        use crate::{Config, FakeBackend};
        let mut p = Pager::with_backend(FakeBackend::new(), Config::default()).unwrap();
        let img = Image::new("/nonexistent/pagerctl/image.png");
        assert_eq!(img.size(), None);
        let err = p.draw_image(0, 0, &img).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        let err = p.draw_image_scaled(0, 0, 10, 10, &img).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }
}
