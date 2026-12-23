#![windows_subsystem = "windows"]
mod cpu;
mod poll;
use windows::{
    core::w,
    Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, PostMessageW, WM_APP},
    },
};

fn main() {
    let arg = std::env::args().nth(1);
    let check_power = arg.as_deref() == Some("--probe-power");
    let probe = check_power || arg.as_deref() == Some("--probe");
    let mut sensor = None;
    poll::run(poll::TEMPERATURE, || {
        let target = unsafe {
            FindWindowW(w!("ComfyTray.Secondary"), None)
                .ok()
                .or_else(|| {
                    let bar = FindWindowW(w!("Shell_SecondaryTrayWnd"), None).ok()?;
                    FindWindowExW(bar, None, w!("ComfyTray.Secondary"), None).ok()
                })
        };
        if target.is_some() || probe {
            if sensor.is_none() {
                match cpu::Sensor::new() {
                    Ok(s) => sensor = Some(s),
                    Err(code) if probe => std::process::exit(code),
                    Err(_) => {}
                }
            }
            let reading = sensor.as_mut().and_then(cpu::Sensor::sample);
            if probe {
                if check_power {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    if !matches!(
                        sensor.as_mut().and_then(cpu::Sensor::sample),
                        Some((_, Some(_)))
                    ) {
                        std::process::exit(7);
                    }
                    std::process::exit(0);
                }
                std::process::exit(if reading.is_some() { 0 } else { 5 });
            }
            if let (Some(hwnd), Some((t, power))) = (target, reading) {
                unsafe {
                    let _ = PostMessageW(
                        hwnd,
                        WM_APP + 3,
                        WPARAM(t as usize),
                        // Negative tenths of a watt distinguish power from legacy +mV.
                        LPARAM(-(power.unwrap_or_default() as isize)),
                    );
                }
            } else {
                sensor = None;
            }
        } else {
            sensor = None;
        }
        true
    });
}
