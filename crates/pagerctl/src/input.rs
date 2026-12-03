//! Linux evdev input events, as read from `/dev/input/event0`.

/// Size in bytes of one `struct input_event` as the Pager's kernel writes it.
///
/// The Pager is 32-bit, so the kernel's `timeval` is two 32-bit words and the struct is 16 bytes
/// (`<llHHi` in pagerctl.py). The layout is decoded by hand rather than through
/// `libc::input_event`, whose size on 32-bit musl depends on the libc's time64 settings.
pub const EVENT_SIZE: usize = 16;

/// `EV_KEY`, the event type buttons report.
pub const EV_KEY: u16 = 1;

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
}
