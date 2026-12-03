//! Where frames, firmware commands, button input and sysfs writes go.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::FRAME_SIZE;

/// The device side of a [`Pager`](crate::Pager): the display, firmware commands, button input
/// and the sysfs files behind the LEDs, buzzer and backlight.
///
/// Sysfs paths are relative to `/sys/class`, such as `leds/a-button-led/brightness`.
pub trait Backend {
    /// Opens the display. Called once, after the UI takeover; if it fails, the `Pager` releases
    /// the takeover and fails to start, as pagerctl.py's `init()` returns -1.
    fn open_display(&mut self) -> io::Result<()> {
        Ok(())
    }

    /// Closes the display; called once as the `Pager` drops, before the UI is released.
    fn close_display(&mut self) {}

    /// Shows one native frame: [`FRAME_SIZE`] bytes of RGB565, little-endian.
    fn write_frame(&mut self, frame: &[u8]) -> io::Result<()>;

    /// Runs a firmware command such as `UI_TAKEOVER`, returning its exit status, or -1 when it
    /// could not run (pagerctl.py's `_run`).
    fn run_cmd(&mut self, argv: &[&str]) -> i32;

    /// Opens the button input: a source of raw 16-byte evdev events, read on a thread. `None`
    /// means no input, as when pagerctl.py cannot open `/dev/input/event0` or runs fake.
    fn open_input(&mut self) -> Option<OwnedFd> {
        None
    }

    /// Writes `value` to an existing sysfs file.
    fn write_sys(&mut self, path: &str, value: &str) -> io::Result<()>;

    /// Reads a sysfs file.
    fn read_sys(&mut self, path: &str) -> io::Result<String>;

    /// The entry names in a sysfs directory, in the order the directory lists them.
    fn list_sys(&mut self, dir: &str) -> io::Result<Vec<String>>;
}

impl<B: Backend + ?Sized> Backend for Box<B> {
    fn open_display(&mut self) -> io::Result<()> {
        (**self).open_display()
    }
    fn close_display(&mut self) {
        (**self).close_display()
    }
    fn write_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        (**self).write_frame(frame)
    }
    fn run_cmd(&mut self, argv: &[&str]) -> i32 {
        (**self).run_cmd(argv)
    }
    fn open_input(&mut self) -> Option<OwnedFd> {
        (**self).open_input()
    }
    fn write_sys(&mut self, path: &str, value: &str) -> io::Result<()> {
        (**self).write_sys(path, value)
    }
    fn read_sys(&mut self, path: &str) -> io::Result<String> {
        (**self).read_sys(path)
    }
    fn list_sys(&mut self, dir: &str) -> io::Result<Vec<String>> {
        (**self).list_sys(dir)
    }
}

/// The real Pager: `/dev/fb0`, `/dev/input/event0`, `/sys/class`, and firmware commands run
/// from `PATH`.
#[derive(Debug)]
pub struct DeviceBackend {
    fb_path: PathBuf,
    input_path: PathBuf,
    sys_root: PathBuf,
    command_timeout: Duration,
    fb: Option<File>,
}

impl Default for DeviceBackend {
    fn default() -> Self {
        Self {
            fb_path: "/dev/fb0".into(),
            input_path: "/dev/input/event0".into(),
            sys_root: "/sys/class".into(),
            command_timeout: Duration::from_secs(10),
            fb: None,
        }
    }
}

impl DeviceBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Backend for DeviceBackend {
    fn open_display(&mut self) -> io::Result<()> {
        // The panel refreshes on the write() path; writes through an mmap never show.
        let fb = File::options().read(true).write(true).open(&self.fb_path)?;
        self.fb = Some(fb);
        Ok(())
    }

    fn close_display(&mut self) {
        self.fb = None;
    }

    fn write_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        match &self.fb {
            Some(fb) => fb.write_all_at(frame, 0),
            None => Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "display not open",
            )),
        }
    }

    /// Runs `argv` with its output discarded, waiting up to 10 seconds, as pagerctl.py's
    /// `subprocess.run(..., timeout=10)`. A command that cannot start or times out (and is
    /// killed) gives -1; one killed by a signal gives minus the signal number.
    ///
    /// Waits by polling as CPython's `Popen.wait(timeout)` does: 0.5 ms at first, doubling up
    /// to 50 ms, so short commands return promptly and long ringtones cost few wakeups.
    fn run_cmd(&mut self, argv: &[&str]) -> i32 {
        let Some((program, args)) = argv.split_first() else {
            return -1;
        };
        let Ok(mut child) = Command::new(program)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return -1;
        };
        let deadline = Instant::now() + self.command_timeout;
        let mut delay = Duration::from_micros(500);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return status
                        .code()
                        .unwrap_or_else(|| status.signal().map_or(-1, |s| -s));
                }
                Ok(None) if Instant::now() < deadline => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    std::thread::sleep(delay.min(left));
                    delay = (delay * 2).min(Duration::from_millis(50));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return -1;
                }
            }
        }
    }

    fn open_input(&mut self) -> Option<OwnedFd> {
        File::open(&self.input_path).ok().map(OwnedFd::from)
    }

    fn write_sys(&mut self, path: &str, value: &str) -> io::Result<()> {
        // Truncate, as Python's open(..., "w") does, but never create: sysfs attributes exist
        // or not.
        let mut f = File::options()
            .write(true)
            .truncate(true)
            .open(self.sys_root.join(path))?;
        io::Write::write_all(&mut f, value.as_bytes())
    }

    fn read_sys(&mut self, path: &str) -> io::Result<String> {
        fs::read_to_string(self.sys_root.join(path))
    }

    fn list_sys(&mut self, dir: &str) -> io::Result<Vec<String>> {
        fs::read_dir(self.sys_root.join(dir))?
            .map(|e| Ok(e?.file_name().to_string_lossy().into_owned()))
            .collect()
    }
}

/// An in-memory backend for host tests, like pagerctl.py's `PAGERCTL_FAKE=1`.
///
/// Clones share state, so a test can keep one clone and inspect what the `Pager` did with the
/// other. Commands are recorded and report success, as pagerctl.py's fake `_run` returns 0.
/// There is no input unless [`set_input`](Self::set_input) supplies some.
///
/// Sysfs is a map of files: only files added with [`set_sys_file`](Self::set_sys_file) can be
/// written or read, as sysfs attributes cannot be created, and every write is logged. A
/// directory lists the names below it in sorted order (as the parity harness lists
/// pagerctl.py's).
#[derive(Debug, Clone, Default)]
pub struct FakeBackend {
    state: Arc<Mutex<FakeState>>,
}

#[derive(Debug)]
struct FakeState {
    surface: Vec<u8>,
    commands: Vec<Vec<String>>,
    input: Option<OwnedFd>,
    sys_files: BTreeMap<String, String>,
    sys_writes: Vec<(String, String)>,
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            surface: vec![0; FRAME_SIZE],
            commands: Vec::new(),
            input: None,
            sys_files: BTreeMap::new(),
            sys_writes: Vec::new(),
        }
    }
}

impl FakeBackend {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, FakeState> {
        // A panic while holding the lock leaves the state usable; keep going.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The last frame written, native RGB565 little-endian; all zeros before the first.
    pub fn surface(&self) -> Vec<u8> {
        self.state().surface.clone()
    }

    /// Every command run so far, in order.
    pub fn commands(&self) -> Vec<Vec<String>> {
        self.state().commands.clone()
    }

    /// Gives the next `Pager` made on this backend an input source, such as the read end of a
    /// pipe that a test writes raw evdev events to.
    pub fn set_input(&self, source: impl Into<OwnedFd>) {
        self.state().input = Some(source.into());
    }

    /// Creates or overwrites sysfs file `path` (relative to `/sys/class`), without logging it.
    pub fn set_sys_file(&self, path: &str, contents: &str) {
        self.state()
            .sys_files
            .insert(path.to_owned(), contents.to_owned());
    }

    /// A sysfs file's contents, if it exists.
    pub fn sys_file(&self, path: &str) -> Option<String> {
        self.state().sys_files.get(path).cloned()
    }

    /// Every sysfs write so far, as (path, value), in order.
    pub fn sys_writes(&self) -> Vec<(String, String)> {
        self.state().sys_writes.clone()
    }
}

fn not_found(path: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("no sysfs file {path}"))
}

impl Backend for FakeBackend {
    fn write_frame(&mut self, frame: &[u8]) -> io::Result<()> {
        if frame.len() != FRAME_SIZE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("frame is {} bytes, expected {FRAME_SIZE}", frame.len()),
            ));
        }
        self.state().surface.copy_from_slice(frame);
        Ok(())
    }

    fn run_cmd(&mut self, argv: &[&str]) -> i32 {
        let argv = argv.iter().map(|a| a.to_string()).collect();
        self.state().commands.push(argv);
        0
    }

    fn open_input(&mut self) -> Option<OwnedFd> {
        self.state().input.take()
    }

    fn write_sys(&mut self, path: &str, value: &str) -> io::Result<()> {
        let mut state = self.state();
        let file = state
            .sys_files
            .get_mut(path)
            .ok_or_else(|| not_found(path))?;
        value.clone_into(file);
        state.sys_writes.push((path.to_owned(), value.to_owned()));
        Ok(())
    }

    fn read_sys(&mut self, path: &str) -> io::Result<String> {
        self.state()
            .sys_files
            .get(path)
            .cloned()
            .ok_or_else(|| not_found(path))
    }

    fn list_sys(&mut self, dir: &str) -> io::Result<Vec<String>> {
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        // A set, not the keys' order: "a-b/x" sorts before "a/x" as a path, after "a" as a name.
        let names: BTreeSet<String> = self
            .state()
            .sys_files
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix))
            .filter_map(|rest| rest.split('/').next())
            .map(str::to_owned)
            .collect();
        if names.is_empty() {
            return Err(not_found(dir));
        }
        Ok(names.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device_in(dir: &std::path::Path) -> DeviceBackend {
        DeviceBackend {
            fb_path: dir.join("fb0"),
            input_path: dir.join("event0"),
            sys_root: dir.join("sys"),
            command_timeout: Duration::from_millis(300),
            fb: None,
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pagerctl-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn run_cmd_reports_status_like_subprocess_run() {
        let mut d = DeviceBackend::new();
        d.command_timeout = Duration::from_millis(300);
        assert_eq!(d.run_cmd(&["true"]), 0);
        assert_eq!(d.run_cmd(&["sh", "-c", "exit 3"]), 3);
        assert_eq!(d.run_cmd(&["sh", "-c", "kill -TERM $$"]), -libc::SIGTERM);
        assert_eq!(d.run_cmd(&["/nonexistent/pagerctl-command"]), -1);
        assert_eq!(d.run_cmd(&[]), -1);
        let start = Instant::now();
        assert_eq!(d.run_cmd(&["sleep", "5"]), -1, "timed out and killed");
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn display_frames_input_and_sysfs_on_files() {
        let dir = temp_dir("device");
        let mut d = device_in(&dir);
        assert!(d.write_frame(&[0; 4]).is_err(), "display not open yet");
        assert!(d.open_display().is_err(), "no fb0 yet");
        fs::write(dir.join("fb0"), [0xAA; 8]).unwrap();
        d.open_display().unwrap();
        d.write_frame(&[1, 2, 3]).unwrap();
        assert_eq!(
            fs::read(dir.join("fb0")).unwrap(),
            [1, 2, 3, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA]
        );

        assert!(d.open_input().is_none());
        fs::write(dir.join("event0"), b"").unwrap();
        assert!(d.open_input().is_some());

        fs::create_dir_all(dir.join("sys/leds/a")).unwrap();
        fs::write(dir.join("sys/leds/a/brightness"), "255\n").unwrap();
        d.write_sys("leds/a/brightness", "0").unwrap();
        assert_eq!(d.read_sys("leds/a/brightness").unwrap(), "0", "truncated");
        assert!(d.write_sys("leds/b/brightness", "1").is_err());
        assert!(
            d.write_sys("leds/a/trigger", "1").is_err(),
            "never creates files"
        );
        assert_eq!(d.list_sys("leds").unwrap(), ["a"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fake_sysfs_only_writes_existing_files_and_logs_writes() {
        let mut f = FakeBackend::new();
        f.set_sys_file("backlight/panel/brightness", "10\n");
        f.set_sys_file("backlight/panel/max_brightness", "255\n");
        f.set_sys_file("leds/a/brightness", "0");
        assert!(f.write_sys("leds/b/brightness", "1").is_err());
        f.write_sys("backlight/panel/brightness", "200").unwrap();
        assert_eq!(f.read_sys("backlight/panel/brightness").unwrap(), "200");
        assert_eq!(f.list_sys("backlight").unwrap(), ["panel"]);
        assert_eq!(f.list_sys("leds/").unwrap(), ["a"]);
        f.set_sys_file("backlight/panel-2/brightness", "0");
        f.set_sys_file("backlight/panel.old/brightness", "0");
        assert_eq!(
            f.list_sys("backlight").unwrap(),
            ["panel", "panel-2", "panel.old"]
        );
        assert!(f.list_sys("power").is_err());
        assert_eq!(
            f.sys_writes(),
            [("backlight/panel/brightness".to_owned(), "200".to_owned())]
        );
    }
}
