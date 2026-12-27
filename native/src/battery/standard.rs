//! USB HID Generic Device Controls / Battery Strength. Read only the
//! advertised feature report, using Windows' HID descriptor parser.
use super::{usb::Kind, Handle};
use windows::Win32::Devices::HumanInterfaceDevice::*;

const PAGE: u16 = 0x06;
const USAGE: u16 = 0x20;

pub(super) fn read(
    handle: &Handle,
    caps: &HIDP_CAPS,
    data: PHIDP_PREPARSED_DATA,
) -> Option<(String, u8)> {
    let count = caps.NumberFeatureValueCaps;
    let length = usize::from(caps.FeatureReportByteLength);
    if !(1..=256).contains(&count) || !(2..=1024).contains(&length) {
        return None;
    }
    let level = {
        let mut values = vec![HIDP_VALUE_CAPS::default(); usize::from(count)];
        let mut found = count;
        let status = unsafe {
            HidP_GetSpecificValueCaps(
                HidP_Feature,
                PAGE,
                0,
                USAGE,
                values.as_mut_ptr(),
                &mut found,
                data,
            )
        };
        if status != HIDP_STATUS_SUCCESS {
            return None;
        }
        values.get(..usize::from(found))?.iter().find_map(|value| {
            if !value.IsAbsolute.as_bool()
                || !(1..=32).contains(&value.BitSize)
                || value.LogicalMin < 0
                || value.LogicalMax <= value.LogicalMin
            {
                return None;
            }
            let report = handle.feature(value.ReportID, length)?;
            let mut raw = 0;
            let status = unsafe {
                HidP_GetUsageValue(
                    HidP_Feature,
                    PAGE,
                    value.LinkCollection,
                    USAGE,
                    &mut raw,
                    data,
                    &report,
                )
            };
            (status == HIDP_STATUS_SUCCESS).then_some(())?;
            percent(raw, value.LogicalMin, value.LogicalMax)
        })
    }?;
    let name = handle.product()?;
    let name = match (caps.UsagePage, caps.Usage) {
        (1, 2) => Kind::Mouse.label(&name),
        (1, 6) => Kind::Keyboard.label(&name),
        _ => name,
    };
    Some((name, level))
}

fn percent(raw: u32, min: i32, max: i32) -> Option<u8> {
    let min = i64::from(min);
    let span = i64::from(max) - min;
    let offset = i64::from(raw) - min;
    // Some idle receivers return zero-filled reports. Leave a zero on the
    // generic route unreported because it does not carry link status.
    if min < 0 || !(1..=span).contains(&offset) {
        return None;
    }
    Some(((offset * 100 + span / 2) / span).max(1) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scale_only_valid_battery_strength_values() {
        assert_eq!(percent(43, 0, 100), Some(43));
        assert_eq!(percent(128, 0, 255), Some(50));
        assert_eq!(percent(15, 10, 20), Some(50));
        assert_eq!(percent(255, 0, 255), Some(100));
        assert_eq!(percent(0, 0, 100), None);
        assert_eq!(percent(255, 0, 100), None);
        assert_eq!(percent(4, 10, 100), None);
        assert_eq!(percent(0, 0, 0), None);
        assert_eq!(percent(u32::MAX, 0, 100), None);
    }
}
