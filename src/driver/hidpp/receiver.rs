//! Logitech LIGHTSPEED wireless receiver enumeration and slot probing (`device_index = 1..=6`).

use crate::driver::hidpp::{
    features, HidppTransport, DEVICE_INDEX_WIRED, RECEIVER_SLOTS, REPORT_ID_SHORT,
};
use crate::error::MouseError;

pub const PID_RECEIVER_LIGHTSPEED_C539: u16 = 0xC539;
pub const PID_RECEIVER_LIGHTSPEED_C53A: u16 = 0xC53A;
pub const PID_RECEIVER_LIGHTSPEED_C53D: u16 = 0xC53D;
pub const PID_RECEIVER_LIGHTSPEED_C53F: u16 = 0xC53F;
pub const PID_RECEIVER_LIGHTSPEED_C541: u16 = 0xC541;
pub const PID_RECEIVER_LIGHTSPEED_C545: u16 = 0xC545;
pub const PID_RECEIVER_LIGHTSPEED_C547: u16 = 0xC547;
pub const PID_RECEIVER_LIGHTSPEED_C54D: u16 = 0xC54D;

pub const LIGHTSPEED_RECEIVER_PIDS: &[(u16, &str)] = &[
    (PID_RECEIVER_LIGHTSPEED_C539, "Logitech LIGHTSPEED Receiver"),
    (
        PID_RECEIVER_LIGHTSPEED_C53A,
        "Logitech PowerPlay / LIGHTSPEED Receiver",
    ),
    (
        PID_RECEIVER_LIGHTSPEED_C53D,
        "Logitech LIGHTSPEED Receiver (G603)",
    ),
    (
        PID_RECEIVER_LIGHTSPEED_C53F,
        "Logitech LIGHTSPEED Receiver (G305)",
    ),
    (
        PID_RECEIVER_LIGHTSPEED_C541,
        "Logitech LIGHTSPEED Receiver (G604)",
    ),
    (
        PID_RECEIVER_LIGHTSPEED_C545,
        "Logitech LIGHTSPEED Receiver (G303)",
    ),
    (
        PID_RECEIVER_LIGHTSPEED_C547,
        "Logitech LIGHTSPEED Receiver (Superlight / G502 X)",
    ),
    (
        PID_RECEIVER_LIGHTSPEED_C54D,
        "Logitech LIGHTSPEED 8K Receiver",
    ),
];

#[allow(dead_code)]
pub fn candidate_device_indices(pid: u16) -> &'static [u8] {
    const WIRED_INDICES: &[u8] = &[DEVICE_INDEX_WIRED];
    const RECEIVER_INDICES: &[u8] = &[1, 2, 3, 4, 5, 6];
    if is_receiver_pid(pid) {
        RECEIVER_INDICES
    } else {
        WIRED_INDICES
    }
}

/// Per-slot probe timeout while scanning receiver slots `1..=6`.
pub const PROBE_TIMEOUT_MS: u64 = 180;

pub fn is_receiver_pid(pid: u16) -> bool {
    receiver_hint(pid).is_some()
}

pub fn receiver_hint(pid: u16) -> Option<&'static str> {
    LIGHTSPEED_RECEIVER_PIDS
        .iter()
        .find(|(p, _)| *p == pid)
        .map(|(_, name)| *name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotStatus {
    Active {
        protocol_major: u8,
        protocol_minor: u8,
    },
    Offline,
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbedSlot {
    pub dev_index: u8,
    pub status: SlotStatus,
    pub name: Option<String>,
    pub device_type: Option<u8>,
}

/// Probe a single receiver slot (`1..=6`) using `IRoot::getProtocolVersion` (`feat=0x00, func=0x01`).
pub fn probe_slot(transport: &mut HidppTransport, dev_index: u8) -> SlotStatus {
    let prev_timeout = transport.timeout_ms();
    transport.set_dev_index(dev_index);
    transport.set_timeout_ms(PROBE_TIMEOUT_MS);

    let res = transport.request(0x00, 0x01, &[0x00, 0x00, 0xAA], false);
    transport.set_timeout_ms(prev_timeout);

    match res {
        Ok(resp) if resp.len() >= 2 && resp[0] >= 2 => SlotStatus::Active {
            protocol_major: resp[0],
            protocol_minor: resp[1],
        },
        Ok(_) => SlotStatus::Empty,
        Err(MouseError::Timeout { .. }) => SlotStatus::Offline,
        Err(MouseError::HidppDeviceError {
            code: 0x04 | 0x07 | 0x08,
            ..
        }) => SlotStatus::Offline,
        Err(_) => SlotStatus::Empty,
    }
}

/// Scan receiver slots `1..=6` and return the first online HID++ 2.0 device along with whether
/// any slot appeared offline/asleep (`Offline`).
pub fn probe_first_active_slot(transport: &mut HidppTransport) -> (Option<ProbedSlot>, bool) {
    let mut any_offline = false;
    for idx in RECEIVER_SLOTS {
        match probe_slot(transport, idx) {
            status @ SlotStatus::Active { .. } => {
                let name = features::get_device_name(transport).ok().flatten();
                let device_type = features::get_device_type(transport).ok().flatten();
                return (
                    Some(ProbedSlot {
                        dev_index: idx,
                        status,
                        name,
                        device_type,
                    }),
                    any_offline,
                );
            }
            SlotStatus::Offline => {
                any_offline = true;
            }
            SlotStatus::Empty => {}
        }
    }
    (None, any_offline)
}

/// Decoded HID++ 1.0 receiver `0x41` Device Connection notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub struct WirelessConnectionEvent {
    pub dev_index: u8,
    pub connected: bool,
    pub encrypted: bool,
    pub wpid: u16,
}

/// Parse a short HID++ `0x41` receiver connection event `[0x10, dev_index(1..=6), 0x41, proto, flags, wpid_lo, wpid_hi]`.
#[allow(dead_code)]
pub fn parse_connection_event(report: &[u8]) -> Option<WirelessConnectionEvent> {
    if report.len() < 7 || report[0] != REPORT_ID_SHORT {
        return None;
    }
    let dev_index = report[1];
    if !RECEIVER_SLOTS.contains(&dev_index) || report[2] != 0x41 {
        return None;
    }
    let flags = report[4];
    let connected = (flags & 0x40) == 0;
    let encrypted = (flags & 0x20) != 0;
    let wpid = u16::from_le_bytes([report[5], report[6]]);
    Some(WirelessConnectionEvent {
        dev_index,
        connected,
        encrypted,
        wpid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_indices_route_wired_vs_receivers() {
        assert_eq!(candidate_device_indices(0xC092), &[DEVICE_INDEX_WIRED]);
        assert_eq!(candidate_device_indices(0xC094), &[DEVICE_INDEX_WIRED]);
        assert_eq!(
            candidate_device_indices(PID_RECEIVER_LIGHTSPEED_C539),
            &[1, 2, 3, 4, 5, 6]
        );
        assert_eq!(
            candidate_device_indices(PID_RECEIVER_LIGHTSPEED_C53F),
            &[1, 2, 3, 4, 5, 6]
        );
        assert_eq!(
            candidate_device_indices(PID_RECEIVER_LIGHTSPEED_C547),
            &[1, 2, 3, 4, 5, 6]
        );
        assert!(is_receiver_pid(0xC539));
        assert!(is_receiver_pid(0xC54D));
        assert!(!is_receiver_pid(0xC092));
    }

    #[test]
    fn parses_receiver_0x41_connection_events() {
        // Slot 1 connected & encrypted, WPID 0x4093 (LE: 0x93, 0x40)
        let ev = parse_connection_event(&[0x10, 0x01, 0x41, 0x0C, 0x21, 0x93, 0x40]).unwrap();
        assert_eq!(
            ev,
            WirelessConnectionEvent {
                dev_index: 1,
                connected: true,
                encrypted: true,
                wpid: 0x4093,
            }
        );

        // Slot 2 disconnected (bit 6 = 0x40 set), unencrypted
        let disc = parse_connection_event(&[0x10, 0x02, 0x41, 0x04, 0x41, 0x74, 0x40]).unwrap();
        assert!(!disc.connected);
        assert!(!disc.encrypted);
        assert_eq!(disc.dev_index, 2);
        assert_eq!(disc.wpid, 0x4074);

        // Reject invalid dev_index (0xFF) or non-0x41 reports
        assert!(parse_connection_event(&[0x10, 0xFF, 0x41, 0x0C, 0x21, 0x93, 0x40]).is_none());
        assert!(parse_connection_event(&[0x10, 0x01, 0x40, 0x0C, 0x21, 0x93, 0x40]).is_none());
    }
}
