use super::*;
use windows::Win32::System::{Com::*, SystemInformation::GetLocalTime};

pub const MIRROR_CLASS: PCWSTR = w!("ComfyTray.Secondary");
pub const SENSORS_UPDATED: u32 = WM_APP + 2;
const NETWORK_INTERVAL: Duration = Duration::from_secs(1);
thread_local! { static LANGUAGE: RefCell<(u32, String)> = RefCell::new((0, "—".into())); }
static NETWORK: Mutex<(Option<bool>, Option<bool>)> = Mutex::new((None, None));
pub const CPU_SAMPLE: u32 = WM_APP + 3;
pub const GPU_SAMPLE: u32 = WM_APP + 4;
type Sample = Option<(i32, Instant)>;
thread_local! {
    static CPU: RefCell<Sample> = const { RefCell::new(None) };
    static CPU_POWER: RefCell<Sample> = const { RefCell::new(None) };
    static RECORDED: std::cell::Cell<Option<(Instant,u8,[u32;2])>> = const { std::cell::Cell::new(None) };
    static LAST_CPU: std::cell::Cell<Option<(Instant,bool)>> = const { std::cell::Cell::new(None) };
}
type GpuSample = (i32, gpu::Source, Instant);
#[derive(Default)]
struct Readings {
    epoch: u64,
    gpu: Option<GpuSample>,
    external: Option<GpuSample>,
    shared: Option<(hwinfo::Snapshot, Instant)>,
}

impl Readings {
    fn reset(&mut self) {
        *self = Self {
            epoch: self.epoch.wrapping_add(1),
            ..Self::default()
        };
    }

    fn fallback(&self) -> Option<(hwinfo::Snapshot, Instant)> {
        self.shared
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(10))
    }

    fn poll_wddm(&self) -> bool {
        // A fresh hardware helper outranks WDDM. Restart fallback polling
        // two intervals before the helper's ten-second expiry.
        self.external
            .is_none_or(|s| s.2.elapsed() >= Duration::from_secs(6))
    }

    fn publish(
        &mut self,
        epoch: u64,
        gpu: Option<GpuSample>,
        shared: Option<(hwinfo::Snapshot, Instant)>,
    ) -> bool {
        // A driver call started before suspend may return after resume.
        if self.epoch != epoch {
            return false;
        }
        self.gpu = gpu;
        if shared.is_some() {
            self.shared = shared;
        }
        true
    }
}

static THERMAL: Mutex<Readings> = Mutex::new(Readings {
    epoch: 0,
    gpu: None,
    external: None,
    shared: None,
});

fn selected_cpu() -> Option<(i32, Instant, Option<hwinfo::Chip>)> {
    if let Some((t, at)) = CPU
        .with(|s| *s.borrow())
        .filter(|(_, at)| at.elapsed() < Duration::from_secs(10))
    {
        return Some((t, at, None));
    }
    let (snapshot, at) = THERMAL.lock().ok()?.fallback()?;
    let chip = snapshot.cpu?;
    Some((chip.degrees, at, Some(chip)))
}

pub fn resume() {
    CPU.with(|s| s.replace(None));
    CPU_POWER.with(|s| s.replace(None));
    // Keep source identities so a different device resets its launch peak.
    if let Ok(mut readings) = THERMAL.lock() {
        readings.reset();
    }
    if let Ok(mut net) = NETWORK.lock() {
        *net = (None, None);
    }
    details::reset_traffic();
    history::clear(history::Series::Cpu);
    history::clear(history::Series::Gpu);
}

fn selected_gpu() -> Option<GpuSample> {
    let valid = |s: &GpuSample| s.2.elapsed() < Duration::from_secs(10);
    let readings = THERMAL.lock().ok()?;
    let native = readings.gpu.filter(valid);
    let external = readings.external.filter(valid);
    match native {
        Some((_, gpu::Source::Nvidia, _)) => native,
        _ => external.or(native).or_else(|| {
            let (snapshot, at) = readings.fallback()?;
            let chip = snapshot.gpu?;
            Some((chip.degrees, gpu::Source::Hwinfo(chip), at))
        }),
    }
}

pub fn gpu_source() -> Option<gpu::Source> {
    selected_gpu().map(|s| s.1)
}

#[test]
#[ignore = "queries local network and NVIDIA hardware"]
fn live_poll_cadence() {
    fn measure(period: Duration, n: usize, mut read: impl FnMut() -> bool) {
        let mut times = Vec::new();
        poll::run(period, || {
            times.push(Instant::now());
            assert!(read());
            times.len() < n
        });
        for pair in times.windows(2) {
            let elapsed = pair[1] - pair[0];
            eprintln!("target {period:?}, measured {elapsed:?}");
            assert!(elapsed.abs_diff(period) < Duration::from_millis(250));
        }
    }
    assert_eq!(NETWORK_INTERVAL, Duration::from_secs(1));
    let gpu = thread::spawn(|| measure(poll::TEMPERATURE, 4, || gpu::temperature(true).is_some()));
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
    }
    {
        let mut internet = status::Internet::default();
        measure(NETWORK_INTERVAL, 7, || {
            internet.connected().is_some() && status::vpn().is_some()
        });
    }
    unsafe {
        CoUninitialize();
    }
    gpu.join().unwrap();
}

pub unsafe fn watch(hwnd: HWND) {
    // A slow GPU wake-up must not delay the network check.
    let handle = hwnd.0 as isize;
    let notify = move || {
        PostMessageW(
            HWND(handle as *mut _),
            SENSORS_UPDATED,
            WPARAM(0),
            LPARAM(0),
        )
        .is_ok()
    };
    thread::spawn(move || {
        poll::run(poll::TEMPERATURE, || {
            let (epoch, previous, allow_wddm) = {
                let Ok(state) = THERMAL.lock() else {
                    return false;
                };
                (
                    state.epoch,
                    state.shared.map(|s| s.0.timestamp),
                    state.poll_wddm(),
                )
            };
            let reading =
                gpu::temperature(allow_wddm).map(|(temp, source)| (temp, source, Instant::now()));
            let shared = hwinfo::read(previous).and_then(|snapshot| {
                let age = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?
                    .as_secs()
                    .checked_sub(snapshot.timestamp)?;
                if age >= 10 {
                    return None;
                }
                Some((
                    snapshot,
                    Instant::now().checked_sub(Duration::from_secs(age))?,
                ))
            });
            if !THERMAL
                .lock()
                .is_ok_and(|mut s| s.publish(epoch, reading, shared))
            {
                return true;
            }
            notify()
        });
    });
    thread::spawn(move || {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let mut internet = status::Internet::default();
        poll::run(NETWORK_INTERVAL, || {
            let network = (if com { internet.connected() } else { None }, status::vpn());
            let mut changed = false;
            if let Ok(mut previous) = NETWORK.lock() {
                changed = *previous != network;
                *previous = network;
            }
            if changed {
                probe::invalidate();
            }
            !changed || notify()
        });
        drop(internet);
        if com {
            CoUninitialize();
        }
    });
}

pub fn sample(msg: u32, value: usize, extra: isize) -> bool {
    if !(1..=125).contains(&value) {
        return false;
    }
    let now = Instant::now();
    if msg == CPU_SAMPLE {
        // Negative tenths of a watt; old sensors send zero or positive mV.
        let power = (-10000..=-1)
            .contains(&extra)
            .then(|| (-(extra as i32), now));
        CPU_POWER.with(|s| s.replace(power));
        CPU.with(|s| s.replace(Some((value as i32, now))));
    } else {
        let Ok(mut readings) = THERMAL.lock() else {
            return false;
        };
        readings.external = Some((value as i32, gpu::Source::Sensor(extra as u64), now));
    }
    true
}

pub fn cpu_deciwatts() -> Option<i32> {
    if let Some(chip) = selected_cpu()?.2 {
        return chip.deciwatts;
    }
    CPU_POWER.with(|slot| fresh(*slot.borrow()))
}

fn fresh(sample: Sample) -> Option<i32> {
    sample
        .filter(|(_, t)| t.elapsed() < Duration::from_secs(10))
        .map(|(v, _)| v)
}

// Capture even if every monitor is temporarily in fullscreen mode.
pub fn record_temperatures() {
    if let Some((temp, at, chip)) = selected_cpu() {
        // The hottest CPU group can change each poll. Keep one continuous curve.
        let shared = chip.is_some();
        let prev = LAST_CPU.with(|s| s.replace(Some((at, shared))));
        if prev.is_some_and(|(_, old)| old != shared) {
            history::clear(history::Series::Cpu);
            tooltip::reset_peak(true);
        }
        if prev != Some((at, shared)) {
            history::add(history::Series::Cpu, [temp as u64, 0]);
            tooltip::temperature(true, temp);
        }
    }
    if let Some((temp, source, at)) = selected_gpu() {
        let (kind, id) = match source {
            gpu::Source::Nvidia => (1, [0; 2]),
            gpu::Source::Sensor(_) => (2, [0; 2]),
            gpu::Source::Wddm(data) => (3, data.luid),
            gpu::Source::Hwinfo(chip) => (4, chip.id),
        };
        let prev = RECORDED.with(|s| s.replace(Some((at, kind, id))));
        if prev.is_some_and(|(_, old, device)| old != kind || device != id) {
            history::clear(history::Series::Gpu);
            tooltip::reset_peak(false);
        }
        if prev != Some((at, kind, id)) {
            history::add(history::Series::Gpu, [temp as u64, 0]);
            tooltip::temperature(false, temp);
        }
    }
}

pub fn add_temperatures(items: &mut Vec<Item>) {
    let cpu = selected_cpu().map(|s| s.0);
    let gpu = selected_gpu().map(|s| s.0);
    for (label, reading, accent) in [
        ("CPU", cpu, Accent::Cpu(cpu)),
        ("GPU", gpu, Accent::Gpu(gpu)),
    ] {
        if let Some(t) = reading {
            items.push((label.to_owned(), format!("{t}°C"), accent));
        }
    }
}

pub unsafe fn language_changed() -> bool {
    let Some(locale) = status::language_id() else {
        return false;
    };
    LANGUAGE.with(|slot| {
        let mut last = slot.borrow_mut();
        if last.0 == locale {
            return false;
        }
        let name = status::language(locale).unwrap_or_else(|| "—".into());
        let changed = name != last.1;
        *last = (locale, name);
        changed
    })
}

pub unsafe fn items() -> Vec<Item> {
    let mut items = battery_items();
    add_temperatures(&mut items);
    let (internet, vpn) = NETWORK.lock().map(|n| *n).unwrap_or_default();
    let online = match internet {
        Some(true) => "В сети",
        Some(false) => "Нет сети",
        None => "Сеть —",
    };
    let tunnel = match vpn {
        Some(true) => "вкл",
        Some(false) => "выкл",
        None => "—",
    };
    items.push((String::new(), online.into(), Accent::Internet(internet)));
    items.push(("VPN".into(), tunnel.into(), Accent::Vpn(vpn)));
    items.push((
        String::new(),
        LANGUAGE.with(|l| l.borrow().1.clone()),
        Accent::Language,
    ));
    let time = GetLocalTime();
    let clock = format!("{:02}:{:02}", time.wHour, time.wMinute);
    let date = format!("{:02}.{:02}.{:04}", time.wDay, time.wMonth, time.wYear);
    items.push((date, clock, Accent::Clock));
    items
}

pub unsafe fn schedule_clock(hwnd: HWND) {
    let time = GetLocalTime();
    // Align updates to the minute independently of the sensor polling period.
    SetTimer(
        hwnd,
        1,
        60_000 - u32::from(time.wSecond) * 1000 - u32::from(time.wMilliseconds),
        None,
    );
}

#[cfg(test)]
static TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn readings_started_before_resume_are_discarded() {
    let mut readings = Readings::default();
    let epoch = readings.epoch;
    let now = Instant::now();
    let native = Some((60, gpu::Source::Nvidia, now));
    assert!(readings.publish(epoch, native, None));
    readings.reset();
    assert!(!readings.publish(epoch, native, Some((hwinfo::Snapshot::default(), now))));
    assert!(readings.gpu.is_none() && readings.fallback().is_none());
    assert!(readings.poll_wddm());
    readings.external = Some((55, gpu::Source::Sensor(0), now));
    assert!(!readings.poll_wddm());
    readings.external = Some((55, gpu::Source::Sensor(0), now - Duration::from_secs(7)));
    assert!(readings.poll_wddm());
}

#[test]
fn temperatures_expire_and_native_gpu_wins() {
    let _guard = TEST_LOCK.lock().unwrap();
    resume();
    let mut items = Vec::new();
    assert!(!sample(CPU_SAMPLE, 0, 0));
    assert!(sample(GPU_SAMPLE, 54, 0));
    THERMAL.lock().unwrap().gpu = Some((63, gpu::Source::Nvidia, Instant::now()));
    add_temperatures(&mut items);
    assert_eq!(items[0].2, Accent::Gpu(Some(63)));
    THERMAL.lock().unwrap().gpu = None;
    items.clear();
    add_temperatures(&mut items);
    assert_eq!(items[0].2, Accent::Gpu(Some(54)));
    THERMAL.lock().unwrap().gpu = Some((55, gpu::Source::Wddm(Default::default()), Instant::now()));
    assert_eq!(gpu_source(), Some(gpu::Source::Sensor(0)));
    THERMAL.lock().unwrap().gpu = Some((
        63,
        gpu::Source::Nvidia,
        Instant::now() - Duration::from_secs(11),
    ));
    assert_eq!(gpu_source(), Some(gpu::Source::Sensor(0)));
    THERMAL.lock().unwrap().gpu = None;
    THERMAL.lock().unwrap().external = Some((
        54,
        gpu::Source::Sensor(0),
        Instant::now() - Duration::from_secs(10),
    ));
    items.clear();
    add_temperatures(&mut items);
    assert!(items.is_empty());
}

#[test]
fn shared_sensors_fill_gaps_without_overriding_native_readings() {
    let _guard = TEST_LOCK.lock().unwrap();
    resume();
    let cpu = hwinfo::Chip {
        degrees: 53,
        deciwatts: Some(287),
        ..Default::default()
    };
    let gpu = hwinfo::Chip {
        degrees: 42,
        ..Default::default()
    };
    let snapshot = hwinfo::Snapshot {
        cpu: Some(cpu),
        gpu: Some(gpu),
        timestamp: 100,
    };
    THERMAL.lock().unwrap().shared = Some((snapshot, Instant::now()));
    assert_eq!(selected_cpu().unwrap().0, 53);
    assert_eq!(cpu_deciwatts(), Some(287));
    assert_eq!(gpu_source(), Some(gpu::Source::Hwinfo(gpu)));
    record_temperatures();
    sample(CPU_SAMPLE, 66, 0);
    sample(GPU_SAMPLE, 48, 0);
    record_temperatures();
    assert_eq!(selected_cpu().unwrap().0, 66);
    assert_eq!(cpu_deciwatts(), None);
    assert_eq!(gpu_source(), Some(gpu::Source::Sensor(0)));
    resume();
    THERMAL.lock().unwrap().shared = Some((snapshot, Instant::now() - Duration::from_secs(11)));
    assert!(selected_cpu().is_none() && selected_gpu().is_none());
    resume();
}

#[test]
fn power_expires_and_ignores_gpu_and_legacy_voltage() {
    let _guard = TEST_LOCK.lock().unwrap();
    assert!(sample(CPU_SAMPLE, 65, -603));
    assert!(sample(GPU_SAMPLE, 52, -1245));
    assert_eq!(cpu_deciwatts(), Some(603));
    CPU_POWER.with(|s| s.replace(Some((603, Instant::now() - Duration::from_secs(10)))));
    assert_eq!(cpu_deciwatts(), None);
    for bad in [0, 959, -10001, isize::MIN, isize::MAX] {
        assert!(sample(CPU_SAMPLE, 64, -550));
        assert!(sample(CPU_SAMPLE, 65, bad));
        assert_eq!(cpu_deciwatts(), None);
        assert_eq!(CPU.with(|s| fresh(*s.borrow())), Some(65));
    }
}
