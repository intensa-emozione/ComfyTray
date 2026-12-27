use std::mem::{size_of_val, transmute};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{s, w};
use windows::Win32::{
    Foundation::{FreeLibrary, FILETIME, HANDLE, NO_ERROR},
    NetworkManagement::{IpHelper::MIB_IF_ROW2, Ndis::IfOperStatusUp},
    System::{
        LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        Performance::{
            PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterValue,
            PdhOpenQueryW, PDH_FMT, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
        },
        Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ},
        Threading::GetSystemTimes,
    },
};

fn text(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_owned()
}

// Discard the baseline after the pointer has left the icon for several seconds.
struct Samples<T>(Mutex<Option<(Instant, T)>>);

impl<T> Samples<T> {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    fn update(&self, value: T) -> Option<(T, f64)> {
        let mut last = self.0.lock().ok()?;
        let now = Instant::now();
        let (then, old) = last.replace((now, value))?;
        let dt = now.duration_since(then);
        (!dt.is_zero() && dt <= Duration::from_secs(3)).then_some((old, dt.as_secs_f64()))
    }
}

fn usage((idle, total): (u64, u64), (old_idle, old_total): (u64, u64)) -> Option<f64> {
    let elapsed = total.checked_sub(old_total)?;
    let busy = elapsed.checked_sub(idle.checked_sub(old_idle)?)?;
    (elapsed > 0).then(|| 100.0 * busy as f64 / elapsed as f64)
}

fn cpu_usage() -> Option<f64> {
    static TIMES: Samples<(u64, u64)> = Samples::new();
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()? };
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // Kernel time already includes idle time.
    let current = (ticks(idle), ticks(kernel) + ticks(user));
    usage(current, TIMES.update(current)?.0)
}

struct ClockQuery {
    query: isize,
    performance: isize,
    base: isize,
    previous: Option<Instant>,
}

impl Drop for ClockQuery {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

fn ghz(base_mhz: f64, percent: f64) -> Option<f64> {
    let value = base_mhz * percent / 100_000.0;
    (0.01..=12.0).contains(&value).then_some(value)
}

impl ClockQuery {
    unsafe fn open() -> Option<Self> {
        let mut query = 0;
        if PdhOpenQueryW(None, 0, &mut query) != 0 {
            return None;
        }
        let mut q = Self {
            query,
            performance: 0,
            base: 0,
            previous: None,
        };
        if PdhAddEnglishCounterW(
            query,
            w!("\\Processor Information(_Total)\\% Processor Performance"),
            0,
            &mut q.performance,
        ) != 0
            || PdhAddEnglishCounterW(
                query,
                w!("\\Processor Information(_Total)\\Processor Frequency"),
                0,
                &mut q.base,
            ) != 0
        {
            return None;
        }
        Some(q)
    }

    unsafe fn read(counter: isize) -> Option<f64> {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        // PDH_FMT_NOCAP100: active cores can boost above nominal speed.
        if PdhGetFormattedCounterValue(
            counter,
            PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000),
            None,
            &mut value,
        ) != 0
            || value.CStatus > 1
        {
            return None;
        }
        Some(value.Anonymous.doubleValue)
    }

    unsafe fn sample(&mut self) -> Option<f64> {
        if PdhCollectQueryData(self.query) != 0 {
            self.previous = None;
            return None;
        }
        let interval = self.previous.replace(Instant::now())?.elapsed();
        if interval < Duration::from_millis(200) || interval > Duration::from_secs(2) {
            return None;
        }
        ghz(Self::read(self.base)?, Self::read(self.performance)?)
    }
}

fn clock_speed() -> Option<f64> {
    thread_local! {
        static SPEED: std::cell::RefCell<Option<ClockQuery>> = std::cell::RefCell::new(unsafe {ClockQuery::open()});
    }
    SPEED.with(|q| unsafe { q.borrow_mut().as_mut()?.sample() })
}

// A fallback for systems where the performance counters are disabled.
// CurrentMhz is the OS-reported P-state; it need not reflect boost.
fn windows_mhz() -> Option<u32> {
    use windows::Win32::System::{
        Power::*,
        SystemInformation::{GetSystemInfo, SYSTEM_INFO},
    };
    let mut info = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut info) };
    if !(1..=1024).contains(&info.dwNumberOfProcessors) {
        return None;
    }
    let mut cores =
        vec![PROCESSOR_POWER_INFORMATION::default(); info.dwNumberOfProcessors as usize];
    unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            None,
            0,
            Some(cores.as_mut_ptr().cast()),
            size_of_val(&cores[..]) as u32,
        )
        .ok()
        .ok()?;
    }
    let mut sum = 0;
    for (i, c) in cores.iter().enumerate() {
        if c.Number as usize != i || !(1..=12000).contains(&c.CurrentMhz) {
            return None;
        }
        sum += c.CurrentMhz;
    }
    Some(sum / info.dwNumberOfProcessors)
}

pub fn cpu() -> String {
    static INFO: OnceLock<String> = OnceLock::new();
    let name = INFO.get_or_init(|| unsafe {
        let key = w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0");
        let mut buf = [0u16; 256];
        let mut len = size_of_val(&buf) as u32;
        if RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        ) == NO_ERROR
        {
            text(&buf)
        } else {
            String::new()
        }
    });
    let mut lines = Vec::new();
    if !name.is_empty() {
        lines.push(name.clone());
    }
    if let Some(load) = cpu_usage() {
        lines.push(format!("Загрузка: {load:.0}%"));
    }
    if let Some(speed) = clock_speed() {
        lines.push(format!("Средняя частота активных ядер: {speed:.2} ГГц").replace('.', ","));
    } else if let Some(mhz) = windows_mhz() {
        lines.push(format!("Частота по данным Windows: {mhz} МГц"));
    }
    lines.join("\n")
}

type Device = *mut std::ffi::c_void;
type Init = unsafe extern "C" fn() -> i32;
type Handle = unsafe extern "C" fn(u32, *mut Device) -> i32;
type Name = unsafe extern "C" fn(Device, *mut u8, u32) -> i32;
type Load = unsafe extern "C" fn(Device, *mut u32) -> i32;
type Memory = unsafe extern "C" fn(Device, *mut u64) -> i32;
type Clock = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;

// nvml.h: nvmlFanSpeedInfo_v1_t, passed to nvmlDeviceGetFanSpeedRPM.
#[repr(C)]
struct FanSpeedInfo {
    version: u32,
    fan: u32,
    speed: u32,
}

type FanRpm = unsafe extern "C" fn(Device, *mut FanSpeedInfo) -> i32;

fn fastest_fan(count: u32, mut read: impl FnMut(&mut FanSpeedInfo) -> i32) -> Option<u32> {
    if count > 32 {
        return None;
    }
    (0..count)
        .filter_map(|fan| {
            let mut info = FanSpeedInfo {
                version: (1 << 24) | std::mem::size_of::<FanSpeedInfo>() as u32,
                fan,
                speed: u32::MAX,
            };
            (read(&mut info) == 0 && info.speed <= 30_000).then_some(info.speed)
        })
        .max()
}

struct Nvml {
    handle: Handle,
    name: Option<Name>,
    load: Option<Load>,
    fan_count: Option<Load>,
    fan_rpm: Option<FanRpm>,
    memory: Option<Memory>,
    clock: Option<Clock>,
    power: Option<Load>,
    temperature: Option<Clock>,
}

impl Nvml {
    fn open() -> Option<Self> {
        unsafe {
            let dll = LoadLibraryExW(
                w!("nvml.dll"),
                HANDLE::default(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
            .ok()?;
            let init = GetProcAddress(dll, s!("nvmlInit_v2"));
            let handle = GetProcAddress(dll, s!("nvmlDeviceGetHandleByIndex_v2"));
            if let (Some(init), Some(handle)) = (init, handle) {
                if transmute::<_, Init>(init)() == 0 {
                    // Keep the module loaded for the lifetime of the cached functions.
                    return Some(Self {
                        handle: transmute::<_, Handle>(handle),
                        name: GetProcAddress(dll, s!("nvmlDeviceGetName"))
                            .map(|f| transmute::<_, Name>(f)),
                        load: GetProcAddress(dll, s!("nvmlDeviceGetUtilizationRates"))
                            .map(|f| transmute::<_, Load>(f)),
                        fan_count: GetProcAddress(dll, s!("nvmlDeviceGetNumFans"))
                            .map(|f| transmute::<_, Load>(f)),
                        fan_rpm: GetProcAddress(dll, s!("nvmlDeviceGetFanSpeedRPM"))
                            .map(|f| transmute::<_, FanRpm>(f)),
                        memory: GetProcAddress(dll, s!("nvmlDeviceGetMemoryInfo"))
                            .map(|f| transmute::<_, Memory>(f)),
                        clock: GetProcAddress(dll, s!("nvmlDeviceGetClockInfo"))
                            .map(|f| transmute::<_, Clock>(f)),
                        power: GetProcAddress(dll, s!("nvmlDeviceGetPowerUsage"))
                            .map(|f| transmute::<_, Load>(f)),
                        temperature: GetProcAddress(dll, s!("nvmlDeviceGetTemperature"))
                            .map(|f| transmute::<_, Clock>(f)),
                    });
                }
            }
            let _ = FreeLibrary(dll);
            None
        }
    }
}

fn nvidia() -> Option<(&'static Nvml, Device)> {
    static NVML: OnceLock<Nvml> = OnceLock::new();
    static RETRY: Mutex<Option<Instant>> = Mutex::new(None);
    if NVML.get().is_none() {
        let mut last = RETRY.lock().ok()?;
        if NVML.get().is_none() {
            if last.is_some_and(|at| at.elapsed() < Duration::from_secs(60)) {
                return None;
            }
            *last = Some(Instant::now());
            let _ = NVML.set(Nvml::open()?);
        }
    }
    let api = NVML.get()?;
    let mut device = std::ptr::null_mut();
    (unsafe { (api.handle)(0, &mut device) } == 0 && !device.is_null()).then_some((api, device))
}

pub fn nvidia_temperature() -> Option<i32> {
    let (api, device) = nvidia()?;
    let mut temp = 0;
    (unsafe { (api.temperature?)(device, 0, &mut temp) } == 0 && (1..=125).contains(&temp))
        .then_some(temp as i32)
}

pub fn gpu() -> String {
    let Some((api, device)) = nvidia() else {
        return String::new();
    };
    let mut lines = Vec::new();
    unsafe {
        let mut buf = [0u8; 128];
        if api
            .name
            .is_some_and(|f| f(device, buf.as_mut_ptr(), buf.len() as u32) == 0)
        {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            if end > 0 {
                lines.push(String::from_utf8_lossy(&buf[..end]).into_owned());
            }
        }
        let mut rates = [0u32; 2]; // nvmlUtilization_t: gpu, memory
        let load = (api.load.is_some_and(|f| f(device, rates.as_mut_ptr()) == 0)
            && rates[0] <= 100)
            .then_some(rates[0]);
        let rpm = api.fan_count.zip(api.fan_rpm).and_then(|(count, read)| {
            let mut fans = 0;
            if count(device, &mut fans) != 0 {
                return None;
            }
            fastest_fan(fans, |info| read(device, info))
        });
        lines.extend(crate::gpu::load_and_fan(load, rpm));
        let mut mhz = 0;
        if api.clock.is_some_and(|f| f(device, 0, &mut mhz) == 0) && (1..=12000).contains(&mhz) {
            lines.push(format!("Частота GPU: {mhz} МГц"));
        }
        let mut mw = 0;
        if api.power.is_some_and(|f| f(device, &mut mw) == 0) && (1..=2_000_000).contains(&mw) {
            lines.push(format!("Мощность GPU: {:.1} Вт", mw as f64 / 1000.0).replace('.', ","));
        }
        let mut bytes = [0u64; 3]; // nvmlMemory_t: total, free, used
        if api
            .memory
            .is_some_and(|f| f(device, bytes.as_mut_ptr()) == 0)
        {
            let [total, _, used] = bytes;
            if total > 0 && total != u64::MAX && used <= total {
                lines.push(format!(
                    "Видеопамять: {} из {} МиБ",
                    used >> 20,
                    total >> 20
                ));
            }
        }
    }
    lines.join("\n")
}

#[derive(Clone, Copy)]
struct Traffic {
    luid: u64,
    received: u64,
    sent: u64,
}

fn busiest(current: &[Traffic], old: &[Traffic]) -> Option<(u64, u64)> {
    current
        .iter()
        .filter_map(|now| {
            let prev = old.iter().find(|t| t.luid == now.luid)?;
            Some((
                now.received.checked_sub(prev.received)?,
                now.sent.checked_sub(prev.sent)?,
            ))
        })
        .max_by_key(|(rx, tx)| rx.saturating_add(*tx))
}

fn speed(bytes: u64, seconds: f64) -> String {
    let kbps = bytes as f64 * 8.0 / seconds / 1000.0;
    if kbps >= 1000.0 {
        format!("{:.2} Мбит/с", kbps / 1000.0)
    } else {
        format!("{kbps:.1} кбит/с")
    }
}

#[derive(PartialEq, Eq)]
struct Tunnel {
    luid: u64,
    alias: String,
    description: String,
}

impl Tunnel {
    fn label(&self) -> String {
        let adapter = if self.alias.is_empty() {
            &self.description
        } else {
            &self.alias
        };
        match client(&self.alias, &self.description) {
            Some(name) if !adapter.eq_ignore_ascii_case(name) => {
                format!("Адаптер: {adapter}\nКлиент: {name}")
            }
            _ => format!("Адаптер: {adapter}"),
        }
    }
}

#[derive(Default)]
struct NetworkSample {
    physical: Vec<Traffic>,
    tunnels: Vec<Tunnel>,
}

impl NetworkSample {
    fn read(rows: &[MIB_IF_ROW2]) -> Self {
        let mut sample = Self::default();
        for row in rows.iter().filter(|row| row.OperStatus == IfOperStatusUp) {
            let luid = unsafe { row.InterfaceLuid.Value };
            if crate::status::active_vpn(row) {
                sample.tunnels.push(Tunnel {
                    luid,
                    alias: text(&row.Alias),
                    description: text(&row.Description),
                });
            } else if row.InterfaceAndOperStatusFlags._bitfield & 3 == 1 {
                // HardwareInterface is bit 0; FilterInterface is bit 1.
                sample.physical.push(Traffic {
                    luid,
                    received: row.InOctets,
                    sent: row.OutOctets,
                });
            }
        }
        // IP Helper can enumerate the same set of adapters in any order.
        sample.physical.sort_unstable_by_key(|row| row.luid);
        sample.tunnels.sort_unstable_by_key(|row| row.luid);
        sample
    }

    fn same_route(&self, old: &Self) -> bool {
        self.tunnels == old.tunnels
            && self
                .physical
                .iter()
                .map(|t| t.luid)
                .eq(old.physical.iter().map(|t| t.luid))
    }
}

struct Network {
    at: Instant,
    sample: NetworkSample,
    rates: Option<(u64, u64)>,
    vpn: String,
}

static NETWORK: Mutex<Option<Network>> = Mutex::new(None);

pub fn reset_traffic() {
    if let Ok(mut last) = NETWORK.lock() {
        *last = None;
    }
    crate::history::clear(crate::history::Series::Traffic);
    crate::probe::invalidate();
}

// One IP Helper snapshot feeds the VPN card, its tooltip and both traffic
// counters. An always-on VPN can change adapters without ever reporting "off".
pub fn traffic(rows: &[MIB_IF_ROW2]) -> bool {
    let sample = NetworkSample::read(rows);
    let active = !sample.tunnels.is_empty();
    if let Ok(mut last) = NETWORK.lock() {
        let at = Instant::now();
        let mut rates = None;
        let mut vpn = String::new();
        if let Some(old) = last.take() {
            let dt = at.duration_since(old.at).as_secs_f64();
            if dt > 3.0 || !sample.same_route(&old.sample) {
                crate::probe::invalidate();
                crate::history::clear(crate::history::Series::Traffic);
            } else {
                vpn = old.vpn;
                if dt >= 0.25 {
                    if let Some((rx, tx)) = busiest(&sample.physical, &old.sample.physical) {
                        let rate = |bytes: u64| (bytes as f64 / dt).round() as u64;
                        let (rx, tx) = (rate(rx), rate(tx));
                        crate::history::add(crate::history::Series::Traffic, [rx, tx]);
                        rates = Some((rx, tx));
                    }
                }
            }
        }
        if active && vpn.is_empty() {
            vpn = sample.tunnels[0].label();
        }
        *last = Some(Network {
            at,
            sample,
            rates,
            vpn,
        });
    }
    active
}

pub fn internet() -> String {
    let Some((rx, tx)) = NETWORK.lock().ok().and_then(|last| {
        let state = last.as_ref()?;
        (state.at.elapsed() < Duration::from_secs(3))
            .then_some(state.rates)
            .flatten()
    }) else {
        return String::new();
    };
    format!("Загрузка: {}\nОтдача: {}", speed(rx, 1.0), speed(tx, 1.0)).replace('.', ",")
}

fn client(alias: &str, description: &str) -> Option<&'static str> {
    let names = format!("{alias} {description}").to_ascii_lowercase();
    let words = names.split(|c: char| !c.is_ascii_alphanumeric());
    for (marker, name) in [
        ("quattro", "Quattro"),
        ("happ", "Happ"),
        ("happtun", "Happ"),
        ("incy", "Incy"),
        ("incytun", "Incy"),
        ("v2raytun", "v2rayTun"),
        ("tailscale", "Tailscale"),
        ("nordlynx", "NordVPN"),
        ("nordvpn", "NordVPN"),
        ("protonvpn", "Proton VPN"),
        ("expressvpn", "ExpressVPN"),
        ("mullvad", "Mullvad"),
        ("surfshark", "Surfshark"),
        ("amneziavpn", "AmneziaVPN"),
        ("anyconnect", "Cisco AnyConnect"),
        ("globalprotect", "GlobalProtect"),
        ("softether", "SoftEther"),
        ("openvpn", "OpenVPN"),
    ] {
        if words.clone().any(|word| word == marker) {
            return Some(name);
        }
    }
    if names.contains("cloudflare warp") {
        Some("Cloudflare WARP")
    } else if names.contains("outline-tun") {
        Some("Outline")
    } else if names.contains("v2ray-tun") || names.contains("v2ray tun") {
        Some("v2rayTun")
    } else {
        None
    }
}

pub fn vpn() -> String {
    NETWORK
        .lock()
        .ok()
        .and_then(|last| {
            last.as_ref()
                .filter(|s| s.at.elapsed() < Duration::from_secs(3))
                .map(|s| s.vpn.clone())
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvml_fans_ignore_errors_and_keep_measured_zero() {
        assert_eq!(fastest_fan(0, |_| unreachable!()), None);
        assert_eq!(fastest_fan(u32::MAX, |_| unreachable!()), None);
        let sample = |info: &mut FanSpeedInfo| {
            assert_eq!(info.version, 0x0100000c);
            info.speed = [0, 1700, 2300, 1600, 31000, 2700][info.fan as usize];
            if info.fan == 5 {
                3
            } else {
                0
            }
        };
        assert_eq!(fastest_fan(1, sample), Some(0));
        assert_eq!(fastest_fan(6, sample), Some(2300));
        assert_eq!(fastest_fan(2, |_| 3), None);
    }

    #[test]
    fn clock_includes_boost_and_rejects_bad_samples() {
        assert_eq!(ghz(2400.0, 185.0), Some(4.44));
        assert_eq!(ghz(2400.0, 50.0), Some(1.2));
        assert_eq!(ghz(0.0, 100.0), None);
        assert_eq!(ghz(2400.0, f64::NAN), None);
    }

    #[test]
    #[ignore = "requires Windows performance counters"]
    fn live_clock() {
        eprintln!("Windows P-state: {:?} MHz", windows_mhz());
        let _ = clock_speed();
        for _ in 0..3 {
            std::thread::sleep(Duration::from_secs(1));
            let speed = clock_speed().expect("No processor performance data");
            eprintln!("Windows active cores: {speed:.3} GHz");
        }
    }

    #[test]
    fn cpu_uses_deltas_and_rejects_bad_samples() {
        assert_eq!(usage((80, 200), (5, 100)), Some(25.0));
        assert_eq!(usage((5, 100), (5, 100)), None);
        assert_eq!(usage((0, 110), (5, 100)), None);
    }

    #[test]
    fn traffic_matches_interfaces_and_ignores_resets() {
        let sample = |luid, received, sent| Traffic {
            luid,
            received,
            sent,
        };
        let old = [sample(1, 100, 50), sample(2, 0, 0)];
        let new = [sample(2, 40, 10), sample(1, 160, 51), sample(3, 900, 0)];
        assert_eq!(busiest(&new, &old), Some((60, 1)));
        assert_eq!(busiest(&[sample(1, 0, 90)], &old), None);
        assert_eq!(speed(250_000, 2.0), "1.00 Мбит/с");
    }

    #[test]
    fn switching_between_live_vpns_changes_the_route_but_reordering_does_not() {
        let mut lan = MIB_IF_ROW2::default();
        lan.OperStatus = IfOperStatusUp;
        lan.InterfaceAndOperStatusFlags._bitfield = 1;
        lan.InterfaceLuid.Value = 10;
        let mut tunnel = lan;
        tunnel.InterfaceLuid.Value = 11;
        for (dst, ch) in tunnel.Alias.iter_mut().zip("Happ-TUN".encode_utf16()) {
            *dst = ch;
        }
        let first = NetworkSample::read(&[lan, tunnel]);
        assert_eq!(first.tunnels.len(), 1);
        assert!(first.tunnels[0].label().contains("Happ-TUN"));
        lan.InOctets = 10;
        assert!(first.same_route(&NetworkSample::read(&[tunnel, lan])));
        tunnel.InterfaceLuid.Value = 12;
        assert!(!first.same_route(&NetworkSample::read(&[lan, tunnel])));
        assert!(!first.same_route(&NetworkSample::read(&[lan])));
    }

    #[test]
    fn vpn_is_excluded_even_with_hardware_flag() {
        let mut row = MIB_IF_ROW2::default();
        row.OperStatus = IfOperStatusUp;
        assert!(NetworkSample::read(&[row]).physical.is_empty());
        row.InterfaceAndOperStatusFlags._bitfield = 1;
        assert_eq!(NetworkSample::read(&[row]).physical.len(), 1);
        for (dst, ch) in row.Alias.iter_mut().zip("Happ-TUN".encode_utf16()) {
            *dst = ch;
        }
        assert!(NetworkSample::read(&[row]).physical.is_empty());
        assert_eq!(client(&text(&row.Alias), "Wintun"), Some("Happ"));
        assert_eq!(client("Office", "Wintun"), None);
    }
}
