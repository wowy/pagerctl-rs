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

/// Where `flip` puts logical (`x`, `y`) on the surface, worked out by hand: the native (row,
/// column) for the rotation, then the reversal `flip` makes in landscape.
fn surface_index(rot: Rotation, x: usize, y: usize) -> usize {
    let (last_row, last_col) = (NATIVE_HEIGHT - 1, NATIVE_WIDTH - 1);
    let (row, col) = match rot {
        Rotation::R0 => (y, x),
        Rotation::R90 => (x, last_col - y),
        Rotation::R180 => (last_row - y, last_col - x),
        Rotation::R270 => (last_row - x, y),
    };
    let i = row * NATIVE_WIDTH + col;
    if rot.is_landscape() {
        NATIVE_WIDTH * NATIVE_HEIGHT - 1 - i
    } else {
        i
    }
}

#[test]
fn pager_frame_matches_surface_after_flip_when_unrotated_by_hand() {
    let (mut p, fake) = pager();
    for rot in ROTATIONS {
        p.set_rotation(rot);
        let (w, h) = (p.width(), p.height());
        // 480×222 pixels have more positions than an RGB565 value can tell apart, so color by x
        // in one pass and by y in the other: together they pin down every pixel.
        for by_x in [true, false] {
            if by_x {
                for x in 0..w {
                    p.vline(x, 0, h, Color(x as u16));
                }
            } else {
                for y in 0..h {
                    p.hline(0, y, w, Color(y as u16));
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
            let frame = p.frame();
            assert_eq!(frame.len(), surface.len(), "{rot:?}");
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let want = if by_x { x } else { y } as u16;
                    let got = frame[y * w as usize + x];
                    assert_eq!(got, want, "{rot:?} frame at ({x}, {y})");
                    assert_eq!(
                        surface[surface_index(rot, x, y)],
                        got,
                        "{rot:?} surface at ({x}, {y})"
                    );
                }
            }
        }
    }
}
