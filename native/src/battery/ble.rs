//! Standard Bluetooth LE Battery Service. No pairing, writes or notifications.
use super::{list, strings, Handle};
use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Devices::{Bluetooth::*, DeviceAndDriverInstallation::*},
        Foundation::GENERIC_READ,
    },
};

fn assigned(uuid: BTH_LE_UUID, number: u16) -> bool {
    unsafe {
        if uuid.IsShortUuid.as_bool() {
            uuid.Value.ShortUuid == number
        } else {
            uuid.Value.LongUuid
                == GUID::from_u128(
                    0x00000000_0000_1000_8000_00805f9b34fb | (u128::from(number) << 96),
                )
        }
    }
}

fn percent(value: &BTH_LE_GATT_CHARACTERISTIC_VALUE) -> Option<u8> {
    (value.DataSize == 1 && value.Data[0] <= 100).then_some(value.Data[0])
}

// A slow radio may consume the entire deadline on one device. Rotate who
// goes first so one timeout cannot permanently starve every subsequent ID.
fn rotate_first<T>(devices: &mut [T], batch: usize) {
    if !devices.is_empty() {
        devices.rotate_left(batch % devices.len());
    }
}

// A synchronous GATT call can wait for the radio for several seconds. Allow
// only one pending batch and keep the regular receiver poll on schedule.
pub(super) fn poll(mut missing: Vec<(u32, Vec<u16>)>) -> Vec<(u32, u8)> {
    use std::{
        sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            mpsc,
        },
        time::{Duration, Instant},
    };
    static BUSY: AtomicBool = AtomicBool::new(false);
    static BATCH: AtomicUsize = AtomicUsize::new(0);
    if missing.is_empty() || BUSY.swap(true, Ordering::AcqRel) {
        return Vec::new();
    }
    rotate_first(&mut missing, BATCH.fetch_add(1, Ordering::Relaxed));
    let (tx, rx) = mpsc::channel();
    let deadline = Instant::now() + Duration::from_millis(900);
    if std::thread::Builder::new()
        .spawn(move || {
            for (node, id) in missing {
                if Instant::now() >= deadline {
                    break;
                }
                if let Some(pct) = level(PCWSTR(id.as_ptr())) {
                    if tx.send((node, pct)).is_err() {
                        break;
                    }
                }
            }
            BUSY.store(false, Ordering::Release);
        })
        .is_err()
    {
        BUSY.store(false, Ordering::Release);
        return Vec::new();
    }
    let mut readings = Vec::new();
    while let Ok(value) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        readings.push(value);
    }
    readings
}

fn level(id: PCWSTR) -> Option<u8> {
    let guid = GUID_BLUETOOTHLE_DEVICE_INTERFACE;
    let paths = list(
        |n| unsafe {
            CM_Get_Device_Interface_List_SizeW(n, &guid, id, CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
        },
        |buf| unsafe {
            CM_Get_Device_Interface_ListW(&guid, id, buf, CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
        },
    );
    let path = strings(&paths).next()?;
    let device = Handle::open(PCWSTR(path.as_ptr()), GENERIC_READ.0)?;
    // Buffers have hard upper bounds. Unusually large service tables are skipped.
    let mut services = [BTH_LE_GATT_SERVICE::default(); 64];
    let mut count = 0;
    unsafe {
        BluetoothGATTGetServices(
            device.0,
            Some(&mut services),
            &mut count,
            BLUETOOTH_GATT_FLAG_NONE,
        )
        .ok()?;
    }
    let service = services
        .get(..count as usize)?
        .iter()
        .find(|s| assigned(s.ServiceUuid, 0x180f))?;
    let mut chars = [BTH_LE_GATT_CHARACTERISTIC::default(); 32];
    unsafe {
        BluetoothGATTGetCharacteristics(
            device.0,
            Some(service),
            Some(&mut chars),
            &mut count,
            BLUETOOTH_GATT_FLAG_NONE,
        )
        .ok()?;
    }
    let ch = chars
        .get(..count as usize)?
        .iter()
        .find(|c| c.IsReadable.as_bool() && assigned(c.CharacteristicUuid, 0x2a19))?;
    let mut value = BTH_LE_GATT_CHARACTERISTIC_VALUE::default();
    unsafe {
        BluetoothGATTGetCharacteristicValue(
            device.0,
            ch,
            std::mem::size_of_val(&value) as u32,
            Some(&mut value),
            None,
            BLUETOOTH_GATT_FLAG_FORCE_READ_FROM_DEVICE,
        )
        .ok()?;
    }
    percent(&value)
}

#[test]
fn one_device_per_deadline_still_reaches_the_whole_list() {
    for batch in 0..6 {
        let mut ids = [1, 2, 3];
        rotate_first(&mut ids, batch);
        assert_eq!(ids[0], batch % 3 + 1);
    }
    rotate_first::<u32>(&mut [], 0);
}

#[test]
fn standard_uuid_and_single_byte_only() {
    let mut uuid = BTH_LE_UUID::default();
    uuid.Value.LongUuid = GUID::from_u128(0x0000180f_0000_1000_8000_00805f9b34fb);
    assert!(assigned(uuid, 0x180f));
    assert!(!assigned(uuid, 0x2a19));
    uuid.IsShortUuid = true.into();
    uuid.Value.ShortUuid = 0x2a19;
    assert!(assigned(uuid, 0x2a19));
    for (len, level, want) in [
        (1, 0, Some(0)),
        (1, 100, Some(100)),
        (2, 50, None),
        (1, 255, None),
        (0, 0, None),
    ] {
        assert_eq!(
            percent(&BTH_LE_GATT_CHARACTERISTIC_VALUE {
                DataSize: len,
                Data: [level]
            }),
            want
        );
    }
}
