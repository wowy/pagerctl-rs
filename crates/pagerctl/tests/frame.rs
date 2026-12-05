//! `Pager::frame` reads the back buffer as the screen shows it, at the current rotation.

use pagerctl::{Color, Config, FakeBackend, NATIVE_HEIGHT, NATIVE_WIDTH, Pager, Rotation};

const ROTATIONS: [Rotation; 4] = [Rotation::R0, Rotation::R90, Rotation::R180, Rotation::R270];

fn pager() -> (Pager<FakeBackend>, FakeBackend) {
    let fake = FakeBackend::new();
    (
        Pager::with_backend(fake.clone(), Config::default()).unwrap(),
        fake,
    )
}

#[test]
fn pager_frame_matches_drawn_pixels_when_rotated() {
    let (mut p, _) = pager();
    for rot in ROTATIONS {
        p.set_rotation(rot);
        p.clear(Color(0));
        let (w, h) = (p.width(), p.height());
        let marks = [
            (0, 0, 0x0001),
            (w - 1, 0, 0x0002),
            (0, h - 1, 0x0003),
            (w - 1, h - 1, 0x0004),
            (7, 11, 0x0005),
        ];
        for &(x, y, c) in &marks {
            p.pixel(x, y, Color(c));
        }

        let frame = p.frame();
        assert_eq!(frame.len(), (w * h) as usize, "{rot:?}");
        for (i, &px) in frame.iter().enumerate() {
            let (x, y) = (i as i32 % w, i as i32 / w);
            let want = marks
                .iter()
                .find(|&&(mx, my, _)| (mx, my) == (x, y))
                .map_or(0, |&(_, _, c)| c);
            assert_eq!(px, want, "{rot:?} at ({x}, {y})");
        }
    }
}

#[test]
fn pager_frame_matches_surface_after_flip_when_unrotated_by_hand() {
    let (mut p, fake) = pager();
    assert_eq!(p.rotation(), Rotation::R270);
    let (w, h) = (p.width(), p.height());
    // A pattern that changes along both axes, so a swapped or mirrored axis shows.
    for y in 0..h {
        for x in 0..w {
            p.pixel(x, y, Color((y * w + x) as u16));
        }
    }
    p.flip().unwrap();

    let surface: Vec<u16> = fake
        .surface()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| u16::from_le_bytes(b))
        .collect();
    assert_eq!(surface.len(), NATIVE_WIDTH * NATIVE_HEIGHT);
    let frame = p.frame();
    assert_eq!(frame.len(), surface.len());
    for y in 0..h as usize {
        for x in 0..w as usize {
            // At 270°, logical (x, y) is native row 479 - x, column y, and flip reverses the
            // buffer: native row x, column 221 - y on the surface.
            let native = x * NATIVE_WIDTH + (NATIVE_WIDTH - 1 - y);
            assert_eq!(frame[y * w as usize + x], surface[native], "({x}, {y})");
        }
    }
}
