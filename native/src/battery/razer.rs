//! Razer's Chroma get-battery command (07:80). Model IDs, transaction IDs
//! and delays are documented by OpenRazer and BatteryTray's Razer provider.
use super::{Duration, Handle, HIDP_CAPS};

const REPORT_LEN: usize = 91;
pub(super) const VENDOR: u16 = 0x1532;

pub(super) struct Model {
    pub name: &'static str,
    pub keyboard: bool,
    pub cable: bool,
    interface: u8,
    transaction: u8,
    wait_ms: u64,
}

struct ModelIds {
    name: &'static str,
    wireless: u16,
    cable: u16,
    radio: (u8, u8, u64),
    wired: (u8, u8, u64),
}

const fn mouse(name: &'static str, wireless: u16, cable: u16, tid: u8, wait: u64) -> ModelIds {
    ModelIds {
        name,
        wireless,
        cable,
        radio: (0, tid, wait),
        wired: (0, tid, wait),
    }
}

const fn keyboard(
    name: &'static str,
    wireless: u16,
    cable: u16,
    radio_interface: u8,
    cable_interface: u8,
    cable_tid: u8,
) -> ModelIds {
    ModelIds {
        name,
        wireless,
        cable,
        radio: (radio_interface, 0x9f, 5),
        wired: (cable_interface, cable_tid, 1),
    }
}

const MICE: &[ModelIds] = &[
    mouse("Razer Naga Epic", 0x001f, 0, 0xff, 1),
    mouse("Razer Mamba 2012", 0x0025, 0x0024, 0xff, 1),
    mouse("Razer Ouroboros", 0x0032, 0, 0xff, 1),
    mouse("Razer Naga Epic Chroma", 0x003e, 0, 0xff, 1),
    mouse("Razer Naga Epic Chroma", 0x003f, 0, 0xff, 1),
    mouse("Razer Mamba", 0x0045, 0x0044, 0xff, 1),
    mouse("Razer Lancehead", 0x005a, 0x0059, 0x3f, 1),
    mouse("Razer Atheris", 0x0062, 0, 0x1f, 400),
    mouse("Razer Lancehead Wireless", 0x006f, 0x0070, 0x1f, 31),
    mouse("Razer Mamba Wireless", 0x0072, 0x0073, 0x3f, 31),
    mouse("Razer Pro Click", 0x0077, 0x0080, 0x1f, 31),
    mouse("Razer Viper Ultimate", 0x007b, 0x007a, 0xff, 60),
    mouse("Razer DeathAdder V2 Pro", 0x007d, 0x007c, 0x3f, 60),
    mouse("Razer Basilisk X HyperSpeed", 0x0083, 0, 0xff, 31),
    mouse("Razer Basilisk Ultimate", 0x0088, 0x0086, 0x1f, 31),
    ModelIds {
        wired: (0, 0x1f, 1),
        ..mouse("Razer Naga Pro", 0x0090, 0x008f, 0x1f, 31)
    },
    mouse("Razer Orochi V2", 0x0094, 0, 0x1f, 400),
    mouse("Razer Orochi V2", 0x0095, 0, 0x1f, 400),
    mouse("Razer Orochi V2", 0x00e0, 0, 0x1f, 400),
    mouse("Razer Pro Click Mini", 0x009a, 0, 0x1f, 31),
    mouse("Razer DeathAdder V2 X HyperSpeed", 0x009c, 0, 0x1f, 31),
    mouse("Razer Viper Mini SE", 0x009f, 0x009e, 0x1f, 60),
    mouse("Razer Viper V2 Pro", 0x00a6, 0x00a5, 0x1f, 31),
    mouse("Razer Naga V2 Pro", 0x00a8, 0x00a7, 0x1f, 31),
    mouse("Razer Basilisk V3 Pro", 0x00ab, 0x00aa, 0x1f, 31),
    mouse("Razer Cobra Pro", 0x00b0, 0x00af, 0x1f, 31),
    mouse("Razer HyperPolling Wireless Mouse", 0x00b3, 0, 0x1f, 60),
    mouse("Razer Naga V2 HyperSpeed", 0x00b4, 0, 0x1f, 31),
    mouse("Razer DeathAdder V3 Pro", 0x00b7, 0x00b6, 0x1f, 31),
    mouse("Razer DeathAdder V3 Pro", 0x00c3, 0x00c2, 0x1f, 31),
    mouse("Razer Viper V3 HyperSpeed", 0x00b8, 0, 0x1f, 60),
    mouse("Razer Basilisk V3 X HyperSpeed", 0x00b9, 0, 0x1f, 31),
    mouse("Razer DeathAdder V4 Pro", 0x00bf, 0x00be, 0x1f, 31),
    mouse("Razer DeathAdder V4 Pro", 0x00f0, 0x00ef, 0x1f, 31),
    ModelIds {
        radio: (0, 0x1f, 60),
        ..mouse("Razer Viper V3 Pro", 0x00c1, 0x00c0, 0x1f, 31)
    },
    mouse("Razer DeathAdder V3 HyperSpeed", 0x00c5, 0x00c4, 0x1f, 31),
    mouse("Razer Pro Click V2 Vertical", 0x00c8, 0x00c7, 0x1f, 31),
    mouse("Razer Basilisk V3 Pro 35K", 0x00cd, 0x00cc, 0x1f, 31),
    mouse("Razer Pro Click V2", 0x00d1, 0x00d0, 0x1f, 31),
    mouse("Razer Basilisk Mobile", 0x00d4, 0x00d3, 0x1f, 31),
    mouse(
        "Razer Basilisk V3 Pro 35K Phantom Green",
        0x00d7,
        0x00d6,
        0x1f,
        31,
    ),
    mouse("Razer Cobra HyperSpeed", 0x00db, 0x00da, 0x1f, 31),
    ModelIds {
        radio: (0, 0x1f, 60),
        ..mouse("Razer Viper V3 Pro SE", 0x00df, 0x00de, 0x1f, 31)
    },
    ModelIds {
        name: "Razer Basilisk V4 Pro",
        wireless: 0x00e3,
        cable: 0x00e2,
        radio: (3, 0x1f, 31),
        wired: (3, 0x1f, 31),
    },
    ModelIds {
        name: "Razer Viper V4 Pro",
        wireless: 0x00e6,
        cable: 0x00e5,
        radio: (3, 0x1f, 60),
        wired: (3, 0x1f, 60),
    },
    ModelIds {
        name: "Razer Naga V3 Pro",
        wireless: 0x00e8,
        cable: 0x00e7,
        radio: (3, 0x1f, 100),
        wired: (0, 0x1f, 31),
    },
    ModelIds {
        name: "Razer Basilisk V4 HyperSpeed",
        wireless: 0x00ea,
        cable: 0x00eb,
        radio: (3, 0x1f, 31),
        wired: (3, 0x1f, 31),
    },
];

const KEYBOARDS: &[ModelIds] = &[
    keyboard(
        "Razer BlackWidow V3 Mini HyperSpeed",
        0x0271,
        0x0258,
        3,
        3,
        0x1f,
    ),
    keyboard("Razer BlackWidow V3 Pro", 0x025c, 0x025a, 2, 2, 0x3f),
    keyboard("Razer DeathStalker V2 Pro", 0x0290, 0x0292, 2, 3, 0x1f),
    keyboard("Razer DeathStalker V2 Pro TKL", 0x0296, 0x0298, 2, 3, 0x1f),
    keyboard(
        "Razer BlackWidow V4 Mini HyperSpeed",
        0x02ba,
        0x02b9,
        3,
        3,
        0x1f,
    ),
    keyboard(
        "Razer BlackWidow V4 TKL HyperSpeed",
        0x02d5,
        0x02d7,
        2,
        3,
        0x1f,
    ),
    keyboard(
        "Razer BlackWidow V4 Low-Profile HyperSpeed",
        0x02c9,
        0x02cc,
        2,
        3,
        0x1f,
    ),
    keyboard(
        "Razer BlackWidow V4 Low-Profile TKL HyperSpeed",
        0x02d2,
        0x02d4,
        2,
        3,
        0x1f,
    ),
    keyboard("Razer Pro Type Ultra", 0x027b, 0x0277, 2, 2, 0x1f),
    keyboard("Razer Pro Type Ergo", 0x02c2, 0x02c4, 2, 3, 0x1f),
];

pub(super) fn model(pid: u16) -> Option<Model> {
    for (models, keyboard) in [(MICE, false), (KEYBOARDS, true)] {
        for entry in models {
            let cable = pid != 0 && pid == entry.cable;
            if cable || pid == entry.wireless {
                let (interface, transaction, wait_ms) =
                    if cable { entry.wired } else { entry.radio };
                return Some(Model {
                    name: entry.name,
                    keyboard,
                    cable,
                    interface,
                    transaction,
                    wait_ms,
                });
            }
        }
    }
    None
}

impl Model {
    pub fn matches(&self, caps: &HIDP_CAPS, interface: u8) -> bool {
        interface == self.interface && usize::from(caps.FeatureReportByteLength) == REPORT_LEN
    }

    pub fn read(&self, handle: &Handle) -> Option<u8> {
        let request = battery_request(self.transaction);
        handle.set_feature(&request)?;
        std::thread::sleep(Duration::from_millis(self.wait_ms));
        battery_reply(self.transaction, &handle.feature(0, REPORT_LEN)?)
    }
}

fn battery_request(transaction: u8) -> [u8; REPORT_LEN] {
    let mut request = [0; REPORT_LEN];
    request[2] = transaction;
    request[6..9].copy_from_slice(&[2, 0x07, 0x80]);
    request[89] = checksum(&request);
    request
}

fn checksum(report: &[u8]) -> u8 {
    report[3..89].iter().fold(0, |acc, byte| acc ^ byte)
}

fn battery_reply(transaction: u8, report: &[u8]) -> Option<u8> {
    if report.len() != REPORT_LEN
        || report[..3] != [0, 2, transaction]
        || report[3..6] != [0, 0, 0]
        || !(2..=80).contains(&report[6])
        || report[7..9] != [0x07, 0x80]
        || report[89] != checksum(report)
        || report[10] == 0
    {
        return None;
    }
    Some(((u16::from(report[10]) * 100 + 127) / 255).max(1) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn known_ids_select_the_correct_interface_and_transport() {
        let mut ids = HashSet::new();
        for row in MICE.iter().chain(KEYBOARDS) {
            assert!(ids.insert(row.wireless));
            if row.cable != 0 {
                assert!(ids.insert(row.cable));
            }
        }
        let keyboard = model(0x0290).unwrap();
        let wired_keyboard = model(0x0292).unwrap();
        assert_eq!(keyboard.transaction, 0x9f);
        assert_eq!(wired_keyboard.transaction, 0x1f);
        assert_eq!(keyboard.name, wired_keyboard.name);
        let caps = HIDP_CAPS {
            FeatureReportByteLength: 91,
            ..Default::default()
        };
        assert!(keyboard.matches(&caps, 2));
        assert!(!keyboard.matches(&caps, 3));
        assert!(wired_keyboard.matches(&caps, 3));
        assert!(model(0).is_none());
    }

    #[test]
    fn battery_read_validates_transaction_status_and_checksum() {
        let mut report = battery_request(0x1f);
        assert_eq!(&report[..11], &[0, 0, 0x1f, 0, 0, 0, 2, 7, 0x80, 0, 0]);
        assert_eq!(report[89], 0x85);
        report[1] = 2;
        report[10] = 128;
        report[89] = checksum(&report);
        assert_eq!(battery_reply(0x1f, &report), Some(50));
        assert_eq!(battery_reply(0x9f, &report), None);
        assert_eq!(battery_reply(0x1f, &report[..90]), None);
        report[1] = 4;
        assert_eq!(battery_reply(0x1f, &report), None);
        report[1] = 2;
        report[10] = 255;
        assert_eq!(battery_reply(0x1f, &report), None);
        report[89] = checksum(&report);
        assert_eq!(battery_reply(0x1f, &report), Some(100));
        report[10] = 0;
        report[89] = checksum(&report);
        assert_eq!(battery_reply(0x1f, &report), None);
    }
}
