//! Peripheral battery telemetry from Windows and specific USB receivers.
mod ble;
mod cache;
pub use cache::{fresh, levels, persist, restore};
mod hidpp;
mod razer;
mod standard;
mod usb;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, HumanInterfaceDevice::*, Properties::*},
        Foundation::{CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE},
        Storage::FileSystem::{
            CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ,
            FILE_SHARE_WRITE, OPEN_EXISTING,
        },
        System::{
            Threading::CreateEventW,
            IO::{CancelIoEx, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED},
        },
    },
};

const BT_BATTERY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
    pid: 2,
};
const BT_CONNECTED: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x83da6326_97a6_4088_9453_a1923f573b29),
    pid: 15,
};
const MAX_LIST: u32 = 1024 * 1024; // UTF-16 code units
const QUERY_TIMEOUT: Duration = Duration::from_millis(400);
static POLL: Mutex<()> = Mutex::new(());
static RESUME_EPOCH: AtomicUsize = AtomicUsize::new(0);
static SOURCES: Mutex<Vec<Reading>> = Mutex::new(Vec::new());

struct Reading {
    name: String,
    source: &'static str,
    stamp: u64,
    instance: String,
    trend: Trend,
    fresh: bool,
}

struct Trend {
    start: Instant,
    last: Instant,
    initial: u8,
    level: u8,
    drops: u8,
}

impl Trend {
    fn new(now: Instant, level: u8) -> Self {
        Self {
            start: now,
            last: now,
            initial: level,
            level,
            drops: 0,
        }
    }

    fn observe(&mut self, now: Instant, level: u8) {
        if now.duration_since(self.last) > Duration::from_secs(35)
            || level > self.level
            || self.level.saturating_sub(level) > 10
        {
            *self = Self::new(now, level);
            return;
        }
        if level < self.level {
            self.drops += 1;
        }
        self.level = level;
        self.last = now;
    }

    fn minutes(&self) -> Option<u64> {
        let elapsed = self.last.duration_since(self.start).as_secs();
        let drop = self.initial.checked_sub(self.level)?;
        if self.level == 0 || elapsed < 1800 || drop < 3 || self.drops < 2 {
            return None;
        }
        let minutes = elapsed.saturating_mul(self.level as u64) / (drop as u64 * 60);
        (1..=60 * 24 * 90).contains(&minutes).then_some(minutes)
    }
}

pub fn resume() {
    if let Ok(mut sources) = SOURCES.lock() {
        RESUME_EPOCH.fetch_add(1, Ordering::Relaxed);
        for r in &mut *sources {
            r.fresh = false;
            r.trend = Trend::new(r.trend.last, r.trend.level);
        }
    }
}

pub fn last_seen(name: &str, level: u8) -> Option<String> {
    let sources = SOURCES.lock().ok()?;
    let r = sources
        .iter()
        .find(|r| r.name.eq_ignore_ascii_case(name) && r.trend.level == level)?;
    let t = cache::local_time(r.stamp)?;
    let mut text = if r.source == "legacy" {
        format!(
            "Старый кэш от {:02}.{:02}.{} в {:02}:{:02}\nВремя замера неизвестно",
            t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute
        )
    } else {
        format!(
            "{}\nЗамер: {:02}.{:02}.{} в {:02}:{:02}:{:02}",
            r.source, t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute, t.wSecond
        )
    };
    if !r.is_fresh() {
        text.push_str("\nНет свежих данных");
    } else if let Some(minutes) = r.trend.minutes() {
        let duration = match minutes {
            0..=59 => format!("{minutes} мин"),
            60..=1439 => format!("{} ч {} мин", minutes / 60, minutes % 60 / 10 * 10),
            _ => format!("{} дн. {} ч", minutes / 1440, minutes / 60 % 24),
        };
        text.push_str(&format!("\nОсталось примерно {duration}"));
    } else if level > 0 {
        text.push_str("\nДля прогноза пока мало данных");
    }
    Some(text)
}

// The panel stores a single level per case-insensitive device name. Resolve
// conflicting samples before updating the tooltip and discharge history too.
// Prefer a direct USB reply over a possibly cached Bluetooth property. Within
// one transport preserve the highest value the old sorted panel would show.
fn merge_levels(
    readings: Vec<(String, u8)>,
    bluetooth_count: usize,
) -> Vec<(String, u8, &'static str)> {
    let mut merged: Vec<(String, u8, &'static str)> = Vec::with_capacity(readings.len());
    for (index, (name, level)) in readings.into_iter().enumerate() {
        let source = if index < bluetooth_count {
            "Bluetooth"
        } else {
            "USB"
        };
        if let Some(old) = merged.iter_mut().find(|r| r.0.eq_ignore_ascii_case(&name)) {
            if old.2 != source || old.1 < level {
                *old = (name, level, source);
            }
        } else {
            merged.push((name, level, source));
        }
    }
    merged
}

/// Returns available readings; unavailable, sleeping and unsupported devices are omitted.
/// Call on a worker thread, not the window/message thread. Avoid frequent polling.
pub fn readings() -> Vec<(String, u8)> {
    let Ok(_poll) = POLL.lock() else {
        return Vec::new();
    };
    let epoch = RESUME_EPOCH.load(Ordering::Relaxed);
    let mut instances = HashMap::new();
    let mut readings = bluetooth_readings(&mut instances);
    let bluetooth_count = readings.len();
    usb_readings(&mut readings);
    let readings = merge_levels(readings, bluetooth_count);
    let removed = cache::unpaired(&readings);
    if let Ok(mut sources) = SOURCES.lock() {
        // A slow device call can span sleep. Don't undo resume()'s invalidation
        // or overwrite the saved panel levels with pre-sleep data.
        if epoch != RESUME_EPOCH.load(Ordering::Relaxed) {
            return Vec::new();
        }
        cache::update(
            &mut sources,
            &readings,
            &instances,
            &removed,
            cache::seconds(),
        );
    }
    let mut readings: Vec<_> = readings
        .into_iter()
        .map(|(name, pct, _)| (name, pct))
        .collect();
    readings.sort_unstable();
    readings
}

fn list(
    mut size: impl FnMut(&mut u32) -> CONFIGRET,
    mut fill: impl FnMut(&mut [u16]) -> CONFIGRET,
) -> Vec<u16> {
    for _ in 0..3 {
        let mut len = 0;
        if size(&mut len) != CR_SUCCESS || !(2..=MAX_LIST).contains(&len) {
            break;
        }
        let mut buf = vec![0; len as usize];
        let result = fill(&mut buf);
        if result == CR_SUCCESS {
            return buf;
        }
        // A device can arrive between the size query and fill.
        if result != CR_BUFFER_SMALL {
            break;
        }
    }
    Vec::new()
}

fn strings(list: &[u16]) -> impl Iterator<Item = &[u16]> {
    list.split_inclusive(|&ch| ch == 0)
        .take_while(|s| s.len() > 1 && s.last() == Some(&0))
}

// Filter the UTF-16 device list before allocating a String for every PnP node.
// Prefixes here are uppercase ASCII, the API can return mixed-case IDs.
fn starts_with_id(id: &[u16], prefix: &[u8]) -> bool {
    id.len() >= prefix.len()
        && id.iter().zip(prefix).all(|(&unit, &code)| {
            unit == u16::from(code) || unit == u16::from(code.to_ascii_lowercase())
        })
}

fn bluetooth_readings(instances: &mut HashMap<String, String>) -> Vec<(String, u8)> {
    let ids = list(
        |len| unsafe {
            CM_Get_Device_ID_List_SizeW(len, PCWSTR::null(), CM_GETIDLIST_FILTER_PRESENT)
        },
        |buf| unsafe { CM_Get_Device_ID_ListW(PCWSTR::null(), buf, CM_GETIDLIST_FILTER_PRESENT) },
    );
    let mut devices = HashMap::new();
    let mut ble_candidates = Vec::new();
    for id in strings(&ids) {
        if ![
            b"BTHENUM\\".as_slice(),
            b"BTHLE\\",
            b"BTHLEDEVICE\\",
            b"HID\\",
        ]
        .iter()
        .any(|prefix| starts_with_id(id, prefix))
        {
            continue;
        }
        let mut node = 0;
        if unsafe { CM_Locate_DevNodeW(&mut node, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) }
            != CR_SUCCESS
        {
            continue;
        }
        if starts_with_id(id, b"BTHLE\\DEV_") && connected(node) == Some(true) {
            ble_candidates.push((node, id));
        }
        let Some(pct) = byte_property(node, &BT_BATTERY, DEVPROP_TYPE_BYTE) else {
            continue;
        };
        if pct > 100 {
            continue;
        }
        let Some(root) = bluetooth_root(node, id) else {
            continue;
        };
        let direct = connected(node);
        let parent = if root == node {
            direct
        } else {
            connected(root)
        };
        if !connected_reading(parent, direct) {
            continue;
        }
        // Prefer the device reading to a cached GATT/HID child, in either scan order.
        if root == node {
            devices.insert(root, pct);
        } else {
            devices.entry(root).or_insert(pct);
        }
    }
    // Only consult the standard Battery Service when neither the root nor a
    // related child already provides a Windows battery percentage.
    let missing = ble_candidates
        .into_iter()
        .filter(|(node, _)| !devices.contains_key(node))
        .map(|(node, id)| (node, id.to_vec()))
        .collect();
    for (node, level) in ble::poll(missing) {
        if connected(node) == Some(true) {
            devices.insert(node, level);
        }
    }
    devices
        .into_iter()
        .filter_map(|(node, pct)| {
            let name = device_name(node)?;
            if let Some(id) = string_property(node, &DEVPKEY_Device_InstanceId) {
                instances.insert(name.clone(), id);
            }
            Some((name, pct))
        })
        .collect()
}

fn is_bt_device(id: &str) -> bool {
    id.starts_with("BTHENUM\\DEV_") || id.starts_with("BTHLE\\DEV_")
}

fn bluetooth_root(mut node: u32, id: &[u16]) -> Option<u32> {
    if starts_with_id(id, b"BTHLE\\DEV_") || starts_with_id(id, b"BTHENUM\\DEV_") {
        return Some(node);
    }
    // A service or HID collection must belong to a Bluetooth peripheral.
    for _ in 0..6 {
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
            break;
        }
        let id = string_property(parent, &DEVPKEY_Device_InstanceId)?;
        if is_bt_device(&id.to_ascii_uppercase()) {
            return Some(parent);
        }
        node = parent;
    }
    None
}

// A cached percentage alone does not establish a new observation.
fn connected_reading(root: Option<bool>, child: Option<bool>) -> bool {
    root != Some(false) && child != Some(false) && (root == Some(true) || child == Some(true))
}

#[test]
fn offline_windows_property_cannot_keep_a_cached_level_alive() {
    for pair in [
        (None, None),
        (Some(false), Some(true)),
        (Some(true), Some(false)),
        (Some(false), None),
    ] {
        assert!(!connected_reading(pair.0, pair.1));
    }
    assert!(connected_reading(Some(true), None));
    assert!(connected_reading(None, Some(true)));
}

fn connected(node: u32) -> Option<bool> {
    byte_property(node, &BT_CONNECTED, DEVPROP_TYPE_BOOLEAN)
        .or_else(|| {
            byte_property(
                node,
                &DEVPKEY_DeviceContainer_IsConnected,
                DEVPROP_TYPE_BOOLEAN,
            )
        })
        .map(|v| v != 0)
}

fn byte_property(node: u32, key: &DEVPROPKEY, expected: DEVPROPTYPE) -> Option<u8> {
    let mut ty = DEVPROPTYPE(0);
    let mut value = 0;
    let mut len = 1;
    let result =
        unsafe { CM_Get_DevNode_PropertyW(node, key, &mut ty, Some(&mut value), &mut len, 0) };
    (result == CR_SUCCESS && ty == expected && len == 1).then_some(value)
}

fn device_name(node: u32) -> Option<String> {
    string_property(node, &DEVPKEY_Device_FriendlyName)
        .or_else(|| string_property(node, &DEVPKEY_NAME))
        .or_else(|| string_property(node, &DEVPKEY_Device_BusReportedDeviceDesc))
}

fn string_property(node: u32, key: &DEVPROPKEY) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut ty = DEVPROPTYPE(0);
    let mut len = std::mem::size_of_val(&buf) as u32;
    if unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            key,
            &mut ty,
            Some(buf.as_mut_ptr().cast()),
            &mut len,
            0,
        )
    } != CR_SUCCESS
        || ty != DEVPROP_TYPE_STRING
        || len < 2
        || len % 2 != 0
    {
        return None;
    }
    name(buf.get(..len as usize / 2)?)
}

fn name(buf: &[u16]) -> Option<String> {
    let end = buf.iter().position(|&c| c == 0)?;
    let decoded = String::from_utf16_lossy(&buf[..end]);
    let value = decoded.trim();
    (!value.is_empty() && !value.chars().any(char::is_control)).then(|| value.to_owned())
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Handle {
    fn open(path: PCWSTR, access: u32) -> Option<Self> {
        unsafe {
            CreateFileW(
                path,
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                HANDLE::default(),
            )
        }
        .ok()
        .map(Self)
    }

    fn with_preparsed<T>(&self, read: impl FnOnce(PHIDP_PREPARSED_DATA) -> Option<T>) -> Option<T> {
        let mut data = PHIDP_PREPARSED_DATA::default();
        if !unsafe { HidD_GetPreparsedData(self.0, &mut data) }.as_bool() {
            return None;
        }
        let value = read(data);
        let _ = unsafe { HidD_FreePreparsedData(data) };
        value
    }

    fn set_feature(&self, report: &[u8]) -> Option<()> {
        unsafe { HidD_SetFeature(self.0, report.as_ptr().cast(), report.len() as u32) }
            .as_bool()
            .then_some(())
    }

    fn feature(&self, id: u8, len: usize) -> Option<Vec<u8>> {
        let mut report = vec![0; len];
        *report.first_mut()? = id;
        if unsafe { HidD_GetFeature(self.0, report.as_mut_ptr().cast(), len as u32) }.as_bool()
            && report[0] == id
        {
            Some(report)
        } else {
            None
        }
    }

    fn product(&self) -> Option<String> {
        let mut buf = [0u16; 128];
        if unsafe {
            HidD_GetProductString(
                self.0,
                buf.as_mut_ptr().cast(),
                std::mem::size_of_val(&buf) as u32,
            )
        }
        .as_bool()
        {
            name(&buf)
        } else {
            None
        }
    }

    fn io(&self, buffer: Transfer<'_>, deadline: Instant) -> Option<usize> {
        let ms = deadline
            .checked_duration_since(Instant::now())?
            .as_millis()
            .max(1) as u32;
        let event = Handle(unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.ok()?);
        let mut op = OVERLAPPED {
            hEvent: event.0,
            ..Default::default()
        };
        let mut count = 0;
        // Keep both the buffer and OVERLAPPED alive until completion, including
        // after cancellation. Use the operation's event, not the file handle.
        unsafe {
            let submit = match buffer {
                Transfer::Read(buf) => ReadFile(self.0, Some(buf), None, Some(&mut op)),
                Transfer::Write(buf) => WriteFile(self.0, Some(buf), None, Some(&mut op)),
            };
            match submit {
                Ok(()) => GetOverlappedResult(self.0, &op, &mut count, false).ok()?,
                Err(err) if err.code() == ERROR_IO_PENDING.to_hresult() => {
                    if GetOverlappedResultEx(self.0, &op, &mut count, ms, false).is_err() {
                        let _ = CancelIoEx(self.0, Some(&op));
                        let _ = GetOverlappedResult(self.0, &op, &mut count, true);
                        return None;
                    }
                }
                Err(_) => return None,
            }
        }
        Some(count as usize)
    }

    fn query<T>(
        &self,
        request: &[u8],
        input_len: u16,
        parse: impl FnMut(&[u8]) -> Option<T>,
    ) -> Option<T> {
        self.query_until(request, input_len, Instant::now() + QUERY_TIMEOUT, parse)
    }

    fn query_until<T>(
        &self,
        request: &[u8],
        input_len: u16,
        deadline: Instant,
        mut parse: impl FnMut(&[u8]) -> Option<T>,
    ) -> Option<T> {
        if self.io(Transfer::Write(request), deadline)? != request.len() {
            return None;
        }
        let mut buf = vec![0; usize::from(input_len)];
        for _ in 0..16 {
            let n = self.io(Transfer::Read(&mut buf), deadline)?;
            if let Some(value) = parse(buf.get(..n)?) {
                return Some(value);
            }
        }
        None
    }
}

enum Transfer<'a> {
    Read(&'a mut [u8]),
    Write(&'a [u8]),
}

#[derive(Debug, PartialEq, Eq)]
enum Receiver {
    Logitech,
    Hidpp(u8),
    Atk,
    Rongyuan,
}

fn receiver(vid: u16, pid: u16, caps: &HIDP_CAPS) -> Option<Receiver> {
    let reports = (caps.InputReportByteLength, caps.OutputReportByteLength);
    match (vid, pid, caps.UsagePage, caps.Usage) {
        (0x046d, 0x0af7, 0xffa0, 1) if reports == (64, 64) => Some(Receiver::Logitech),
        (0x046d, 0xc52b | 0xc532 | 0xc548, 0xff00, 2) if reports == (20, 20) => {
            Some(Receiver::Hidpp(6))
        }
        (
            0x046d,
            0xc539 | 0xc53a | 0xc53d | 0xc53f | 0xc541 | 0xc545 | 0xc547 | 0xc54d,
            0xff00,
            2,
        ) if reports == (20, 20) => Some(Receiver::Hidpp(1)),
        (0x373b, 0x11d9, 0xff02, 2) if reports == (17, 17) => Some(Receiver::Atk),
        (0x3151, 0x5038, 0xffff, 2) if (7..=65).contains(&caps.FeatureReportByteLength) => {
            Some(Receiver::Rongyuan)
        }
        _ => None,
    }
}

fn usb_readings(out: &mut Vec<(String, u8)>) {
    let guid = unsafe { HidD_GetHidGuid() };
    let paths = list(
        |len| unsafe {
            CM_Get_Device_Interface_List_SizeW(
                len,
                &guid,
                PCWSTR::null(),
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        },
        |buf| unsafe {
            CM_Get_Device_Interface_ListW(
                &guid,
                PCWSTR::null(),
                buf,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        },
    );
    let mut additional = HashMap::<String, (u8, bool)>::new();
    for raw in strings(&paths) {
        let mut path_string = String::from_utf16_lossy(raw);
        path_string.make_ascii_lowercase();
        let Some((vendor, product, interface)) = usb_ids(&path_string) else {
            continue;
        };
        let path = PCWSTR(raw.as_ptr());
        let Some(meta) = Handle::open(path, 0) else {
            continue;
        };
        let mut attrs = HIDD_ATTRIBUTES {
            Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
            ..Default::default()
        };
        if !unsafe { HidD_GetAttributes(meta.0, &mut attrs) }.as_bool()
            || (attrs.VendorID, attrs.ProductID) != (vendor, product)
        {
            continue;
        }
        // Inspect each HID descriptor only once, including generic devices
        // where Battery Strength is obtained from the same parsed descriptor.
        let Some((caps, kind)) = meta.with_preparsed(|data| {
            let mut caps = HIDP_CAPS::default();
            if unsafe { HidP_GetCaps(data, &mut caps) } != HIDP_STATUS_SUCCESS {
                return None;
            }
            let kind = receiver(vendor, product, &caps);
            if kind.is_none() && !usb::known(vendor, product) {
                if let Some((name, pct)) = standard::read(&meta, &caps, data) {
                    additional.entry(name).or_insert((pct, false));
                }
                return None;
            }
            Some((caps, kind))
        }) else {
            continue;
        };
        if let Some(Receiver::Hidpp(slots)) = kind {
            if let Some(h) = Handle::open(path, GENERIC_READ.0 | GENERIC_WRITE.0) {
                hidpp::read(&h, slots, out);
            }
        } else if kind == Some(Receiver::Logitech) {
            if let Some(pct) = Handle::open(path, GENERIC_READ.0 | GENERIC_WRITE.0)
                .and_then(|h| logitech_battery(&h))
            {
                out.push(("Logitech G PRO X 2 LIGHTSPEED".into(), pct));
            }
        } else if kind == Some(Receiver::Atk) {
            if let Some(pct) = Handle::open(path, GENERIC_READ.0 | GENERIC_WRITE.0)
                .and_then(|h| atk_battery(&h, &caps))
            {
                out.push((
                    meta.product()
                        .filter(|s| !s.starts_with("Wireless mouse"))
                        .unwrap_or_else(|| "ATK wireless mouse".into()),
                    pct,
                ));
            }
        } else if kind == Some(Receiver::Rongyuan) {
            if let Some(pct) = rongyuan_keyboard_battery(&meta, caps.FeatureReportByteLength) {
                out.push(("Wireless keyboard".into(), pct));
            }
        } else {
            if let Some((name, pct, cable)) =
                usb::read(path, &meta, vendor, product, interface, &caps)
            {
                let entry = additional.entry(name).or_insert((pct, cable));
                if cable && !entry.1 {
                    *entry = (pct, true);
                }
            }
        }
    }
    out.extend(additional.into_iter().map(|(name, (pct, _))| (name, pct)));
}

fn usb_ids(path: &str) -> Option<(u16, u16, u8)> {
    // Bluetooth HID paths are enumerated by the same API. A USB interface
    // starts with its USB VID/PID, not a Bluetooth service GUID.
    let hardware = path.strip_prefix(r"\\?\hid#")?.split('#').next()?;
    let mut segments = hardware.split('&');
    let vendor = u16::from_str_radix(segments.next()?.strip_prefix("vid_")?, 16).ok()?;
    let product = u16::from_str_radix(segments.next()?.strip_prefix("pid_")?, 16).ok()?;
    let interface = match segments.find_map(|part| part.strip_prefix("mi_")) {
        Some(value) => u8::from_str_radix(value, 16).ok()?,
        None => 0,
    };
    Some((vendor, product, interface))
}

// PRO X 2 legacy battery request, as documented by Sapd/HeadsetControl's
// LogitechGProX2Lightspeed. The output report requests status; it sets no option.
fn logitech_battery(h: &Handle) -> Option<u8> {
    if let Some(pct) = centurion_battery(h) {
        return pct;
    }
    let mut req = [0; 64];
    req[..10].copy_from_slice(&[0x51, 0x08, 0, 0x03, 0x1a, 0, 0x03, 0, 0x04, 0x0a]);
    h.query(&req, 64, logitech_reply)?
}

// Newer firmware exposes BatterySoC (0x0104) through the Centurion bridge
// (0x0003). Only root lookups and a single-frame get-status are needed.
const LOGI_SW_ID: u8 = 0x0d;

fn centurion_frame(payload: &[u8]) -> [u8; 64] {
    let mut frame = [0; 64];
    frame[0] = 0x51;
    frame[1] = (payload.len() + 1) as u8;
    frame[3..3 + payload.len()].copy_from_slice(payload);
    frame
}

fn centurion_payload(frame: &[u8]) -> Option<&[u8]> {
    if *frame.first()? != 0x51 || *frame.get(2)? != 0 {
        return None;
    }
    frame.get(3..2 + usize::from(frame[1]))
}

fn centurion_bridge_reply(frame: &[u8], bridge: u8, feature: u8) -> Option<u8> {
    let p = centurion_payload(frame)?;
    if p.len() < 8 || p[..2] != [bridge, 0x10] || p[4..7] != [0, feature, LOGI_SW_ID] {
        return None;
    }
    Some(p[7])
}

// Outer None requests legacy fallback; inner None means known-disconnected.
fn centurion_battery(h: &Handle) -> Option<Option<u8>> {
    let req = centurion_frame(&[0, LOGI_SW_ID, 0, 3]);
    let bridge = h
        .query(&req, 64, |r| {
            let p = centurion_payload(r)?;
            (p.len() >= 3 && p[..2] == [0, LOGI_SW_ID]).then(|| p[2])
        })
        .filter(|index| *index != 0)?;
    let req = centurion_frame(&[bridge, LOGI_SW_ID]);
    if h.query(&req, 64, |r| {
        let p = centurion_payload(r)?;
        (p.len() >= 6 && p[..2] == [bridge, LOGI_SW_ID]).then(|| p[4..6] != [0, 0])
    }) == Some(false)
    {
        return Some(None);
    }
    let req = centurion_frame(&[bridge, 0x10 | LOGI_SW_ID, 0, 5, 0, 0, LOGI_SW_ID, 1, 4]);
    let feature = h
        .query(&req, 64, |r| centurion_bridge_reply(r, bridge, 0))
        .filter(|index| *index != 0)?;
    let req = centurion_frame(&[bridge, 0x10 | LOGI_SW_ID, 0, 3, 0, feature, LOGI_SW_ID]);
    h.query(&req, 64, |r| centurion_bridge_reply(r, bridge, feature))
        .filter(|pct| *pct <= 100)
        .map(Some)
}

fn logitech_reply(r: &[u8]) -> Option<Option<u8>> {
    if r.len() >= 7 && r[..2] == [0x51, 0x05] && r[6] == 0 {
        return Some(None); // Headset powered off, despite the receiver being present.
    }
    if r.len() >= 13 && r[..2] == [0x51, 0x0b] && r[8] == 0x04 && r[10] <= 100 {
        return Some(Some(r[10]));
    }
    None
}

// Kysona/ATK report 08 (Wireless Battery v1.0.4, src/drivers/kysona.cpp).
// Command 03 checks that the mouse is online; 04 requests battery telemetry.
fn atk_battery(h: &Handle, caps: &HIDP_CAPS) -> Option<u8> {
    let query = |cmd| {
        let mut req = vec![0; usize::from(caps.OutputReportByteLength)];
        req[0] = 8;
        req[1] = cmd;
        req[16] = checksum(&req[..16]);
        h.query(&req, caps.InputReportByteLength, |r| atk_reply(r, cmd))
    };
    if query(3)? != 1 {
        return None;
    }
    query(4).filter(|pct| *pct <= 100)
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0x55, |acc, &b| acc.wrapping_sub(b))
}

fn atk_reply(r: &[u8], cmd: u8) -> Option<u8> {
    if r.len() >= 17 && r[..2] == [8, cmd] && r[16] == checksum(&r[..16]) {
        Some(r[6])
    } else {
        None
    }
}

// Rongyuan's F7 receiver-status poll (BatteryTray's RongyuanDongleProvider).
// Slot 0 is the keyboard. Zero is not a reliable reading on this protocol.
fn rongyuan_keyboard_battery(h: &Handle, len: u16) -> Option<u8> {
    let mut req = vec![0u8; usize::from(len)];
    req[1] = 0xf7;
    if !unsafe { HidD_SetFeature(h.0, req.as_ptr().cast(), u32::from(len)) }.as_bool() {
        return None;
    }
    std::thread::sleep(Duration::from_millis(20));
    let mut reply = vec![0u8; usize::from(len)];
    if !unsafe { HidD_GetFeature(h.0, reply.as_mut_ptr().cast(), u32::from(len)) }.as_bool() {
        return None;
    }
    rongyuan_keyboard_reply(&reply)
}

fn rongyuan_keyboard_reply(reply: &[u8]) -> Option<u8> {
    match reply {
        [0, 0, pct @ 1..=100, _, 0, ..] => Some(*pct),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_sample_per_device_for_history_and_display() {
        let input = vec![
            ("Headset".into(), 98),
            ("Mouse".into(), 30),
            ("MOUSE".into(), 15),
            ("headset".into(), 42),
            ("Keyboard".into(), 80),
        ];
        assert_eq!(
            merge_levels(input, 3),
            vec![
                ("headset".into(), 42, "USB"),
                ("Mouse".into(), 30, "Bluetooth"),
                ("Keyboard".into(), 80, "USB"),
            ]
        );
    }

    #[test]
    fn usb_paths_distinguish_interfaces_and_bluetooth_services() {
        assert_eq!(
            usb_ids(r"\\?\hid#vid_1532&pid_0290&mi_02&col01#7&abcd"),
            Some((0x1532, 0x0290, 2))
        );
        assert_eq!(
            usb_ids(r"\\?\hid#vid_046d&pid_c548#7&abcd"),
            Some((0x046d, 0xc548, 0))
        );
        assert_eq!(
            usb_ids(r"\\?\hid#{00001812-0000-1000-8000-00805f9b34fb}_vid&00021532_pid&0290#7&abcd"),
            None
        );
        assert_eq!(
            usb_ids(r"\\?\hid#vid_1532&pid_0290&mi_invalid#7&abcd"),
            None
        );
    }

    #[test]
    fn projection_requires_stable_discharge_and_restarts_after_a_gap_or_charge() {
        let start = Instant::now();
        let mut trend = Trend::new(start, 83);
        for i in 1..=180 {
            assert_eq!(trend.minutes(), None);
            trend.observe(start + Duration::from_secs(i * 10), 83 - (i / 60) as u8);
        }
        assert_eq!(trend.minutes(), Some(800));
        trend.observe(start + Duration::from_secs(1810), 81);
        assert_eq!(trend.minutes(), None);
        trend.observe(start + Duration::from_secs(9000), 78);
        assert_eq!(trend.initial, 78);
        assert_eq!(trend.minutes(), None);
        trend.observe(start + Duration::from_secs(9010), 50);
        assert_eq!(trend.initial, 50);
    }

    #[test]
    fn pnp_filter_accepts_mixed_case_and_rejects_partial_bus_names() {
        let id: Vec<_> = r"BthLE\Dev_123".encode_utf16().collect();
        assert!(starts_with_id(&id, b"BTHLE\\DEV_"));
        assert!(!starts_with_id(&id[..5], b"BTHLE\\"));
        assert!(!starts_with_id(&id, b"BTHLEDEVICE\\"));
        // A non-ASCII UTF-16 code unit with the same low byte is not ASCII.
        assert!(!starts_with_id(&[0x0142], b"B"));
    }

    #[test]
    fn bluetooth_services_need_a_device_parent() {
        assert!(is_bt_device(r"BTHENUM\DEV_AABBCCDDEEFF\1"));
        assert!(is_bt_device(r"BTHLE\DEV_AABBCCDDEEFF\2"));
        assert!(!is_bt_device(r"BTHLEDEVICE\{0000180F}\3"));
        assert!(!is_bt_device(r"BTHENUM\{0000110B}\4"));
        assert!(!is_bt_device(r"HID\DEV_AABBCCDDEEFF\5"));
    }

    #[test]
    fn hidpp_is_limited_to_known_receivers_and_long_reports() {
        let mut caps = HIDP_CAPS {
            UsagePage: 0xff00,
            Usage: 2,
            InputReportByteLength: 20,
            OutputReportByteLength: 20,
            ..Default::default()
        };
        for pid in [0xc52b, 0xc532, 0xc548] {
            assert_eq!(receiver(0x046d, pid, &caps), Some(Receiver::Hidpp(6)));
        }
        assert_eq!(receiver(0x046d, 0xc539, &caps), Some(Receiver::Hidpp(1)));
        assert_eq!(receiver(0x046d, 0xc33f, &caps), None);
        caps.Usage = 1;
        assert_eq!(receiver(0x046d, 0xc548, &caps), None);
        caps.Usage = 2;
        caps.InputReportByteLength = 7;
        assert_eq!(receiver(0x046d, 0xc548, &caps), None);
    }

    #[test]
    fn receiver_requires_known_ids_and_matching_collection() {
        let mut caps = HIDP_CAPS {
            UsagePage: 0xffa0,
            Usage: 1,
            InputReportByteLength: 64,
            OutputReportByteLength: 64,
            ..Default::default()
        };
        assert_eq!(receiver(0x046d, 0x0af7, &caps), Some(Receiver::Logitech));
        assert_eq!(receiver(0x046d, 0x0af8, &caps), None);
        assert_eq!(receiver(0x373b, 0x11d9, &caps), None);
        caps.UsagePage = 0xff02;
        caps.Usage = 2;
        caps.InputReportByteLength = 17;
        assert_eq!(receiver(0x373b, 0x11d9, &caps), None);
        caps.OutputReportByteLength = 17;
        assert_eq!(receiver(0x373b, 0x11d9, &caps), Some(Receiver::Atk));
        caps.UsagePage = 0xffff;
        caps.FeatureReportByteLength = 65;
        assert_eq!(receiver(0x3151, 0x5038, &caps), Some(Receiver::Rongyuan));
        caps.FeatureReportByteLength = 66;
        assert_eq!(receiver(0x3151, 0x5038, &caps), None);
    }

    #[test]
    fn logitech_filters_unrelated_reports_and_handles_offline() {
        let mut r = [0; 64];
        r[..2].copy_from_slice(&[0x51, 0x03]);
        assert_eq!(logitech_reply(&r), None);
        r[1] = 0x05;
        assert_eq!(logitech_reply(&r), Some(None));
        r[1] = 0x0b;
        r[8] = 4;
        r[10] = 82;
        assert_eq!(logitech_reply(&r[..12]), None);
        assert_eq!(logitech_reply(&r), Some(Some(82)));
        r[10] = 255;
        assert_eq!(logitech_reply(&r), None);
    }

    #[test]
    fn atk_reply_requires_matching_command_and_checksum() {
        let mut r = [0; 32];
        r[..2].copy_from_slice(&[8, 4]);
        r[6] = 48;
        r[16] = 0x19;
        assert_eq!(atk_reply(&r[..16], 4), None);
        assert_eq!(atk_reply(&r, 3), None);
        assert_eq!(atk_reply(&r, 4), Some(48));
        r[6] ^= 1;
        assert_eq!(atk_reply(&r, 4), None);
    }

    #[test]
    fn centurion_requires_matching_bridge_feature_and_software_id() {
        let frame = centurion_frame(&[3, 0x10, 0, 4, 0, 5, LOGI_SW_ID, 67]);
        assert_eq!(centurion_bridge_reply(&frame, 3, 5), Some(67));
        assert_eq!(centurion_bridge_reply(&frame, 3, 0), None);
        assert_eq!(centurion_bridge_reply(&frame[..10], 3, 5), None);
        let mut ack = frame;
        ack[4] |= LOGI_SW_ID;
        assert_eq!(centurion_bridge_reply(&ack, 3, 5), None);
    }

    #[test]
    fn rongyuan_rejects_disconnected_error_and_empty_slots() {
        assert_eq!(rongyuan_keyboard_reply(&[0, 0, 81, 0, 0, 1, 1]), Some(81));
        assert_eq!(rongyuan_keyboard_reply(&[0, 0, 81, 0, 1, 1, 1]), None);
        assert_eq!(rongyuan_keyboard_reply(&[0, 1, 81, 0, 0, 1, 1]), None);
        assert_eq!(rongyuan_keyboard_reply(&[0, 0, 0, 0, 0, 1, 1]), None);
    }

    #[test]
    #[ignore = "queries currently connected peripherals"]
    fn live_peripherals() {
        eprintln!("{:?}", readings());
    }
}
