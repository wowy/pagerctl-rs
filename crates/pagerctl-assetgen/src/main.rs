//! `pagerctl-assetgen`: builds the assets pagerctl-rs draws, on a host. A port of pagerctl.py's
//! `tools/build_assets.py`, writing the same files:
//!
//! - `fonts`: a `<font>.fatlas` glyph atlas next to every `.ttf` and `.otf` under `--root`;
//! - `images`: an `<image>.r565` next to every `.png` and `.bmp` under `--root`;
//! - `all`: both (build_assets.py with no flags);
//! - `prewarm`: pre-scaled native `.nbg` backgrounds and `.nspr` sprites for each theme in
//!   `<root>/themes`, in `prewarm/` next to their sources.
//!
//! Directories whose path contains `prewarm` are skipped when looking for fonts and images.

mod atlas;
mod images;
mod resample;

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use serde_json::Value;

/// A failure that stops the build, with what to tell the user.
#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |e| Error(format!("{}: {e}", path.display()))
}

#[derive(Parser)]
#[command(
    version,
    about = "Build pagerctl-rs assets: font atlases, .r565 images and prewarmed theme blobs"
)]
struct Cli {
    /// The directory to work in.
    #[arg(long, global = true, default_value = ".")]
    root: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Build a .fatlas next to every .ttf and .otf under --root.
    Fonts(FontArgs),
    /// Write an .r565 next to every .png and .bmp under --root.
    Images,
    /// Fonts and images.
    All(FontArgs),
    /// Pre-scale theme backgrounds and status sprites under <root>/themes.
    Prewarm {
        /// Only this theme (a directory name under <root>/themes).
        #[arg(long)]
        theme: Option<String>,
    },
}

#[derive(Args)]
struct FontArgs {
    /// Pixel sizes: a range such as 8-40, or a list such as 10,12,16.
    #[arg(long, default_value = "8-40", value_parser = parse_sizes)]
    sizes: Sizes,
    /// Rotations to render, such as 0,270.
    #[arg(long, default_value = "0,270", value_delimiter = ',')]
    rot: Vec<u16>,
}

#[derive(Clone)]
struct Sizes(Vec<i64>);

/// build_assets.py's `parse_sizes`: `a-b` (inclusive) or `a,b,c`.
fn parse_sizes(s: &str) -> Result<Sizes, String> {
    let int = |t: &str| t.trim().parse::<i64>().map_err(|e| format!("{t:?}: {e}"));
    if s.contains('-') {
        let (a, b) = s
            .split_once('-')
            .filter(|(_, b)| !b.contains('-'))
            .ok_or_else(|| format!("{s:?} is not a range a-b"))?;
        Ok(Sizes((int(a)?..=int(b)?).collect()))
    } else {
        s.split(',').map(int).collect::<Result<_, _>>().map(Sizes)
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pagerctl-assetgen: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), Error> {
    let root = std::path::absolute(&cli.root).map_err(io_err(&cli.root))?;
    match cli.command {
        Command::Fonts(args) => fonts(&root, &args),
        Command::Images => image_files(&root),
        Command::All(args) => {
            fonts(&root, &args)?;
            image_files(&root)
        }
        Command::Prewarm { theme } => prewarm(&root, theme.as_deref()),
    }
}

/// Every file under `root` whose name ends in one of `exts` (lowercase, with the dot), as
/// `os.walk` finds them, leaving out files in any directory for which `skip` is true. Sorted.
///
/// Like `os.walk`, a directory that can't be read is passed over (with a warning here).
fn walk(root: &Path, exts: &[&str], skip: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let warn = |path: &Path, e: std::io::Error| eprintln!("  skipping {}: {e}", path.display());
    let mut found = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let skipped = skip(&dir);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) => {
                warn(&dir, e);
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    warn(&dir, e);
                    continue;
                }
            };
            let path = entry.path();
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(e) => {
                    warn(&path, e);
                    continue;
                }
            };
            if kind.is_dir() {
                dirs.push(path);
            } else if kind.is_symlink() && path.is_dir() {
                // os.walk lists a link to a directory as a directory, and doesn't follow it.
            } else if !skipped {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if exts.iter().any(|e| name.ends_with(e)) {
                    found.push(path);
                }
            }
        }
    }
    found.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    found
}

/// The fonts or images under `root`, outside any directory whose path contains "prewarm" (the
/// whole path, as build_assets.py checks it).
///
/// Unlike `os.walk`, which finds nothing there, a `root` that can't be read is an error: it is
/// almost always a mistyped `--root`.
fn find(root: &Path, exts: &[&str]) -> Result<Vec<PathBuf>, Error> {
    fs::read_dir(root).map_err(io_err(root))?;
    Ok(walk(root, exts, |dir| {
        dir.to_string_lossy().contains("prewarm")
    }))
}

fn fonts(root: &Path, args: &FontArgs) -> Result<(), Error> {
    let fonts = find(root, &[".ttf", ".otf"])?;
    let sizes = &args.sizes.0;
    let span = match (sizes.first(), sizes.last()) {
        (Some(a), Some(b)) => format!("{a}-{b}"),
        _ => "none".into(),
    };
    println!(
        "== Fonts: {} files, sizes {span}, rots {:?} ==",
        fonts.len(),
        args.rot
    );
    let mut total = 0;
    // Without fonts there is nothing for FreeType to do, so `all` still builds the images
    // when the FreeType here is too old.
    if !fonts.is_empty() {
        let lib = freetype::Library::init().map_err(|e| Error(format!("FreeType: {e}")))?;
        atlas::check_freetype(&lib)?;
        for font in &fonts {
            let blob = atlas::build(&lib, font, sizes, &args.rot)?;
            let out = font.with_extension("fatlas");
            fs::write(&out, &blob).map_err(io_err(&out))?;
            total += blob.len();
        }
    }
    println!("  atlas total: {:.2} MiB", total as f64 / 1024.0 / 1024.0);
    Ok(())
}

/// `<path>.r565`: the suffix appended, not substituted.
fn appended(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    s.into()
}

fn image_files(root: &Path) -> Result<(), Error> {
    let found = find(root, &[".png", ".bmp"])?;
    println!("== Images: {} -> .r565 ==", found.len());
    let (mut ok, mut failed) = (0, 0);
    for path in &found {
        // As build_assets.py, an image that won't open is counted and skipped.
        match images::open(path).and_then(|img| images::r565(&img)) {
            Ok(blob) => {
                let out = appended(path, ".r565");
                fs::write(&out, blob).map_err(io_err(&out))?;
                ok += 1;
            }
            Err(e) => {
                eprintln!("  {e}");
                failed += 1;
            }
        }
    }
    println!("  images: {ok} ok, {failed} errors");
    Ok(())
}

/// The backgrounds build_assets.py prewarms, by file name: full screen at 270° or 0°.
const BACKGROUNDS: [(&str, usize, usize, u16); 6] = [
    ("main_bg.png", 480, 222, 270),
    ("pause_bg.png", 480, 222, 270),
    ("menu_bg.png", 480, 222, 270),
    ("settings_bg.png", 480, 222, 270),
    ("main_bg_portrait.png", 222, 480, 0),
    ("pause_bg_portrait.png", 222, 480, 0),
];

fn prewarm(root: &Path, only: Option<&str>) -> Result<(), Error> {
    let themes_dir = root.join("themes");
    // As build_assets.py's `if args.theme`, an empty name means every theme.
    let themes = match only.filter(|t| !t.is_empty()) {
        Some(t) => vec![t.to_owned()],
        None => {
            let mut names = fs::read_dir(&themes_dir)
                .map_err(io_err(&themes_dir))?
                .map(|e| {
                    Ok(e.map_err(io_err(&themes_dir))?
                        .file_name()
                        .to_string_lossy()
                        .into_owned())
                })
                .collect::<Result<Vec<_>, Error>>()?;
            names.sort();
            names
        }
    };
    println!("== Prewarm native blobs: themes={themes:?} ==");
    for name in themes {
        let dir = themes_dir.join(&name);
        if dir.is_dir() {
            prewarm_theme(&dir, &name)?;
        }
    }
    Ok(())
}

/// A size from theme.json, as Pillow's `resize` takes it: a positive integer, or `true` (which
/// Python counts as 1).
fn dimension(v: &Value, what: &str) -> Result<usize, Error> {
    match v {
        Value::Bool(true) => Some(1),
        _ => v.as_u64().and_then(|n| usize::try_from(n).ok()),
    }
    .filter(|&n| n > 0)
    .ok_or_else(|| Error(format!("theme.json: {what} is {v}, not a positive integer")))
}

/// Python's truthiness, for the JSON values theme.json can hold.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// build_assets.py's `theme_boxes`: the character box for each orientation, from
/// `skin_layout_<orientation>.character.{w,h}`, else 170 (landscape) and 145 (portrait).
/// Where build_assets.py's lookup would raise, it keeps what it has so far.
///
/// The values are as theme.json gives them: like build_assets.py, they are checked only when a
/// sprite is scaled to them, after the backgrounds are written.
fn theme_boxes(theme: &Value) -> [(Value, Value); 2] {
    let mut boxes = [(170.into(), 170.into()), (145.into(), 145.into())];
    let Some(obj) = theme.as_object() else {
        return boxes;
    };
    for (i, key) in ["skin_layout_landscape", "skin_layout_portrait"]
        .into_iter()
        .enumerate()
    {
        let character = match obj.get(key) {
            None => continue,
            Some(Value::Object(layout)) => layout.get("character"),
            Some(_) => break,
        };
        match character {
            Some(Value::Object(c)) => {
                if let (Some(w), Some(h)) = (c.get("w"), c.get("h")) {
                    boxes[i] = (w.clone(), h.clone());
                }
            }
            // Python's `"w" in c` and `c["w"]` raise for anything else that is truthy, and
            // the exception ends the lookup.
            Some(v) if truthy(v) => {
                let has = |k: &str| match v {
                    Value::String(s) => s.contains(k),
                    Value::Array(a) => a.iter().any(|e| e == k),
                    _ => true,
                };
                if has("w") && has("h") {
                    break;
                }
            }
            _ => {}
        }
    }
    boxes
}

/// `skin_layout_<orientation>.status.icon_size`, if set (truthy), as theme.json gives it.
fn icon_size(theme: &Value, key: &str) -> Option<Value> {
    theme
        .get(key)
        .and_then(|l| l.get("status"))
        .and_then(|s| s.get("icon_size"))
        .filter(|v| truthy(v))
        .cloned()
}

/// A size as Python's f-string writes it into a prewarm file name: `true` is `True`.
fn py_str(v: &Value) -> String {
    match v {
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        _ => v.to_string(),
    }
}

/// `<dir>/prewarm/<name>.<w>x<h>.r<rot>.<ext>`, with the sizes as theme.json spells them.
fn prewarm_path(src: &Path, w: &Value, h: &Value, rot: u16, ext: &str) -> Result<PathBuf, Error> {
    let dir = src.parent().unwrap_or(Path::new(".")).join("prewarm");
    fs::create_dir_all(&dir).map_err(io_err(&dir))?;
    let name = src.file_name().unwrap_or_default().to_string_lossy();
    let (w, h) = (py_str(w), py_str(h));
    Ok(dir.join(format!("{name}.{w}x{h}.r{rot}.{ext}")))
}

fn write_blob(path: &Path, blob: &[u8]) -> Result<(), Error> {
    fs::write(path, blob).map_err(io_err(path))
}

fn prewarm_theme(dir: &Path, name: &str) -> Result<(), Error> {
    // A missing or unreadable theme.json means the defaults.
    let theme: Value = fs::read_to_string(dir.join("theme.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Object(Default::default()));
    let [landscape, portrait] = theme_boxes(&theme);
    let images_dir = dir.join("images");

    let mut n_bg = 0;
    for (file, w, h, rot) in BACKGROUNDS {
        let src = images_dir.join(file);
        if src.exists() {
            let blob = images::nbg(&images::open(&src)?, w, h, rot)?;
            write_blob(
                &prewarm_path(&src, &w.into(), &h.into(), rot, "nbg")?,
                &blob,
            )?;
            n_bg += 1;
        }
    }

    // Status sprites at the character box and, if the theme sets one, the icon size.
    let icon_l = icon_size(&theme, "skin_layout_landscape");
    let icon_p = icon_size(&theme, "skin_layout_portrait");
    let mut targets = vec![(&landscape.0, &landscape.1, 270)];
    targets.extend(icon_l.as_ref().map(|s| (s, s, 270)));
    targets.push((&portrait.0, &portrait.1, 0));
    targets.extend(icon_p.as_ref().map(|s| (s, s, 0)));

    // Every .png under status/, prewarm/ included (it holds only blobs). os.walk of a missing
    // directory finds nothing.
    let status = images_dir.join("status");
    let sprites = if status.is_dir() {
        walk(&status, &[".png"], |_| false)
    } else {
        Vec::new()
    };
    let mut n_spr = 0;
    for src in &sprites {
        let img = images::open(src)?;
        for &(w, h, rot) in &targets {
            let blob = images::nspr(
                &img,
                dimension(w, "a sprite width")?,
                dimension(h, "a sprite height")?,
                rot,
            )?;
            write_blob(&prewarm_path(src, w, h, rot, "nspr")?, &blob)?;
            n_spr += 1;
        }
    }
    let show = |s: Option<Value>| s.map_or("None".to_owned(), |s| s.to_string());
    println!(
        "  [{name}] boxes={{landscape: ({}, {}), portrait: ({}, {})}}  icon_sizes=({},{})  bg={n_bg}  sprites={n_spr}",
        landscape.0,
        landscape.1,
        portrait.0,
        portrait.1,
        show(icon_l),
        show(icon_p)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sizes_parse_like_build_assets() {
        assert_eq!(parse_sizes("8-11").unwrap().0, [8, 9, 10, 11]);
        assert_eq!(parse_sizes("10,12").unwrap().0, [10, 12]);
        assert_eq!(parse_sizes("12-10").unwrap().0, Vec::<i64>::new());
        assert!(parse_sizes("1-2-3").is_err());
        assert!(parse_sizes("a").is_err());
    }

    #[test]
    fn theme_boxes_default_and_override() {
        let boxes =
            |t: Value| theme_boxes(&t).map(|(w, h)| (w.as_u64().unwrap(), h.as_u64().unwrap()));
        assert_eq!(boxes(json!({})), [(170, 170), (145, 145)]);
        let t = json!({"skin_layout_portrait": {"character": {"w": 100, "h": 90}}});
        assert_eq!(boxes(t), [(170, 170), (100, 90)]);
        // A layout that isn't an object stops the lookup, as Python's AttributeError does.
        let t = json!({"skin_layout_landscape": 5, "skin_layout_portrait": {"character": {"w": 1, "h": 1}}});
        assert_eq!(boxes(t), [(170, 170), (145, 145)]);
        // A list or string that doesn't hold both keys is passed over; one that does raises.
        let t = json!({"skin_layout_landscape": {"character": ["w"]},
                       "skin_layout_portrait": {"character": {"w": 1, "h": 2}}});
        assert_eq!(boxes(t), [(170, 170), (1, 2)]);
        let t = json!({"skin_layout_landscape": {"character": "wh"},
                       "skin_layout_portrait": {"character": {"w": 1, "h": 2}}});
        assert_eq!(boxes(t), [(170, 170), (145, 145)]);
        // Taken as given, to be checked when used.
        let t = json!({"skin_layout_landscape": {"character": {"w": "x", "h": true}}});
        assert_eq!(theme_boxes(&t)[0], (json!("x"), json!(true)));
    }

    #[test]
    fn dimensions_are_what_pillow_resizes_to() {
        assert_eq!(dimension(&json!(24), "w").unwrap(), 24);
        assert_eq!(dimension(&json!(true), "w").unwrap(), 1);
        for bad in [
            json!(0),
            json!(false),
            json!(-1),
            json!(2.0),
            json!("3"),
            json!(null),
        ] {
            assert!(dimension(&bad, "w").is_err(), "{bad}");
        }
    }

    /// Like os.walk: names matched without regard to case, prewarm directories left out, and a
    /// link to a directory neither followed nor taken for a file. A link to a file is a file.
    #[cfg(unix)]
    #[test]
    fn find_walks_like_build_assets() {
        let base =
            std::env::temp_dir().join(format!("pagerctl-assetgen-walk-{}", std::process::id()));
        let (root, outside) = (base.join("root"), base.join("outside"));
        let _ = fs::remove_dir_all(&base);
        for d in [root.join("sub"), root.join("prewarm"), outside.clone()] {
            fs::create_dir_all(d).unwrap();
        }
        for f in ["a.png", "B.PNG", "c.txt", "sub/d.bmp", "prewarm/e.png"] {
            fs::write(root.join(f), b"").unwrap();
        }
        fs::write(outside.join("f.png"), b"").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link.png")).unwrap();
        std::os::unix::fs::symlink(root.join("a.png"), root.join("sub/g.png")).unwrap();
        let found = find(&root, &[".png", ".bmp"]).unwrap();
        let names: Vec<_> = found
            .iter()
            .map(|p| p.strip_prefix(&root).unwrap().to_owned())
            .collect();
        fs::remove_dir_all(&base).unwrap();
        let want = ["B.PNG", "a.png", "sub/d.bmp", "sub/g.png"].map(PathBuf::from);
        assert_eq!(names, want);
    }

    #[test]
    fn icon_sizes_are_optional() {
        let t = json!({"skin_layout_landscape": {"status": {"icon_size": 48}},
                       "skin_layout_portrait": {"status": {"icon_size": 0}}});
        assert_eq!(icon_size(&t, "skin_layout_landscape"), Some(json!(48)));
        assert_eq!(icon_size(&t, "skin_layout_portrait"), None);
        assert_eq!(icon_size(&json!([]), "skin_layout_portrait"), None);
    }
}
