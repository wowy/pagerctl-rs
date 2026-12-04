//! `Font::text_width` and `Font::line_height` measure what a `Pager` measures and draws, for every
//! atlas upstream pagerctl.py commits.
//!
//! The upstream checkout is `../pagerctl.py` next to this repo, or `$PAGERCTL_PY_REPO`, at the
//! revision in `tools/parity/UPSTREAM_REV`. Without it the test skips locally and fails in CI.

// The qemu-mipsel run has no upstream checkout.
#![cfg(not(target_arch = "mips"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use pagerctl::{Color, Config, FakeBackend, Font, Pager, Rotation};

const FONTS_DIR: &str = "payloads/user/utilities/pagerctl/fonts";

const ROTATIONS: [Rotation; 4] = [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Whether `CI` is set to something other than empty, `0` or `false`.
fn in_ci() -> bool {
    std::env::var("CI")
        .is_ok_and(|v| !(v.is_empty() || v == "0" || v.eq_ignore_ascii_case("false")))
}

/// Upstream's committed atlases, by file name, at the pinned revision; `None` to skip.
fn upstream_fonts() -> Option<Vec<(String, Font)>> {
    let repo = std::env::var_os("PAGERCTL_PY_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("../pagerctl.py"));
    let dir = repo.join(FONTS_DIR);
    if !dir.is_dir() {
        let msg = format!(
            "no pagerctl.py checkout at {} (set PAGERCTL_PY_REPO)",
            repo.display()
        );
        assert!(!in_ci(), "{msg}");
        eprintln!("skipping font measurement tests: {msg}");
        return None;
    }
    let pinned = fs::read_to_string(workspace_root().join("tools/parity/UPSTREAM_REV")).unwrap();
    let head = git(&repo, &["rev-parse", "HEAD"]);
    assert_eq!(
        head.trim(),
        pinned.trim(),
        "{} is not at the pinned revision",
        repo.display()
    );
    let clean = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["diff", "--quiet", "HEAD", "--", FONTS_DIR])
        .status()
        .expect("run git");
    assert!(clean.success(), "{} has local changes", dir.display());

    // Only the atlases upstream commits: an untracked one (a local assetgen run, say) is not
    // upstream's, and `git diff` would not see it.
    let mut paths: Vec<PathBuf> = git(&repo, &["ls-files", "--", &format!("{FONTS_DIR}/*.fatlas")])
        .lines()
        .map(|p| repo.join(p))
        .collect();
    paths.sort();
    assert!(
        !paths.is_empty(),
        "no committed .fatlas files in {}",
        dir.display()
    );
    Some(
        paths
            .into_iter()
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                let font = Font::load(&p).unwrap_or_else(|e| panic!("{name}: {e}"));
                (name, font)
            })
            .collect(),
    )
}

/// The stdout of `git -C repo args`, which must succeed.
fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {} failed in {}: {}",
        args.join(" "),
        repo.display(),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Sizes on and between the atlases' sizes, past both ends, and the odd ones.
fn sizes() -> Vec<f64> {
    let mut sizes: Vec<f64> = (-4..=200).map(|h| f64::from(h) / 2.0).collect();
    sizes.extend([12.4, 12.6, f64::NAN, f64::INFINITY, f64::NEG_INFINITY]);
    sizes
}

fn texts() -> Vec<String> {
    let latin1: String = (0u8..=0xFF).map(char::from).collect();
    [
        "",
        "Hello, World! 0123456789",
        "tab\tnewline\n",
        "€ 😀 中",
        "naïve café – 50€",
        &latin1,
    ]
    .map(String::from)
    .to_vec()
}

fn fake_pager() -> Pager<FakeBackend> {
    Pager::with_backend(FakeBackend::new(), Config::default()).unwrap()
}

#[test]
fn font_text_width_matches_ttf_width_when_measured_on_a_fake_pager() {
    let Some(fonts) = upstream_fonts() else {
        return;
    };
    let mut p = fake_pager();
    let texts = texts();
    for (name, font) in &fonts {
        for rotation in ROTATIONS {
            p.set_rotation(rotation);
            for size in sizes() {
                for text in &texts {
                    let width = font.text_width(text, size, rotation);
                    let ctx = format!("{name} {rotation:?} size {size} text {text:?}");
                    assert_eq!(width, p.ttf_width(text, font, size), "ttf_width: {ctx}");
                    let drawn = p.draw_ttf(0, 0, text, Color::WHITE, font, size);
                    assert_eq!(width, drawn, "draw_ttf's advance: {ctx}");
                }
            }
        }
    }
}

#[test]
fn font_line_height_matches_ttf_height_when_measured_on_a_fake_pager() {
    let Some(fonts) = upstream_fonts() else {
        return;
    };
    let mut p = fake_pager();
    for (name, font) in &fonts {
        for rotation in ROTATIONS {
            p.set_rotation(rotation);
            for size in sizes() {
                assert_eq!(
                    font.line_height(size, rotation),
                    p.ttf_height(font, size),
                    "{name} {rotation:?} size {size}"
                );
            }
        }
    }
}
