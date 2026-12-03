//! Differential tests against pagerctl.py, the reference implementation.
//!
//! Each scene in `tests/scenes/` runs through upstream pagerctl.py's fake framebuffer (by
//! `tools/parity/render_py.py`) and through this crate's [`FakeBackend`]. The two must agree byte
//! for byte on the final surface, on every op's return value, on the firmware commands run, and
//! on the sysfs writes.
//!
//! The upstream checkout is `../pagerctl.py` next to this repo, or `$PAGERCTL_PY_REPO`, at the
//! revision in `tools/parity/UPSTREAM_REV`. Without it the test skips locally and fails in CI.
//! On a mismatch the expected, actual and diff images go to `target/tmp/parity/` as PPMs.

// The qemu-mipsel run has no Python and no upstream checkout.
#![cfg(not(target_arch = "mips"))]

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use pagerctl::{
    Color, Config, FRAME_SIZE, FakeBackend, Font, Image, NATIVE_HEIGHT, NATIVE_WIDTH, Pager,
    Rotation, RtttlMode, rtttl,
};
use serde_json::Value;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The upstream checkout, or `None` to skip. Panics in CI, where a skip would hide a broken setup.
fn upstream_repo() -> Option<PathBuf> {
    let repo = std::env::var_os("PAGERCTL_PY_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("../pagerctl.py"));
    let module = repo.join(MODULE_DIR).join("pagerctl.py");
    if module.is_file() {
        return Some(repo);
    }
    let msg = format!(
        "no pagerctl.py checkout at {} (set PAGERCTL_PY_REPO)",
        repo.display()
    );
    if in_ci() {
        panic!("{msg}");
    }
    eprintln!("skipping parity tests: {msg}");
    None
}

/// Whether `CI` is set to something other than empty, `0` or `false`.
fn in_ci() -> bool {
    std::env::var("CI")
        .is_ok_and(|v| !(v.is_empty() || v == "0" || v.eq_ignore_ascii_case("false")))
}

fn check_upstream_rev(repo: &Path) {
    let pinned = fs::read_to_string(workspace_root().join("tools/parity/UPSTREAM_REV")).unwrap();
    let pinned = pinned.trim();
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git rev-parse failed in {}",
        repo.display()
    );
    let head = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        head.trim(),
        pinned,
        "{} is not at the pinned revision; check out {pinned} there, or bump \
         tools/parity/UPSTREAM_REV deliberately",
        repo.display()
    );
    // Local edits would change the reference without changing HEAD. Only tracked files count:
    // importing pagerctl.py leaves an untracked __pycache__ in the checkout.
    let status = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["diff", "--quiet", "HEAD", "--"])
        .status()
        .expect("run git");
    assert!(
        status.success(),
        "{} has uncommitted changes to tracked files (or git diff failed: {status}); parity \
         needs pagerctl.py exactly as pinned",
        repo.display()
    );
}

const MODULE_DIR: &str = "payloads/user/utilities/pagerctl";

struct Scene {
    name: String,
    ops: Vec<Op>,
    /// Names of the scene's synthetic atlases and images, which render_py.py writes.
    atlases: HashSet<String>,
    images: HashSet<String>,
    /// Whether the built-in font (upstream's Arial.fatlas) is available.
    builtin_font: bool,
    /// Files under `/sys/class`, by path below it.
    sysfs: Vec<(String, String)>,
}

/// Fonts and images by scene name: the scene's synthetic ones, else upstream's fonts/ and
/// images/, each made once per scene as pagerctl.py caches atlases and blobs per Pager.
struct Assets<'a> {
    scene: &'a Scene,
    atlas_dir: PathBuf,
    image_dir: PathBuf,
    upstream_fonts: PathBuf,
    upstream_images: PathBuf,
    fonts: HashMap<String, Font>,
    images: HashMap<String, Image>,
}

impl Assets<'_> {
    fn font(&mut self, name: &str) -> Font {
        let dir = if self.scene.atlases.contains(name) {
            &self.atlas_dir
        } else {
            &self.upstream_fonts
        };
        let path = dir.join(format!("{name}.ttf"));
        self.fonts
            .entry(name.to_owned())
            .or_insert_with(|| {
                Font::load(&path)
                    .unwrap_or_else(|e| panic!("{}: font {name}: {e}", self.scene.name))
            })
            .clone()
    }

    fn image(&mut self, name: &str) -> Image {
        let dir = if self.scene.images.contains(name) {
            &self.image_dir
        } else {
            &self.upstream_images
        };
        let path = dir.join(name);
        self.images
            .entry(name.to_owned())
            .or_insert_with(|| Image::new(path))
            .clone()
    }
}

/// pagerctl.py's 0 for success and -1 for failure.
fn status(r: std::io::Result<()>) -> Value {
    if r.is_ok() { 0 } else { -1 }.into()
}

/// pagerctl.py's brightness getters: the value, or -1 on any failure.
fn or_minus_one(r: std::io::Result<i64>) -> Value {
    r.unwrap_or(-1).into()
}

/// One scene op, parsed and range-checked when the scene loads.
#[derive(Debug)]
enum Op {
    Clear(Color),
    Flip,
    SetRotation(Rotation),
    Width,
    Height,
    Rgb(u8, u8, u8),
    HexColor(u32),
    FillRect(i32, i32, i32, i32, Color),
    Rect(i32, i32, i32, i32, Color),
    Hline(i32, i32, i32, Color),
    Vline(i32, i32, i32, Color),
    Pixel(i32, i32, Color),
    Line(i32, i32, i32, i32, Color),
    Circle(i32, i32, i32, Color),
    FillCircle(i32, i32, i32, Color),
    DrawTtf(i32, i32, String, Color, String, f64),
    TtfWidth(String, String, f64),
    TtfHeight(String, f64),
    DrawTtfCentered(i32, String, Color, String, f64),
    DrawTtfRight(i32, String, Color, String, f64, i32),
    DrawText(i32, i32, String, Color, i32),
    DrawChar(i32, i32, char, Color, i32),
    DrawTextCentered(i32, String, Color, i32),
    TextWidth(String, i32),
    DrawNumber(i32, i32, i64, Color, i32),
    /// `draw_image_file_scaled`, and `draw_image_file_scaled_rotated`, whose rotation argument
    /// pagerctl.py ignores: 0 or -1.
    DrawImageFileScaled(i32, i32, i32, i32, String),
    /// `draw_image_file`: 0 or -1.
    DrawImageFile(i32, i32, String),
    GetImageInfo(String),
    /// `draw_image`: no return value.
    DrawImage(i32, i32, String),
    /// `draw_image_scaled` and `draw_image_scaled_rotated`: no return value.
    DrawImageScaled(i32, i32, i32, i32, String),
    /// `RTTTL_TETRIS` and the other ringtone constants.
    RtttlConst(&'static str),
    PlayRtttl(String, RtttlMode),
    PlayRtttlSync(String, bool),
    StopAudio,
    AudioPlaying,
    Beep(u32, u64),
    Vibrate(u32),
    VibratePattern(String),
    LedSet(String, i32),
    LedRgb(String, i32, i32, i32),
    LedDpad(String, u32),
    LedAllOff,
    LedStatus(String, Option<String>),
    /// `set_brightness`: 0 or -1.
    SetBrightness(i32),
    /// The value or -1.
    GetBrightness,
    GetMaxBrightness,
    /// `screen_off` and `screen_on`: 0 or -1.
    ScreenOff,
    ScreenOn,
}

/// An op's arguments, read in order.
struct Args<'a>(std::slice::Iter<'a, Value>);

impl Args<'_> {
    /// The next integer. Python ints are unbounded; the scenes stay within i64.
    fn int(&mut self) -> Result<i64, String> {
        let v = self.0.next().ok_or("too few arguments")?;
        v.as_i64().ok_or_else(|| format!("{v} is not an integer"))
    }

    fn i32(&mut self) -> Result<i32, String> {
        let v = self.int()?;
        i32::try_from(v).map_err(|_| format!("{v} does not fit in i32"))
    }

    /// The Rust API takes u8 channels, where pagerctl.py's `rgb` takes any int.
    fn channel(&mut self) -> Result<u8, String> {
        let v = self.int()?;
        u8::try_from(v).map_err(|_| format!("channel {v} is not 0..=255"))
    }

    /// pagerctl.py masks colors with `& 0xFFFF`; truncating to u16 is the same, for any i64.
    fn color(&mut self) -> Result<Color, String> {
        Ok(Color(self.int()? as u16))
    }

    fn str(&mut self) -> Result<String, String> {
        let v = self.0.next().ok_or("too few arguments")?;
        v.as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{v} is not a string"))
    }

    fn char(&mut self) -> Result<char, String> {
        let s = self.str()?;
        let mut chars = s.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => Ok(c),
            _ => Err(format!("{s:?} is not one character")),
        }
    }

    /// A font argument, `{"font": "<name>"}`.
    fn font(&mut self) -> Result<String, String> {
        let v = self.0.next().ok_or("too few arguments")?;
        match v.as_object().map(|o| (o.len(), o.get("font"))) {
            Some((1, Some(Value::String(name)))) => Ok(name.clone()),
            _ => Err(format!(
                "{v} is not a font argument {{\"font\": \"<name>\"}}"
            )),
        }
    }

    /// An image argument, `{"image": "<name>"}`.
    fn image(&mut self) -> Result<String, String> {
        let v = self.0.next().ok_or("too few arguments")?;
        match v.as_object().map(|o| (o.len(), o.get("image"))) {
            Some((1, Some(Value::String(name)))) => Ok(name.clone()),
            _ => Err(format!(
                "{v} is not an image argument {{\"image\": \"<name>\"}}"
            )),
        }
    }

    /// A font size: pagerctl.py takes ints or floats.
    fn size(&mut self) -> Result<f64, String> {
        let v = self.0.next().ok_or("too few arguments")?;
        v.as_f64().ok_or_else(|| format!("{v} is not a number"))
    }

    /// An optional trailing i32 with pagerctl.py's default.
    fn i32_or(&mut self, default: i32) -> Result<i32, String> {
        if self.0.len() == 0 {
            Ok(default)
        } else {
            self.i32()
        }
    }

    fn u32(&mut self) -> Result<u32, String> {
        let v = self.int()?;
        u32::try_from(v).map_err(|_| format!("{v} is not 0..=u32::MAX"))
    }

    fn bool(&mut self) -> Result<bool, String> {
        let v = self.0.next().ok_or("too few arguments")?;
        v.as_bool().ok_or_else(|| format!("{v} is not a bool"))
    }

    fn is_empty(&self) -> bool {
        self.0.len() == 0
    }

    /// An optional trailing string, where pagerctl.py's default is None.
    fn opt_str(&mut self) -> Result<Option<String>, String> {
        match self.0.clone().next() {
            None => Ok(None),
            Some(Value::Null) => {
                self.0.next();
                Ok(None)
            }
            Some(_) => self.str().map(Some),
        }
    }

    fn done(mut self) -> Result<(), String> {
        match self.0.next() {
            Some(_) => Err("too many arguments".into()),
            None => Ok(()),
        }
    }
}

impl Op {
    /// Parses an op, rejecting arguments pagerctl.py accepts but the Rust API rules out, so a
    /// scene fails when it loads instead of partway through replay.
    fn parse(name: &str, args: &[Value]) -> Result<Self, String> {
        let mut a = Args(args.iter());
        let op = match name {
            // clear(color=0)
            "clear" if args.is_empty() => Self::Clear(Color(0)),
            "clear" => Self::Clear(a.color()?),
            "flip" => Self::Flip,
            "set_rotation" => {
                let degrees = a.int()?;
                Self::SetRotation(Rotation::try_from(degrees).map_err(|_| {
                    format!(
                        "set_rotation({degrees}): pagerctl.py treats any value other than \
                         90/180/270 as 0, but the Rust API takes only 0, 90, 180 or 270"
                    )
                })?)
            }
            "width" => Self::Width,
            "height" => Self::Height,
            "rgb" => Self::Rgb(a.channel()?, a.channel()?, a.channel()?),
            "hex_color" => {
                let v = a.int()?;
                Self::HexColor(u32::try_from(v).map_err(|_| format!("{v} is not a u32"))?)
            }
            "fill_rect" => Self::FillRect(a.i32()?, a.i32()?, a.i32()?, a.i32()?, a.color()?),
            "rect" => Self::Rect(a.i32()?, a.i32()?, a.i32()?, a.i32()?, a.color()?),
            "hline" => Self::Hline(a.i32()?, a.i32()?, a.i32()?, a.color()?),
            "vline" => Self::Vline(a.i32()?, a.i32()?, a.i32()?, a.color()?),
            "pixel" => Self::Pixel(a.i32()?, a.i32()?, a.color()?),
            "line" => Self::Line(a.i32()?, a.i32()?, a.i32()?, a.i32()?, a.color()?),
            "circle" => Self::Circle(a.i32()?, a.i32()?, a.i32()?, a.color()?),
            "fill_circle" => Self::FillCircle(a.i32()?, a.i32()?, a.i32()?, a.color()?),
            "draw_ttf" => Self::DrawTtf(
                a.i32()?,
                a.i32()?,
                a.str()?,
                a.color()?,
                a.font()?,
                a.size()?,
            ),
            "ttf_width" => Self::TtfWidth(a.str()?, a.font()?, a.size()?),
            "ttf_height" => Self::TtfHeight(a.font()?, a.size()?),
            "draw_ttf_centered" => {
                Self::DrawTtfCentered(a.i32()?, a.str()?, a.color()?, a.font()?, a.size()?)
            }
            "draw_ttf_right" => Self::DrawTtfRight(
                a.i32()?,
                a.str()?,
                a.color()?,
                a.font()?,
                a.size()?,
                a.i32_or(0)?,
            ),
            "draw_text" => Self::DrawText(a.i32()?, a.i32()?, a.str()?, a.color()?, a.i32_or(1)?),
            "draw_char" => Self::DrawChar(a.i32()?, a.i32()?, a.char()?, a.color()?, a.i32_or(1)?),
            "draw_text_centered" => {
                Self::DrawTextCentered(a.i32()?, a.str()?, a.color()?, a.i32_or(1)?)
            }
            "text_width" => Self::TextWidth(a.str()?, a.i32_or(1)?),
            "draw_number" => {
                Self::DrawNumber(a.i32()?, a.i32()?, a.int()?, a.color()?, a.i32_or(1)?)
            }
            "draw_image_file_scaled" => {
                Self::DrawImageFileScaled(a.i32()?, a.i32()?, a.i32()?, a.i32()?, a.image()?)
            }
            "draw_image_file_scaled_rotated" => {
                let op =
                    Self::DrawImageFileScaled(a.i32()?, a.i32()?, a.i32()?, a.i32()?, a.image()?);
                a.i32_or(0)?; // rotation, ignored
                op
            }
            "draw_image_file" => Self::DrawImageFile(a.i32()?, a.i32()?, a.image()?),
            "get_image_info" => Self::GetImageInfo(a.image()?),
            "draw_image" => Self::DrawImage(a.i32()?, a.i32()?, a.image()?),
            "draw_image_scaled" => {
                Self::DrawImageScaled(a.i32()?, a.i32()?, a.i32()?, a.i32()?, a.image()?)
            }
            "draw_image_scaled_rotated" => {
                let op = Self::DrawImageScaled(a.i32()?, a.i32()?, a.i32()?, a.i32()?, a.image()?);
                a.i32_or(0)?; // rotation, ignored
                op
            }
            "RTTTL_TETRIS" => Self::RtttlConst(rtttl::TETRIS),
            "RTTTL_GAME_OVER" => Self::RtttlConst(rtttl::GAME_OVER),
            "RTTTL_LEVEL_UP" => Self::RtttlConst(rtttl::LEVEL_UP),
            "play_rtttl" => {
                let melody = a.str()?;
                // mode=None, or RTTTL_SOUND_ONLY, _SOUND_VIBRATE or _VIBRATE_ONLY.
                let mode = match a.0.next() {
                    None | Some(Value::Null) => RtttlMode::SoundOnly,
                    Some(v) => match v.as_i64() {
                        Some(0) => RtttlMode::SoundOnly,
                        Some(1) => RtttlMode::SoundVibrate,
                        Some(2) => RtttlMode::VibrateOnly,
                        _ => return Err(format!("RtttlMode has no mode {v}")),
                    },
                };
                Self::PlayRtttl(melody, mode)
            }
            "play_rtttl_sync" => {
                let melody = a.str()?;
                let vibrate = if a.is_empty() { false } else { a.bool()? };
                Self::PlayRtttlSync(melody, vibrate)
            }
            "stop_audio" => Self::StopAudio,
            "audio_playing" => Self::AudioPlaying,
            "beep" => {
                let freq = a.u32()?;
                Self::Beep(freq, a.u32()?.into())
            }
            "vibrate" => Self::Vibrate(if a.is_empty() { 200 } else { a.u32()? }),
            "vibrate_pattern" => Self::VibratePattern(a.str()?),
            "led_set" => Self::LedSet(a.str()?, a.i32()?),
            "led_rgb" => Self::LedRgb(a.str()?, a.i32()?, a.i32()?, a.i32()?),
            "led_dpad" => Self::LedDpad(a.str()?, a.u32()?),
            "led_all_off" => Self::LedAllOff,
            "led_status" => Self::LedStatus(a.str()?, a.opt_str()?),
            "set_brightness" => Self::SetBrightness(a.i32()?),
            "get_brightness" => Self::GetBrightness,
            "get_max_brightness" => Self::GetMaxBrightness,
            "screen_off" => Self::ScreenOff,
            "screen_on" => Self::ScreenOn,
            other => return Err(format!("{other} has no Rust mapping in Op::parse yet")),
        };
        a.done()?;
        Ok(op)
    }

    /// Runs the op through the Rust API, returning what pagerctl.py's method would return.
    fn apply(&self, p: &mut Pager<FakeBackend>, assets: &mut Assets) -> Value {
        match *self {
            Self::DrawTtf(x, y, ref text, c, ref font, size) => {
                return p.draw_ttf(x, y, text, c, &assets.font(font), size).into();
            }
            Self::TtfWidth(ref text, ref font, size) => {
                return p.ttf_width(text, &assets.font(font), size).into();
            }
            Self::TtfHeight(ref font, size) => {
                return p.ttf_height(&assets.font(font), size).into();
            }
            Self::DrawTtfCentered(y, ref text, c, ref font, size) => {
                p.draw_ttf_centered(y, text, c, &assets.font(font), size)
            }
            Self::DrawTtfRight(y, ref text, c, ref font, size, pad) => {
                p.draw_ttf_right(y, text, c, &assets.font(font), size, pad)
            }
            Self::DrawText(x, y, ref text, c, size) => {
                return p.draw_text(x, y, text, c, size).into();
            }
            Self::DrawChar(x, y, ch, c, size) => return p.draw_char(x, y, ch, c, size).into(),
            Self::DrawTextCentered(y, ref text, c, size) => p.draw_text_centered(y, text, c, size),
            Self::TextWidth(ref text, size) => return p.text_width(text, size).into(),
            Self::DrawNumber(x, y, n, c, size) => return p.draw_number(x, y, n, c, size).into(),
            Self::DrawImageFileScaled(x, y, w, h, ref img) => {
                return status(p.draw_image_scaled(x, y, w, h, &assets.image(img)));
            }
            Self::DrawImageFile(x, y, ref img) => {
                return status(p.draw_image(x, y, &assets.image(img)));
            }
            Self::GetImageInfo(ref img) => {
                return match assets.image(img).size() {
                    Some((w, h)) => serde_json::json!([w, h]),
                    None => Value::Null,
                };
            }
            Self::DrawImage(x, y, ref img) => {
                let _ = p.draw_image(x, y, &assets.image(img));
            }
            Self::DrawImageScaled(x, y, w, h, ref img) => {
                let _ = p.draw_image_scaled(x, y, w, h, &assets.image(img));
            }
            Self::Clear(c) => p.clear(c),
            Self::Flip => p.flip().unwrap(),
            Self::SetRotation(r) => p.set_rotation(r),
            Self::Width => return p.width().into(),
            Self::Height => return p.height().into(),
            Self::Rgb(r, g, b) => return Color::rgb(r, g, b).0.into(),
            Self::HexColor(h) => return Color::hex(h).0.into(),
            Self::FillRect(x, y, w, h, c) => p.fill_rect(x, y, w, h, c),
            Self::Rect(x, y, w, h, c) => p.rect(x, y, w, h, c),
            Self::Hline(x, y, w, c) => p.hline(x, y, w, c),
            Self::Vline(x, y, h, c) => p.vline(x, y, h, c),
            Self::Pixel(x, y, c) => p.pixel(x, y, c),
            Self::Line(x0, y0, x1, y1, c) => p.line(x0, y0, x1, y1, c),
            Self::Circle(cx, cy, r, c) => p.circle(cx, cy, r, c),
            Self::FillCircle(cx, cy, r, c) => p.fill_circle(cx, cy, r, c),
            Self::RtttlConst(s) => return s.into(),
            Self::PlayRtttl(ref m, mode) => p.play_rtttl(m, mode),
            Self::PlayRtttlSync(ref m, vibrate) => p.play_rtttl_sync(m, vibrate),
            Self::StopAudio => p.stop_audio(),
            Self::AudioPlaying => return p.audio_playing().into(),
            Self::Beep(freq, ms) => p.beep(freq, ms),
            Self::Vibrate(ms) => p.vibrate(ms),
            Self::VibratePattern(ref pat) => p.vibrate_pattern(pat),
            Self::LedSet(ref name, v) => p.led_set(name, v),
            Self::LedRgb(ref button, r, g, b) => p.led_rgb(button, r, g, b),
            Self::LedDpad(ref dir, rgb) => p.led_dpad(dir, rgb),
            Self::LedAllOff => p.led_all_off(),
            Self::LedStatus(ref state, ref pat) => p.led_status(state, pat.as_deref()),
            Self::SetBrightness(pct) => return status(p.set_brightness(pct)),
            Self::GetBrightness => return or_minus_one(p.get_brightness()),
            Self::GetMaxBrightness => return or_minus_one(p.get_max_brightness()),
            Self::ScreenOff => return status(p.screen_off()),
            Self::ScreenOn => return status(p.screen_on()),
        }
        Value::Null
    }
}

fn load_scenes() -> Vec<(PathBuf, Scene)> {
    let dir = workspace_root().join("tests/scenes");
    let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no scenes in {}", dir.display());
    paths
        .into_iter()
        .map(|path| {
            let v: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            let obj = v.as_object().expect("scene is an object");
            for key in obj.keys() {
                assert!(
                    [
                        "description",
                        "ops",
                        "atlases",
                        "builtin_font",
                        "images",
                        "sysfs"
                    ]
                    .contains(&key.as_str()),
                    "{}: unknown key {key}",
                    path.display()
                );
            }
            let atlases = obj
                .get("atlases")
                .map(|a| {
                    a.as_object()
                        .expect("atlases is an object")
                        .keys()
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let images = obj
                .get("images")
                .map(|a| {
                    a.as_object()
                        .expect("images is an object")
                        .keys()
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let builtin_font = obj
                .get("builtin_font")
                .map(|b| b.as_bool().expect("builtin_font is a bool"))
                .unwrap_or(true);
            let sysfs = obj
                .get("sysfs")
                .map(|f| {
                    f.as_object()
                        .expect("sysfs is an object")
                        .iter()
                        .map(|(k, v)| (k.clone(), v.as_str().expect("sysfs file").to_owned()))
                        .collect()
                })
                .unwrap_or_default();
            let ops = obj["ops"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, op)| {
                    let parsed = match op.as_array().map(Vec::as_slice) {
                        Some([name, args]) => match (name.as_str(), args.as_array()) {
                            (Some(name), Some(args)) => {
                                Op::parse(name, args).map_err(|e| format!("{op}: {e}"))
                            }
                            _ => Err("op must be [name, [args...]]".into()),
                        },
                        _ => Err("op must be [name, [args...]]".into()),
                    };
                    parsed.unwrap_or_else(|e| panic!("{}: op {i}: {e}", path.display()))
                })
                .collect();
            let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
            let scene = Scene {
                name,
                ops,
                atlases,
                images,
                builtin_font,
                sysfs,
            };
            (path, scene)
        })
        .collect()
}

struct Rendered {
    surface: Vec<u8>,
    returns: Vec<Value>,
    commands: Vec<Vec<String>>,
    sys_writes: Vec<(String, String)>,
}

fn render_rust(scene: &Scene, repo: &Path, py_out: &Path) -> Rendered {
    let mut assets = Assets {
        scene,
        atlas_dir: py_out.join("atlases").join(&scene.name),
        image_dir: py_out.join("images").join(&scene.name),
        upstream_fonts: repo.join(MODULE_DIR).join("fonts"),
        upstream_images: repo.join(MODULE_DIR).join("images"),
        fonts: HashMap::new(),
        images: HashMap::new(),
    };
    let fake = FakeBackend::new();
    for (path, contents) in &scene.sysfs {
        fake.set_sys_file(path, contents);
    }
    let mut p = Pager::with_backend(fake.clone(), Config::default()).unwrap();
    // pagerctl.py finds fonts/Arial.fatlas next to its module, whatever the scene's own atlases
    // are called; the Rust side is told.
    let builtin = scene.builtin_font.then(|| {
        Font::load(assets.upstream_fonts.join("Arial.ttf")).expect("upstream fonts/Arial.fatlas")
    });
    p.set_default_font(builtin);
    let returns = scene
        .ops
        .iter()
        .map(|op| op.apply(&mut p, &mut assets))
        .collect();
    drop(p);
    Rendered {
        surface: fake.surface(),
        returns,
        commands: fake.commands(),
        sys_writes: fake.sys_writes(),
    }
}

fn render_py(repo: &Path, scenes: &[(PathBuf, Scene)], out: &Path) -> Vec<Rendered> {
    let status = Command::new("python3")
        .arg("-I")
        .arg(workspace_root().join("tools/parity/render_py.py"))
        .arg("--upstream")
        .arg(repo)
        .arg("--out")
        .arg(out)
        .args(scenes.iter().map(|(path, _)| path))
        .status()
        .expect("run python3");
    assert!(status.success(), "render_py.py failed: {status}");
    scenes
        .iter()
        .map(|(_, scene)| {
            let surface = fs::read(out.join(format!("{}.fb", scene.name))).unwrap();
            let json = fs::read_to_string(out.join(format!("{}.json", scene.name))).unwrap();
            let v: Value = serde_json::from_str(&json).unwrap();
            Rendered {
                surface,
                returns: v["returns"].as_array().unwrap().clone(),
                commands: serde_json::from_value(v["commands"].clone()).unwrap(),
                sys_writes: serde_json::from_value(v["sys_writes"].clone()).unwrap(),
            }
        })
        .collect()
}

fn rgb888(surface: &[u8]) -> impl Iterator<Item = [u8; 3]> + '_ {
    surface.as_chunks::<2>().0.iter().map(|&px| {
        let c = u16::from_le_bytes(px);
        let (r, g, b) = (c >> 11, (c >> 5) & 0x3F, c & 0x1F);
        [
            (r << 3 | r >> 2) as u8,
            (g << 2 | g >> 4) as u8,
            (b << 3 | b >> 2) as u8,
        ]
    })
}

fn write_ppm(path: &Path, pixels: impl Iterator<Item = [u8; 3]>) {
    let mut data = format!("P6\n{NATIVE_WIDTH} {NATIVE_HEIGHT}\n255\n").into_bytes();
    data.extend(pixels.flatten());
    fs::write(path, data).unwrap();
}

/// Writes expected, actual and diff images (native orientation) and describes the difference.
fn surface_mismatch(name: &str, expected: &[u8], actual: &[u8], dir: &Path) -> String {
    if actual.len() != FRAME_SIZE || expected.len() != FRAME_SIZE {
        return format!(
            "surface is {} bytes, expected {} (both should be {FRAME_SIZE})",
            actual.len(),
            expected.len()
        );
    }
    let differs = |i: usize| expected[2 * i..2 * i + 2] != actual[2 * i..2 * i + 2];
    let n_px = FRAME_SIZE / 2;
    let count = (0..n_px).filter(|&i| differs(i)).count();
    let first = (0..n_px).find(|&i| differs(i)).unwrap();
    fs::create_dir_all(dir).unwrap();
    write_ppm(&dir.join(format!("{name}-expected.ppm")), rgb888(expected));
    write_ppm(&dir.join(format!("{name}-actual.ppm")), rgb888(actual));
    // Differing pixels in red over a dimmed copy of the expected image.
    let diff = rgb888(expected).enumerate().map(|(i, px)| {
        if differs(i) {
            [255, 0, 0]
        } else {
            px.map(|c| c / 3)
        }
    });
    write_ppm(&dir.join(format!("{name}-diff.ppm")), diff);
    format!(
        "{count} of {n_px} pixels differ; first at native row {}, column {}; images in {}",
        first / NATIVE_WIDTH,
        first % NATIVE_WIDTH,
        dir.display()
    )
}

#[test]
fn scenes_match_pagerctl_py() {
    let Some(repo) = upstream_repo() else {
        return;
    };
    check_upstream_rev(&repo);
    let scenes = load_scenes();
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity");
    let py_out = tmp.join("py");
    let _ = fs::remove_dir_all(&tmp);
    let expected = render_py(&repo, &scenes, &py_out);

    let mut failures = Vec::new();
    let mut failed_scenes = 0;
    for ((_, scene), want) in scenes.iter().zip(&expected) {
        let got = render_rust(scene, &repo, &py_out);
        let name = &scene.name;
        let before = failures.len();
        if got.surface != want.surface {
            let why = surface_mismatch(name, &want.surface, &got.surface, &tmp);
            failures.push(format!("{name}: surface: {why}"));
        }
        if got.returns.len() != want.returns.len() {
            failures.push(format!(
                "{name}: {} return values from python, {} from rust",
                want.returns.len(),
                got.returns.len()
            ));
        } else if let Some(i) = (0..got.returns.len()).find(|&i| got.returns[i] != want.returns[i])
        {
            let differing = (0..got.returns.len())
                .filter(|&i| got.returns[i] != want.returns[i])
                .count();
            failures.push(format!(
                "{name}: returns: {differing} differ; first is op {i} ({:?}): python {}, rust {}",
                scene.ops[i], want.returns[i], got.returns[i]
            ));
        }
        if got.commands != want.commands {
            failures.push(format!(
                "{name}: commands: python {:?}, rust {:?}",
                want.commands, got.commands
            ));
        }
        if got.sys_writes != want.sys_writes {
            failures.push(format!(
                "{name}: sysfs writes: python {:?}, rust {:?}",
                want.sys_writes, got.sys_writes
            ));
        }
        failed_scenes += usize::from(failures.len() > before);
    }
    assert!(
        failures.is_empty(),
        "{failed_scenes} of {} scenes differ from pagerctl.py:\n  {}",
        scenes.len(),
        failures.join("\n  ")
    );
    eprintln!("{} scenes match pagerctl.py", scenes.len());
}
