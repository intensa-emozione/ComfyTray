use std::{arch::x86_64::__cpuid, mem::transmute, time::Instant};
use windows::{
    core::{s, w, PCSTR},
    Win32::{
        Foundation::{CloseHandle, FreeLibrary, HANDLE, HMODULE, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::LibraryLoader::{
            GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        },
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
};

type Open = unsafe extern "system" fn(*mut HANDLE) -> i32;
type Load = unsafe extern "system" fn(HANDLE, *const u8, usize) -> i32;
// PawnIOLib.h uses counts of 64-bit entries, not byte lengths.
type Execute = unsafe extern "system" fn(
    HANDLE,
    *const u8,
    *const u64,
    usize,
    *mut u64,
    usize,
    *mut usize,
) -> i32;
type Close = unsafe extern "system" fn(HANDLE) -> i32;
struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}
struct Module {
    handle: HANDLE,
    execute: Execute,
    close: Close,
}
impl Drop for Module {
    fn drop(&mut self) {
        unsafe {
            (self.close)(self.handle);
        }
    }
}
impl Module {
    fn msr(&self, address: u64) -> Option<u32> {
        let mut raw = [0];
        self.query(s!("ioctl_read_msr"), &[address], &mut raw)?;
        Some(raw[0] as u32)
    }

    fn query(&self, command: PCSTR, input: &[u64], output: &mut [u64]) -> Option<()> {
        let mut count = 0;
        let hr = unsafe {
            (self.execute)(
                self.handle,
                command.as_ptr(),
                input.as_ptr(),
                input.len(),
                output.as_mut_ptr(),
                output.len(),
                &mut count,
            )
        };
        (hr >= 0 && count == output.len()).then_some(())
    }
}

pub struct Sensor {
    cpu: Module,
    model: u32,
    previous: Option<(u32, Instant)>,
    pci: HANDLE,
    // Keep the DLL loaded until the PawnIO session has closed.
    _library: Library,
}
impl Drop for Sensor {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.pci);
        }
    }
}

fn with_pci<T>(pci: HANDLE, read: impl FnOnce() -> Option<T>) -> Option<T> {
    if !matches!(
        unsafe { WaitForSingleObject(pci, 50) },
        WAIT_OBJECT_0 | WAIT_ABANDONED
    ) {
        return None;
    }
    let result = read();
    unsafe {
        let _ = ReleaseMutex(pci);
    }
    result
}

// AMD Package Energy Status is a wrapping 32-bit counter. The energy unit
// is 2^-ESU joules; elapsed time includes actual scheduling delays.
fn package_deciwatts(units: u32, before: u32, after: u32, seconds: f64) -> Option<i32> {
    let esu = (units >> 8) & 31;
    if esu == 0 || esu == 31 || !(0.25..=5.0).contains(&seconds) {
        return None;
    }
    let joules = f64::from(after.wrapping_sub(before)) / f64::from(1u32 << esu);
    let power = (joules * 10.0 / seconds).round() as i32;
    (1..=10000).contains(&power).then_some(power)
}

impl Sensor {
    pub fn new() -> Result<Self, i32> {
        unsafe {
            let vendor = __cpuid(0);
            let family = __cpuid(1).eax;
            if vendor.ebx.to_le_bytes() != *b"Auth"
                || vendor.edx.to_le_bytes() != *b"enti"
                || vendor.ecx.to_le_bytes() != *b"cAMD"
                || (family >> 8) & 15 != 15
                || (family >> 20) & 255 != 10
            {
                return Err(1);
            }
            let dll = Library(
                LoadLibraryExW(
                    w!("C:\\Program Files\\PawnIO\\PawnIOLib.dll"),
                    HANDLE::default(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
                )
                .map_err(|_| 2)?,
            );
            let open: Open = transmute(GetProcAddress(dll.0, s!("pawnio_open")).ok_or(2)?);
            let load: Load = transmute(GetProcAddress(dll.0, s!("pawnio_load")).ok_or(2)?);
            let execute: Execute = transmute(GetProcAddress(dll.0, s!("pawnio_execute")).ok_or(2)?);
            let close: Close = transmute(GetProcAddress(dll.0, s!("pawnio_close")).ok_or(2)?);
            let mut handle = HANDLE::default();
            if open(&mut handle) < 0 {
                return Err(3);
            }
            let cpu = Module {
                handle,
                execute,
                close,
            };
            let bytes = include_bytes!("../resources/AMDFamily17.bin");
            if load(handle, bytes.as_ptr(), bytes.len()) < 0 {
                return Err(4);
            }
            let pci = CreateMutexW(None, false, w!("Global\\Access_PCI")).map_err(|_| 6)?;
            Ok(Self {
                cpu,
                model: ((family >> 12) & 0xf0) | ((family >> 4) & 15),
                previous: None,
                pci,
                _library: dll,
            })
        }
    }
    fn power(&mut self) -> Option<i32> {
        let previous = self.previous.take();
        let units = self.cpu.msr(0xc0010299)?;
        let energy = self.cpu.msr(0xc001029b)?;
        let now = Instant::now();
        self.previous = Some((energy, now));
        let (before, time) = previous?;
        package_deciwatts(units, before, energy, (now - time).as_secs_f64())
    }
    pub fn sample(&mut self) -> Option<(i32, Option<i32>)> {
        let temperature = with_pci(self.pci, || {
            hottest(self.model, |address| {
                let mut raw = [0];
                self.cpu.query(s!("ioctl_read_smn"), &[address], &mut raw)?;
                Some(raw[0] as u32)
            })
        })?;
        Some((temperature, self.power()))
    }
}

#[test]
fn package_energy_uses_real_interval_and_handles_wrap() {
    let units = 16 << 8;
    assert_eq!(package_deciwatts(units, 0, 120 << 16, 2.0), Some(600));
    assert_eq!(package_deciwatts(units, 0, 120 << 16, 2.5), Some(480));
    let before = u32::MAX - 23;
    let after = before.wrapping_add(121 << 16);
    assert_eq!(package_deciwatts(units, before, after, 2.0), Some(605));
}

#[test]
fn power_rejects_stale_samples_and_counter_resets() {
    let units = 16 << 8;
    for seconds in [0.0, 0.01, 6.0, f64::NAN] {
        assert_eq!(package_deciwatts(units, 0, 120 << 16, seconds), None);
    }
    assert_eq!(package_deciwatts(0, 0, 120, 2.0), None);
    assert_eq!(package_deciwatts(units, 100, 100, 2.0), None);
    assert_eq!(package_deciwatts(units, 100, 0, 2.0), None);
}

// Family 19h CCD offsets and validity bit as in Linux hwmon/k10temp.
fn hottest(model: u32, mut read: impl FnMut(u64) -> Option<u32>) -> Option<i32> {
    let package = read(0x59800).and_then(decode);
    let (offset, count) = match model {
        0..=1 | 8 | 0x21 | 0x50..=0x5f => (0x154, 8),
        0x40..=0x4f => (0x300, 8),
        0x60..=0x7f => (0x308, 8),
        0x10..=0x1f | 0xa0..=0xaf => (0x300, 12),
        _ => return package,
    };
    (0..count)
        .filter_map(|i| read(0x59800 + offset + i * 4))
        .filter(|raw| raw & 0x800 != 0)
        .map(|raw| (((raw & 0x7ff) + 4) / 8) as i32 - 49)
        .filter(|v| (1..=125).contains(v))
        .chain(package)
        .max()
}

#[test]
fn current_max_ignores_invalid_and_unavailable_ccds() {
    let poll = |ccd| hottest(0x61, |addr| match addr {
        0x59800 => Some(64 * 8 << 21),
        0x59b08 => Some(0x800 | ((49 + ccd) * 8u32)),
        0x59b0c => Some(140 * 8), // missing valid bit
        0x59b10 => Some(u32::MAX),
        _ => None,
    });
    assert_eq!(poll(82u32), Some(82));
    assert_eq!(poll(50u32), Some(64));
    assert_eq!(hottest(0x21, |a| (a == 0x59954).then_some(0x800 | 1000)), Some(76));
    assert_eq!(hottest(0xff, |_| None), None);
}

fn decode(raw: u32) -> Option<i32> {
    let offset = if raw & 0x80000 != 0 || raw & 0x30000 == 0x30000 {
        49
    } else {
        0
    };
    let degrees = (((raw >> 21) + 4) / 8) as i32 - offset;
    (1..=125).contains(&degrees).then_some(degrees)
}

#[test]
fn zen_temperature_range_and_invalid_samples() {
    assert_eq!(decode(72 * 8 << 21), Some(72));
    for flag in [0x80000, 0x30000, 0xb0000] {
        assert_eq!(decode((121 * 8 << 21) | flag), Some(72));
    }
    assert_eq!(decode(0), None);
    assert_eq!(decode(u32::MAX), None);
}
