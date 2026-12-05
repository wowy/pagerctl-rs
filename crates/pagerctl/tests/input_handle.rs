//! `Pager::input` hands another thread an `InputHandle` onto the same queue as
//! `get_input_event`, which it can block on.

use std::io::{PipeWriter, Write};
use std::thread;
use std::time::{Duration, Instant};

use pagerctl::{Buttons, Config, EventKind, FakeBackend, InputHandle, Pager};

const BTN_A: u16 = 305;
const BTN_B: u16 = 304;

/// One 16-byte `EV_KEY` event: value 1 a press, 0 a release.
fn key(code: u16, value: i32) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[8..10].copy_from_slice(&1u16.to_le_bytes()); // EV_KEY
    b[10..12].copy_from_slice(&code.to_le_bytes());
    b[12..16].copy_from_slice(&value.to_le_bytes());
    b
}

/// A Pager on a fake backend reading buttons from a pipe, and the pipe's write end.
fn piped() -> (Pager<FakeBackend>, PipeWriter) {
    let fake = FakeBackend::new();
    let (rx, tx) = std::io::pipe().unwrap();
    fake.set_input(rx);
    (Pager::with_backend(fake, Config::default()).unwrap(), tx)
}

/// Waits, up to a few seconds, until the reader has stopped.
fn wait_closed(handle: &InputHandle) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !handle.is_closed() {
        assert!(Instant::now() < deadline, "input never closed");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn input_handle_returns_event_when_written_from_another_thread() {
    let (p, mut tx) = piped();
    let handle = p.input();
    let waiter = thread::spawn(move || handle.wait_event(None));
    thread::sleep(Duration::from_millis(20));
    tx.write_all(&key(BTN_A, 1)).unwrap();
    let ev = waiter.join().unwrap().expect("an event");
    assert_eq!((ev.button, ev.kind), (Buttons::A, EventKind::Press));
}

#[test]
fn input_handle_returns_none_when_timeout_passes() {
    let (p, _tx) = piped();
    let handle = p.input();
    let start = Instant::now();
    assert_eq!(handle.wait_event(Some(Duration::from_millis(50))), None);
    assert!(start.elapsed() >= Duration::from_millis(50));
    assert!(!handle.is_closed());
}

#[test]
fn input_handle_returns_none_when_pager_is_dropped() {
    let (p, tx) = piped();
    let handle = p.input();
    let waiter = {
        let handle = handle.clone();
        thread::spawn(move || handle.wait_event(None))
    };
    thread::sleep(Duration::from_millis(20));
    // The pipe is still open, so only dropping the Pager can release the waiter.
    drop(p);
    assert_eq!(waiter.join().unwrap(), None);
    assert!(handle.is_closed());
    drop(tx);
}

#[test]
fn input_handle_shares_queue_with_get_input_event_when_both_read() {
    let (p, mut tx) = piped();
    let handle = p.input();
    tx.write_all(&[key(BTN_A, 1), key(BTN_B, 1)].concat())
        .unwrap();
    drop(tx);
    wait_closed(&handle);
    assert_eq!(handle.next_event().map(|e| e.button), Some(Buttons::A));
    assert_eq!(p.get_input_event().map(|e| e.button), Some(Buttons::B));
    assert_eq!(handle.next_event(), None);
    assert_eq!(p.get_input_event(), None);
    // Closed and empty: no waiting.
    assert_eq!(handle.wait_event(None), None);
}

#[test]
fn input_handle_is_send_sync_and_without_input_is_closed() {
    fn assert_traits<T: Send + Sync + Clone + std::fmt::Debug>() {}
    assert_traits::<InputHandle>();
    let p = Pager::with_backend(FakeBackend::new(), Config::default()).unwrap();
    let handle = p.input();
    assert!(handle.is_closed());
    assert_eq!(handle.wait_event(None), None);
}
