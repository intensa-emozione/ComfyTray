#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Nvidia,
    Wddm(WindowsGpu),
    Hwinfo(crate::hwinfo::Chip),
    Sensor(u64),
}

// A single row keeps the chart in place when a driver omits fan telemetry.
// For boards with several fans, display the highest current tachometer reading.
pub fn load_and_fan(load: Option<u32>, rpm: Option<u32>) -> Option<String> {
    match (load, rpm) {
        (Some(load), Some(rpm)) => Some(format!("Загрузка: {load}% · Вентилятор: {rpm} об/мин")),
        (Some(load), None) => Some(format!("Загрузка: {load}%")),
        (None, Some(rpm)) => Some(format!("Вентилятор: {rpm} об/мин")),
        (None, None) => None,
    }
}

impl Source {
    pub fn details(self) -> String {
        match self {
            Self::Nvidia => crate::details::gpu(),
            Self::Wddm(sample) => sample.details(),
            Self::Hwinfo(chip) => chip.details(),
            Self::Sensor(bits) => {
                // Hardware.cs: load + 1, MHz, tenths of W, used and total in 2 MiB.
                let mut lines = Vec::new();
                let load = bits & 127;
                let mhz = (bits >> 7) & 8191;
                let power = (bits >> 20) & 16383;
                let used = ((bits >> 34) & 32767) * 2;
                let total = (bits >> 49) * 2;
                if (1..=101).contains(&load) {
                    lines.push(format!("Загрузка: {}%", load - 1));
                }
                if mhz > 0 {
                    lines.push(format!("Частота GPU: {mhz} МГц"));
                }
                if power > 0 {
                    lines.push(format!("Мощность GPU: {},{} Вт", power / 10, power % 10));
                }
                if total > 0 && used <= total {
                    lines.push(format!("Видеопамять: {used} из {total} МиБ"));
                }
                lines.join("\n")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindowsGpu {
    pub luid: [u32; 2],
    engine_mhz: u64,
    memory_mhz: u64,
    rpm: u32,
}

impl WindowsGpu {
    fn details(self) -> String {
        let mut lines = Vec::new();
        if (1..=12000).contains(&self.engine_mhz) {
            lines.push(format!("Частота GPU: {} МГц", self.engine_mhz));
        }
        if (1..=32000).contains(&self.memory_mhz) {
            lines.push(format!("Частота видеопамяти: {} МГц", self.memory_mhz));
        }
        if (1..=30000).contains(&self.rpm) {
            lines.push(format!("Вентилятор: {} об/мин", self.rpm));
        }
        lines.join("\n")
    }
}

// Windows SDK d3dkmthk.h. The WDDM performance query does not require
// an elevated process. Drivers may return zero for unsupported fields.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Adapter {
    handle: u32,
    luid: [u32; 2],
    sources: u32,
    precise: i32,
}
#[repr(C)]
struct Enumeration {
    count: u32,
    adapters: *mut Adapter,
}
#[repr(C)]
struct Query {
    handle: u32,
    kind: u32,
    data: *mut std::ffi::c_void,
    size: u32,
}
#[repr(C)]
#[derive(Default)]
struct PerfData {
    index: u32,
    clocks_and_bandwidth: [u64; 5],
    rpm: u32,
    power: u32,
    temperature: u32,
    power_override: u8,
}
#[repr(C)]
#[derive(Default)]
struct NodePerfData {
    ordinal: u32,
    index: u32,
    frequency: u64,
    max_frequencies: [u64; 2],
    voltage: [u32; 3],
    latency: u64,
}

fn query<T>(handle: u32, kind: u32, data: &mut T) -> bool {
    let request = Query {
        handle,
        kind,
        data: std::ptr::from_mut(data).cast(),
        size: std::mem::size_of::<T>() as u32,
    };
    unsafe { D3DKMTQueryAdapterInfo(&request) >= 0 }
}
#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTEnumAdapters2(list: *mut Enumeration) -> i32;
    fn D3DKMTQueryAdapterInfo(query: *const Query) -> i32;
    fn D3DKMTCloseAdapter(handle: *const u32) -> i32;
}

fn wddm() -> Option<(i32, Source)> {
    let mut adapters = [Adapter::default(); 32];
    let mut list = Enumeration {
        count: adapters.len() as u32,
        adapters: adapters.as_mut_ptr(),
    };
    if unsafe { D3DKMTEnumAdapters2(&mut list) } < 0 {
        return None;
    }
    let mut best = None;
    for adapter in adapters.iter().take(list.count as usize) {
        if adapter.handle == 0 {
            continue;
        }
        let mut data = PerfData::default();
        if query(adapter.handle, 62, &mut data) && (10..=1250).contains(&data.temperature) {
            let temp = ((data.temperature + 5) / 10) as i32;
            // ADAPTERPERFDATA contains memory clocks. Engine clocks are per
            // node, and Power is a percentage of TDP, never a watt reading.
            if best.is_none_or(|(t, _)| temp > t) {
                let mut node = NodePerfData::default();
                let engine_mhz = if query(adapter.handle, 61, &mut node) {
                    node.frequency / 1_000_000
                } else {
                    0
                };
                best = Some((
                    temp,
                    Source::Wddm(WindowsGpu {
                        luid: adapter.luid,
                        engine_mhz,
                        memory_mhz: data.clocks_and_bandwidth[0] / 1_000_000,
                        rpm: data.rpm,
                    }),
                ));
            }
        }
        unsafe {
            D3DKMTCloseAdapter(&adapter.handle);
        }
    }
    best
}

pub fn temperature(allow_wddm: bool) -> Option<(i32, Source)> {
    if let Some(t) = crate::details::nvidia_temperature() {
        return Some((t, Source::Nvidia));
    }
    if allow_wddm { wddm() } else { None }
}

#[test]
fn sensor_fields_are_separate_and_old_helpers_have_no_details() {
    assert!(Source::Sensor(0).details().is_empty());
    let data =
        Source::Sensor(68 | (1234 << 7) | (785 << 20) | (512 << 34) | (4096 << 49)).details();
    for expected in ["67%", "1234 МГц", "78,5 Вт", "1024 из 8192 МиБ"] {
        assert!(data.contains(expected));
    }
}

#[test]
fn memory_is_not_an_engine_clock_and_no_watts_are_inferred() {
    let mut sample = WindowsGpu {
        memory_mhz: 1750,
        rpm: 2130,
        ..Default::default()
    };
    assert_eq!(
        sample.details(),
        "Частота видеопамяти: 1750 МГц\nВентилятор: 2130 об/мин"
    );
    sample.engine_mhz = 2210;
    assert!(sample.details().starts_with("Частота GPU: 2210 МГц"));
    assert!(WindowsGpu::default().details().is_empty());
}

#[test]
fn wddm_abi() {
    assert_eq!(std::mem::size_of::<Adapter>(), 20);
    assert_eq!(std::mem::size_of::<PerfData>(), 64);
    assert_eq!(std::mem::offset_of!(PerfData, temperature), 56);
    assert_eq!(std::mem::size_of::<Query>(), 24);
    assert_eq!(std::mem::size_of::<NodePerfData>(), 56);
    assert_eq!(std::mem::offset_of!(NodePerfData, frequency), 8);
    eprintln!("WDDM: {:?}", wddm());
}
