//! Wall-clock timestamps survive sleep and restart. Instant is only used for live trends.
use super::*;
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};

const DAY: u64 = 86400;
const VERSION: &str = "ComfyTray batteries v3";
const LIMIT: usize = 128;

pub(super) fn seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn local_time(stamp: u64) -> Option<SYSTEMTIME> {
    let ticks = stamp.checked_add(11644473600)?.checked_mul(10000000)?;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&file, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(local)
}

impl Reading {
    fn visible(&self, now: u64) -> bool {
        self.stamp > 0 && now.saturating_sub(self.stamp) < DAY
    }
    pub(super) fn is_fresh(&self) -> bool {
        self.fresh && self.trend.last.elapsed() < Duration::from_secs(20)
    }
}

pub fn levels() -> Vec<(String, u8)> {
    let now = seconds();
    SOURCES
        .lock()
        .map(|rows| {
            rows.iter()
                .filter(|r| r.visible(now))
                .map(|r| (r.name.clone(), r.trend.level))
                .collect()
        })
        .unwrap_or_default()
}

pub fn fresh(name: &str, pct: u8) -> bool {
    SOURCES.lock().is_ok_and(|rows| {
        rows.iter()
            .any(|r| r.name.eq_ignore_ascii_case(name) && r.trend.level == pct && r.is_fresh())
    })
}

type Sample = (String, u8, &'static str);

// Only check cached Bluetooth devices missing from this poll. Sleeping paired
// peripherals can have a non-present (phantom) node. Do not equate errors or
// a missing adapter with an explicit unpair.
pub(super) fn unpaired(samples: &[Sample]) -> Vec<String> {
    let ids: Vec<_> = SOURCES
        .lock()
        .map(|rows| {
            rows.iter()
                .filter(|r| {
                    r.source == "Bluetooth"
                        && !r.instance.is_empty()
                        && !samples.iter().any(|s| s.0.eq_ignore_ascii_case(&r.name))
                })
                .map(|r| r.instance.clone())
                .collect()
        })
        .unwrap_or_default();
    let mut adapter = None;
    ids.into_iter()
        .filter(|id| {
            let wide: Vec<_> = id.encode_utf16().chain([0]).collect();
            let mut node = 0;
            let missing = match unsafe {
                CM_Locate_DevNodeW(&mut node, PCWSTR(wide.as_ptr()), CM_LOCATE_DEVNODE_PHANTOM)
            } {
                CR_SUCCESS => {
                    byte_property(
                        node,
                        &DEVPKEY_DeviceContainer_IsPaired,
                        DEVPROP_TYPE_BOOLEAN,
                    ) == Some(0)
                }
                CR_NO_SUCH_DEVNODE => true,
                _ => false,
            };
            missing && *adapter.get_or_insert_with(radio_available)
        })
        .collect()
}

fn radio_available() -> bool {
    use windows::Win32::Devices::Bluetooth::*;
    let params = BLUETOOTH_FIND_RADIO_PARAMS {
        dwSize: std::mem::size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
    };
    unsafe {
        let mut radio = HANDLE::default();
        let Ok(search) = BluetoothFindFirstRadio(&params, &mut radio) else {
            return false;
        };
        let _ = BluetoothFindRadioClose(search);
        let _ = CloseHandle(radio);
        true
    }
}

pub(super) fn update(
    rows: &mut Vec<Reading>,
    samples: &[Sample],
    instances: &HashMap<String, String>,
    removed: &[String],
    stamp: u64,
) {
    let now = Instant::now();
    rows.retain(|r| r.visible(stamp) && !removed.contains(&r.instance));
    for r in rows.iter_mut() {
        r.fresh = false;
        r.stamp = r.stamp.min(stamp);
    }
    for (name, level, source) in samples {
        let instance = if *source == "Bluetooth" {
            instances.get(name).cloned().unwrap_or_default()
        } else {
            String::new()
        };
        // Windows keeps the Bluetooth instance ID when a user renames a device.
        // Do not retain the old caption for another day.
        if !instance.is_empty() {
            rows.retain(|r| {
                !r.instance.eq_ignore_ascii_case(&instance) || r.name.eq_ignore_ascii_case(name)
            });
        }
        if let Some(r) = rows.iter_mut().find(|r| r.name.eq_ignore_ascii_case(name)) {
            if r.source != *source || r.instance != instance {
                r.trend = Trend::new(now, *level);
            }
            r.trend.observe(now, *level);
            r.stamp = stamp;
            r.instance = instance;
            r.source = source;
            r.fresh = true;
        } else {
            if rows.len() >= LIMIT {
                let oldest = rows
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, r)| (r.fresh, r.stamp))
                    .unwrap()
                    .0;
                rows.remove(oldest);
            }
            rows.push(Reading {
                name: name.clone(),
                source,
                stamp,
                instance,
                trend: Trend::new(now, *level),
                fresh: true,
            });
        }
    }
    rows.sort_unstable_by(|a, b| a.name.cmp(&b.name));
}

fn decode(data: &str, modified: u64, now: u64) -> Vec<Reading> {
    let mut rows = Vec::<Reading>::new();
    let mut add = |name: &str, level: u8, stamp: u64, source: &'static str, instance: &str| {
        if rows.len() >= LIMIT
            || level > 100
            || name.trim().is_empty()
            || name.len() > 2048
            || instance.len() > 2048
            || name.contains(['\0', '\r', '\n', '\t'])
            || instance.contains(['\0', '\r', '\n', '\t'])
            || rows.iter().any(|r| r.name.eq_ignore_ascii_case(name))
        {
            return;
        }
        if !instance.is_empty()
            && (source != "Bluetooth" || !is_bt_device(&instance.to_ascii_uppercase()))
        {
            return;
        }
        let row = Reading {
            name: name.into(),
            source,
            stamp: stamp.min(now),
            instance: instance.into(),
            trend: Trend::new(Instant::now(), level),
            fresh: false,
        };
        if row.visible(now) {
            rows.push(row)
        }
    };
    if data.lines().next() == Some(VERSION) {
        for line in data.lines().skip(1) {
            let mut fields = line.split('\t');
            let (Some(name), Some(pct), Some(stamp), Some(source), Some(id), None) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) else {
                continue;
            };
            let source = match source {
                "USB" => "USB",
                "Bluetooth" => "Bluetooth",
                "legacy" => "legacy",
                _ => continue,
            };
            if let (Ok(level), Ok(stamp)) = (pct.parse(), stamp.parse()) {
                add(name, level, stamp, source, id)
            }
        }
    } else {
        for (name, level) in crate::parse_battery_cache(data) {
            add(&name, level, modified, "legacy", "")
        }
    }
    rows
}

fn encode(rows: &[Reading]) -> String {
    let mut out = format!("{VERSION}\n");
    for r in rows {
        if !r.name.contains(['\0', '\r', '\n', '\t'])
            && !r.instance.contains(['\0', '\r', '\n', '\t'])
        {
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                r.name, r.trend.level, r.stamp, r.source, r.instance
            ));
        }
    }
    out
}

pub fn restore() {
    let Some(path) = crate::battery_cache_path() else {
        return;
    };
    let Ok(meta) = path.metadata() else { return };
    if meta.len() > 1024 * 1024 {
        return;
    }
    let Ok(data) = fs::read_to_string(path) else {
        return;
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|v| v.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default()
        .as_secs();
    if let Ok(mut rows) = SOURCES.lock() {
        *rows = decode(&data, modified, seconds())
    }
}

// Checkpoint unchanged percentages at most once per five minutes. Flush the
// exact sample when the device goes quiet, the application exits or Windows ends the session.
type Key = Vec<(String, u8, &'static str, String, bool)>;
static SAVED: Mutex<Option<(Key, u64)>> = Mutex::new(None);
pub fn persist(force: bool) {
    let Some(path) = crate::battery_cache_path() else {
        return;
    };
    let Ok(mut saved) = SAVED.lock() else { return };
    let Ok(rows) = SOURCES.lock() else { return };
    let latest = rows.iter().map(|r| r.stamp).max().unwrap_or(0);
    let key = rows
        .iter()
        .map(|r| {
            (
                r.name.clone(),
                r.trend.level,
                r.source,
                r.instance.clone(),
                r.fresh,
            )
        })
        .collect::<Key>();
    if saved.as_ref().is_some_and(|(prev, last)| {
        *prev == key && (*last == latest || (!force && latest >= *last && latest - *last < 300))
    }) {
        return;
    }
    if saved.is_none() && rows.is_empty() && !path.exists() {
        *saved = Some((key, latest));
        return;
    }
    let data = encode(&rows);
    drop(rows);
    let temp = path.with_extension("tmp");
    if fs::create_dir_all(path.parent().unwrap()).is_ok()
        && fs::write(&temp, data).is_ok()
        && fs::rename(&temp, &path).is_ok()
    {
        *saved = Some((key, latest));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: u64 = 1_800_000_000;
    const BT: &str = "BTHLE\\DEV_0123456789AB\\instance";

    #[test]
    fn exact_boundary_survives_restart_and_return() {
        let mut rows = Vec::new();
        let reply = [("Mouse".into(), 12, "USB")];
        update(&mut rows, &reply, &HashMap::new(), &[], T);
        assert!(rows[0].is_fresh());
        let data = encode(&rows);
        let mut rows = decode(&data, T + 900, T + DAY - 1);
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].is_fresh());
        assert_eq!(rows[0].stamp, T);
        update(&mut rows, &[], &HashMap::new(), &[], T + DAY);
        assert!(rows.is_empty());
        assert!(decode(&data, T + DAY, T + DAY).is_empty());
        assert!(decode(&encode(&rows), T + DAY, T + DAY).is_empty());
        update(&mut rows, &reply, &HashMap::new(), &[], T + DAY + 1);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].is_fresh());
    }

    #[test]
    fn same_percent_renews_only_responding_device() {
        let mut rows = Vec::new();
        let samples = [
            ("Headset".into(), 56, "USB"),
            ("Mouse".into(), 7, "USB"),
            ("Keyboard".into(), 5, "USB"),
        ];
        update(&mut rows, &samples, &HashMap::new(), &[], T);
        update(&mut rows, &samples[..1], &HashMap::new(), &[], T + DAY - 10);
        assert!(rows
            .iter()
            .filter(|r| r.name != "Headset")
            .all(|r| !r.is_fresh() && r.stamp == T));
        let rows = decode(&encode(&rows), T + DAY, T + DAY);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Headset");
        assert_eq!(rows[0].stamp, T + DAY - 10);
    }

    #[test]
    fn unpair_only_removes_matching_instance_and_usb_can_take_over() {
        let ids = HashMap::from([("Mouse".into(), BT.into())]);
        let mut rows = Vec::new();
        update(
            &mut rows,
            &[
                ("Mouse".into(), 15, "Bluetooth"),
                ("Keyboard".into(), 65, "USB"),
            ],
            &ids,
            &[],
            T,
        );
        let mut rows = decode(&encode(&rows), T, T + 5);
        update(&mut rows, &[], &ids, &[], T + 8);
        assert_eq!(rows.len(), 2);
        let mut alt = decode(&encode(&rows), T, T + 9);
        update(&mut rows, &[], &ids, &[BT.into()], T + 10);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Keyboard");
        update(
            &mut alt,
            &[("mouse".into(), 70, "USB")],
            &ids,
            &[BT.into()],
            T + 10,
        );
        assert_eq!(alt.len(), 2);
        assert!(alt
            .iter()
            .any(|r| r.name == "mouse" && r.instance.is_empty() && r.is_fresh()));
    }

    #[test]
    fn bluetooth_rename_does_not_duplicate_a_card() {
        let mut rows = Vec::new();
        for (i, name) in ["Old Mouse", "New Mouse"].into_iter().enumerate() {
            let ids = HashMap::from([(name.into(), BT.into())]);
            update(
                &mut rows,
                &[(name.into(), 22, "Bluetooth")],
                &ids,
                &[],
                T + i as u64,
            );
        }
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "New Mouse");
    }

    #[test]
    fn legacy_age_not_reset_on_conversion() {
        for data in ["Mouse\t10\n", "ComfyTray batteries v2\nMouse\t10\n"] {
            let rows = decode(data, T, T + DAY - 1);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].source, "legacy");
            assert!(!rows[0].is_fresh());
            assert!(decode(&encode(&rows), T + DAY, T + DAY).is_empty());
            assert!(decode(data, T, T + DAY).is_empty());
        }
    }

    #[test]
    fn bad_records_do_not_extend_or_duplicate_a_reading() {
        let input=format!("{VERSION}\nMouse\t10\t{T}\tUSB\t\nmouse\t20\t{T}\tUSB\t\nBad\t110\t{T}\tUSB\t\nA\t7\tbogus\tUSB\t\nB\t10\t0\tUSB\t\nC\t15\t{T}\tBluetooth\tbad\n");
        let rows = decode(&input, T, T);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].trend.level, 10);
        assert!(local_time(T).is_some());
    }
}
