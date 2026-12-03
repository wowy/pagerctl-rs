//! Differential tests against pagerctl.py, the reference implementation.
//!
//! Each scene in `tests/scenes/` runs through upstream pagerctl.py's fake framebuffer (by
//! `tools/parity/render_py.py`) and through this crate's [`FakeBackend`]. The two must agree byte
//! for byte on the final surface, on every op's return value, and on the firmware commands run.
//!
//! The upstream checkout is `../pagerctl.py` next to this repo, or `$PAGERCTL_PY_REPO`, at the
//! revision in `tools/parity/UPSTREAM_REV`. Without it the test skips locally and fails in CI.
//! On a mismatch the expected, actual and diff images go to `target/tmp/parity/` as PPMs.

// The qemu-mipsel run has no Python and no upstream checkout.
#![cfg(not(target_arch = "mips"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use pagerctl::{
    Color, Config, FRAME_SIZE, FakeBackend, NATIVE_HEIGHT, NATIVE_WIDTH, Pager, Rotation,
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
    let module = repo.join("payloads/user/utilities/pagerctl/pagerctl.py");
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

struct Scene {
    name: String,
    ops: Vec<Op>,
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
            other => return Err(format!("{other} has no Rust mapping in Op::parse yet")),
        };
        a.done()?;
        Ok(op)
    }

    /// Runs the op through the Rust API, returning what pagerctl.py's method would return.
    fn apply(&self, p: &mut Pager<FakeBackend>) -> Value {
        match *self {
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
                    key == "description" || key == "ops",
                    "{}: unknown key {key}",
                    path.display()
                );
            }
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
            (path, Scene { name, ops })
        })
        .collect()
}

struct Rendered {
    surface: Vec<u8>,
    returns: Vec<Value>,
    commands: Vec<Vec<String>>,
}

fn render_rust(scene: &Scene) -> Rendered {
    let fake = FakeBackend::new();
    let mut p = Pager::with_backend(fake.clone(), Config::default());
    let returns = scene.ops.iter().map(|op| op.apply(&mut p)).collect();
    drop(p);
    Rendered {
        surface: fake.surface(),
        returns,
        commands: fake.commands(),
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
    for ((_, scene), want) in scenes.iter().zip(&expected) {
        let got = render_rust(scene);
        let name = &scene.name;
        if got.surface != want.surface {
            let why = surface_mismatch(name, &want.surface, &got.surface, &tmp);
            failures.push(format!("{name}: surface: {why}"));
        }
        if got.returns != want.returns {
            failures.push(format!(
                "{name}: returns: python {:?}, rust {:?}",
                want.returns, got.returns
            ));
        }
        if got.commands != want.commands {
            failures.push(format!(
                "{name}: commands: python {:?}, rust {:?}",
                want.commands, got.commands
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} scenes differ from pagerctl.py:\n  {}",
        failures.len(),
        scenes.len(),
        failures.join("\n  ")
    );
    eprintln!("{} scenes match pagerctl.py", scenes.len());
}
