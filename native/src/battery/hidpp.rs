//! Read-only HID++ 2.0 features for the receiver's long-report collection.
//! See Logitech cpg-docs/hidpp20: Root, DeviceName, BatteryStatus and UnifiedBattery.
use super::{Handle, Instant, QUERY_TIMEOUT};
type Frame = [u8; 20];
type Payload = [u8; 16];

fn reply(sent: &Frame, received: &[u8]) -> Option<Option<Payload>> {
    if received.len() != 20 || received[..2] != sent[..2] {
        return None;
    }
    if received[2] == 0xff && received[3..5] == sent[2..4] {
        return Some(None);
    }
    (received[2..4] == sent[2..4]).then(|| received[4..].try_into().ok())
}

fn sample(slot: u8, mut send: impl FnMut(Frame) -> Option<Payload>) -> Option<(String, u8)> {
    let mut request = |feature: u8, function: u8, software: u8, args: [u8; 2]| {
        let mut frame = [0; 20];
        frame[..6].copy_from_slice(&[
            0x11,
            slot,
            feature,
            (function << 4) | software,
            args[0],
            args[1],
        ]);
        send(frame)
    };
    // Feature indices belong to a paired device, not its slot. Discover them
    // anew each poll; never send a command to an assumed or cached index.
    let mut pct = None;
    for (id, func, sw) in [(0x1004u16, 1, 13), (0x1000, 0, 12)] {
        let index = request(0, 0, sw, id.to_be_bytes())?[0];
        if !(1..=0x7f).contains(&index) {
            continue;
        }
        let status = request(index, func, sw, [0; 2])?;
        // A zero here can mean a device with coarse levels only.
        if (1..=100).contains(&status[0]) {
            pct = Some(status[0]);
            break;
        }
    }
    let pct = pct?;
    let info = request(0, 0, 11, [0, 5])?[0];
    if !(1..=0x7f).contains(&info) {
        return None;
    }
    let kind = match request(info, 2, 11, [0; 2])?[0] {
        0 => "keyboard",
        3 | 5 => "mouse",
        8 => "headset",
        _ => return None,
    };
    let len = request(info, 0, 11, [0; 2])?[0] as usize;
    if !(1..=64).contains(&len) {
        return None;
    }
    let mut bytes = Vec::with_capacity(len);
    for offset in (0..len).step_by(16) {
        let chunk = request(info, 1, 11, [offset as u8, 0])?;
        bytes.extend_from_slice(&chunk[..(len - offset).min(16)]);
    }
    let name = std::str::from_utf8(&bytes).ok()?.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return None;
    }
    Some((format!("Logitech {name} ({kind})"), pct))
}

pub(super) fn read(handle: &Handle, slots: u8, out: &mut Vec<(String, u8)>) {
    for slot in 1..=slots {
        // All feature lookups, status and name chunks share the slot's budget.
        let deadline = Instant::now() + QUERY_TIMEOUT;
        if let Some(reading) = sample(slot, |frame| {
            handle.query_until(&frame, 20, deadline, |r| reply(&frame, r))?
        }) {
            out.push(reading);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn match_slot_report_feature_and_function() {
        let mut sent = [0; 20];
        sent[..4].copy_from_slice(&[0x11, 2, 5, 0x1d]);
        let mut frame = sent;
        frame[4] = 87;
        assert_eq!(reply(&sent, &frame).unwrap().unwrap()[0], 87);
        for i in 0..4 {
            frame[i] ^= 1;
            assert!(reply(&sent, &frame).is_none());
            frame[i] ^= 1;
        }
        assert!(reply(&sent, &frame[..19]).is_none());
        frame[2..5].copy_from_slice(&[0xff, 5, 0x1d]);
        assert_eq!(reply(&sent, &frame), Some(None));
    }

    #[test]
    fn paired_devices_use_discovered_features_only() {
        for unified in [true, false] {
            for level in [0, 63, 101, 255] {
                let result = sample(3, |f| {
                    assert_eq!(&f[..2], &[0x11, 3]);
                    let mut data = [0; 16];
                    match (f[2], f[3] >> 4, f[4], f[5]) {
                        (0, 0, 0x10, 4) => data[0] = if unified { 8 } else { 0 },
                        (0, 0, 0x10, 0) => data[0] = 7,
                        (8, 1, 0, 0) | (7, 0, 0, 0) => data[0] = level,
                        (0, 0, 0, 5) => data[0] = 4,
                        (4, 2, 0, 0) => data[0] = 3,
                        (4, 0, 0, 0) => data[0] = 17,
                        (4, 1, 0, 0) => data.copy_from_slice(b"Example Wireless"),
                        (4, 1, 16, 0) => data[0] = b'2',
                        _ => panic!("Unexpected request {f:?}"),
                    }
                    Some(data)
                });
                assert_eq!(
                    result,
                    (level == 63).then(|| ("Logitech Example Wireless2 (mouse)".into(), 63))
                );
            }
        }
        assert_eq!(sample(1, |_| None), None);
    }
}
