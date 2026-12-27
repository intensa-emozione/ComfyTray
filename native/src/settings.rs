use super::*;
use std::cell::Cell;
mod visual;
pub(super) use visual::battery_polled;

const KEY: PCWSTR = w!("Software\\ComfyTray");
const VALUE: PCWSTR = w!("Cards");
// Separate defaults for one screen, the main taskbar and additional taskbars.
// Slot 6 is reserved in v1 exports. Never renumber mouse/keyboard/headset.
const RETIRED: u8 = 6;
const MASK: u32 = 0x3ff & !(1 << RETIRED);
const DEFAULT: u32 = MASK | (0x387 << 10) | (MASK << 20);
const LABELS: [&str; 10] = [
    "Другие устройства",
    "Температура CPU",
    "Температура GPU",
    "Интернет",
    "VPN",
    "Раскладка",
    "", // reserved
    "Наушники",
    "Мышь",
    "Клавиатура",
];
pub const MENU: u32 = WM_APP + 12;
const NO_TIPS: u32 = 1 << 30;
const NO_ALERTS: u32 = 1 << 31;

// Read the global flags once for the UI thread, not once per hover tick.
// Writes, imports, display and Windows settings changes invalidate both caches.
fn flags() -> u32 {
    FLAGS.with(|cached| {
        if let Some(value) = cached.get() {
            return value;
        }
        let value = load();
        cached.set(Some(value));
        value
    })
}

pub fn alerts_enabled() -> bool {
    flags() & NO_ALERTS == 0
}
pub fn tips_enabled() -> bool {
    !OPEN.with(Cell::get) && flags() & NO_TIPS == 0
}

const PROFILES: PCWSTR = w!("Software\\ComfyTray\\Profiles");
pub const DESIGNS: [&str; 8] = [
    "Группы",
    "Карточки",
    "Без плашек",
    "Единая",
    "Контур",
    "Линии",
    "Капсулы",
    "Метки",
];
const ORDER: [u8; 9] = [7, 8, 9, 0, 1, 2, 3, 4, 5];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Style {
    pub design: u8,
    pub display: u8,
    pub font: i32,
    pub opacity: u8,
    pub palette: u8,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            design: 0,
            display: 0,
            font: 13,
            opacity: 255,
            palette: 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Profile {
    cards: u32,
    order: [u8; ORDER.len()],
    style: Style,
}

impl Profile {
    fn inherited(flags: u32, multi: bool, primary: bool) -> Self {
        let shift = if !multi {
            0
        } else if primary {
            10
        } else {
            20
        };
        Self {
            cards: (flags >> shift) & MASK,
            order: ORDER,
            style: Style::default(),
        }
    }

    // Version, little-endian mask, style, permutation of card IDs.
    fn encode(self) -> [u8; 18] {
        let mut bytes = [0; 18];
        let s = self.style;
        bytes[0] = 1;
        // Preserve an old clock-only profile as hidden across exports.
        let cards = if self.cards == 0 {
            1 << RETIRED
        } else {
            self.cards
        };
        bytes[1..3].copy_from_slice(&(cards as u16).to_le_bytes());
        bytes[3..8].copy_from_slice(&[s.design, s.display, s.font as u8, s.opacity, s.palette]);
        bytes[8..17].copy_from_slice(&self.order);
        bytes[17] = RETIRED;
        bytes
    }

    fn decode(b: &[u8]) -> Option<Self> {
        if b.len() != 18
            || b[0] != 1
            || b[3] as usize >= DESIGNS.len()
            || b[4] > 3
            || !(11..=16).contains(&b[5])
            || b[6] < 128
            || b[7] > 3
        {
            return None;
        }
        let cards = u16::from_le_bytes([b[1], b[2]]) as u32;
        if cards == 0
            || cards > 0x3ff
            || !b[8..].contains(&RETIRED)
            || !ORDER.iter().all(|id| b[8..].contains(id))
        {
            return None;
        }
        let mut order = ORDER;
        for (slot, id) in order
            .iter_mut()
            .zip(b[8..].iter().copied().filter(|id| *id != RETIRED))
        {
            *slot = id;
        }
        Some(Self {
            cards: cards & MASK,
            order,
            style: Style {
                design: b[3],
                display: b[4],
                font: b[5] as i32,
                opacity: b[6],
                palette: b[7],
            },
        })
    }

    fn apply(&mut self, cmd: i32) {
        match cmd {
            1..=10 => self.cards = change(self.cards, 0, cmd),
            100..=129 if (cmd % 10) < ORDER.len() as i32 => {
                let i = (cmd % 10) as usize;
                match cmd / 10 {
                    10 => self.order.swap(i, i.saturating_sub(1)),
                    11 => self.order.swap(i, (i + 1).min(ORDER.len() - 1)),
                    _ => self.order[..=i].rotate_right(1),
                }
            }
            200..=209 if ((cmd - 200) as usize) < DESIGNS.len() => {
                self.style.design = (cmd - 200) as u8;
            }
            210..=213 => self.style.display = (cmd - 210) as u8,
            221..=226 => self.style.font = cmd - 210,
            428..=555 => self.style.opacity = (cmd - 300) as u8,
            600..=603 => self.style.palette = (cmd - 600) as u8,
            _ => {}
        }
    }
}

pub fn valid_profile(bytes: &[u8]) -> bool {
    Profile::decode(bytes).is_some()
}

fn profile_name(id: &str, multi: bool) -> String {
    format!("{}:{}", if multi { "multi" } else { "single" }, id)
}

unsafe fn display_id(device: &[u16]) -> String {
    let text =
        |s: &[u16]| String::from_utf16_lossy(s.split(|&v| v == 0).next().unwrap_or_default());
    let mut display = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    for index in 0.. {
        if !EnumDisplayDevicesW(
            PCWSTR(device.as_ptr()),
            index,
            &mut display,
            EDD_GET_DEVICE_INTERFACE_NAME,
        )
        .as_bool()
        {
            break;
        }
        if display.StateFlags & DISPLAY_DEVICE_ACTIVE != 0 && display.DeviceID[0] != 0 {
            return text(&display.DeviceID);
        }
    }
    text(device)
}

struct Screen {
    name: Vec<u16>,
    primary: bool,
    multi: bool,
    profile: Profile,
}

unsafe fn screen(monitor: HMONITOR, primary: Option<bool>) -> Option<Screen> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if !GetMonitorInfoW(monitor, &mut info.monitorInfo).as_bool() {
        return None;
    }
    let primary = primary.unwrap_or(info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0);
    let multi = FindWindowW(w!("Shell_SecondaryTrayWnd"), None).is_ok();
    let name = wide(&profile_name(&display_id(&info.szDevice), multi));
    let mut bytes = [0u8; 18];
    let mut len = bytes.len() as u32;
    let status = RegGetValueW(
        HKEY_CURRENT_USER,
        PROFILES,
        PCWSTR(name.as_ptr()),
        RRF_RT_REG_BINARY,
        None,
        Some(bytes.as_mut_ptr().cast()),
        Some(&mut len),
    );
    let profile = (status == ERROR_SUCCESS && len == bytes.len() as u32)
        .then(|| Profile::decode(&bytes))
        .flatten()
        .unwrap_or_else(|| Profile::inherited(load(), multi, primary));
    Some(Screen {
        name,
        primary,
        multi,
        profile,
    })
}

pub fn invalidate() {
    FLAGS.with(|f| f.set(None));
    CACHE.with(|c| c.borrow_mut().clear());
}

fn cached(bar: HWND, primary: Option<bool>) -> Profile {
    if let Some(p) = CACHE.with(|c| c.borrow().iter().find(|e| e.0 == bar).map(|e| e.1)) {
        return p;
    }
    let Some(s) = (unsafe { screen(MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST), primary) })
    else {
        return Profile::inherited(load(), false, true);
    };
    CACHE.with(|c| c.borrow_mut().push((bar, s.profile)));
    s.profile
}

pub fn style(bar: HWND) -> Style {
    cached(bar, None).style
}

fn bit(accent: Accent) -> u32 {
    match accent {
        Accent::Battery(_) | Accent::SavedBattery(_) => 1,
        Accent::Cpu(None) | Accent::Gpu(None) | Accent::Internet(None) | Accent::Vpn(None) => 0,
        Accent::Cpu(_) => 2,
        Accent::Gpu(_) => 4,
        Accent::Internet(_) => 8,
        Accent::Vpn(_) => 16,
        Accent::Language => 32,
    }
}

fn item_bit(item: &Item) -> u32 {
    if matches!(item.2, Accent::Battery(_) | Accent::SavedBattery(_)) {
        return match battery_base(&item.0) {
            "Наушники" => 128,
            "Мышь" => 256,
            "Клавиатура" => 512,
            _ => 1,
        };
    }
    bit(item.2)
}

fn load() -> u32 {
    let mut flags = 0u32;
    let mut len = 4;
    unsafe {
        if RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            VALUE,
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::addr_of_mut!(flags).cast()),
            Some(&mut len),
        ) == ERROR_SUCCESS
        {
            return flags;
        }
    }
    DEFAULT
}

pub(super) fn filter_items(items: &mut Vec<Item>, primary: bool, bar: HWND) {
    let p = cached(bar, Some(primary));
    items.retain(|item| p.cards & item_bit(item) != 0 && item.1 != "—");
    let mut rank = [0; 10];
    for (i, id) in p.order.iter().enumerate() {
        rank[*id as usize] = i;
    }
    items.sort_by_key(|item| rank[item_bit(item).trailing_zeros() as usize]);
}

fn change(flags: u32, shift: usize, cmd: i32) -> u32 {
    let mask = 0x3ff << shift;
    match cmd {
        1..=10 if cmd != 7 => flags ^ ((1u32 << (cmd - 1)) << shift),
        11 => (flags & !mask) | (DEFAULT & mask),
        13 => flags ^ NO_TIPS,
        14 => flags ^ NO_ALERTS,
        _ => flags,
    }
}

thread_local! {
    static FLAGS: Cell<Option<u32>> = const { Cell::new(None) };
    static CACHE: RefCell<Vec<(HWND, Profile)>> = const { RefCell::new(Vec::new()) };
    static PRESSED: Cell<Option<HWND>> = const { Cell::new(None) };
    static TARGET: Cell<Option<(HWND, POINT)>> = const { Cell::new(None) };
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

unsafe fn hit(pt: POINT) -> Option<HWND> {
    let root = GetAncestor(WindowFromPoint(pt), GA_ROOT);
    let panels = PANELS.with(|p| p.try_borrow().ok().map(|v| v.clone()))?;
    for (bar, _, hwnd) in panels {
        if bar.is_invalid() || (root != bar && root != hwnd) {
            continue;
        }
        // The entire physical strip is one target, including padding and gaps.
        if bounds(hwnd)
            .is_some_and(|r| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom)
        {
            return Some(bar);
        }
    }
    None
}

// Layered click-through windows receive no WM_CONTEXTMENU. Only intercept
// right clicks on visible cards. Run the menu outside the hook callback.
unsafe extern "system" fn mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && !OPEN.with(Cell::get) {
        match wp.0 as u32 {
            WM_RBUTTONDOWN => {
                let pt = (*(lp.0 as *const MSLLHOOKSTRUCT)).pt;
                let target = hit(pt);
                PRESSED.with(|p| p.set(target));
                if target.is_some() {
                    return LRESULT(1);
                }
            }
            WM_RBUTTONUP => {
                if let Some(bar) = PRESSED.with(Cell::take) {
                    let pt = (*(lp.0 as *const MSLLHOOKSTRUCT)).pt;
                    if hit(pt) == Some(bar) && TARGET.with(Cell::get).is_none() {
                        if PostMessageW(OWNER.with(Cell::get), MENU, WPARAM(0), LPARAM(0)).is_ok() {
                            TARGET.with(|t| t.set(Some((bar, pt))));
                        }
                    }
                    return LRESULT(1);
                }
            }
            _ => {}
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

pub unsafe fn listen() -> Option<HHOOK> {
    SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), GetModuleHandleW(None).ok()?, 0).ok()
}

unsafe fn save(screen: &Screen, cmd: i32) -> bool {
    let name = PCWSTR(screen.name.as_ptr());
    match cmd {
        11 => matches!(
            RegDeleteKeyValueW(HKEY_CURRENT_USER, PROFILES, name),
            ERROR_SUCCESS | ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND
        ),
        13 | 14 => {
            let next = change(load(), 0, cmd);
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                KEY,
                VALUE,
                REG_DWORD.0,
                Some(std::ptr::addr_of!(next).cast()),
                4,
            ) == ERROR_SUCCESS
        }
        _ => {
            let mut profile = screen.profile;
            profile.apply(cmd);
            let bytes = profile.encode();
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PROFILES,
                name,
                REG_BINARY.0,
                Some(bytes.as_ptr().cast()),
                bytes.len() as u32,
            ) == ERROR_SUCCESS
        }
    }
}

pub unsafe fn popup(owner: HWND, from_settings: bool) {
    // --settings posts 1; the hook posts 0 and remembers the exact taskbar.
    let target = if from_settings {
        None
    } else {
        TARGET.with(Cell::take)
    };
    if OPEN.with(Cell::get) {
        return;
    }
    let mut pt = POINT::default();
    let monitor = match target {
        Some((bar, click)) => {
            pt = click;
            MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST)
        }
        None => {
            if GetCursorPos(&mut pt).is_err() {
                return;
            }
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        }
    };
    let battery = target.is_some_and(|(bar, click)| tooltip::battery_at(click, bar));
    visual::open(owner, monitor, pt, battery);
}

unsafe fn copy_from(owner: HWND, screen: &Screen, available: u32) -> Option<Profile> {
    let copies: Vec<_> = preferences::saved_profiles()
        .into_iter()
        .filter(|(id, _)| id.as_slice() != &screen.name[..screen.name.len() - 1])
        .filter_map(|(id, bytes)| Some((String::from_utf16_lossy(&id), Profile::decode(&bytes)?)))
        .take(128)
        .collect();
    if copies.is_empty() {
        return None;
    }
    let m = CreatePopupMenu().ok()?;
    for (i, (name, profile)) in copies.iter().enumerate() {
        let (mode, device) = name.split_once(':').unwrap_or(("", name));
        let mode = if mode == "single" {
            "Один экран"
        } else {
            "Несколько экранов"
        };
        let model = device.split('#').nth(1).unwrap_or(device);
        let model: String = model
            .chars()
            .filter(|c| !c.is_control() && *c != '&')
            .take(32)
            .collect();
        let design = DESIGNS[profile.style.design as usize];
        let label = wide(&format!("{}. {model} · {mode} · {design}", i + 1));
        let flags = if profile.cards & available != 0 {
            MF_STRING
        } else {
            MF_GRAYED
        };
        let _ = AppendMenuW(m, flags, 1000 + i, PCWSTR(label.as_ptr()));
    }
    let r = bounds(owner).unwrap_or_default();
    let cmd = TrackPopupMenu(
        m,
        TPM_RETURNCMD | TPM_BOTTOMALIGN,
        r.left + 20,
        r.top + (r.bottom - r.top) * 2 / 3,
        0,
        owner,
        None,
    )
    .0;
    let _ = DestroyMenu(m);
    copies.get((cmd - 1000) as usize).map(|p| p.1)
}

#[test]
fn legacy_masks_and_profile_names_are_independent() {
    let flags = 1 | (2 << 10) | (4 << 20) | NO_ALERTS | NO_TIPS;
    assert_eq!(Profile::inherited(flags, false, true).cards, 1);
    assert_eq!(Profile::inherited(flags, true, true).cards, 2);
    assert_eq!(Profile::inherited(flags, true, false).cards, 4);
    assert_ne!(profile_name("A", false), profile_name("A", true));
    assert_ne!(profile_name("A", true), profile_name("B", true));
}

#[test]
fn profile_changes_round_trip() {
    let mut p = Profile::inherited(DEFAULT, false, true);
    p.apply(110);
    assert_eq!(p.order[0], ORDER[1]);
    p.apply(101);
    assert_eq!(p.order, ORDER);
    for cmd in [1, 128, 203, 212, 226, 428, 603] {
        p.apply(cmd);
    }
    assert_eq!(p.order[0], 5);
    assert_eq!(&p.order[1..], &ORDER[..8]);
    assert_eq!(p.cards, MASK ^ 1);
    assert_eq!(
        p.style,
        Style {
            design: 3,
            display: 2,
            font: 16,
            opacity: 128,
            palette: 3
        }
    );
    assert_eq!(Profile::decode(&p.encode()), Some(p));
}

#[test]
fn old_profiles_ignore_the_clock_without_reordering_other_cards() {
    let mut bytes = Profile::inherited(DEFAULT, true, false).encode();
    bytes[8..].copy_from_slice(&[5, 9, 6, 2, 3, 7, 0, 1, 4, 8]);
    bytes[1] |= 64;
    let mut p = Profile::decode(&bytes).unwrap();
    assert_eq!(p.order, [5, 9, 2, 3, 7, 0, 1, 4, 8]);
    assert_eq!(p.cards, MASK);
    p.apply(118);
    assert_eq!(p.order[8], 8);
    assert_eq!(Profile::decode(&p.encode()), Some(p));
    bytes[1..3].copy_from_slice(&64u16.to_le_bytes());
    let hidden = Profile::decode(&bytes).unwrap();
    assert_eq!(hidden.cards, 0);
    assert_eq!(Profile::decode(&hidden.encode()), Some(hidden));
}

#[test]
fn every_design_survives_profile_reload() {
    let mut profile = Profile::inherited(DEFAULT, true, false);
    for design in 0..DESIGNS.len() {
        profile.apply(200 + design as i32);
        assert_eq!(profile.style.design, design as u8);
        assert_eq!(Profile::decode(&profile.encode()), Some(profile));
    }
}

#[test]
fn icon_display_round_trips() {
    let mut p = Profile::inherited(DEFAULT, false, true);
    p.apply(213);
    assert_eq!(p.style.display, 3);
    let bytes = p.encode();
    assert_eq!(bytes[4], 3);
    assert_eq!(Profile::decode(&bytes), Some(p));
}

#[test]
fn reject_corrupt_profiles() {
    let bytes = Profile::inherited(DEFAULT, true, true).encode();
    assert!(valid_profile(&bytes));
    assert!(!valid_profile(&bytes[..17]));
    assert!(!valid_profile(&[0; 19]));
    for (i, value) in [
        (0, 2),
        (2, 4),
        (3, DESIGNS.len() as u8),
        (4, 4),
        (5, 10),
        (5, 17),
        (6, 127),
        (7, 4),
        (8, ORDER[1]),
        (9, 255),
    ] {
        let mut bad = bytes;
        bad[i] = value;
        assert!(!valid_profile(&bad));
    }
}

#[test]
fn global_flags_share_profile_invalidation() {
    FLAGS.with(|f| f.set(Some(NO_ALERTS | NO_TIPS)));
    assert!(!tips_enabled() && !alerts_enabled());
    invalidate();
    assert_eq!(FLAGS.with(Cell::get), None);
}

#[test]
fn menu_profiles_are_independent() {
    for shift in [0, 10, 20] {
        for id in (1..=10).filter(|&id| id != 7) {
            let flags = change(DEFAULT, shift, id);
            assert_eq!((flags ^ DEFAULT).count_ones(), 1);
            assert_eq!(change(flags, shift, 11), DEFAULT);
            assert_eq!(change(flags, shift, id), DEFAULT);
            assert_eq!(change(flags, shift, 0), flags);
        }
    }
    assert_eq!(bit(Accent::Gpu(None)), 0);
    assert_eq!(change(DEFAULT, 0, 7), DEFAULT);
    assert_eq!(change(DEFAULT, 10, 12), DEFAULT);
    assert_eq!(
        change(change(DEFAULT, 0, 13), 20, 14),
        DEFAULT | NO_TIPS | NO_ALERTS
    );
    for (index, title) in LABELS.iter().enumerate().skip(7) {
        let item = (title.to_string(), "40%".into(), Accent::Battery(40));
        assert_eq!(item_bit(&item), 1 << index);
    }
}
