//! The atlases pagerctl-assetgen builds must be byte-identical to the ones upstream pagerctl.py
//! commits, which its `tools/build_assets.py` made with Pillow.
//!
//! The upstream checkout is `../pagerctl.py` next to this repo, or `$PAGERCTL_PY_REPO`, at the
//! revision in `tools/parity/UPSTREAM_REV`. Without it the test skips locally and fails in CI.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const FONTS_DIR: &str = "payloads/user/utilities/pagerctl/fonts";

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Whether `CI` is set to something other than empty, `0` or `false`.
fn in_ci() -> bool {
    std::env::var("CI")
        .is_ok_and(|v| !(v.is_empty() || v == "0" || v.eq_ignore_ascii_case("false")))
}

/// The upstream fonts directory, at the pinned revision, or `None` to skip.
fn upstream_fonts() -> Option<PathBuf> {
    let repo = std::env::var_os("PAGERCTL_PY_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("../pagerctl.py"));
    let fonts = repo.join(FONTS_DIR);
    if !fonts.is_dir() {
        let msg = format!(
            "no pagerctl.py checkout at {} (set PAGERCTL_PY_REPO)",
            repo.display()
        );
        assert!(!in_ci(), "{msg}");
        eprintln!("skipping atlas parity: {msg}");
        return None;
    }
    let pinned = fs::read_to_string(workspace_root().join("tools/parity/UPSTREAM_REV")).unwrap();
    let head = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("run git");
    assert_eq!(
        String::from_utf8_lossy(&head.stdout).trim(),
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
    assert!(clean.success(), "{} has local changes", fonts.display());
    Some(fonts)
}

/// Where two atlases first part, for the failure message.
fn first_difference(a: &[u8], b: &[u8]) -> String {
    match a.iter().zip(b).position(|(x, y)| x != y) {
        Some(i) => format!(
            "first differing byte at {i} (lengths {} and {})",
            a.len(),
            b.len()
        ),
        None => format!("lengths {} and {}", a.len(), b.len()),
    }
}

#[test]
fn fonts_match_upstream_atlases() {
    let Some(upstream) = upstream_fonts() else {
        return;
    };
    let work = std::env::temp_dir().join(format!("pagerctl-assetgen-atlas-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).unwrap();
    let mut fonts: Vec<_> = fs::read_dir(&upstream)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "ttf"))
        .collect();
    fonts.sort();
    assert!(!fonts.is_empty(), "no fonts in {}", upstream.display());
    for f in &fonts {
        fs::copy(f, work.join(f.file_name().unwrap())).unwrap();
    }

    // build_assets.py's defaults, which made the committed atlases.
    let status = Command::new(env!("CARGO_BIN_EXE_pagerctl-assetgen"))
        .arg("--root")
        .arg(&work)
        .arg("fonts")
        .status()
        .unwrap();
    assert!(status.success(), "pagerctl-assetgen fonts: {status}");

    let mut wrong = Vec::new();
    for f in &fonts {
        let name = f.with_extension("fatlas");
        let name = name.file_name().unwrap();
        let want = fs::read(upstream.join(name)).unwrap();
        let got = fs::read(work.join(name)).unwrap();
        if got != want {
            wrong.push(format!(
                "{}: {}",
                name.display(),
                first_difference(&want, &got)
            ));
        }
    }
    fs::remove_dir_all(&work).unwrap();
    assert!(
        wrong.is_empty(),
        "atlases differ from upstream:\n{}",
        wrong.join("\n")
    );
}
