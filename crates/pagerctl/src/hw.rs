//! LEDs, buzzer, backlight, ringtones, vibration and the firmware status LED.
//!
//! LEDs, the buzzer and the backlight are sysfs files under `/sys/class`; ringtones, vibration
//! and the status LED are firmware commands. As in pagerctl.py, failures to reach an LED or the
//! buzzer are ignored: those calls return nothing.

use std::io;
use std::time::Duration;

use crate::backend::Backend;
use crate::pager::Pager;

/// pagerctl.py's sample ringtones, in RTTTL.
pub mod rtttl {
    pub const TETRIS: &str = "tetris:d=4,o=5,b=160:e6,8b,8c6,8d6,16e6,16d6,8c6,8b,a,8a,\
                              8c6,e6,8d6,8c6,b,8b,8c6,d6,e6,c6,a,2a";
    pub const GAME_OVER: &str = "smbdeath:d=4,o=5,b=90:8p,16b,16f6,16p,16f6,16f.6,16e.6,16d6,16c6";
    pub const LEVEL_UP: &str = "levelup:d=16,o=5,b=200:c,e,g,c6,8p,g,c6,e6,8g6";
}

/// How [`Pager::play_rtttl`] plays a ringtone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RtttlMode {
    /// The buzzer only (pagerctl.py's `RTTTL_SOUND_ONLY`, and its default).
    #[default]
    SoundOnly,
    /// The buzzer, with the vibration motor following the notes.
    SoundVibrate,
    /// The vibration motor only.
    VibrateOnly,
}

const LED_BASE: &str = "leds";
const BACKLIGHT: &str = "backlight";

impl<B: Backend> Pager<B> {
    /// Plays an RTTTL ringtone with the firmware's `RINGTONE` (or `VIBRATE`) command, returning
    /// when it ends.
    pub fn play_rtttl(&mut self, melody: &str, mode: RtttlMode) {
        let argv: &[&str] = match mode {
            RtttlMode::SoundOnly => &["RINGTONE", melody],
            RtttlMode::SoundVibrate => &["RINGTONE", "--vibrate", melody],
            RtttlMode::VibrateOnly => &["VIBRATE", melody],
        };
        self.backend.run_cmd(argv);
    }

    /// [`play_rtttl`](Self::play_rtttl) with sound, and vibration if asked. Like pagerctl.py's
    /// `play_rtttl_sync`; every ringtone call returns when the ringtone ends.
    pub fn play_rtttl_sync(&mut self, melody: &str, with_vibration: bool) {
        let mode = if with_vibration {
            RtttlMode::SoundVibrate
        } else {
            RtttlMode::SoundOnly
        };
        self.play_rtttl(melody, mode);
    }

    /// Does nothing: ringtones play to the end before their call returns. Kept from pagerctl.py.
    pub fn stop_audio(&mut self) {}

    /// Always false, for the same reason as [`stop_audio`](Self::stop_audio).
    pub fn audio_playing(&self) -> bool {
        false
    }

    /// Sounds the buzzer at `freq` Hz for `duration_ms`, blocking meanwhile. Does nothing if the
    /// buzzer cannot be reached.
    pub fn beep(&mut self, freq: u32, duration_ms: u64) {
        let _ = self.try_beep(freq, duration_ms);
    }

    fn try_beep(&mut self, freq: u32, duration_ms: u64) -> io::Result<()> {
        let b = &mut self.backend;
        b.write_sys(&format!("{LED_BASE}/buzzer/frequency"), &freq.to_string())?;
        b.write_sys(&format!("{LED_BASE}/buzzer/brightness"), "255")?;
        std::thread::sleep(Duration::from_millis(duration_ms));
        b.write_sys(&format!("{LED_BASE}/buzzer/brightness"), "0")
    }

    /// Runs the vibration motor for about `duration_ms`, as one quarter note of an RTTTL tune
    /// whose tempo makes a quarter note that long, clamped to 25..=900 bpm (67..=2400 ms).
    pub fn vibrate(&mut self, duration_ms: u32) {
        let bpm = (60000.0 / f64::from(duration_ms.max(1)))
            .round_ties_even()
            .clamp(25.0, 900.0) as u32;
        self.backend
            .run_cmd(&["VIBRATE", &format!("v:d=4,o=5,b={bpm}:c")]);
    }

    /// Vibrates to an RTTTL `pattern`.
    pub fn vibrate_pattern(&mut self, pattern: &str) {
        self.backend.run_cmd(&["VIBRATE", pattern]);
    }

    /// Sets LED `name` (a directory in `/sys/class/leds`, such as `a-button-led`) to
    /// `brightness`, clamped to 0..=255. Does nothing if the LED cannot be reached.
    pub fn led_set(&mut self, name: &str, brightness: i32) {
        let value = brightness.clamp(0, 255).to_string();
        let _ = self
            .backend
            .write_sys(&format!("{LED_BASE}/{name}/brightness"), &value);
    }

    /// Sets the red, green and blue LEDs of `button` (`up`, `down`, `left` or `right`): the
    /// LEDs `<button>-led-red` and so on.
    pub fn led_rgb(&mut self, button: &str, r: i32, g: i32, b: i32) {
        for (channel, v) in [("red", r), ("green", g), ("blue", b)] {
            self.led_set(&format!("{button}-led-{channel}"), v);
        }
    }

    /// [`led_rgb`](Self::led_rgb) with a `0xRRGGBB` color.
    pub fn led_dpad(&mut self, direction: &str, rgb: u32) {
        let [_, r, g, b] = rgb.to_be_bytes().map(i32::from);
        self.led_rgb(direction, r, g, b);
    }

    /// Turns off the four D-pad LEDs and the A and B button LEDs.
    pub fn led_all_off(&mut self) {
        for d in ["up", "down", "left", "right"] {
            self.led_rgb(d, 0, 0, 0);
        }
        self.led_set("a-button-led", 0);
        self.led_set("b-button-led", 0);
    }

    /// Sets the firmware status LED with the `LED` command: a color or state, and optionally a
    /// pattern. An empty pattern is left out, as in pagerctl.py.
    ///
    /// The firmware daemon drives this LED; don't mix it with heavy use of the other LEDs in
    /// the same instant.
    pub fn led_status(&mut self, state: &str, pattern: Option<&str>) {
        match pattern.filter(|p| !p.is_empty()) {
            Some(p) => self.backend.run_cmd(&["LED", state, p]),
            None => self.backend.run_cmd(&["LED", state]),
        };
    }

    /// The backlight's directory: the first entry in `/sys/class/backlight`.
    fn backlight(&mut self) -> io::Result<String> {
        let first = self.backend.list_sys(BACKLIGHT)?.into_iter().next();
        let dir = first.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no backlight"))?;
        Ok(format!("{BACKLIGHT}/{dir}"))
    }

    /// Parses a sysfs integer. Python's `int()` also takes `1_000` and non-ASCII digits, which
    /// the kernel never writes.
    fn read_int(&mut self, path: &str) -> io::Result<i64> {
        let text = self.backend.read_sys(path)?;
        text.trim()
            .parse()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{path}: {e}")))
    }

    /// Sets the backlight to `percent` of its maximum, rounded down.
    ///
    /// Under the UI takeover, pagerOS owns the backlight and soon puts back its own value; this
    /// sticks only when the pager daemon is stopped.
    pub fn set_brightness(&mut self, percent: i32) -> io::Result<()> {
        let dir = self.backlight()?;
        let max = self.read_int(&format!("{dir}/max_brightness"))?;
        // pagerctl.py: int(mx * percent / 100), which truncates toward zero, as `/` does.
        let value = i128::from(max) * i128::from(percent) / 100;
        self.backend
            .write_sys(&format!("{dir}/brightness"), &value.to_string())
    }

    /// The backlight's level as a percentage of its maximum, rounded down.
    pub fn get_brightness(&mut self) -> io::Result<i64> {
        let dir = self.backlight()?;
        let max = self.read_int(&format!("{dir}/max_brightness"))?;
        let cur = self.read_int(&format!("{dir}/brightness"))?;
        let pct = (i128::from(cur) * 100)
            .checked_div(i128::from(max))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "max_brightness is 0"))?;
        i64::try_from(pct).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    /// The backlight's raw maximum level.
    pub fn get_max_brightness(&mut self) -> io::Result<i64> {
        let dir = self.backlight()?;
        self.read_int(&format!("{dir}/max_brightness"))
    }

    /// Dims the backlight to 10%, where this panel goes dark; 0 misbehaves.
    pub fn screen_off(&mut self) -> io::Result<()> {
        self.set_brightness(10)
    }

    /// Sets the backlight to 80%.
    pub fn screen_on(&mut self) -> io::Result<()> {
        self.set_brightness(80)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, FakeBackend};

    fn pager() -> (Pager<FakeBackend>, FakeBackend) {
        let fake = FakeBackend::new();
        let config = Config {
            external_takeover: true,
            ..Config::default()
        };
        (Pager::with_backend(fake.clone(), config).unwrap(), fake)
    }

    fn cmd(argv: &[&str]) -> Vec<String> {
        argv.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn vibrate_tempo_rounds_half_to_even_and_clamps() {
        let (mut p, fake) = pager();
        for ms in [960, 200, 0, 1, 66, 67, 2400, 2401, u32::MAX] {
            p.vibrate(ms);
        }
        let bpms: Vec<String> = fake.commands().into_iter().map(|c| c[1].clone()).collect();
        let want = [62, 300, 900, 900, 900, 896, 25, 25, 25].map(|b| format!("v:d=4,o=5,b={b}:c"));
        assert_eq!(bpms, want);
    }

    #[test]
    fn ringtones_and_status_led_commands() {
        let (mut p, fake) = pager();
        p.play_rtttl("x", RtttlMode::SoundOnly);
        p.play_rtttl("x", RtttlMode::SoundVibrate);
        p.play_rtttl("x", RtttlMode::VibrateOnly);
        p.play_rtttl_sync("y", false);
        p.play_rtttl_sync("y", true);
        p.vibrate_pattern("z");
        p.led_status("red", None);
        p.led_status("red", Some(""));
        p.led_status("red", Some("blink"));
        assert_eq!(
            fake.commands(),
            [
                cmd(&["RINGTONE", "x"]),
                cmd(&["RINGTONE", "--vibrate", "x"]),
                cmd(&["VIBRATE", "x"]),
                cmd(&["RINGTONE", "y"]),
                cmd(&["RINGTONE", "--vibrate", "y"]),
                cmd(&["VIBRATE", "z"]),
                cmd(&["LED", "red"]),
                cmd(&["LED", "red"]),
                cmd(&["LED", "red", "blink"]),
            ]
        );
    }

    #[test]
    fn beep_stops_at_the_first_failed_write() {
        let (mut p, fake) = pager();
        p.beep(440, 0);
        assert!(fake.sys_writes().is_empty(), "no buzzer");
        fake.set_sys_file("leds/buzzer/frequency", "0");
        p.beep(440, 0);
        assert_eq!(
            fake.sys_writes(),
            [("leds/buzzer/frequency".to_owned(), "440".to_owned())]
        );
    }

    #[test]
    fn brightness_errors() {
        let (mut p, fake) = pager();
        assert_eq!(
            p.get_brightness().unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        fake.set_sys_file("backlight/panel/max_brightness", "0\n");
        fake.set_sys_file("backlight/panel/brightness", "7\n");
        assert_eq!(p.get_max_brightness().unwrap(), 0);
        assert_eq!(
            p.get_brightness().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        fake.set_sys_file("backlight/panel/max_brightness", "lots\n");
        assert!(p.set_brightness(50).is_err());
        assert!(fake.sys_writes().is_empty());
    }
}
