use super::*;
use std::{cell::Cell, ffi::OsString, io::Read, os::windows::ffi::OsStringExt};
use windows::{
    core::PWSTR,
    Win32::{
        Globalization::{CompareStringOrdinal, CSTR_EQUAL},
        UI::Controls::Dialogs::*,
    },
};

const ROOT: PCWSTR = w!("Software\\ComfyTray");
const PROFILES: PCWSTR = w!("Software\\ComfyTray\\Profiles");
const CARDS: PCWSTR = w!("Cards");
const LEVELS: PCWSTR = w!("BatteryThresholds");
const WAVES: PCWSTR = w!("BatteryWaves");
pub const ANIMATED: i32 = 5020;
pub const STATIC: i32 = 5021;
pub const EXPORT: i32 = 5010;
pub const IMPORT: i32 = 5011;
const MAGIC: &[u8] = b"ComfyTray\x01";
const MAGIC_V2: &[u8] = b"ComfyTray\x02";
const LIMIT: usize = 8 * 1024 * 1024;
const MAX_PROFILES: usize = 128;
const MAX_NAME: usize = 256;
type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "Файл настроек повреждён или имеет неподдерживаемый формат.";
const READ: &str = "Не удалось прочитать настройки ComfyTray в реестре.";
const WRITE: &str = "Не удалось сохранить все настройки в реестре.";

unsafe fn dword(name: PCWSTR, default: u32) -> Result<u32> {
    let mut value = 0u32;
    let mut len = 4;
    match RegGetValueW(
        HKEY_CURRENT_USER,
        ROOT,
        name,
        RRF_RT_REG_DWORD,
        None,
        Some(std::ptr::addr_of_mut!(value).cast()),
        Some(&mut len),
    ) {
        ERROR_SUCCESS if len == 4 => Ok(value),
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(default),
        _ => Err(READ),
    }
}

unsafe fn read_preset() -> Result<usize> {
    let index = dword(LEVELS, 0)? as usize;
    (index < alerts::PRESETS.len()).then_some(index).ok_or(READ)
}

thread_local! {
    static MOTION: Cell<bool> = Cell::new(cfg!(test) || unsafe { dword(WAVES,1).unwrap_or(1)!=0 });
    static ACTIVE: Cell<usize> = Cell::new(if cfg!(test) { 0 } else {
        unsafe { read_preset().unwrap_or(0) }
    });
}

pub fn waves() -> bool {
    MOTION.with(Cell::get)
}

unsafe fn set_waves(enabled: bool) -> Result<()> {
    set(ROOT, WAVES, REG_DWORD, &u32::from(enabled).to_le_bytes())?;
    MOTION.with(|v| v.set(enabled));
    Ok(())
}

pub fn preset() -> usize {
    ACTIVE.with(Cell::get)
}

unsafe fn set(path: PCWSTR, name: PCWSTR, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<()> {
    if RegSetKeyValueW(
        HKEY_CURRENT_USER,
        path,
        name,
        kind.0,
        Some(data.as_ptr().cast()),
        data.len() as u32,
    ) != ERROR_SUCCESS
    {
        return Err(WRITE);
    }
    Ok(())
}

unsafe fn select(index: usize) -> Result<()> {
    set(ROOT, LEVELS, REG_DWORD, &(index as u32).to_le_bytes())?;
    ACTIVE.with(|active| active.set(index));
    Ok(())
}

pub unsafe fn command(owner: HWND, cmd: i32) {
    let result = match cmd {
        ANIMATED | STATIC => set_waves(cmd == ANIMATED),
        IMPORT | EXPORT => transfer(owner, cmd == EXPORT),
        5000.. if ((cmd - 5000) as usize) < alerts::PRESETS.len() => select((cmd - 5000) as usize),
        _ => return,
    };
    if let Err(message) = result {
        let _ = MessageBoxW(
            owner,
            PCWSTR(wide(message).as_ptr()),
            TITLE,
            MB_OK | MB_ICONERROR,
        );
    }
}

// Names are registry value names, never subkeys. Preserve the original UTF-16 units.
struct Backup {
    cards: u32,
    preset: usize,
    waves: bool,
    profiles: Vec<(Vec<u16>, Vec<u8>)>,
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

pub unsafe fn saved_profiles() -> Vec<(Vec<u16>, Vec<u8>)> {
    snapshot().map(|b| b.profiles).unwrap_or_default()
}

pub(super) fn same_name(a: &[u16], b: &[u16]) -> bool {
    unsafe { CompareStringOrdinal(a, b, true) == CSTR_EQUAL }
}

// Enumerate names separately so imports can check capacity even when
// replacing an unreadable old profile. The callback receives a terminated name.
unsafe fn visit_profiles(mut visit: impl FnMut(HKEY, &[u16], u32) -> Result<()>) -> Result<()> {
    let mut key = HKEY::default();
    match RegOpenKeyExW(HKEY_CURRENT_USER, PROFILES, 0, KEY_QUERY_VALUE, &mut key) {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => return Ok(()),
        ERROR_SUCCESS => (),
        _ => return Err(READ),
    }
    let key = Key(key);
    let mut name = vec![0u16; MAX_NAME + 1];
    let mut size = MAGIC.len() + 16;
    let mut profiles = 0;
    for i in 0.. {
        let mut count = name.len() as u32;
        let mut kind = 0;
        let mut len = 0;
        match RegEnumValueW(
            key.0,
            i,
            PWSTR(name.as_mut_ptr()),
            &mut count,
            None,
            Some(&mut kind),
            None,
            Some(&mut len),
        ) {
            ERROR_NO_MORE_ITEMS => break,
            ERROR_SUCCESS => (),
            _ => return Err(READ),
        }
        if count == 0 || kind != REG_BINARY.0 {
            continue;
        }
        profiles += 1;
        if len as usize > LIMIT || profiles > MAX_PROFILES {
            return Err(READ);
        }
        size += 8 + count as usize * 2 + len as usize;
        if size > LIMIT {
            return Err(READ);
        }
        visit(key.0, &name[..=count as usize], len)?;
    }
    Ok(())
}

unsafe fn snapshot() -> Result<Backup> {
    let mut backup = Backup {
        cards: dword(CARDS, 0x3FFE1FFF)?,
        preset: read_preset()?,
        waves: dword(WAVES, 1)? != 0,
        profiles: Vec::new(),
    };
    visit_profiles(|key, name, mut len| {
        let mut data = vec![0; len as usize];
        if RegGetValueW(
            key,
            None,
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut len),
        ) != ERROR_SUCCESS
            || len as usize != data.len()
            || !settings::valid_profile(&data)
        {
            return Err(READ);
        }
        backup
            .profiles
            .push((name[..name.len() - 1].to_vec(), data));
        Ok(())
    })?;
    Ok(backup)
}

// Detect accidental corruption, including changes to Cards (all 32 bits are meaningful).
fn checksum(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .fold(2166136261, |h, &b| (h ^ b as u32).wrapping_mul(16777619))
}

fn encode(backup: &Backup) -> Vec<u8> {
    let mut bytes = MAGIC_V2.to_vec();
    bytes.extend(backup.cards.to_le_bytes());
    bytes.extend(alerts::PRESETS[backup.preset]);
    bytes.push(backup.waves.into());
    bytes.extend((backup.profiles.len() as u32).to_le_bytes());
    for (name, data) in &backup.profiles {
        bytes.extend((name.len() as u32).to_le_bytes());
        for unit in name {
            bytes.extend(unit.to_le_bytes());
        }
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
    }
    bytes.extend(checksum(&bytes).to_le_bytes());
    bytes
}

fn take<'a>(input: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (part, rest) = input.split_at_checked(n).ok_or(INVALID)?;
    *input = rest;
    Ok(part)
}

fn number(input: &mut &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(take(input, 4)?.try_into().unwrap()))
}

fn decode(bytes: &[u8]) -> Result<Backup> {
    if !(4..=LIMIT).contains(&bytes.len()) {
        return Err(INVALID);
    }
    let (body, sum) = bytes.split_at(bytes.len() - 4);
    if checksum(body).to_le_bytes() != sum {
        return Err(INVALID);
    }
    let legacy = body.starts_with(MAGIC);
    let mut input = body
        .strip_prefix(if legacy { MAGIC } else { MAGIC_V2 })
        .ok_or(INVALID)?;
    let cards = number(&mut input)?;
    let levels = take(&mut input, 3)?;
    let preset = alerts::PRESETS
        .iter()
        .position(|p| p == levels)
        .ok_or(INVALID)?;
    let waves = if legacy {
        true
    } else {
        match take(&mut input, 1)?[0] {
            0 => false,
            1 => true,
            _ => return Err(INVALID),
        }
    };
    let count = number(&mut input)? as usize;
    if count > MAX_PROFILES {
        return Err(INVALID);
    }
    let mut backup = Backup {
        cards,
        preset,
        waves,
        profiles: Vec::new(),
    };
    for _ in 0..count {
        let n = number(&mut input)? as usize;
        if !(1..=MAX_NAME).contains(&n) {
            return Err(INVALID);
        }
        let name: Vec<u16> = take(&mut input, n * 2)?
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        if name.contains(&0) || backup.profiles.iter().any(|(old, _)| same_name(old, &name)) {
            return Err(INVALID);
        }
        let len = number(&mut input)? as usize;
        let data = take(&mut input, len)?;
        if !settings::valid_profile(data) {
            return Err(INVALID);
        }
        backup.profiles.push((name, data.to_vec()));
    }
    if !input.is_empty() {
        return Err(INVALID);
    }
    Ok(backup)
}

fn check_capacity(existing: usize, additions: usize) -> Result<()> {
    if existing + additions > MAX_PROFILES {
        Err("После импорта останется больше 128 профилей. Настройки не изменены.")
    } else {
        Ok(())
    }
}

unsafe fn apply(mut backup: Backup) -> Result<()> {
    // Check for collisions with unrelated value types before the first write.
    dword(CARDS, 0x3FFE1FFF)?;
    dword(LEVELS, 0)?;
    dword(WAVES, 1)?;
    let mut additions = 0;
    for (name, _) in &mut backup.profiles {
        name.push(0);
        let mut len = 0;
        match RegGetValueW(
            HKEY_CURRENT_USER,
            PROFILES,
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut len),
        ) {
            ERROR_SUCCESS => (),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => additions += 1,
            _ => return Err(READ),
        }
    }
    // A valid backup merged with local profiles must still be exportable.
    if additions != 0 {
        let mut existing = 0;
        visit_profiles(|_, _, _| {
            existing += 1;
            Ok(())
        })?;
        check_capacity(existing, additions)?;
    }
    for (name, data) in backup.profiles {
        set(PROFILES, PCWSTR(name.as_ptr()), REG_BINARY, &data)?;
    }
    set(ROOT, CARDS, REG_DWORD, &backup.cards.to_le_bytes())?;
    set_waves(backup.waves)?;
    select(backup.preset)
}

unsafe fn transfer(owner: HWND, save: bool) -> Result<()> {
    let mut path = vec![0u16; 32768];
    if save {
        let default = wide("ComfyTray.comfytray");
        path[..default.len()].copy_from_slice(&default);
    }
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: w!("Настройки ComfyTray (*.comfytray)\0*.comfytray\0"),
        nFilterIndex: 1,
        lpstrDefExt: w!("comfytray"),
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrTitle: if save {
            w!("Экспорт настроек")
        } else {
            w!("Импорт настроек")
        },
        Flags: OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    let chosen = if save {
        GetSaveFileNameW(&mut dialog)
    } else {
        GetOpenFileNameW(&mut dialog)
    };
    if !chosen.as_bool() {
        return if CommDlgExtendedError().0 == 0 {
            Ok(())
        } else {
            Err("Не удалось выбрать файл.")
        };
    }
    let end = path.iter().position(|&c| c == 0).ok_or(INVALID)?;
    let path = OsString::from_wide(&path[..end]);
    if save {
        let bytes = encode(&snapshot()?);
        fs::write(path, bytes).map_err(|_| "Не удалось записать файл настроек.")?;
    } else {
        let mut bytes = Vec::new();
        fs::File::open(path)
            .and_then(|f| f.take(LIMIT as u64 + 1).read_to_end(&mut bytes))
            .map_err(|_| "Не удалось прочитать файл настроек.")?;
        let backup = decode(&bytes)?;
        if MessageBoxW(
            owner,
            w!("Заменить текущие настройки и одноимённые профили? Остальные профили сохранятся."),
            TITLE,
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) != IDYES
        {
            return Ok(());
        }
        apply(backup)?;
        let _ = MessageBoxW(
            owner,
            w!("Настройки импортированы."),
            TITLE,
            MB_OK | MB_ICONINFORMATION,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_levels_and_all_card_bits_round_trip() {
        for preset in 0..alerts::PRESETS.len() {
            let bytes = encode(&Backup {
                cards: 0xffe01234,
                preset,
                waves: preset != 1,
                profiles: vec![],
            });
            let parsed = decode(&bytes).unwrap();
            assert_eq!(parsed.cards, 0xffe01234);
            assert_eq!(parsed.preset, preset);
            assert_eq!(parsed.waves, preset != 1);
            let mut older = bytes[..bytes.len() - 4].to_vec();
            older[..MAGIC.len()].copy_from_slice(MAGIC);
            older.remove(MAGIC.len() + 7);
            older.extend(checksum(&older).to_le_bytes());
            assert!(decode(&older).unwrap().waves);
            for n in 0..bytes.len() {
                assert!(decode(&bytes[..n]).is_err());
            }
            let mut corrupted = bytes;
            corrupted[MAGIC.len()] ^= 1;
            assert!(decode(&corrupted).is_err());
        }
    }

    #[test]
    fn profile_ids_are_preserved_and_case_collisions_rejected() {
        let data = vec![1, 255, 3, 0, 0, 13, 255, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
        let name = "multi:Экран\\ABC".encode_utf16().collect();
        let mut icons = data.clone();
        icons[3] = 7;
        icons[4] = 3;
        let mut backup = Backup {
            cards: 1,
            preset: 1,
            waves: false,
            profiles: vec![
                (name, data.clone()),
                ("single:Экран\\ABC".encode_utf16().collect(), icons),
            ],
        };
        assert_eq!(decode(&encode(&backup)).unwrap().profiles, backup.profiles);
        backup
            .profiles
            .push(("multi:Экран\\abc".encode_utf16().collect(), data));
        assert!(decode(&encode(&backup)).is_err());
    }

    #[test]
    fn merging_profiles_preserves_export_capacity() {
        assert!(check_capacity(MAX_PROFILES, 0).is_ok());
        assert!(check_capacity(MAX_PROFILES - 2, 2).is_ok());
        assert!(check_capacity(MAX_PROFILES - 2, 3).is_err());
    }

    #[test]
    fn rejects_invalid_records_even_with_correct_checksum() {
        let mut backup = Backup {
            cards: 0,
            preset: 0,
            waves: true,
            profiles: vec![],
        };
        let mut bytes = encode(&backup);
        bytes[MAGIC.len() + 4] = 101;
        bytes.truncate(bytes.len() - 4);
        bytes.extend(checksum(&bytes).to_le_bytes());
        assert!(decode(&bytes).is_err());
        for name in [vec![], vec![65, 0, 66], vec![65]] {
            backup.profiles = vec![(name, vec![])];
            assert!(decode(&encode(&backup)).is_err());
        }
    }
}
