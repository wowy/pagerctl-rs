//! Feature demo for pagerctl-rs: a port of pagerctl.py's `demo.py`.
//!
//! Eight sections: display basics, screen size and colors, LEDs, sound and vibration,
//! brightness, TTF fonts, an image, and a test that waits for every button. GREEN (A) moves on.
//!
//! Fonts and images are looked up next to the executable, in `fonts/` and `images/`, as the
//! payload lays them out (see `payload/README.md`).
//!
//! One change from demo.py: when input ends (no input device, or `PAGERCTL_FAKE=1`), every wait
//! for a button returns at once, so the demo runs straight through instead of hanging.

use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use pagerctl::{AnyBackend, Buttons, Color, Font, Image, Pager, Rotation, RtttlMode};

type P = Pager<AnyBackend>;

fn main() -> ExitCode {
    let mut p = match Pager::open() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("pagerctl-demo: cannot open the display: {e}");
            return ExitCode::FAILURE;
        }
    };
    let here = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    let result = run(&mut p, &here);
    // Release the UI before reporting, as demo.py prints "Done!" after its `with` block.
    drop(p);
    match result {
        Ok(()) => {
            println!("Done!");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("pagerctl-demo: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(p: &mut P, here: &Path) -> io::Result<()> {
    p.set_rotation(Rotation::R270); // landscape
    println!("=== pagerctl Full Demo ===");

    println!("[1/8] Display basics...");
    display_basics(p)?;
    println!("[2/8] Screen properties...");
    screen_properties(p)?;
    println!("[3/8] LED control...");
    leds(p)?;
    println!("[4/8] Audio and vibration...");
    audio(p)?;
    println!("[5/8] Brightness control...");
    brightness(p)?;
    println!("[6/8] TTF Font rendering...");
    fonts(p, &here.join("fonts"))?;
    println!("[7/8] Image loading...");
    image(p, &here.join("images").join("test_image.jpg"))?;
    println!("[8/8] Button input...");
    buttons(p)?;

    println!("Exiting...");
    p.beep(523, 100);
    p.beep(392, 100);
    p.beep(262, 200);
    p.clear(Color::BLACK);
    p.draw_text_centered(100, "Goodbye!", Color::GREEN, 2);
    p.flip()?;
    p.delay(1000);
    p.clear(Color::BLACK);
    p.flip()
}

/// The next button press, or `None` once input has ended.
fn next_press(p: &P) -> Option<Buttons> {
    let b = p.wait_button();
    (!b.is_empty()).then_some(b)
}

/// Shows `message` and waits for GREEN, dropping stray presses before and after.
fn wait_for_green(p: &mut P, message: &str) -> io::Result<()> {
    p.clear_input_events();
    p.draw_text_centered(200, message, Color::GREEN, 1);
    p.flip()?;
    while let Some(b) = next_press(p) {
        if b.contains(Buttons::A) {
            break;
        }
    }
    p.clear_input_events();
    Ok(())
}

fn wait_green(p: &mut P) -> io::Result<()> {
    wait_for_green(p, "Press GREEN to continue...")
}

/// Waits `ms`, unless GREEN is pressed first; returns whether it was.
fn skippable_delay(p: &P, ms: u64) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        if p.poll_input().pressed.contains(Buttons::A) {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Blanks a full-width band and draws a centered line in it.
fn banner(p: &mut P, band: (i32, i32), bg: Color, y: i32, text: &str, color: Color) {
    let w = p.width();
    p.fill_rect(0, band.0, w, band.1, bg);
    p.draw_text_centered(y, text, color, 1);
}

fn display_basics(p: &mut P) -> io::Result<()> {
    p.clear(Color::rgb(0, 0, 51));
    p.draw_text_centered(20, "PAGERCTL DEMO", Color::YELLOW, 2);
    p.draw_text(10, 60, "Left aligned", Color::RED, 1);
    p.draw_text_centered(80, "Centered text", Color::GREEN, 1);
    // Right-aligned the way demo.py does it: 6 pixels per character, plus padding.
    let right = "Right aligned";
    let right_x = p.width() - right.len() as i32 * 6 - 10;
    p.draw_text(right_x, 100, right, Color::BLUE, 1);
    p.fill_rect(150, 130, 180, 40, Color::ORANGE);
    p.draw_text(170, 145, "Graphics!", Color::BLACK, 1);
    wait_green(p)
}

fn screen_properties(p: &mut P) -> io::Result<()> {
    p.clear(Color::BLACK);
    let size = format!("Screen: {}x{}", p.width(), p.height());
    p.draw_text_centered(30, &size, Color::WHITE, 1);
    let bar = p.width() / 6;
    let colors = [
        Color::RED,
        Color::BLUE,
        Color::YELLOW,
        Color::GREEN,
        Color::ORANGE,
        Color::MAGENTA,
    ];
    for (i, color) in (0..).zip(colors) {
        p.fill_rect(i * bar, 60, bar, 60, color);
    }
    p.draw_text_centered(140, "Rainbow!", Color::WHITE, 2);
    wait_green(p)
}

/// Blinks a button LED three times; returns whether GREEN skipped it.
fn blink(p: &mut P, led: &str) -> bool {
    for _ in 0..3 {
        p.led_set(led, 255);
        if skippable_delay(p, 500) {
            return true;
        }
        p.led_set(led, 0);
        if skippable_delay(p, 300) {
            return true;
        }
    }
    false
}

/// Runs the LED sequence once; returns whether GREEN skipped it.
fn led_sequence(p: &mut P, bg: Color) -> io::Result<bool> {
    let colors = [0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0xFF00FF, 0x00FFFF];
    for color in colors {
        for led in ["up", "right", "down", "left"] {
            p.led_dpad(led, color);
        }
        if skippable_delay(p, 800) {
            return Ok(true);
        }
    }
    p.led_all_off();
    if skippable_delay(p, 300) {
        return Ok(true);
    }
    // The sysfs names are swapped: b-button-led is the green A button, a-button-led the red B.
    banner(p, (60, 30), bg, 70, "A button LED (Green)", Color::GREEN);
    p.flip()?;
    if blink(p, "b-button-led") {
        return Ok(true);
    }
    banner(p, (60, 30), bg, 70, "B button LED (Red)", Color::RED);
    p.flip()?;
    Ok(blink(p, "a-button-led"))
}

fn leds(p: &mut P) -> io::Result<()> {
    let bg = Color::rgb(0, 17, 0);
    loop {
        p.clear(bg);
        p.draw_text_centered(30, "LED Demo", Color::WHITE, 2);
        p.draw_text_centered(70, "Watch D-pad + A/B buttons!", Color::GRAY, 1);
        p.draw_text(100, 200, "GREEN=skip/continue", Color::GREEN, 1);
        p.draw_text(300, 200, "RED=repeat", Color::RED, 1);
        p.flip()?;
        p.clear_input_events(); // a queued GREEN must not skip the LED demo

        let skipped = led_sequence(p, bg)?;
        p.led_all_off();
        if skipped {
            return Ok(());
        }
        banner(p, (60, 30), bg, 70, "LED test complete!", Color::WHITE);
        p.flip()?;
        // GREEN moves on, RED repeats.
        loop {
            match next_press(p) {
                None => return Ok(()),
                Some(b) if b.contains(Buttons::A) => return Ok(()),
                Some(b) if b.contains(Buttons::B) => break,
                Some(_) => {}
            }
        }
    }
}

/// The scale, vibration and ringtones; returns whether GREEN skipped them.
fn audio_sequence(p: &mut P, bg: Color) -> io::Result<bool> {
    for freq in [262, 294, 330, 349, 392, 440, 494, 523] {
        p.beep(freq, 150);
        if skippable_delay(p, 50) {
            return Ok(true);
        }
    }
    if skippable_delay(p, 300) {
        return Ok(true);
    }

    banner(p, (70, 30), bg, 80, "Vibrating...", Color::GRAY);
    p.flip()?;
    p.vibrate(100);
    if !skippable_delay(p, 100) {
        p.vibrate(100);
        if !skippable_delay(p, 100) {
            p.vibrate(200);
            skippable_delay(p, 300);
        }
    }

    // Each ringtone plays to the end before play_rtttl returns.
    let melody = "Demo:d=4,o=5,b=140:8c,8e,8g,c6";
    let modes = [
        ("RTTTL: Sound only", Color::GRAY, RtttlMode::SoundOnly),
        (
            "RTTTL: Sound + Vibrate",
            Color::CYAN,
            RtttlMode::SoundVibrate,
        ),
        (
            "RTTTL: Vibrate only (silent)",
            Color::YELLOW,
            RtttlMode::VibrateOnly,
        ),
    ];
    for (i, (label, color, mode)) in modes.into_iter().enumerate() {
        if i > 0 && skippable_delay(p, 300) {
            return Ok(true);
        }
        banner(p, (70, 30), bg, 80, label, color);
        p.flip()?;
        p.play_rtttl(melody, mode);
    }
    Ok(false)
}

fn audio(p: &mut P) -> io::Result<()> {
    let bg = Color::rgb(34, 0, 17);
    p.clear(bg);
    p.draw_text_centered(30, "Audio Demo", Color::WHITE, 2);
    p.draw_text_centered(80, "Playing scale...", Color::GRAY, 1);
    p.draw_text_centered(200, "GREEN=skip", Color::GREEN, 1);
    p.flip()?;
    p.clear_input_events(); // a queued GREEN must not skip the scale

    audio_sequence(p, bg)?;
    p.stop_audio();
    banner(p, (70, 150), bg, 80, "Audio test complete!", Color::WHITE);
    wait_green(p)
}

/// Shows and sets each brightness level in turn; returns whether GREEN skipped.
fn brightness_steps(p: &mut P, bg: Color, levels: impl Iterator<Item = i32>) -> io::Result<bool> {
    for level in levels {
        let _ = p.set_brightness(level);
        banner(
            p,
            (110, 30),
            bg,
            120,
            &format!("Brightness: {level}%"),
            Color::YELLOW,
        );
        p.flip()?;
        if skippable_delay(p, 300) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn brightness(p: &mut P) -> io::Result<()> {
    let bg = Color::rgb(0, 0, 51);
    p.clear(bg);
    p.draw_text_centered(30, "Brightness Demo", Color::WHITE, 2);
    p.draw_text_centered(200, "GREEN=skip", Color::GREEN, 1);
    p.flip()?;
    p.clear_input_events(); // a queued GREEN must not skip the dim steps

    let original = p.get_brightness();

    banner(p, (70, 50), bg, 80, "Dimming down...", Color::GRAY);
    p.flip()?;
    let mut skipped = brightness_steps(p, bg, (20..=100).rev().step_by(10))?;
    if !skipped {
        banner(p, (70, 50), bg, 80, "Brightening up...", Color::GRAY);
        p.flip()?;
        skipped = brightness_steps(p, bg, (20..=100).step_by(10))?;
    }
    if !skipped {
        banner(
            p,
            (70, 80),
            bg,
            80,
            "Screen off in 2 seconds...",
            Color::RED,
        );
        p.flip()?;
        if !skippable_delay(p, 2000) {
            let _ = p.screen_off();
            thread::sleep(Duration::from_secs(2)); // not skippable
            let _ = p.screen_on();
            banner(p, (70, 80), bg, 80, "Screen back on!", Color::GREEN);
            p.flip()?;
            skippable_delay(p, 500);
        }
    }

    // Put back what was there, or 80% if it could not be read.
    let restore = match original {
        Ok(b) if b > 0 => i32::try_from(b).unwrap_or(100),
        _ => 80,
    };
    let _ = p.set_brightness(restore);

    banner(
        p,
        (70, 150),
        bg,
        80,
        "Brightness test complete!",
        Color::WHITE,
    );
    wait_green(p)
}

fn fonts(p: &mut P, dir: &Path) -> io::Result<()> {
    p.clear(Color::rgb(0, 0, 32));
    p.draw_text_centered(10, "TTF Font Demo", Color::YELLOW, 2);

    let load = |name: &str| Font::load(dir.join(name)).ok();
    if let Some(roboto) = load("Roboto-Regular.ttf") {
        let mut y = 40;
        p.draw_ttf(10, y, "Roboto 16px", Color::WHITE, &roboto, 16.0);
        y += 18;
        p.draw_ttf(10, y, "Roboto 24px", Color::WHITE, &roboto, 24.0);
        y += 26;
        p.draw_ttf(10, y, "Roboto 32px", Color::CYAN, &roboto, 32.0);
        if let Some(bold) = load("Roboto-Bold.ttf") {
            y += 34;
            p.draw_ttf(10, y, "Roboto Bold", Color::GREEN, &bold, 28.0);
        }
        if let Some(retro) = load("PressStart2P.ttf") {
            y += 40;
            p.draw_ttf(10, y, "RETRO!", Color::MAGENTA, &retro, 16.0);
        }
        p.draw_ttf_centered(168, "Centered TTF", Color::ORANGE, &roboto, 20.0);
    } else {
        p.draw_text_centered(100, "No TTF fonts found!", Color::RED, 1);
        p.draw_text_centered(130, "Add the fonts/*.fatlas atlases", Color::GRAY, 1);
    }
    wait_green(p)
}

fn image(p: &mut P, path: &Path) -> io::Result<()> {
    p.clear(Color::BLACK);
    p.draw_text_centered(10, "Image Demo", Color::YELLOW, 2);

    if !path.exists() {
        p.draw_text_centered(80, "No test image found!", Color::RED, 1);
        p.draw_text_centered(110, "Copy test_image.jpg to:", Color::GRAY, 1);
        p.draw_text_centered(130, &path.display().to_string(), Color::GRAY, 1);
        return wait_green(p);
    }
    let img = Image::new(path);
    let Some((w, h)) = img.size() else {
        p.draw_text_centered(100, "Failed to get image info!", Color::RED, 1);
        return wait_green(p);
    };
    p.draw_text_centered(35, &format!("Image: {w}x{h}"), Color::GRAY, 1);
    // Fit within 400x160, leaving room for the text, and never scale up.
    let (w, h) = (f64::from(w), f64::from(h));
    let scale = (400.0 / w).min(160.0 / h).min(1.0);
    let (dst_w, dst_h) = ((w * scale) as i32, (h * scale) as i32);
    let x = (p.width() - dst_w).div_euclid(2);
    // The image runs to the bottom of the screen, so it has no label.
    if p.draw_image_scaled(x, 50, dst_w, dst_h, &img).is_err() {
        p.draw_text_centered(100, "Failed to load image!", Color::RED, 1);
    }
    wait_green(p)
}

fn draw_button_status(p: &mut P, seen: &[(&str, Buttons, bool)]) -> io::Result<()> {
    p.clear(Color::rgb(0, 0, 51));
    p.draw_text_centered(20, "Button Test", Color::WHITE, 2);
    p.draw_text_centered(50, "Press ALL buttons!", Color::YELLOW, 1);
    for (y, &(name, _, pressed)) in (80..).step_by(18).zip(seen) {
        let (color, mark) = if pressed {
            (Color::GREEN, "[X]")
        } else {
            (Color::rgb(80, 80, 80), "[ ]")
        };
        p.draw_text(100, y, &format!("{mark} {name}"), color, 1);
    }
    let remaining = seen.iter().filter(|s| !s.2).count();
    if remaining > 0 {
        let msg = format!("{remaining} buttons remaining");
        p.draw_text_centered(200, &msg, Color::GRAY, 1);
    } else {
        p.draw_text_centered(200, "All pressed! GREEN to exit", Color::GREEN, 1);
    }
    p.flip()
}

fn buttons(p: &mut P) -> io::Result<()> {
    let mut seen = [
        ("UP", Buttons::UP, false),
        ("DOWN", Buttons::DOWN, false),
        ("LEFT", Buttons::LEFT, false),
        ("RIGHT", Buttons::RIGHT, false),
        ("A", Buttons::A, false),
        ("B", Buttons::B, false),
        ("POWER", Buttons::POWER, false),
    ];
    draw_button_status(p, &seen)?;

    'test: while let Some(b) = next_press(p) {
        for (_, button, pressed) in &mut seen {
            if b.contains(*button) {
                *pressed = true;
            }
        }
        for (button, dir) in [
            (Buttons::UP, "up"),
            (Buttons::DOWN, "down"),
            (Buttons::LEFT, "left"),
            (Buttons::RIGHT, "right"),
        ] {
            if b.contains(button) {
                p.led_dpad(dir, 0x00FF00);
            }
        }
        // Swapped in sysfs, as in the LED section.
        if b.contains(Buttons::A) {
            p.led_set("b-button-led", 255);
        }
        if b.contains(Buttons::B) {
            p.led_set("a-button-led", 255);
        }
        p.beep(600, 50);
        draw_button_status(p, &seen)?;

        if seen.iter().all(|s| s.2) {
            // Every button is done: GREEN exits, anything else buzzes.
            while let Some(b) = next_press(p) {
                if b.contains(Buttons::A) {
                    break 'test;
                }
                p.beep(400, 50);
            }
            break;
        }
    }
    p.led_all_off();
    Ok(())
}
