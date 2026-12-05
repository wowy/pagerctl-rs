//! Buttons, from Linux evdev events as read from `/dev/input/event0`.
//!
//! A reader thread decodes events into shared state: which buttons are held, which were pressed
//! or released since the last [`Pager::poll_input`](crate::Pager::poll_input), and a queue of the
//! last 128 press and release events, as pagerctl.py keeps them. An [`InputHandle`] reads the
//! same queue from another thread.
//!
//! Known gap, shared with pagerctl.py: if the kernel drops events (`SYN_DROPPED`) and a release
//! is among them, that button stays held until it is pressed and released again
//! (<https://github.com/wowy/pagerctl-rs/issues/6>).

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, PipeReader, PipeWriter, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Size in bytes of one `struct input_event` as the Pager's kernel writes it.
///
/// The Pager is 32-bit, so the kernel's `timeval` is two 32-bit words and the struct is 16 bytes
/// (`<llHHi` in pagerctl.py). The layout is decoded by hand rather than through
/// `libc::input_event`, whose size on 32-bit musl depends on the libc's time64 settings.
pub const EVENT_SIZE: usize = 16;

/// `EV_KEY`, the event type buttons report.
pub const EV_KEY: u16 = 1;

/// How many events the queue keeps; older ones are dropped (pagerctl.py's `deque(maxlen=128)`).
pub const QUEUE_LEN: usize = 128;

/// One decoded input event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawEvent {
    pub sec: i32,
    pub usec: i32,
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

impl RawEvent {
    /// Decodes one little-endian 16-byte event.
    pub fn decode(b: &[u8; EVENT_SIZE]) -> Self {
        let i32_at = |o: usize| i32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let u16_at = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
        Self {
            sec: i32_at(0),
            usec: i32_at(4),
            kind: u16_at(8),
            code: u16_at(10),
            value: i32_at(12),
        }
    }

    /// Decodes every whole event in `data`, ignoring a trailing partial one, as pagerctl.py does.
    pub fn decode_all(data: &[u8]) -> impl Iterator<Item = Self> + '_ {
        data.as_chunks::<EVENT_SIZE>().0.iter().map(Self::decode)
    }
}

bitflags::bitflags! {
    /// The Pager's buttons, with pagerctl.py's bit values.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct Buttons: u8 {
        const UP = 0x01;
        const DOWN = 0x02;
        const LEFT = 0x04;
        const RIGHT = 0x08;
        /// The green button.
        const A = 0x10;
        /// The red button.
        const B = 0x20;
        const POWER = 0x40;
    }
}

impl Buttons {
    /// The button for an `EV_KEY` code, as pagerctl.py's `_KEYMAP`.
    pub fn from_key_code(code: u16) -> Option<Self> {
        Some(match code {
            103 => Self::UP,
            108 => Self::DOWN,
            105 => Self::LEFT,
            106 => Self::RIGHT,
            305 => Self::A,
            304 => Self::B,
            116 => Self::POWER,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    Press,
    Release,
}

/// A press or release, timestamped in milliseconds since the `Pager` started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub button: Buttons,
    pub kind: EventKind,
    pub ms: u64,
}

/// What [`Pager::poll_input`](crate::Pager::poll_input) returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ButtonState {
    /// Held now.
    pub held: Buttons,
    /// Pressed since the last poll.
    pub pressed: Buttons,
    /// Released since the last poll.
    pub released: Buttons,
}

#[derive(Debug, Default)]
struct State {
    buttons: ButtonState,
    events: VecDeque<Event>,
    /// The reader has stopped, or there never was one: no more events will come.
    closed: bool,
}

impl State {
    /// Applies one raw event, as pagerctl.py's `_input_loop` does: only `EV_KEY` events for
    /// mapped buttons, value 1 a press, 0 a release, anything else (2 is autorepeat) ignored.
    fn apply(&mut self, ev: RawEvent, ms: u64) {
        if ev.kind != EV_KEY {
            return;
        }
        let Some(button) = Buttons::from_key_code(ev.code) else {
            return;
        };
        let kind = match ev.value {
            1 => {
                self.buttons.held |= button;
                self.buttons.pressed |= button;
                EventKind::Press
            }
            0 => {
                self.buttons.held -= button;
                self.buttons.released |= button;
                EventKind::Release
            }
            _ => return,
        };
        if self.events.len() == QUEUE_LEN {
            self.events.pop_front();
        }
        self.events.push_back(Event { button, kind, ms });
    }
}

#[derive(Debug)]
struct Shared {
    start: Instant,
    state: Mutex<State>,
    /// Signaled when an event is queued or the reader stops.
    changed: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn close(&self) {
        self.state().closed = true;
        self.changed.notify_all();
    }

    /// Takes the oldest queued event, waiting up to `timeout` (`None`: without limit) for one.
    /// `None` on timeout, or once input has closed with nothing queued.
    fn wait_event(&self, timeout: Option<Duration>) -> Option<Event> {
        let waiting = |state: &mut State| state.events.is_empty() && !state.closed;
        let state = self.state();
        let mut state = match timeout {
            None => self
                .changed
                .wait_while(state, waiting)
                .unwrap_or_else(|e| e.into_inner()),
            Some(timeout) => {
                self.changed
                    .wait_timeout_while(state, timeout, waiting)
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            }
        };
        state.events.pop_front()
    }

    fn next_event(&self) -> Option<Event> {
        self.state().events.pop_front()
    }
}

/// A handle onto a [`Pager`](crate::Pager)'s input, for another thread to wait on, from
/// [`Pager::input`](crate::Pager::input). It is `Clone + Send + Sync`.
///
/// It reads the same queue as [`Pager::get_input_event`](crate::Pager::get_input_event), so an
/// event goes to whichever reader takes it first. Dropping the `Pager` stops the reader and
/// closes the queue, which releases any thread blocked in [`wait_event`](Self::wait_event). With
/// no input source the queue is closed from the start.
///
/// The `Pager`'s own readers take from the queue too:
/// [`wait_button`](crate::Pager::wait_button) discards the releases ahead of the press it
/// returns, and [`clear_input_events`](crate::Pager::clear_input_events) empties the queue. A
/// thread that must see every event should be the queue's only reader.
///
/// pagerctl.py has no counterpart: it has no threads to hand its queue to.
#[derive(Debug, Clone)]
pub struct InputHandle {
    shared: Arc<Shared>,
}

impl InputHandle {
    /// The next press or release, waiting up to `timeout` (`None`: until one comes or input
    /// closes). `None` on timeout, or once input has closed and the queue is empty.
    ///
    /// With a timeout, `None` can mean either, so a loop that waits with one should check
    /// [`is_closed`](Self::is_closed) to stop, rather than spin once input has closed:
    ///
    /// ```no_run
    /// # use std::time::Duration;
    /// # fn run(handle: pagerctl::InputHandle) {
    /// loop {
    ///     match handle.wait_event(Some(Duration::from_millis(100))) {
    ///         Some(event) => println!("{event:?}"),
    ///         None if handle.is_closed() => break,
    ///         None => {} // timed out: do periodic work here
    ///     }
    /// }
    /// # }
    /// ```
    pub fn wait_event(&self, timeout: Option<Duration>) -> Option<Event> {
        self.shared.wait_event(timeout)
    }

    /// The oldest queued press or release, if any, without waiting.
    pub fn next_event(&self) -> Option<Event> {
        self.shared.next_event()
    }

    /// Whether input has closed: the `Pager` was dropped, the device stopped delivering, or
    /// there was never an input source. Events queued before then can still be read.
    pub fn is_closed(&self) -> bool {
        self.shared.state().closed
    }
}

/// The input side of a `Pager`: shared state, and the reader thread if there is an input source.
#[derive(Debug)]
pub(crate) struct Input {
    shared: Arc<Shared>,
    reader: Option<Reader>,
}

#[derive(Debug)]
struct Reader {
    wake: PipeWriter,
    thread: JoinHandle<()>,
}

impl Input {
    /// Starts reading `source` on a thread, timing events from `start`. Without a source, or if
    /// the thread cannot start, input is closed from the start: no events, as with pagerctl.py's
    /// fake mode.
    pub fn new(start: Instant, source: Option<OwnedFd>) -> Self {
        let shared = Arc::new(Shared {
            start,
            state: Mutex::default(),
            changed: Condvar::new(),
        });
        let reader = source.and_then(|src| Reader::spawn(src, Arc::clone(&shared)).ok());
        if reader.is_none() {
            shared.close();
        }
        Self { shared, reader }
    }

    pub fn ms(&self) -> u64 {
        self.shared.ms()
    }

    /// Stops and joins the reader thread. Idempotent.
    pub fn stop(&mut self) {
        if let Some(Reader { wake, thread }) = self.reader.take() {
            // Closing the write end wakes the reader's poll (POLLHUP). Writing a byte instead
            // would raise SIGPIPE if the reader had already exited, in a host that doesn't
            // ignore it.
            drop(wake);
            let _ = thread.join();
        }
        self.shared.close();
    }

    pub fn handle(&self) -> InputHandle {
        InputHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Skips releases and returns the first press, holding the lock from one to the other, so
    /// that another reader of the queue cannot take the press after a release is skipped.
    pub fn wait_button(&self) -> Buttons {
        let mut state = self.shared.state();
        loop {
            while let Some(ev) = state.events.pop_front() {
                if ev.kind == EventKind::Press {
                    return ev.button;
                }
            }
            if state.closed {
                return Buttons::empty();
            }
            state = self
                .shared
                .changed
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn poll(&self) -> ButtonState {
        let mut state = self.shared.state();
        let now = state.buttons;
        state.buttons.pressed = Buttons::empty();
        state.buttons.released = Buttons::empty();
        now
    }

    pub fn next_event(&self) -> Option<Event> {
        self.shared.next_event()
    }

    pub fn has_events(&self) -> bool {
        !self.shared.state().events.is_empty()
    }

    pub fn held(&self) -> Buttons {
        self.shared.state().buttons.held
    }

    pub fn clear(&self) {
        let mut state = self.shared.state();
        state.events.clear();
        state.buttons.pressed = Buttons::empty();
        state.buttons.released = Buttons::empty();
    }

    /// Blocks until the reader has stopped (its source closed): for tests that write events and
    /// then close the source.
    #[cfg(test)]
    pub fn wait_closed(&self) {
        let mut state = self.shared.state();
        while !state.closed {
            state = self.shared.changed.wait(state).unwrap();
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Reader {
    fn spawn(source: OwnedFd, shared: Arc<Shared>) -> io::Result<Self> {
        set_nonblocking(&source)?;
        let (wake_rx, wake) = io::pipe()?;
        let thread = std::thread::Builder::new()
            .name("pagerctl-input".into())
            .spawn(move || {
                // Closes input however the loop ends, unwinding included, so `wait_button`
                // never waits on a reader that is gone.
                let _close = CloseOnDrop(&shared);
                read_loop(File::from(source), &wake_rx, &shared);
            })?;
        Ok(Self { wake, thread })
    }
}

struct CloseOnDrop<'a>(&'a Shared);

impl Drop for CloseOnDrop<'_> {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Makes reads on `fd` return `WouldBlock` rather than block, so a readiness report that turns
/// out stale (another reader of the same file took the data) cannot strand the reader in `read`.
fn set_nonblocking(fd: &OwnedFd) -> io::Result<()> {
    let fd = fd.as_raw_fd();
    // SAFETY: fcntl on a valid, owned descriptor with integer arguments.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Reads events until the source ends or fails, or `wake` becomes readable.
///
/// Waiting in `poll` on both, rather than in a blocking `read`, lets [`Input::stop`] end the
/// thread without closing a file descriptor another thread is reading.
fn read_loop(mut source: File, wake: &PipeReader, shared: &Shared) {
    let mut buf = [0u8; EVENT_SIZE * 16];
    // A partial event carried to the next read. evdev never splits events; a pipe may.
    let mut pending: Vec<u8> = Vec::with_capacity(EVENT_SIZE);
    loop {
        let mut fds = [
            libc::pollfd {
                fd: source.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: `fds` is a valid array of two pollfds for the duration of the call.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
        if n < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if fds[1].revents != 0 {
            return;
        }
        if fds[0].revents == 0 {
            continue;
        }
        let len = match source.read(&mut buf) {
            Ok(0) => return,
            Ok(len) => len,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(_) => return,
        };
        pending.extend_from_slice(&buf[..len]);
        let whole = pending.len() - pending.len() % EVENT_SIZE;
        if whole > 0 {
            let mut state = shared.state();
            for ev in RawEvent::decode_all(&pending[..whole]) {
                // Per event, as pagerctl.py calls get_ticks() per event.
                state.apply(ev, shared.ms());
            }
            drop(state);
            shared.changed.notify_all();
            pending.drain(..whole);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(e: RawEvent) -> [u8; EVENT_SIZE] {
        let mut b = [0u8; EVENT_SIZE];
        b[0..4].copy_from_slice(&e.sec.to_le_bytes());
        b[4..8].copy_from_slice(&e.usec.to_le_bytes());
        b[8..10].copy_from_slice(&e.kind.to_le_bytes());
        b[10..12].copy_from_slice(&e.code.to_le_bytes());
        b[12..16].copy_from_slice(&e.value.to_le_bytes());
        b
    }

    fn key(code: u16, value: i32) -> [u8; EVENT_SIZE] {
        encode(RawEvent {
            sec: 0,
            usec: 0,
            kind: EV_KEY,
            code,
            value,
        })
    }

    const UP: u16 = 103;
    const A: u16 = 305;
    const B: u16 = 304;
    const POWER: u16 = 116;

    use std::io::Write;

    /// An input reading a pipe, and the pipe's write end.
    fn piped() -> (Input, PipeWriter) {
        let (rx, tx) = io::pipe().unwrap();
        (Input::new(Instant::now(), Some(OwnedFd::from(rx))), tx)
    }

    /// Feeds `bytes` through a pipe, closes it, and waits for the reader to finish.
    fn fed(bytes: &[u8]) -> Input {
        let (input, mut tx) = piped();
        tx.write_all(bytes).unwrap();
        drop(tx);
        input.wait_closed();
        input
    }

    #[test]
    fn decodes_key_press() {
        // BTN_A (code 305) pressed.
        let e = RawEvent {
            sec: 1_700_000_000,
            usec: 123_456,
            kind: EV_KEY,
            code: 305,
            value: 1,
        };
        assert_eq!(RawEvent::decode(&encode(e)), e);
    }

    #[test]
    fn decode_all_skips_trailing_partial_event() {
        let a = RawEvent {
            sec: 1,
            usec: 2,
            kind: EV_KEY,
            code: 103,
            value: 1,
        };
        let b = RawEvent {
            sec: 3,
            usec: 4,
            kind: EV_KEY,
            code: 103,
            value: 0,
        };
        let mut data = Vec::new();
        data.extend_from_slice(&encode(a));
        data.extend_from_slice(&encode(b));
        data.extend_from_slice(&[0xAA; 7]);
        assert_eq!(RawEvent::decode_all(&data).collect::<Vec<_>>(), vec![a, b]);
    }

    #[test]
    fn negative_value_round_trips() {
        let e = RawEvent {
            sec: -1,
            usec: 0,
            kind: 3,
            code: 0,
            value: -42,
        };
        assert_eq!(RawEvent::decode(&encode(e)), e);
    }

    #[test]
    fn keymap_matches_pagerctl_py() {
        let map = [
            (103, 0x01),
            (108, 0x02),
            (105, 0x04),
            (106, 0x08),
            (305, 0x10),
            (304, 0x20),
            (116, 0x40),
        ];
        for (code, bits) in map {
            assert_eq!(Buttons::from_key_code(code).map(|b| b.bits()), Some(bits));
        }
        assert_eq!(Buttons::from_key_code(30), None);
    }

    #[test]
    fn presses_and_releases_update_state_and_queue() {
        let input = fed(&[key(UP, 1), key(A, 1), key(UP, 0)].concat());
        let s = input.poll();
        assert_eq!(s.held, Buttons::A);
        assert_eq!(s.pressed, Buttons::UP | Buttons::A);
        assert_eq!(s.released, Buttons::UP);
        // poll_input resets pressed and released, not held.
        let s = input.poll();
        assert_eq!(
            (s.held, s.pressed, s.released),
            (Buttons::A, Buttons::empty(), Buttons::empty())
        );
        assert_eq!(input.held(), Buttons::A);
        let kinds: Vec<_> = std::iter::from_fn(|| input.next_event())
            .map(|e| (e.button, e.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                (Buttons::UP, EventKind::Press),
                (Buttons::A, EventKind::Press),
                (Buttons::UP, EventKind::Release)
            ]
        );
        assert!(!input.has_events());
    }

    #[test]
    fn ignores_autorepeat_unknown_codes_and_other_event_types() {
        let other_type = encode(RawEvent {
            sec: 0,
            usec: 0,
            kind: 3,
            code: A,
            value: 1,
        });
        let input = fed(&[key(A, 2), key(30, 1), key(B, -1), other_type].concat());
        assert_eq!(input.poll(), ButtonState::default());
        assert!(!input.has_events());
    }

    #[test]
    fn queue_keeps_the_newest_128() {
        let mut bytes = Vec::new();
        for _ in 0..100 {
            bytes.extend(key(A, 1));
            bytes.extend(key(A, 0));
        }
        bytes.extend(key(B, 1));
        let input = fed(&bytes);
        let events: Vec<_> = std::iter::from_fn(|| input.next_event()).collect();
        assert_eq!(events.len(), QUEUE_LEN);
        assert_eq!(events.last().map(|e| e.button), Some(Buttons::B));
        // 201 events in, the first 73 dropped: the queue starts on a release of A.
        assert_eq!(
            (events[0].button, events[0].kind),
            (Buttons::A, EventKind::Release)
        );
    }

    #[test]
    fn events_split_across_reads_are_reassembled() {
        let (input, mut tx) = piped();
        let bytes = [key(UP, 1), key(POWER, 1)].concat();
        tx.write_all(&bytes[..5]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        tx.write_all(&bytes[5..21]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        tx.write_all(&bytes[21..]).unwrap();
        drop(tx);
        input.wait_closed();
        assert_eq!(input.poll().held, Buttons::UP | Buttons::POWER);
    }

    #[test]
    fn wait_button_skips_releases_and_returns_presses() {
        let input = fed(&[key(A, 0), key(B, 1), key(B, 0), key(UP, 1)].concat());
        assert_eq!(input.wait_button(), Buttons::B);
        assert_eq!(input.wait_button(), Buttons::UP);
        // Nothing left and the source is closed: empty rather than blocking forever.
        assert_eq!(input.wait_button(), Buttons::empty());
    }

    #[test]
    fn wait_button_blocks_until_a_press_arrives() {
        let (input, mut tx) = piped();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            tx.write_all(&key(A, 1)).unwrap();
            tx
        });
        assert_eq!(input.wait_button(), Buttons::A);
        drop(writer.join().unwrap());
    }

    #[test]
    fn clear_drops_queue_and_edges_but_keeps_held() {
        let input = fed(&[key(A, 1), key(B, 1), key(B, 0)].concat());
        input.clear();
        assert!(!input.has_events());
        assert_eq!(
            input.poll(),
            ButtonState {
                held: Buttons::A,
                ..Default::default()
            }
        );
    }

    #[test]
    fn stop_wakes_a_reader_whose_source_is_still_open() {
        let (mut input, mut tx) = piped();
        tx.write_all(&key(A, 1)).unwrap();
        assert_eq!(input.wait_button(), Buttons::A);
        // The writer is still open, so the reader is blocked in poll; stop must not hang.
        input.stop();
        assert_eq!(input.wait_button(), Buttons::empty());
        drop(tx);
    }

    #[test]
    fn no_source_is_closed_from_the_start() {
        let input = Input::new(Instant::now(), None);
        assert_eq!(input.wait_button(), Buttons::empty());
        assert!(!input.has_events());
    }

    #[test]
    fn stop_after_the_reader_exited_is_quiet() {
        // The source closes first, so the reader is gone (and its end of the wake pipe with it)
        // before stop runs.
        let (mut input, tx) = piped();
        drop(tx);
        input.wait_closed();
        input.stop();
        input.stop();
    }

    #[test]
    fn a_stale_readiness_report_does_not_strand_the_reader() {
        // Another reader of the same pipe can take data between poll and read; with a blocking
        // source the reader would then hang in read and stop would never return.
        let (rx, mut tx) = io::pipe().unwrap();
        let mut thief = rx.try_clone().unwrap();
        let mut input = Input::new(Instant::now(), Some(OwnedFd::from(rx)));
        for _ in 0..50 {
            tx.write_all(&key(A, 1)).unwrap();
            let mut buf = [0u8; 64];
            let _ = thief.read(&mut buf);
        }
        input.stop();
        drop(tx);
    }

    #[test]
    fn timestamps_count_from_start() {
        let (input, mut tx) = piped();
        std::thread::sleep(std::time::Duration::from_millis(30));
        tx.write_all(&key(A, 1)).unwrap();
        drop(tx);
        input.wait_closed();
        let ev = input.next_event().unwrap();
        assert!(ev.ms >= 30 && ev.ms <= input.ms(), "{ev:?}");
    }
}
