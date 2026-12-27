//! Optional fallback for already running HWiNFO Sensors (hwisenssm2.h).
//! Use the local read-only mapping, never start or configure the publisher.
use std::time::{SystemTime, UNIX_EPOCH};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::{
            Memory::*,
            Threading::{
                OpenMutexW, ReleaseMutex, WaitForSingleObject, MUTEX_MODIFY_STATE,
                SYNCHRONIZATION_SYNCHRONIZE,
            },
        },
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Chip {
    pub id: [u32; 2],
    pub degrees: i32,
    pub deciwatts: Option<i32>,
    pub mhz: Option<i32>,
    pub load: Option<i32>,
    pub fan_rpm: Option<u32>,
}

impl Chip {
    pub fn details(self) -> String {
        let mut lines = vec!["HWiNFO".to_owned()];
        lines.extend(crate::gpu::load_and_fan(
            self.load.map(|v| v as u32),
            self.fan_rpm,
        ));
        if let Some(v) = self.mhz {
            lines.push(format!("Частота GPU: {v} МГц"));
        }
        if let Some(v) = self.deciwatts {
            lines.push(format!("Мощность GPU: {},{} Вт", v / 10, v % 10));
        }
        lines.join("\n")
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Snapshot {
    pub cpu: Option<Chip>,
    pub gpu: Option<Chip>,
    pub timestamp: u64,
}

const HEADER: usize = 44;
const MAX_BYTES: usize = 8 * 1024 * 1024;
fn number(bytes: &[u8], offset: usize) -> u32 {
    // Callers establish the minimum header or record size before reading.
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}
fn field(bytes: &[u8]) -> &[u8] {
    bytes.split(|&v| v == 0).next().unwrap_or_default()
}

fn cpu_temperature(label: &[u8]) -> bool {
    const EXCLUDE: &[&[u8]] = &[
        b"distance",
        b"tjmax",
        b"tj max",
        b"limit",
        b"margin",
        b"offset",
        b"critical",
        b"threshold",
        b"vrm",
        b"vr ",
        b"mosfet",
        b"dimm",
    ];
    !label.is_empty()
        && !EXCLUDE.iter().any(|key| {
            label
                .windows(key.len())
                .any(|part| part.eq_ignore_ascii_case(key))
        })
}

fn timestamp(data: &[u8], now: u64) -> Option<u64> {
    if data.len() < HEADER
        || data.len() > MAX_BYTES
        || !matches!(&data[..4], b"HWiS" | b"SiWH")
        || !matches!(number(data, 4), 1 | 2)
    {
        return None;
    }
    let timestamp = u64::from_le_bytes(data[12..20].try_into().ok()?);
    (now.checked_sub(timestamp)? < 10).then_some(timestamp)
}

fn parse(data: &[u8], now: u64) -> Option<Snapshot> {
    let timestamp = timestamp(data, now)?;
    // Both layouts retain the same ANSI fields and append optional strings.
    let section = |offset, minimum, max_count| {
        let start = number(data, offset) as usize;
        let stride = number(data, offset + 4) as usize;
        let count = number(data, offset + 8) as usize;
        if start < HEADER || stride < minimum || count > max_count {
            return None;
        }
        let end = start.checked_add(stride.checked_mul(count)?)?;
        Some((data.get(start..end)?, stride, end))
    };
    let (sensors, ss, end) = section(20, 264, 1024)?;
    let (readings, rs, _) = section(32, 316, 16384)?;
    if end > number(data, 32) as usize {
        return None;
    }
    let mut groups = Vec::with_capacity(sensors.len() / ss);
    for row in sensors.chunks_exact(ss) {
        let name = field(&row[8..136]);
        let cpu = name.starts_with(b"CPU [#");
        let gpu = name.starts_with(b"GPU [#");
        let chip = Chip {
            id: [number(row, 0), number(row, 4)],
            ..Default::default()
        };
        groups.push((cpu, gpu, chip, 0));
    }
    for row in readings.chunks_exact(rs) {
        let Some((cpu, gpu, chip, rank)) = groups.get_mut(number(row, 4) as usize) else {
            continue;
        };
        if !*cpu && !*gpu {
            continue;
        }
        let v = f64::from_le_bytes(row[284..292].try_into().ok()?);
        if !v.is_finite() {
            continue;
        }
        let unit = field(&row[268..284]);
        let label = field(&row[12..140]);
        match (number(row, 0), *cpu, label) {
            (1, _, _) if unit.ends_with(b"C") && (1.0..=125.0).contains(&v) => {
                let priority = match (*cpu, label) {
                    (true, name) if cpu_temperature(name) => v.round() as i32,
                    (false, b"GPU Temperature" | b"GPU Core Temperature") => 3,
                    (false, b"GPU Hot Spot Temperature") => 1,
                    _ => continue,
                };
                if priority > *rank {
                    chip.degrees = v.round() as i32;
                    *rank = priority;
                }
            }
            // SENSOR_TYPE_FAN = 3 in hwisenssm2.h. Type 4 is current.
            (3, false, name)
                if name.starts_with(b"GPU Fan")
                    && unit.eq_ignore_ascii_case(b"RPM")
                    && (0.0..=30_000.0).contains(&v) =>
            {
                chip.fan_rpm = chip.fan_rpm.max(Some(v.round() as u32));
            }
            (5, true, b"CPU Package Power")
            | (5, false, b"GPU Power" | b"GPU Package Power" | b"GPU Total Board Power")
                if unit == b"W" && (0.05..=1000.0).contains(&v) =>
            {
                chip.deciwatts = Some((10.0 * v).round() as i32)
            }
            (6, false, b"GPU Clock") if unit == b"MHz" && (1.0..=12000.0).contains(&v) => {
                chip.mhz = Some(v.round() as i32)
            }
            (7, false, b"GPU Core Load" | b"GPU Utilization")
                if unit == b"%" && (0.0..=100.0).contains(&v) =>
            {
                chip.load = Some(v.round() as i32)
            }
            _ => {}
        }
    }
    // Never combine values from different sensor groups. Prefer a core reading
    // to a hot spot; keep the first matching device stable across polls.
    let best = |cpu| {
        groups
            .iter()
            .filter(|g| g.0 == cpu && g.3 > 0)
            // An intermittent power counter must not switch the selected GPU.
            .max_by_key(|g| {
                (
                    g.3,
                    cpu && g.2.deciwatts.is_some(),
                    std::cmp::Reverse(g.2.id),
                )
            })
            .map(|g| g.2)
    };
    Some(Snapshot {
        cpu: best(true),
        gpu: best(false),
        timestamp,
    })
}

unsafe fn copy_view(view: MEMORY_MAPPED_VIEW_ADDRESS, previous: Option<u64>) -> Option<Vec<u8>> {
    let mut info = MEMORY_BASIC_INFORMATION::default();
    if VirtualQuery(Some(view.Value), &mut info, std::mem::size_of_val(&info)) == 0
        || info.State != MEM_COMMIT
        || info.BaseAddress != view.Value
        || info.RegionSize < HEADER
    {
        return None;
    }
    let ptr = view.Value.cast::<u8>();
    let mut header = [0; HEADER];
    std::ptr::copy_nonoverlapping(ptr, header.as_mut_ptr(), HEADER);
    // Inspect just the header before copying a potentially multi-MiB snapshot
    // while holding the publisher's mutex.
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    if Some(timestamp(&header, now)?) == previous {
        return None;
    }
    let len = (number(&header, 32) as usize)
        .checked_add((number(&header, 36) as usize).checked_mul(number(&header, 40) as usize)?)?;
    if !(HEADER..=info.RegionSize.min(MAX_BYTES)).contains(&len) {
        return None;
    }
    let mut bytes = vec![0; len];
    std::ptr::copy_nonoverlapping(ptr, bytes.as_mut_ptr(), len);
    Some(bytes)
}

fn read_mapping(mapping: PCWSTR, mutex: PCWSTR, previous: Option<u64>) -> Option<Snapshot> {
    let bytes = unsafe {
        let file = OpenFileMappingW(FILE_MAP_READ.0, false, mapping).ok()?;
        let view = MapViewOfFile(file, FILE_MAP_READ, 0, 0, 0);
        let _ = CloseHandle(file);
        if view.Value.is_null() {
            return None;
        }
        let mut bytes = None;
        if let Ok(lock) = OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
            false,
            mutex,
        ) {
            let status = WaitForSingleObject(lock, 10);
            if status == WAIT_OBJECT_0 || status == WAIT_ABANDONED {
                if status == WAIT_OBJECT_0 {
                    bytes = copy_view(view, previous);
                }
                let _ = ReleaseMutex(lock);
            }
            let _ = CloseHandle(lock);
        }
        let _ = UnmapViewOfFile(view);
        bytes?
    };
    parse(
        &bytes,
        SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs(),
    )
}

pub fn read(previous: Option<u64>) -> Option<Snapshot> {
    read_mapping(
        w!("Global\\HWiNFO_SENS_SM2"),
        w!("Global\\HWiNFO_SM2_MUTEX"),
        previous,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(version: u32) -> Vec<u8> {
        let (ss, rs) = if version == 1 { (264, 316) } else { (392, 460) };
        let start = 48 + 3 * ss;
        let mut b = vec![0; start + rs * 8];
        for (i, n) in [
            0x53695748,
            version,
            1,
            100,
            0,
            48,
            ss as u32,
            3,
            start as u32,
            rs as u32,
            8,
        ]
        .into_iter()
        .enumerate()
        {
            b[i * 4..i * 4 + 4].copy_from_slice(&n.to_le_bytes());
        }
        for (i, name) in ["CPU [#0]: Example", "GPU [#0]: Example", "GPU [#1]: Other"]
            .into_iter()
            .enumerate()
        {
            b[48 + i * ss] = i as u8;
            b[56 + i * ss..56 + i * ss + name.len()].copy_from_slice(name.as_bytes());
        }
        for (i, (kind, idx, name, unit, v)) in [
            (1, 0, "CPU Package", "C", 61.8f64),
            (5, 0, "CPU Package Power", "W", 31.6),
            (1, 1, "GPU Temperature", "C", 48.2),
            (1, 1, "GPU Hot Spot Temperature", "C", 90.0),
            (5, 2, "GPU Power", "W", 303.0),
            (6, 1, "GPU Clock", "MHz", 1350.0),
            (7, 1, "GPU Core Load", "%", 0.0),
            (5, 1, "GPU Power", "%", 66.0),
        ]
        .into_iter()
        .enumerate()
        {
            let row = &mut b[start + i * rs..][..rs];
            row[0] = kind;
            row[4] = idx;
            row[12..12 + name.len()].copy_from_slice(name.as_bytes());
            row[268..268 + unit.len()].copy_from_slice(unit.as_bytes());
            row[284..292].copy_from_slice(&v.to_le_bytes());
        }
        b
    }
    #[test]
    fn reads_a_private_windows_mapping_and_requires_its_mutex() {
        use windows::Win32::{Foundation::INVALID_HANDLE_VALUE, System::Threading::CreateMutexW};
        let mut data = fixture(2);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        data[12..20].copy_from_slice(&now.to_le_bytes());
        let suffix = format!("{}-{now}", std::process::id());
        let name = crate::wide(&format!("Local\\ComfyTray.Mock.{suffix}"));
        let lock = crate::wide(&format!("Local\\ComfyTray.Lock.{suffix}"));
        let (mapping, mutex) = (PCWSTR(name.as_ptr()), PCWSTR(lock.as_ptr()));
        unsafe {
            let file = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                data.len() as u32,
                mapping,
            )
            .unwrap();
            let view = MapViewOfFile(file, FILE_MAP_WRITE, 0, 0, data.len());
            assert!(!view.Value.is_null());
            std::ptr::copy_nonoverlapping(data.as_ptr(), view.Value.cast::<u8>(), data.len());
            UnmapViewOfFile(view).unwrap();
            assert!(read_mapping(mapping, mutex, None).is_none());
            let guard = CreateMutexW(None, false, mutex).unwrap();
            let snapshot = read_mapping(mapping, mutex, None).unwrap();
            assert!(read_mapping(mapping, mutex, Some(snapshot.timestamp)).is_none());
            assert!(read_mapping(mapping, mutex, Some(snapshot.timestamp - 1)).is_some());
            CloseHandle(guard).unwrap();
            CloseHandle(file).unwrap();
            assert_eq!(snapshot.cpu.unwrap().degrees, 62);
            assert_eq!(snapshot.gpu.unwrap().mhz, Some(1350));
            assert!(read_mapping(mapping, mutex, None).is_none());
        }
    }

    #[test]
    fn current_cpu_max_across_groups_excludes_limits_and_margins() {
        for version in [1, 2] {
            let mut b = fixture(version);
            let start = number(&b, 32) as usize;
            let rs = number(&b, 36) as usize;
            let ss = number(&b, 24) as usize;
            b[56 + 2 * ss..59 + 2 * ss].copy_from_slice(b"CPU");
            let row = &mut b[start + 3 * rs..][..rs];
            row[4] = 0;
            row[12..140].fill(0);
            row[12..19].copy_from_slice(b"Core #2");
            assert_eq!(parse(&b, 101).unwrap().cpu.unwrap().degrees, 90);
            b[start + 3 * rs + 4] = 2;
            assert_eq!(parse(&b, 101).unwrap().cpu.unwrap().degrees, 90);
            for name in [
                "Core Distance to TjMAX",
                "CPU Thermal Limit",
                "VRM",
                "Margin",
            ] {
                let row = &mut b[start + 3 * rs..][..rs];
                row[12..140].fill(0);
                row[12..12 + name.len()].copy_from_slice(name.as_bytes());
                assert_eq!(parse(&b, 101).unwrap().cpu.unwrap().degrees, 62);
            }
        }
    }

    #[test]
    fn gpu_fan_uses_rpm_from_the_selected_adapter_only() {
        for version in [1, 2] {
            let mut b = fixture(version);
            let rs = number(&b, 36) as usize;
            let fan = number(&b, 32) as usize + 7 * rs;
            for (device, unit, value, expected) in [
                (1, "RPM", 1523.0f64, Some(1523)),
                (1, "rpm", 0.0, Some(0)),
                (1, "%", 84.0, None),
                (1, "RPM", -1.0, None),
                (2, "RPM", 1900.0, None),
            ] {
                let row = &mut b[fan..][..rs];
                row.fill(0);
                row[0] = 3;
                row[4] = device;
                row[12..22].copy_from_slice(b"GPU Fan #1");
                row[268..268 + unit.len()].copy_from_slice(unit.as_bytes());
                row[284..292].copy_from_slice(&value.to_le_bytes());
                let chip = parse(&b, 101).unwrap().gpu.unwrap();
                assert_eq!(chip.fan_rpm, expected);
                assert_eq!(chip.details().contains("об/мин"), expected.is_some());
                b[fan] = 4;
                assert_eq!(parse(&b, 101).unwrap().gpu.unwrap().fan_rpm, None);
            }
        }
    }

    #[test]
    fn unavailable_power_does_not_change_gpu_identity() {
        let mut b = fixture(2);
        let start = number(&b, 32) as usize;
        let rs = number(&b, 36) as usize;
        // GPU #1 has a power reading, GPU #0 does not. Both have a core reading.
        b.copy_within(start + 2 * rs..start + 3 * rs, start + 3 * rs);
        b[start + 3 * rs + 4] = 2;
        let before = parse(&b, 101).unwrap().gpu.unwrap();
        b[start + 4 * rs] = 0;
        let after = parse(&b, 101).unwrap().gpu.unwrap();
        assert_eq!(before.id, [1, 0]);
        assert_eq!(before, after);
    }

    #[test]
    fn layouts_keep_gpu_and_cpu_readings_separate() {
        for v in [1, 2] {
            let b = fixture(v);
            let s = parse(&b, 101).unwrap();
            let cpu = s.cpu.unwrap();
            let gpu = s.gpu.unwrap();
            assert_eq!((cpu.degrees, cpu.deciwatts), (62, Some(316)));
            assert_eq!(
                (gpu.degrees, gpu.deciwatts, gpu.load, gpu.mhz),
                (48, None, Some(0), Some(1350))
            );
        }
    }
    #[test]
    fn rejects_stale_partial_or_out_of_range_data() {
        let mut b = fixture(2);
        for n in 0..b.len() {
            assert!(parse(&b[..n], 101).is_none());
        }
        assert!(parse(&b, 110).is_none());
        assert!(parse(&b, 99).is_none());
        let r = number(&b, 32) as usize;
        b[r + 284..r + 292].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(parse(&b, 101).unwrap().cpu.is_none());
        for i in [20, 24, 28, 32, 36, 40] {
            let mut bad = b.clone();
            bad[i..i + 4].fill(255);
            assert!(parse(&bad, 101).is_none());
        }
        b[..4].copy_from_slice(b"DEAD");
        assert!(parse(&b, 101).is_none());
    }
}
