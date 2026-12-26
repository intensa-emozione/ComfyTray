//! Battery queries on allowlisted USB HID collections. Protocol references
//! and the model coverage are listed in docs/peripherals.md.
use super::{razer, Duration, Handle, Instant, GENERIC_READ, GENERIC_WRITE, HIDP_CAPS, PCWSTR};
use std::sync::atomic::{AtomicU8, Ordering};
use windows::Win32::Devices::HumanInterfaceDevice::HidD_FlushQueue;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Headset,
    Mouse,
    Keyboard,
}

impl Kind {
    pub fn label(self, name: &str) -> String {
        let kind = match self {
            Self::Headset => "headset",
            Self::Mouse => "mouse",
            Self::Keyboard => "keyboard",
        };
        format!("{name} ({kind})")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Protocol {
    ArctisSteps,
    Nova7Steps,
    Nova7,
    Nova5,
    GameBuds,
    Void,
    CloudAlpha,
    CloudIiHp,
    CloudIii,
    CloudIiiS,
    HyperxUniversal,
    Inzone,
    InzoneBuds,
    Status5565,
    RogHeadset,
    Moondrop,
    RazerAudio,
    MsiMouse,
    Keychron8k,
    Pulsar,
    Evision,
    Apex,
    Semico,
    Nuphy,
}

struct Model {
    vendor: u16,
    products: &'static [u16],
    name: &'static str,
    kind: Kind,
    protocol: Protocol,
}

use Kind::{Headset, Keyboard, Mouse};
use Protocol::*;

const fn device(
    vendor: u16,
    products: &'static [u16],
    name: &'static str,
    kind: Kind,
    protocol: Protocol,
) -> Model {
    Model {
        vendor,
        products,
        name,
        kind,
        protocol,
    }
}

const MODELS: &[Model] = &[
    device(
        0x1038,
        &[0x220e],
        "SteelSeries Arctis 7+",
        Headset,
        ArctisSteps,
    ),
    device(
        0x1038,
        &[0x2212],
        "SteelSeries Arctis 7P+",
        Headset,
        ArctisSteps,
    ),
    device(
        0x1038,
        &[0x2216, 0x2236],
        "SteelSeries Arctis 7X+",
        Headset,
        ArctisSteps,
    ),
    device(
        0x1038,
        &[0x2202, 0x223a, 0x227a],
        "SteelSeries Arctis Nova 7",
        Headset,
        Nova7Steps,
    ),
    device(
        0x1038,
        &[0x2206, 0x22a4],
        "SteelSeries Arctis Nova 7X",
        Headset,
        Nova7Steps,
    ),
    device(
        0x1038,
        &[0x220a],
        "SteelSeries Arctis Nova 7P",
        Headset,
        Nova7Steps,
    ),
    device(
        0x1038,
        &[0x22a1, 0x22a9],
        "SteelSeries Arctis Nova 7",
        Headset,
        Nova7,
    ),
    device(
        0x1038,
        &[0x227e],
        "SteelSeries Arctis Nova 7 Gen 2",
        Headset,
        Nova7,
    ),
    device(
        0x1038,
        &[0x2258, 0x229e, 0x22ad, 0x22a5],
        "SteelSeries Arctis Nova 7X",
        Headset,
        Nova7,
    ),
    device(
        0x1038,
        &[0x22a7, 0x2298],
        "SteelSeries Arctis Nova 7P",
        Headset,
        Nova7,
    ),
    device(
        0x1038,
        &[0x2232],
        "SteelSeries Arctis Nova 5",
        Headset,
        Nova5,
    ),
    device(
        0x1038,
        &[0x2253],
        "SteelSeries Arctis Nova 5X",
        Headset,
        Nova5,
    ),
    device(
        0x1038,
        &[0x2269],
        "SteelSeries Arctis Nova 3P",
        Headset,
        Nova5,
    ),
    device(
        0x1038,
        &[0x226d],
        "SteelSeries Arctis Nova 3X",
        Headset,
        Nova5,
    ),
    device(
        0x1038,
        &[0x230a],
        "SteelSeries Arctis GameBuds",
        Headset,
        GameBuds,
    ),
    device(
        0x1b1c,
        &[
            0x1b1c, 0x1b27, 0x0a14, 0x0a16, 0x0a17, 0x0a1d, 0x0a1a, 0x1b2a, 0x1b23, 0x1b29, 0x0a55,
            0x0a51, 0x0a52, 0x0a38, 0x0a4f, 0x0a2b, 0x0a75, 0x0a56,
        ],
        "Corsair Void / HS70",
        Headset,
        Void,
    ),
    device(
        0x03f0,
        &[0x098d, 0x1743, 0x1765],
        "HyperX Cloud Alpha Wireless",
        Headset,
        CloudAlpha,
    ),
    device(
        0x03f0,
        &[0x0696, 0x018b],
        "HyperX Cloud II Wireless",
        Headset,
        CloudIiHp,
    ),
    device(
        0x03f0,
        &[0x0d93],
        "HyperX Cloud Stinger 2 Wireless",
        Headset,
        CloudIiHp,
    ),
    device(
        0x03f0,
        &[0x069f, 0x0995],
        "HyperX Cloud II Core Wireless",
        Headset,
        CloudIii,
    ),
    device(
        0x03f0,
        &[0x05b7, 0x0c9d],
        "HyperX Cloud III Wireless",
        Headset,
        CloudIii,
    ),
    device(
        0x03f0,
        &[0x06be, 0x02cc],
        "HyperX Cloud III S Wireless",
        Headset,
        CloudIiiS,
    ),
    device(
        0x03f0,
        &[0x08be],
        "HyperX Cloud Alpha 2 Wireless",
        Headset,
        HyperxUniversal,
    ),
    device(0x054c, &[0x0ebf], "Sony INZONE H5", Headset, Inzone),
    device(0x054c, &[0x0fa8], "Sony INZONE H9 II", Headset, Inzone),
    device(0x054c, &[0x0ec2], "Sony INZONE Buds", Headset, InzoneBuds),
    device(0x3837, &[0x6045], "MCHOSE X9", Headset, Status5565),
    device(0x3142, &[0x00c3], "FIFINE HT6", Headset, Status5565),
    device(0x373b, &[0x1262], "ATK N9 V2 Ultimate", Headset, Status5565),
    device(0x373b, &[0x12d4], "ATK N9 V2 Pro", Headset, Status5565),
    device(0x373b, &[0x12d6], "ATK N9 V2 Ultra", Headset, Status5565),
    device(0x0b05, &[0x1b84], "ASUS ROG Pelta", Headset, RogHeadset),
    device(
        0x0b05,
        &[0x1afa, 0x1d41],
        "ASUS ROG Delta II",
        Headset,
        RogHeadset,
    ),
    device(0x35d8, &[0x0133], "MOONDROP GM01 Pro", Headset, Moondrop),
    device(
        0x1532,
        &[0x0565, 0x056e],
        "Razer BlackShark V2 HyperSpeed",
        Headset,
        RazerAudio,
    ),
    device(
        0x1532,
        &[0x0568, 0x0567],
        "Razer Kraken V4 Pro",
        Headset,
        RazerAudio,
    ),
    device(0x1532, &[0x056c], "Razer Kraken V4", Headset, RazerAudio),
    device(
        0x1532,
        &[0x0588, 0x0587],
        "Razer Kraken Kitty V3 Pro",
        Headset,
        RazerAudio,
    ),
    device(
        0x03f0,
        &[0x0f98, 0x0d97],
        "HyperX Pulsefire Haste 2 Wireless",
        Mouse,
        HyperxUniversal,
    ),
    device(
        0x03f0,
        &[0x0ab5],
        "HyperX Pulsefire Haste 2 Core Wireless",
        Mouse,
        HyperxUniversal,
    ),
    device(
        0x03f0,
        &[0x0da0],
        "HyperX Pulsefire Haste 2 Mini",
        Mouse,
        HyperxUniversal,
    ),
    device(
        0x0db0,
        &[0x9e22],
        "MSI VERSA 300 ELITE WIRELESS",
        Mouse,
        MsiMouse,
    ),
    device(
        0x0db0,
        &[0x0d3c, 0x0d3b],
        "MSI CLUTCH GM31 LIGHTWEIGHT WIRELESS",
        Mouse,
        MsiMouse,
    ),
    device(0x3710, &[0x5402], "Pulsar wireless mouse", Mouse, Pulsar),
    device(0x3710, &[0x5403], "Pulsar wireless mouse", Mouse, Pulsar),
    device(0x3710, &[0x3402], "Pulsar X2 V3", Mouse, Pulsar),
    device(0x3710, &[0x3406], "Pulsar X2 V3 eS", Mouse, Pulsar),
    device(
        0x3434,
        &[
            0xd048, 0xd049, 0xd050, 0xd051, 0xd052, 0xd053, 0xd054, 0xd055, 0xd056, 0xd060,
        ],
        "Keychron 8K mouse",
        Mouse,
        Keychron8k,
    ),
    device(0x38ee, &[0x000c], "Akko V9 Dash Pro", Mouse, Evision),
    device(0x38ee, &[0x000f], "Akko Dash V9 Ultra", Mouse, Evision),
    device(
        0x046a,
        &[0x00ea, 0x00e3],
        "CHERRY MX 3.0S Wireless",
        Keyboard,
        Evision,
    ),
    device(0x046a, &[0x01e4], "CHERRY PIXIU 75", Keyboard, Evision),
    device(
        0x1038,
        &[0x1644, 0x1646],
        "SteelSeries Apex Pro TKL Wireless Gen 3",
        Keyboard,
        Apex,
    ),
    device(0x1a2c, &[0xa034], "Attack Shark X98", Keyboard, Semico),
    device(0x1a2c, &[0xa036], "AJAZZ AK820 Max Plus", Keyboard, Semico),
    device(
        0x1a2c,
        &[0x8fff],
        "Semico wireless keyboard",
        Keyboard,
        Semico,
    ),
    device(0x19f5, &[0xa011], "NuPhy WH80", Keyboard, Nuphy),
];

fn model(vendor: u16, product: u16) -> Option<&'static Model> {
    MODELS
        .iter()
        .find(|row| row.vendor == vendor && row.products.contains(&product))
}

pub(super) fn known(vendor: u16, product: u16) -> bool {
    model(vendor, product).is_some() || (vendor == razer::VENDOR && razer::model(product).is_some())
}

pub(super) fn read(
    path: PCWSTR,
    meta: &Handle,
    vendor: u16,
    product: u16,
    interface: u8,
    caps: &HIDP_CAPS,
) -> Option<(String, u8, bool)> {
    if vendor == razer::VENDOR {
        if let Some(model) = razer::model(product) {
            if !model.matches(caps, interface) {
                return None;
            }
            let kind = if model.keyboard { Keyboard } else { Mouse };
            return Some((kind.label(model.name), model.read(meta)?, model.cable));
        }
    }

    let model = model(vendor, product)?;
    let protocol = model.protocol;
    if !protocol.matches(caps, interface) {
        return None;
    }
    let level = if protocol == Pulsar {
        pulsar(meta, caps.FeatureReportByteLength, model.is_cable(product))?
    } else {
        let handle = Handle::open(path, GENERIC_READ.0 | GENERIC_WRITE.0)?;
        protocol.read(&handle, caps, product, model.is_cable(product))?
    };
    let display = match protocol {
        Void => meta.product().filter(|name| {
            let name = name.to_ascii_lowercase();
            name.contains("void") || name.contains("hs70") || name.contains("hs80")
        }),
        Keychron8k => meta
            .product()
            .filter(|name| name.to_ascii_lowercase().contains("keychron")),
        _ => None,
    };
    Some((
        model.kind.label(display.as_deref().unwrap_or(model.name)),
        level,
        model.is_cable(product),
    ))
}

impl Model {
    fn is_cable(&self, product: u16) -> bool {
        matches!(
            (self.protocol, product),
            (RazerAudio, 0x056e | 0x0567 | 0x0587)
                | (HyperxUniversal, 0x0d97)
                | (MsiMouse, 0x0d3b)
                | (Pulsar, 0x3402 | 0x3406)
                | (Evision, 0x00e3)
                | (Apex, 0x1646)
                | (Semico, 0xa034 | 0xa036)
                | (Keychron8k | Nuphy, _)
        )
    }
}

impl Protocol {
    fn matches(self, caps: &HIDP_CAPS, interface: u8) -> bool {
        let (page, usage) = (caps.UsagePage, caps.Usage);
        let (input, output) = (caps.InputReportByteLength, caps.OutputReportByteLength);
        if self == Pulsar {
            return (page, usage) == (0xffff, 1)
                && (65..=128).contains(&caps.FeatureReportByteLength);
        }
        // Enough room to read the response and zero-pad the request. The
        // collection must also match its documented usage or report layout.
        if !(2..=128).contains(&input) || !(2..=128).contains(&output) {
            return false;
        }
        match self {
            ArctisSteps | Nova7Steps | Nova7 | Nova5 | GameBuds => {
                (page, usage) == (0xffc0, 1) && interface == 3 && input >= 7
            }
            Void => (page, usage) == (0xffc5, 1) && interface == 3 && input >= 5,
            CloudAlpha => page >= 0xff00 && (input, output) == (31, 31),
            CloudIiHp => (page, usage) == (0xff90, 0x0303) && output >= 52 && input >= 8,
            CloudIii => page >= 0xff00 && output >= 62 && input >= 5,
            CloudIiiS => (page, usage) == (0x01c0, 1) && (input, output) == (64, 64),
            HyperxUniversal => page >= 0xff00 && (input, output) == (64, 64),
            Inzone | InzoneBuds => page == 0xff04 && output >= 64 && input >= 19,
            Status5565 => (page, usage) == (0xff90, 1) && output >= 3 && input >= 4,
            RogHeadset => page == 0xff00 && output >= 64 && input >= 9,
            Moondrop => (page, usage) == (0x000c, 1) && output >= 4 && input >= 10,
            RazerAudio => {
                matches!(page, 0xff00 | 0xff14) && usage == 1 && (input, output) == (64, 64)
            }
            MsiMouse => {
                matches!((page, usage), (0xff0d, 0x00b0) | (0xff00, 1))
                    && interface == 1
                    && output >= 3
                    && input >= 16
            }
            Keychron8k => (page, usage) == (0xffc1, 1) && input >= 21 && output >= 21,
            Evision => (page, usage) == (0xff1c, 0x0092) && (input, output) == (64, 64),
            Apex => page == 0xffc0,
            Semico => (page, usage) == (0xff02, 2) && interface == 0 && (input, output) == (65, 65),
            Nuphy => (page, usage) == (1, 0) && interface == 1 && (input, output) == (65, 65),
            Pulsar => false,
        }
    }

    fn read(self, handle: &Handle, caps: &HIDP_CAPS, product: u16, cable: bool) -> Option<u8> {
        let deadline = Instant::now() + Duration::from_millis(1200);
        let ask = |request: &[u8], parse: &dyn Fn(&[u8]) -> Option<u8>| {
            let mut output = vec![0; usize::from(caps.OutputReportByteLength)];
            output.get_mut(..request.len())?.copy_from_slice(request);
            let _ = unsafe { HidD_FlushQueue(handle.0) };
            handle.query_until(&output, caps.InputReportByteLength, deadline, |raw| {
                parse(raw.strip_prefix(&[0]).unwrap_or(raw))
            })
        };
        let request: &[u8] = match self {
            ArctisSteps | Nova7Steps | Nova7 | Nova5 | GameBuds => &[0, 0xb0],
            Void => &[0xc9, 0x64],
            CloudAlpha => {
                if ask(&[0x21, 0xbb, 0x03], &|r| field(r, &[0x21, 0xbb, 0x03], 3))? == 1 {
                    return None;
                }
                &[0x21, 0xbb, 0x0b]
            }
            CloudIiHp => &[0x06, 0xff, 0xbb, 0x02],
            CloudIii => {
                if ask(&[0x66, 0x82], &|r| field(r, &[0x66, 0x82], 2))? != 1 {
                    return None;
                }
                &[0x66, 0x89]
            }
            CloudIiiS => {
                if ask(&[0x0c, 2, 3, 1, 0, 2], &|r| cloud_iii_s(r, 2))? != 2 {
                    return None;
                }
                &[0x0c, 2, 3, 1, 0, 6]
            }
            HyperxUniversal => {
                if !cable && ask(&[0x52, 1], &|r| field(r, &[0x53, 1], 2))? == 0 {
                    return None;
                }
                &[0x50, 2]
            }
            Inzone | InzoneBuds => &[2, 0x0c, 1, 0, 0xfc, 8, 0x96, 0xc3, 0x41, 4, 1, 2, 0, 0xa1],
            Status5565 => &[0x55, 0x65, 1],
            RogHeadset => &[0xcc, 0x12, 0x07],
            Moondrop => &[0x4b, 0x80, 0x27, 0],
            RazerAudio => {
                static NEXT: AtomicU8 = AtomicU8::new(0);
                let mut packet = [0; 64];
                packet[0] = 2;
                packet[2] = if product == 0x0565 || product == 0x056e {
                    0x60 | (NEXT.fetch_add(1, Ordering::Relaxed) & 0x1f)
                } else {
                    0x60
                };
                packet[6] = 4;
                packet[9] = if cable { 0 } else { 0x80 };
                packet[10] = 0x21;
                packet[62] = xor(&packet[..62]);
                return ask(&packet, &|r| razer_audio_reply(r, &packet)).filter(|n| *n <= 100);
            }
            MsiMouse => &[0, 0x0f, 0x20],
            Keychron8k => &[0xb3, 0x06],
            Evision => &[0x04, 0x72, 0, 0x1a, 0x03, 0, 0, 0x55],
            Apex if cable => &[0, 0x92],
            Apex => &[0, 0xd2],
            Semico => &[0, 0xaa, 0x55, 0xcc, 0x33, 0x0e],
            Nuphy => &[0, 0x55, 0x05, 0, 0x21, 1, 0x20, 0, 0],
            Pulsar => return None,
        };
        ask(request, &|r| self.parse(r, cable)).filter(|n| *n <= 100)
    }

    fn parse(self, r: &[u8], cable: bool) -> Option<u8> {
        let battery = match self {
            ArctisSteps if r.get(1)? != &1 => steps(field(r, &[0xb0], 2)?)?,
            Nova7Steps if r.get(3)? != &0 => steps(field(r, &[0xb0], 2)?)?,
            Nova7 if r.get(3)? != &0 => field(r, &[0xb0], 2)?,
            Nova5 if r.get(1)? != &2 => field(r, &[0xb0], 3)?,
            GameBuds => {
                if r.first() != Some(&0xb0) {
                    return None;
                }
                [(r.get(3)?, r.get(5)?), (r.get(4)?, r.get(6)?)]
                    .into_iter()
                    .filter_map(|(&state, &level)| (state == 3 && level <= 100).then_some(level))
                    .min()?
            }
            Void if *r.get(4)? != 0 => field(r, &[0x64], 2)? & 0x7f,
            CloudAlpha => field(r, &[0x21, 0xbb, 0x0b], 3)?,
            CloudIiHp => field(r, &[0x06, 0xff, 0xbb, 0x02], 7)?,
            CloudIii if (*r.get(2)? | *r.get(3)?) != 0 => field(r, &[0x66, 0x89], 4)?,
            CloudIiiS => cloud_iii_s(r, 6)?,
            HyperxUniversal if r.len() >= 4 => field(r, &[0x51, 2], 2)?,
            Inzone => inzone(r, 2)?[1],
            InzoneBuds => {
                let payload = inzone(r, 6)?;
                [payload[1], payload[3]]
                    .into_iter()
                    .filter(|n| *n <= 100)
                    .min()?
            }
            Status5565 if matches!(r.get(3)?, 2..=4) => field(r, &[0x55, 0x65], 2)?,
            RogHeadset if r.len() >= 9 && r[5..7] != [0xff, 0xaa] => {
                field(r, &[0xcc, 0x12, 0x07], 6)?
            }
            Moondrop if *r.get(3)? >= 6 && *r.get(8)? != 0 => field(r, &[0x4b, 0x80, 0x27], 9)?,
            MsiMouse => encoded_percent(field(r, &[0x0f, 0x20], 14)?)?,
            Keychron8k => encoded_percent(field(r, &[0xb4, 0x06], 20)?)?,
            Evision if r.get(3)? == &0x1a => {
                let percent = field(r, &[0x04], 8)?;
                (percent != 0 && r.len() >= 10).then_some(percent)?
            }
            Apex => {
                let command = if cable { 0x92 } else { 0xd2 };
                let step = (field(r, &[command], 1)? & 0x7f).checked_sub(1)?;
                step.checked_mul(5)?
            }
            Semico if matches!(r.get(6)?, 1..=3) => {
                let percent = field(r, &[0xaa, 0x55, 0xcc, 0x33, 0x0e], 5)?;
                (percent != 0).then_some(percent)?
            }
            Nuphy => {
                let report = r.get(..64)?;
                let checksum = report[4..]
                    .iter()
                    .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
                if report[..3] != [0xaa, 5, 0]
                    || report[3] != checksum
                    || report[4..8] != [1, 0x20, 0, 0]
                {
                    return None;
                }
                report[8] & 0x7f
            }
            _ => return None,
        };
        (battery <= 100).then_some(battery)
    }
}

fn field(report: &[u8], header: &[u8], at: usize) -> Option<u8> {
    report
        .starts_with(header)
        .then(|| report.get(at).copied())
        .flatten()
}

fn steps(value: u8) -> Option<u8> {
    (value <= 4).then(|| value * 25)
}

fn encoded_percent(value: u8) -> Option<u8> {
    let level = value & 0x7f;
    (level <= 100 && value != 0).then_some(level)
}

fn cloud_iii_s(reply: &[u8], command: u8) -> Option<u8> {
    if *reply.get(5)? == command {
        field(reply, &[0x0c], 6)
    } else {
        None
    }
}

fn inzone(reply: &[u8], size: usize) -> Option<&[u8]> {
    let payload = reply.get(13..13 + size)?;
    if !reply.starts_with(&[2])
        || usize::from(*reply.get(1)?) < 12 + size
        || reply.get(2..4)? != [4, 0xff]
        || reply.get(6..8)? != [0x96, 0xc3]
        || reply[8] >> 4 != 1
        || reply[9] != 4
        || !matches!(reply[10], 0x10 | 0xa0)
        || reply[11..13] != [2, 0]
    {
        return None;
    }
    Some(payload)
}

fn xor(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |acc, byte| acc ^ byte)
}

fn razer_audio_reply(r: &[u8], request: &[u8; 64]) -> Option<u8> {
    if r.len() < 64
        || r[..3] != [2, 2, request[2]]
        || r[10..12] != [0x21, 1]
        || !(r[9] == request[9] || (request[9] == 0 && r[9] == 0x80))
        || !(r[62] == xor(&r[1..62]) || r[62] == xor(&r[..62]))
        || r[12] == 0
        || r[6].checked_sub(4) != Some(r[12])
    {
        return None;
    }
    Some(r[13])
}

fn pulsar(handle: &Handle, feature_len: u16, cable: bool) -> Option<u8> {
    let mut request = vec![0; usize::from(feature_len)];
    request[2..5].copy_from_slice(&[0x08, 0x81, 0x01]);
    request[63..65].copy_from_slice(&0x008au16.to_le_bytes());
    handle.set_feature(&request)?;
    for _ in 0..6 {
        std::thread::sleep(Duration::from_millis(50));
        let reply = handle.feature(0, request.len())?;
        if reply.get(1..5) == Some(&[1, 8, 0x81, 1]) {
            let level = reply[7];
            return (level <= 100 && (level != 0 || cable)).then_some(level);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_ids_are_unique_and_require_the_correct_collections() {
        let mut ids = HashSet::new();
        for row in MODELS {
            for pid in row.products {
                assert!(ids.insert((row.vendor, pid)));
                assert!(known(row.vendor, *pid));
                assert!(row.vendor != razer::VENDOR || razer::model(*pid).is_none());
            }
        }
        let mut caps = HIDP_CAPS {
            UsagePage: 0xffc0,
            Usage: 1,
            InputReportByteLength: 64,
            OutputReportByteLength: 64,
            ..Default::default()
        };
        assert!(Nova7.matches(&caps, 3));
        assert!(!Nova7.matches(&caps, 2));
        caps.UsagePage = 0xffc1;
        assert!(!Nova7.matches(&caps, 3));
        assert!(model(0x1038, 0xffff).is_none());
    }

    #[test]
    fn wire_formats_distinguish_levels_and_ignore_other_input_reports() {
        for (protocol, raw, expected) in [
            (ArctisSteps, &[0xb0, 0, 3, 0, 0][..], Some(75)),
            (ArctisSteps, &[0xb0, 1, 3, 0, 0], None),
            (Nova7Steps, &[0xb0, 0, 6, 1, 0], None),
            (Nova7, &[0xb0, 0, 0, 1, 0], Some(0)),
            (Nova7, &[0xb0, 0, 75, 0, 0], None),
            (Nova5, &[0xb0, 0, 0, 45, 0], Some(45)),
            (GameBuds, &[0xb0, 0, 0, 3, 2, 70, 0], Some(70)),
            (GameBuds, &[0xb0, 0, 0, 3, 3, 70, 36], Some(36)),
            (Void, &[0x64, 0, 0xdb, 0, 4], Some(91)),
            (Void, &[0x64, 0, 100, 0, 0], None),
            (CloudAlpha, &[0x21, 0xbb, 0x23, 70], None),
            (CloudAlpha, &[0x21, 0xbb, 0x0b, 70], Some(70)),
            (CloudIiHp, &[0x06, 0xff, 0xbb, 2, 0, 0, 0, 70], Some(70)),
            (CloudIii, &[0x66, 0x89, 0, 0, 100], None),
            (CloudIii, &[0x66, 0x89, 0, 1, 65], Some(65)),
            (CloudIiiS, &[0x0c, 0, 0, 0, 0, 2, 2], None),
            (CloudIiiS, &[0x0c, 0, 0, 0, 0, 6, 81], Some(81)),
            (HyperxUniversal, &[0x51, 2, 85, 1], Some(85)),
            (HyperxUniversal, &[0x53, 1, 85, 1], None),
            (Status5565, &[0x55, 0x65, 51, 3], Some(51)),
            (Status5565, &[0x55, 0x65, 51, 0x1a], None),
            (RogHeadset, &[0xcc, 0x12, 7, 0, 0, 0, 59, 0, 0], Some(59)),
            (RogHeadset, &[0xcc, 0xff, 0xaa, 0, 0, 0, 100, 0, 0], None),
            (
                Moondrop,
                &[0x4b, 0x80, 0x27, 6, 0, 0, 0, 0, 1, 75],
                Some(75),
            ),
            (Evision, &[4, 0, 0, 0x1a, 0, 0, 0, 0, 37, 1], Some(37)),
            (Apex, &[0xd2, 0x8b], Some(50)),
            (Apex, &[0x92, 0x8b], None),
            (Semico, &[0xaa, 0x55, 0xcc, 0x33, 0x0e, 87, 0], None),
            (Semico, &[0xaa, 0x55, 0xcc, 0x33, 0x0e, 87, 2], Some(87)),
        ] {
            assert_eq!(protocol.parse(raw, false), expected, "{protocol:?}");
            assert_eq!(protocol.parse(&[], false), None, "{protocol:?}");
        }
        assert_eq!(Apex.parse(&[0x92, 0x8b], true), Some(50));
        assert_eq!(encoded_percent(0xcd), Some(77));
        assert_eq!(encoded_percent(0xff), None);
    }

    #[test]
    fn usb_headsets_validate_route_transaction_and_response_length() {
        let r = [2, 14, 4, 0xff, 0, 0, 0x96, 0xc3, 0x11, 4, 0x10, 2, 0, 0, 71];
        assert_eq!(Inzone.parse(&r, false), Some(71));
        for n in 0..r.len() {
            assert_eq!(Inzone.parse(&r[..n], false), None);
        }
        let mut packet = [0; 64];
        packet[2] = 0x63;
        packet[9] = 0x80;
        let mut answer = packet;
        answer[..3].copy_from_slice(&[2, 2, 0x63]);
        answer[6] = 5;
        answer[10..14].copy_from_slice(&[0x21, 1, 1, 70]);
        answer[62] = xor(&answer[..62]);
        assert_eq!(razer_audio_reply(&answer, &packet), Some(70));
        answer[13] ^= 1;
        assert_eq!(razer_audio_reply(&answer, &packet), None);
    }

    #[test]
    fn nuphy_reply_checks_the_report_sum_and_offset() {
        let mut reply = [0; 64];
        reply[..9].copy_from_slice(&[0xaa, 5, 0, 5, 1, 0x20, 0, 0, 0xe4]);
        assert_eq!(Nuphy.parse(&reply, true), Some(100));
        reply[3] = 4;
        assert_eq!(Nuphy.parse(&reply, true), None);
        reply[5] = 0x21;
        reply[3] = 6;
        assert_eq!(Nuphy.parse(&reply, true), None);
    }
}
