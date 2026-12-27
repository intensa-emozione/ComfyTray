#![windows_subsystem = "windows"]
mod alerts;
mod appearance;
mod battery;
mod details;
#[cfg(test)]
mod display_tests;
mod fullscreen;
mod gpu;
mod history;
mod hwinfo;
mod mirror;
mod order;
mod poll;
mod preferences;
mod probe;
mod settings;
mod tooltip;
use settings::{filter_items, Style};
mod space;
mod status;

use std::{
    cell::RefCell,
    fs,
    mem::size_of,
    path::PathBuf,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, Registry::*},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

const TITLE: PCWSTR = w!("ComfyTray");
const CLASS: PCWSTR = w!("ComfyTray.Battery");
const CONTROLLER: PCWSTR = w!("ComfyTray.Controller");
const POLL: Duration = Duration::from_secs(10);
const BATTERY_UPDATED: u32 = WM_APP + 1;
const DEVICE_TIMER: usize = 103;
const WAVE_TIMER: usize = 104;
const SHELL_TIMER: usize = 105;
const FRAME_MS: u32 = 66;
static BATTERY_WAKE: std::sync::OnceLock<std::sync::mpsc::Sender<bool>> =
    std::sync::OnceLock::new();
static READINGS: Mutex<Vec<(String, u8)>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Device {
    Headset,
    Mouse,
    Keyboard,
    Other,
}
fn device(name: &str) -> Device {
    let name = name.to_lowercase();
    for (suffix, kind) in [
        (" (mouse)", Device::Mouse),
        (" (keyboard)", Device::Keyboard),
        (" (headset)", Device::Headset),
    ] {
        if name.ends_with(suffix) {
            return kind;
        }
    }
    if [
        "mx master",
        "mx anywhere",
        "mx vertical",
        "mx ergo",
        "superlight",
        "deathadder",
        "basilisk",
        "trackball",
    ]
    .iter()
    .any(|key| name.contains(key))
    {
        return Device::Mouse;
    }
    if [
        "mx keys",
        "mx mechanical",
        "keychron",
        "nuphy wh80",
        "numpad",
    ]
    .iter()
    .any(|key| name.contains(key))
    {
        return Device::Keyboard;
    }
    if [
        "headset",
        "headphone",
        "pro x 2 lightspeed",
        "airpods",
        "earbuds",
        "galaxy buds",
        "freebuds",
        "inzone buds",
        "wf-1000",
        "wh-1000",
        "\u{0433}\u{0430}\u{0440}\u{043d}\u{0438}\u{0442}\u{0443}\u{0440}",
        "\u{043d}\u{0430}\u{0443}\u{0448}\u{043d}\u{0438}\u{043a}",
    ]
    .iter()
    .any(|v| name.contains(v))
        && !name.contains("mouse")
        && !name.contains("keyboard")
        && !name
            .contains("\u{043a}\u{043b}\u{0430}\u{0432}\u{0438}\u{0430}\u{0442}\u{0443}\u{0440}")
        && !name.contains("\u{043c}\u{044b}\u{0448}")
    {
        Device::Headset
    } else if ["mouse", "\u{043c}\u{044b}\u{0448}", "atk"]
        .iter()
        .any(|v| name.contains(v))
    {
        Device::Mouse
    } else if name.contains("keyboard")
        || name.contains("\u{043a}\u{043b}\u{0430}\u{0432}\u{0438}\u{0430}\u{0442}\u{0443}\u{0440}")
    {
        Device::Keyboard
    } else {
        Device::Other
    }
}

fn device_label(device: Device, name: &str) -> &str {
    match device {
        Device::Headset => "\u{041d}\u{0430}\u{0443}\u{0448}\u{043d}\u{0438}\u{043a}\u{0438}",
        Device::Mouse => "\u{041c}\u{044b}\u{0448}\u{044c}",
        Device::Keyboard => {
            "\u{041a}\u{043b}\u{0430}\u{0432}\u{0438}\u{0430}\u{0442}\u{0443}\u{0440}\u{0430}"
        }
        Device::Other => name,
    }
}

fn remember_readings(previous: &mut Vec<(String, u8)>, current: Vec<(String, u8)>) {
    // Keep distinct models seen together, including while one is sleeping.
    // Preserve the original single-device replacement rule for legacy aliases.
    let mut multi = [false; 4];
    for batch in [&*previous, &current] {
        let mut seen = [false; 4];
        for (name, _) in batch {
            let i = device(name) as usize;
            multi[i] |= seen[i];
            seen[i] = true;
        }
    }
    for (name, percentage) in current {
        let kind = device(&name);
        let matches_device = |previous_name: &str| {
            let previous_kind = device(previous_name);
            kind == previous_kind
                && ((kind != Device::Other && !multi[kind as usize])
                    || name.eq_ignore_ascii_case(previous_name))
        };
        if let Some(index) = previous
            .iter()
            .position(|(previous_name, _)| matches_device(previous_name))
        {
            previous[index] = (name, percentage);
        } else {
            previous.push((name, percentage));
        }
    }
    previous.sort_unstable();
}

fn parse_battery_cache(contents: &str) -> Vec<(String, u8)> {
    let mut readings = Vec::new();
    let mut batch = Vec::new();
    let multi = contents.lines().next() == Some("ComfyTray batteries v2");
    for line in contents.lines() {
        let Some((name, value)) = line.split_once('\t') else {
            continue;
        };
        let name = name.trim();
        let Ok(percentage) = value.trim().parse::<u8>() else {
            continue;
        };
        if name.is_empty() || percentage > 100 || name.contains(['\t', '\r', '\n']) {
            continue;
        }
        batch.push((name.to_owned(), percentage));
        if !multi {
            remember_readings(&mut readings, std::mem::take(&mut batch));
        }
    }
    remember_readings(&mut readings, batch);
    readings
}

fn battery_cache_path() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("ComfyTray")
            .join("battery.txt"),
    )
}

fn load_battery_cache() -> Vec<(String, u8)> {
    battery_cache_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .map(|contents| parse_battery_cache(&contents))
        .unwrap_or_default()
}

fn save_battery_cache(readings: &[(String, u8)]) {
    if readings.is_empty() {
        return;
    }
    let Some(path) = battery_cache_path() else {
        return;
    };
    let mut contents = String::from("ComfyTray batteries v2\n");
    contents.extend(
        readings
            .iter()
            .filter(|(name, percentage)| *percentage <= 100 && !name.contains(['\t', '\r', '\n']))
            .map(|(name, percentage)| format!("{name}\t{percentage}\n")),
    );
    if fs::create_dir_all(path.parent().unwrap_or(path.as_path())).is_ok() {
        let temporary = path.with_extension("tmp");
        if fs::write(&temporary, contents).is_ok() && fs::rename(&temporary, &path).is_err() {
            let _ = fs::remove_file(temporary);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Accent {
    Battery(u8),
    Cpu(Option<i32>),
    Gpu(Option<i32>),
    Internet(Option<bool>),
    Vpn(Option<bool>),
    Language,
    Clock,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Group {
    Power,
    Sensors,
    Status,
    Clock,
}

impl Accent {
    fn group(self) -> Group {
        match self {
            Self::Battery(_) => Group::Power,
            Self::Cpu(_) | Self::Gpu(_) => Group::Sensors,
            Self::Internet(_) | Self::Vpn(_) | Self::Language => Group::Status,
            Self::Clock => Group::Clock,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pill {
    full_title: String,
    icon: Option<(char, i32)>, // Fluent glyph and measured advance
    pad: i32,
    title: String,
    value: String,
    bounds: RECT,
    accent: Accent,
}

fn rgb(red: u8, green: u8, blue: u8) -> COLORREF {
    COLORREF(u32::from(red) | (u32::from(green) << 8) | (u32::from(blue) << 16))
}

fn gradient(value: i32, stops: &[(i32, COLORREF)]) -> COLORREF {
    let mut previous = stops[0];
    if value <= previous.0 {
        return previous.1;
    }
    for &(limit, color) in &stops[1..] {
        if value <= limit {
            let span = limit - previous.0;
            let weight = ((value - previous.0) * 100 + span / 2) / span;
            return mix_color(previous.1, color, weight as u32);
        }
        previous = (limit, color);
    }
    previous.1
}

fn accent_color(accent: Accent) -> COLORREF {
    let red = rgb(239, 139, 145);
    let amber = rgb(231, 197, 137);
    let green = rgb(131, 207, 167);
    match accent {
        Accent::Battery(p) => gradient(
            i32::from(p),
            &[
                (0, red),
                (25, rgb(236, 168, 127)),
                (50, amber),
                (75, rgb(180, 207, 148)),
                (100, green),
            ],
        ),
        Accent::Cpu(Some(t)) | Accent::Gpu(Some(t)) => gradient(
            t,
            &[
                (35, rgb(135, 177, 236)),
                (55, rgb(133, 205, 209)),
                (70, amber),
                (80, rgb(237, 168, 125)),
                (90, red),
            ],
        ),
        Accent::Internet(Some(false)) => red,
        Accent::Internet(Some(true)) | Accent::Vpn(Some(true)) => green,
        Accent::Language => rgb(202, 185, 232),
        Accent::Clock => rgb(172, 201, 235),
        _ => rgb(245, 247, 251),
    }
}

fn mix_color(background: COLORREF, foreground: COLORREF, amount: u32) -> COLORREF {
    fn channel(background: u32, foreground: u32, amount: u32) -> u8 {
        ((background * (100 - amount) + foreground * amount + 50) / 100) as u8
    }

    let background = background.0;
    let foreground = foreground.0;
    rgb(
        channel(background & 0xff, foreground & 0xff, amount),
        channel((background >> 8) & 0xff, (foreground >> 8) & 0xff, amount),
        channel((background >> 16) & 0xff, (foreground >> 16) & 0xff, amount),
    )
}

fn text_color(background: COLORREF) -> COLORREF {
    let red = background.0 & 0xff;
    let green = (background.0 >> 8) & 0xff;
    let blue = (background.0 >> 16) & 0xff;
    if 299 * red + 587 * green + 114 * blue >= 128_000 {
        rgb(32, 38, 50)
    } else {
        rgb(245, 247, 251)
    }
}

#[derive(Default, PartialEq)]
struct Widget {
    bounds: RECT,
    available: i32,
    labels: Vec<Pill>,
    background: COLORREF,
    scale: i32,
    style: Style,
    clock_mask: i32,
    clock_strip: Vec<u32>,
    highlight: bool,
    animate: bool,
}
#[derive(Clone, Copy)]
struct Panel(HWND);

thread_local! {
    static VIEWS: RefCell<std::collections::HashMap<usize, std::rc::Rc<RefCell<Widget>>>> = RefCell::new(Default::default());
    static PANELS: RefCell<Vec<(HWND, bool, HWND)>> = const { RefCell::new(Vec::new()) };
    static OWNER: std::cell::Cell<HWND> = std::cell::Cell::new(HWND::default());
    static TASKBAR_CREATED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static SHELL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static COLORS: RefCell<std::collections::HashMap<usize, Instant>> = RefCell::new(Default::default());
}

impl Panel {
    fn with<T>(self, f: impl FnOnce(&RefCell<Widget>) -> T) -> T {
        // Release the map borrow before calling Win32 (which can reenter wndproc).
        let hwnd = self.0;
        let view = VIEWS.with(|views| {
            views
                .borrow_mut()
                .entry(hwnd.0 as usize)
                .or_default()
                .clone()
        });
        f(&view)
    }
}

fn rect(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}
fn px(n: i32, dpi: i32) -> i32 {
    (n * dpi + 48) / 96
}
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
unsafe fn bounds(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    if hwnd.is_invalid()
        || !IsWindowVisible(hwnd).as_bool()
        || GetWindowRect(hwnd, &mut r).is_err()
        || r.right <= r.left
        || r.bottom <= r.top
    {
        None
    } else {
        Some(r)
    }
}
unsafe fn hide(hwnd: HWND) {
    if IsWindowVisible(hwnd).as_bool() {
        let _ = KillTimer(hwnd, WAVE_TIMER);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

unsafe fn wave_time(animate: bool) -> u64 {
    if animate {
        windows::Win32::System::SystemInformation::GetTickCount64()
    } else {
        u64::MAX
    }
}

// The text meter normalizes all digits to '0'. Changing a temperature
// within the same digit count cannot change any measured run. Validate
// the complete row before changing even one pill, including compact views.
fn same_layout(pill: &Pill, (title, value, accent): &Item) -> bool {
    if *title != pill.full_title {
        return false;
    }
    match (pill.accent, *accent) {
        (Accent::Cpu(Some(_)), Accent::Cpu(Some(_)))
        | (Accent::Gpu(Some(_)), Accent::Gpu(Some(_))) => pill.value.len() == value.len(),
        _ => pill.accent == *accent && pill.value == *value,
    }
}

fn update_values(labels: &mut [Pill], entries: &[Item]) -> Option<RECT> {
    let mut dirty: Option<RECT> = None;
    for (p, (_, value, accent)) in labels.iter_mut().zip(entries) {
        if p.accent == *accent && p.value == *value {
            continue;
        }
        p.value.clone_from(value);
        p.accent = *accent;
        // Include the outer padding of individually tinted cards.
        let mut r = p.bounds;
        r.left -= p.pad;
        r.right += p.pad;
        if let Some(area) = &mut dirty {
            area.left = area.left.min(r.left);
            area.right = area.right.max(r.right);
        } else {
            dirty = Some(r);
        }
    }
    dirty
}

fn colors_fresh(hwnd: HWND) -> bool {
    COLORS.with(|c| {
        c.borrow()
            .get(&(hwnd.0 as usize))
            .is_some_and(|t| t.elapsed() < Duration::from_secs(10))
    })
}

unsafe fn refresh(hwnd: HWND, bar: HWND, primary: bool, readings: &[Item]) {
    let Some(panel) = bounds(bar) else {
        hide(hwnd);
        return;
    };
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(
        MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    )
    .as_bool()
        || panel.bottom > monitor.rcMonitor.bottom
        || panel.top < monitor.rcMonitor.top
        || panel.right - panel.left < panel.bottom - panel.top
    {
        hide(hwnd);
        return;
    }
    let other_widget = FindWindowExW(bar, None, w!("WirelessBatteryWidget"), None)
        .ok()
        .and_then(|h| bounds(h));
    if other_widget.is_some() {
        hide(hwnd);
        return;
    }
    let dpi = GetDpiForWindow(bar).max(96) as i32;
    let mut entries = readings.to_vec();
    filter_items(&mut entries, primary, bar);
    let style = settings::style(bar);
    if entries.is_empty() {
        hide(hwnd);
        return;
    }
    let Some((content_end, mut tray_start, clock_left)) = space::edges(bar, panel, dpi) else {
        hide(hwnd);
        return;
    };
    // Never draw two clocks if a tray control prevents us from covering
    // Explorer's clock. Use one UIA snapshot for placement and masking.
    if !primary {
        if clock_left.map_or(tray_start < panel.right, |x| x >= tray_start) {
            entries.retain(|e| e.2 != Accent::Clock);
        }
        if !entries.iter().any(|e| e.2 == Accent::Clock) {
            tray_start = tray_start.min(clock_left.unwrap_or(tray_start));
        }
    }
    let gap = group_gap(dpi);
    let (top, right, trailing) = if primary {
        let Some(notify) = FindWindowExW(bar, None, w!("TrayNotifyWnd"), None)
            .ok()
            .and_then(|tray| bounds(tray))
        else {
            hide(hwnd);
            return;
        };
        (panel.top + px(2, dpi), notify.left.min(tray_start) - gap, 0)
    } else {
        (panel.top, panel.right.min(tray_start), gap)
    };
    let widget_h = (panel.bottom - top).max(1);
    let available = (right - trailing - content_end.max(panel.left) - px(8, dpi)).max(0);
    let clock_mask = if !primary && entries.iter().any(|e| e.2 == Accent::Clock) {
        clock_left.map_or_else(|| px(112, dpi), |edge| right - edge)
    } else {
        0
    };
    if colors_fresh(hwnd) && GetParent(hwnd).ok() == Some(bar) {
        let actual = bounds(hwnd);
        let reused = Panel(hwnd).with(|cell| {
            let mut view = cell.borrow_mut();
            if actual != Some(view.bounds)
                || view.bounds.top != top
                || view.bounds.bottom != panel.bottom
                || view.bounds.right != right
                || view.scale != dpi
                || view.available != available
                || view.style != style
                || view.clock_mask != clock_mask
                || view.labels.len() != entries.len()
                || view.highlight
                    != (entries.iter().any(|e| alerts::active(e.2)) && settings::alerts_enabled())
                || view.animate != (view.highlight && preferences::waves())
                || !view
                    .labels
                    .iter()
                    .zip(&entries)
                    .all(|(p, e)| same_layout(p, e))
            {
                return None;
            }
            Some(update_values(&mut view.labels, &entries))
        });
        if let Some(dirty) = reused {
            order::ensure(hwnd, bar);
            if let Some(r) = dirty {
                let _ = InvalidateRect(hwnd, Some(&r), false);
                let _ = UpdateWindow(hwnd);
            }
            return;
        }
    }
    let (labels, x) = styled_layout(entries, available, widget_h, dpi, style);
    if labels.is_empty() {
        hide(hwnd);
        return;
    }
    // Every fallback that drops cards retains the clock when present.
    debug_assert!(clock_mask == 0 || labels.iter().any(|p| p.accent == Accent::Clock));
    let width = (x + trailing).max(clock_mask);
    if width > available + trailing {
        hide(hwnd);
        return;
    }
    let left = right - width;
    let mut labels = labels;
    let offset = (width - x - trailing) / 2;
    if offset > 0 {
        for pill in &mut labels {
            pill.bounds.left += offset;
            pill.bounds.right += offset;
        }
    }
    let desired = rect(left, top, right, panel.bottom);
    let (background, clock_strip) = taskbar_colors(bar, desired, dpi, Panel(hwnd), clock_mask);
    let highlight = labels.iter().any(|p| alerts::active(p.accent)) && settings::alerts_enabled();
    let new_view = Widget {
        bounds: desired,
        available,
        labels,
        background,
        scale: dpi,
        style,
        clock_mask,
        clock_strip,
        highlight,
        animate: highlight && preferences::waves(),
    };
    present(hwnd, bar, new_view, Panel(hwnd));
}

type Item = (String, String, Accent);

fn group_gap(dpi: i32) -> i32 {
    px(4, dpi)
}

fn side_padding(dpi: i32) -> i32 {
    px(6, dpi)
}

fn label_gap(title: &str, dpi: i32) -> i32 {
    if title.is_empty() {
        0
    } else {
        content_gap(dpi)
    }
}

fn content_gap(dpi: i32) -> i32 {
    (px(5, dpi) * 2 + 1) / 3
}

fn battery_base(title: &str) -> &str {
    title
        .rsplit_once(" №")
        .filter(|(_, n)| n.parse::<usize>().is_ok())
        .map_or(title, |(base, _)| base)
}

fn battery_entries(readings: &[(String, u8)]) -> Vec<(String, &str, u8)> {
    let mut entries = readings
        .iter()
        .map(|(n, p)| (device(n), n.as_str(), *p))
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.0);
    let mut result = Vec::with_capacity(entries.len());
    for group in entries.chunk_by(|a, b| a.0 == b.0) {
        for (index, &(kind, name, p)) in group.iter().enumerate() {
            let label = device_label(kind, name);
            let title = if kind != Device::Other && group.len() > 1 {
                format!("{label} №{}", index + 1)
            } else {
                label.to_owned()
            };
            result.push((title, name, p));
        }
    }
    result
}

fn battery_items() -> Vec<Item> {
    let Ok(readings) = READINGS.lock() else {
        return Vec::new();
    };
    let low = alerts::low();
    battery_entries(&readings)
        .into_iter()
        .map(|(title, _, p)| {
            (
                title,
                format!("{p}%{}", if p <= low { "!" } else { "" }),
                Accent::Battery(p),
            )
        })
        .collect()
}

#[cfg(test)]
unsafe fn layout(items: Vec<Item>, available: i32, h: i32, dpi: i32) -> (Vec<Pill>, i32) {
    styled_layout(items, available, h, dpi, Style::default())
}

unsafe fn styled_layout(
    mut items: Vec<Item>,
    available: i32,
    h: i32,
    dpi: i32,
    style: Style,
) -> (Vec<Pill>, i32) {
    if available <= 0 || items.is_empty() {
        return (Vec::new(), 0);
    }
    // Keep the font size and every reading as long as possible. On an
    // extremely crowded secondary taskbar drop duplicated batteries first.
    let full_titles: Vec<_> = items.iter().map(|i| (i.2, i.0.clone())).collect();
    style.compact(&mut items);
    let mut row_style = style;
    for level in 0..=8 {
        match level {
            2 if style.display == 0 => Style {
                display: 1,
                ..style
            }
            .compact(&mut items),
            3 | 4 if style.display == appearance::ICONS => {
                let Some((date, _, _)) = items.iter_mut().find(|i| i.2 == Accent::Clock) else {
                    continue;
                };
                if level == 3 {
                    *date = date.chars().take(5).collect();
                } else {
                    date.clear();
                }
            }
            3 | 4 => continue,
            5 if style.display == 2 => continue,
            5 if style.display == appearance::ICONS => {
                // Preserve all readings before dropping any cards.
                row_style.display = 2;
                row_style.compact(&mut items);
            }
            5 => {
                for (title, _, accent) in &mut items {
                    if matches!(accent, Accent::Battery(_)) {
                        let suffix = &title[battery_base(title).len()..];
                        *title = title.chars().take(1).collect::<String>() + suffix;
                    }
                }
            }
            6 if row_style.display == 2 => continue,
            // Try bare values before dropping batteries. Keep the compact
            // labels so the remaining sensors can get their names back.
            6 => row_style.display = 2,
            7 => {
                items.retain(|v| v.2.group() != Group::Power);
                if style.display < 2 {
                    row_style.display = style.display;
                }
            }
            8 => {
                items.retain(|v| v.2.group() == Group::Clock);
                row_style.display = 2;
            }
            _ => {}
        }
        if items.is_empty() {
            break;
        }
        let pad = match level {
            0 => side_padding(dpi),
            1 => px(4, dpi),
            _ => px(3, dpi),
        };
        let (mut labels, mut width) = measure_row(&items, h, dpi, pad, row_style, true);
        if width > available {
            // Keep the original compact layout on crowded taskbars.
            (labels, width) = measure_row(&items, h, dpi, pad, row_style, false);
        }
        if width <= available {
            let mut names = full_titles.into_iter();
            for pill in &mut labels {
                if let Some((_, title)) = names.find(|(kind, _)| *kind == pill.accent) {
                    pill.full_title = title;
                }
            }
            return (labels, width);
        }
    }
    (Vec::new(), 0)
}

unsafe fn measure_row(
    items: &[Item],
    h: i32,
    dpi: i32,
    outer: i32,
    style: Style,
    reserve_value_width: bool,
) -> (Vec<Pill>, i32) {
    let gap = group_gap(dpi);
    // Two neighbouring entries each contribute half of the visual gap.
    // Add the missing half at each outer edge of every rounded group.
    let meter = CreateCompatibleDC(None);
    let inset = card_inset(h, dpi);
    let fonts = RowFonts::new(style, h - 2 * inset, dpi);
    let old = SelectObject(meter, fonts.title);
    let mut x = outer;
    let mut last = None;
    let mut labels = Vec::with_capacity(items.len());
    // Measure the actual strings in the same fonts used for painting.
    for (title, value, accent) in items {
        let icon = fonts.icon.map(|font| {
            SelectObject(meter, font);
            let glyph = appearance::icon(title, *accent);
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(meter, &[glyph as u16], &mut size);
            SelectObject(meter, fonts.title);
            (glyph, size.cx)
        });
        let title = if style.display == 2 || (icon.is_some() && *accent != Accent::Clock) {
            ""
        } else {
            title
        };
        let label = measure_text(meter, title) + label_gap(title, dpi);
        SelectObject(meter, fonts.value);
        let mut value_width = measure_text(meter, value);
        if reserve_value_width {
            let reserve = match accent {
                Accent::Battery(_) => "99%!",
                Accent::Cpu(_) | Accent::Gpu(_) => "125°C",
                _ => "",
            };
            if !reserve.is_empty() {
                value_width = value_width.max(measure_text(meter, reserve));
                if matches!(accent, Accent::Battery(_)) {
                    value_width = value_width.max(measure_text(meter, "100%"));
                }
            }
        }
        SelectObject(meter, fonts.title);
        let width = icon.map_or(0, |(_, w)| w + content_gap(dpi)) + label + value_width + 2 * outer;
        let accent = *accent;
        if last.is_some_and(|previous| !style.joined(previous, accent)) {
            x += gap + 2 * outer;
        }
        last = Some(accent);
        let right = x + width;
        labels.push(Pill {
            icon,
            full_title: String::new(),
            pad: outer,
            title: title.to_owned(),
            value: value.clone(),
            accent,
            bounds: rect(x, inset, right, h - inset),
        });
        x = right;
    }
    SelectObject(meter, old);
    let _ = DeleteDC(meter);
    (labels, x + outer)
}

fn card_inset(height: i32, dpi: i32) -> i32 {
    ((height - px(30, dpi)) / 2).max(px(2, dpi)).min(height / 4)
}

fn strip_info(width: i32) -> BITMAPINFO {
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = 1;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info
}

// DIB pixels use BGR byte order. Smooth the acrylic grain without losing
// the horizontal gradient, and never punch holes through the native clock.
fn smooth_strip(pixels: &mut [u32], key: COLORREF) {
    let transparent = key.0.swap_bytes() >> 8;
    for block in pixels.chunks_mut(5) {
        let mut color = 0;
        for shift in [0, 8, 16] {
            let sum: u32 = block.iter().map(|p| (p >> shift) & 255u32).sum();
            color |= ((sum + block.len() as u32 / 2) / block.len() as u32) << shift;
        }
        block.fill(if color == transparent {
            color ^ 1
        } else {
            color
        });
    }
}

unsafe fn clock_background(dc: HDC, bar: HWND, dest: RECT, width: i32, key: COLORREF) -> Vec<u32> {
    if width <= 0 {
        return Vec::new();
    }
    // The bottom edge stays transparent in every design. Sample only this
    // exposed row, never the existing mask, the date or the adjacent bell.
    let x = dest.right - width;
    let y = dest.bottom - 2;
    if [x, dest.right - 1]
        .iter()
        .any(|&x| GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) != bar)
    {
        return Vec::new();
    }
    let mem = CreateCompatibleDC(dc);
    if mem.is_invalid() {
        return Vec::new();
    }
    let bitmap = CreateCompatibleBitmap(dc, width, 1);
    let mut pixels = Vec::new();
    if !bitmap.is_invalid() {
        let old = SelectObject(mem, bitmap);
        let copied = BitBlt(mem, 0, 0, width, 1, dc, x, y, SRCCOPY).is_ok();
        SelectObject(mem, old);
        if copied {
            pixels.resize(width as usize, 0u32);
            if GetDIBits(
                dc,
                bitmap,
                0,
                1,
                Some(pixels.as_mut_ptr().cast()),
                &mut strip_info(width),
                DIB_RGB_COLORS,
            ) == 1
            {
                smooth_strip(&mut pixels, key);
            } else {
                pixels.clear();
            }
        }
        let _ = DeleteObject(bitmap);
    }
    let _ = DeleteDC(mem);
    pixels
}

unsafe fn taskbar_colors(
    bar: HWND,
    dest: RECT,
    dpi: i32,
    panel: Panel,
    width: i32,
) -> (COLORREF, Vec<u32>) {
    let (previous, same_position) = panel.with(|p| {
        let v = p.borrow();
        let same = v.scale == dpi
            && v.bounds.right == dest.right
            && v.bounds.bottom == dest.bottom
            && v.clock_mask == width;
        let color = if v.scale == 0 {
            COLORREF(0x1c1c1c)
        } else {
            v.background
        };
        (
            (
                color,
                if same {
                    v.clock_strip.clone()
                } else {
                    Vec::new()
                },
            ),
            same,
        )
    });
    // Reading the desktop forces a GPU synchronization. Temperatures change
    // frequently, whereas taskbar color is stable between theme changes.
    let key = panel.0 .0 as usize;
    if same_position && colors_fresh(panel.0) {
        return previous;
    }
    let point = POINT {
        x: dest.left - px(8, dpi),
        y: dest.bottom - px(3, dpi),
    };
    let dc = GetDC(None);
    let mut color = previous.0;
    if GetAncestor(WindowFromPoint(point), GA_ROOT) == bar {
        let sample = GetPixel(dc, point.x, point.y);
        if sample.0 != u32::MAX {
            color = sample;
        }
    }
    let strip = clock_background(dc, bar, dest, width, transparent_key(color));
    ReleaseDC(None, dc);
    if width > 0 && strip.is_empty() {
        COLORS.with(|c| c.borrow_mut().remove(&key));
        return previous;
    }
    COLORS.with(|c| c.borrow_mut().insert(key, Instant::now()));
    (color, strip)
}

// GDI antialiases text and icons against the transparent color in the
// borderless design. Use a near match to the taskbar, differing by one blue
// level so the opaque mask over Explorer's clock stays visible.
fn transparent_key(background: COLORREF) -> COLORREF {
    COLORREF(background.0 ^ 0x0001_0000)
}

unsafe fn present(hwnd: HWND, bar: HWND, new_view: Widget, panel: Panel) {
    let desired = new_view.bounds;
    let key = transparent_key(new_view.background);
    let animate = new_view.animate;
    let (moved, changed, rekey, was_animating) = panel.with(|view| {
        let mut v = view.borrow_mut();
        let result = (
            v.bounds != desired,
            *v != new_view,
            v.scale == 0 || v.background != new_view.background,
            v.animate,
        );
        if result.1 {
            *v = new_view;
        }
        result
    });
    let rebind = GetParent(hwnd).ok() != Some(bar);
    let child = order::attach(hwnd, bar);
    if rekey || (child && rebind) {
        let _ = SetLayeredWindowAttributes(hwnd, key, 255, LWA_COLORKEY);
    }
    let showing = !IsWindowVisible(hwnd).as_bool();
    if animate && (showing || !was_animating) {
        SetTimer(hwnd, WAVE_TIMER, FRAME_MS, None);
    } else if was_animating && !animate {
        let _ = KillTimer(hwnd, WAVE_TIMER);
    }
    if moved || showing || (child && rebind) || bounds(hwnd) != Some(desired) {
        let mut origin = POINT {
            x: desired.left,
            y: desired.top,
        };
        if child {
            let _ = ScreenToClient(bar, &mut origin);
        }
        let _ = SetWindowPos(
            hwnd,
            if child { HWND_TOP } else { HWND_TOPMOST },
            origin.x,
            origin.y,
            desired.right - desired.left,
            desired.bottom - desired.top,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
        );
    } else {
        order::ensure(hwnd, bar);
    }
    if changed || showing {
        let _ = InvalidateRect(hwnd, None, false);
        let _ = UpdateWindow(hwnd);
    }
}

unsafe fn make_font(size: i32, weight: i32) -> HFONT {
    CreateFontW(
        -size,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1,
        0,
        0,
        CLEARTYPE_QUALITY.0.into(),
        0,
        w!("Segoe UI"),
    )
}

// Uniform width across readings: every digit is measured as '0'.
unsafe fn measure_text(dc: HDC, text: &str) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let units: Vec<u16> = text
        .encode_utf16()
        .map(|c| if (48..=57).contains(&c) { 48 } else { c })
        .collect();
    let mut size = SIZE::default();
    let _ = GetTextExtentPoint32W(dc, &units, &mut size);
    size.cx
}

unsafe fn draw_row(
    dc: HDC,
    labels: &[Pill],
    background: COLORREF,
    dpi: i32,
    style: Style,
    wave: Option<u64>,
) {
    let Some(first) = labels.first() else { return };
    let fonts = RowFonts::new(style, first.bounds.bottom - first.bounds.top, dpi);
    SetBkMode(dc, TRANSPARENT);
    let old = SelectObject(dc, fonts.title);
    for group in labels.chunk_by(|a, b| style.joined(a.accent, b.accent)) {
        draw_group(dc, group, background, dpi, style, &fonts, wave);
    }
    SelectObject(dc, old);
}

struct RowFonts {
    title: HFONT,
    value: HFONT,
    icon: Option<HFONT>,
}

impl RowFonts {
    unsafe fn new(style: Style, height: i32, dpi: i32) -> Self {
        let size = px(style.font, dpi).min(height).max(1);
        Self {
            title: make_font(size, 400),
            value: make_font(size, 600),
            icon: (style.display == appearance::ICONS).then(|| style.icon_font(height, dpi)),
        }
    }
}

impl Drop for RowFonts {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.title);
            let _ = DeleteObject(self.value);
            if let Some(font) = self.icon {
                let _ = DeleteObject(font);
            }
        }
    }
}

unsafe fn draw_group(
    dc: HDC,
    pills: &[Pill],
    background: COLORREF,
    dpi: i32,
    style: Style,
    fonts: &RowFonts,
    wave: Option<u64>,
) {
    let mut bounds = pills[0].bounds;
    bounds.left -= pills[0].pad;
    bounds.right = pills.last().unwrap().bounds.right + pills[0].pad;
    if !RectVisible(dc, &bounds).as_bool() {
        return;
    }
    let foreground = text_color(background);
    if !matches!(style.design, 2 | 5) {
        let tint = style.accent(pills[0].accent);
        let surface = style.blend(
            match style.design {
                1 => mix_color(background, tint, 12),
                3 => mix_color(background, foreground, 9),
                4 => background,
                6 => mix_color(background, tint, 17),
                7 => mix_color(background, foreground, 5),
                _ => mix_color(background, foreground, 7),
            },
            background,
        );
        let outline = match style.design {
            1 => style.blend(mix_color(background, tint, 32), background),
            4 => style.blend(mix_color(background, foreground, 32), background),
            _ => surface,
        };
        let border = CreatePen(PS_SOLID, 1, outline);
        let brush = CreateSolidBrush(surface);
        let old_pen = SelectObject(dc, border);
        let old_brush = SelectObject(dc, brush);
        let radius = px(
            match style.design {
                1 => 16,
                3 | 6 => 30,
                4 => 18,
                7 => 8,
                _ => 12,
            },
            dpi,
        )
        .min(bounds.bottom - bounds.top)
        .max(1);
        let _ = RoundRect(
            dc,
            bounds.left,
            bounds.top,
            bounds.right,
            bounds.bottom,
            radius,
            radius,
        );
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        let _ = DeleteObject(brush);
        let _ = DeleteObject(border);
    }
    if pills.len() > 1
        && (matches!(style.design, 2..=4)
            || (style.design == 0 && pills[0].accent.group() == Group::Status))
    {
        let line = CreateSolidBrush(style.blend(mix_color(background, foreground, 20), background));
        for pair in pills.windows(2) {
            if style.design == 2 && pair[0].accent.group() == pair[1].accent.group() {
                continue;
            }
            let b = pair[1].bounds;
            let mid = (b.top + b.bottom) / 2;
            let half = px(6, dpi).min((b.bottom - b.top) / 3);
            FillRect(dc, &rect(b.left, mid - half, b.left + 1, mid + half), line);
        }
        let _ = DeleteObject(line);
    }
    for pill in pills {
        if !RectVisible(dc, &pill.bounds).as_bool() {
            continue;
        }
        let warn = wave.filter(|_| alerts::active(pill.accent));
        if let Some(t) = warn {
            alerts::paint(dc, pill, background, dpi, t);
        } else if matches!(style.design, 5 | 7) {
            let b = pill.bounds;
            let accent = style.accent(pill.accent);
            let ink = if foreground == rgb(32, 38, 50) {
                mix_color(accent, foreground, 35)
            } else {
                accent
            };
            let brush = CreateSolidBrush(style.blend(ink, background));
            let stroke = px(2, dpi).max(1);
            let mark = if style.design == 5 {
                let y = b.bottom - px(3, dpi);
                rect(b.left + pill.pad, y, b.right - pill.pad, y + stroke)
            } else {
                let mid = (b.top + b.bottom) / 2;
                let half = px(7, dpi).min((b.bottom - b.top) / 3);
                rect(b.left, mid - half, b.left + stroke, mid + half)
            };
            FillRect(dc, &mark, brush);
            let _ = DeleteObject(brush);
        }
        draw_pill(dc, pill, background, dpi, style, fonts, warn.is_some());
    }
}

// Sample text and icons at triple resolution. Copy the exact background
// first so warning waves and transparent areas stay intact at glyph edges.
unsafe fn draw_run(dc: HDC, text: &mut [u16], bounds: RECT, align_ink: bool) {
    smooth_text(dc, text, bounds, DT_CENTER, align_ink);
}

unsafe fn smooth_text(
    dc: HDC,
    text: &mut [u16],
    bounds: RECT,
    alignment: DRAW_TEXT_FORMAT,
    align_ink: bool,
) {
    const SCALE: i32 = 3;
    let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
    if w <= 0 || h <= 0 || text.is_empty() || !RectVisible(dc, &bounds).as_bool() {
        return;
    }
    let mut font = LOGFONTW::default();
    let len = size_of::<LOGFONTW>() as i32;
    if GetObjectW(
        GetCurrentObject(dc, OBJ_FONT),
        len,
        Some((&mut font as *mut LOGFONTW).cast()),
    ) != len
    {
        return draw_native_run(dc, text, bounds, alignment, align_ink);
    }
    font.lfHeight *= SCALE;
    font.lfQuality = ANTIALIASED_QUALITY;
    let large = CreateFontIndirectW(&font);
    let src = CreateCompatibleDC(dc);
    let mut painted = false;
    if !src.is_invalid() && !large.is_invalid() {
        let old_font = SelectObject(src, large);
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(src, text, &mut size);
        // Hinting can round advances differently at each size. Fit the
        // full run before reducing it to its original layout slot.
        let sw = if alignment == DT_CENTER {
            (w * SCALE).max(size.cx)
        } else {
            // Long tooltip descriptions retain normal ellipsis behavior.
            w * SCALE
        };
        let sh = h * SCALE;
        let bitmap = CreateCompatibleBitmap(dc, sw, sh);
        if !bitmap.is_invalid() {
            let old_image = SelectObject(src, bitmap);
            if StretchBlt(
                src,
                0,
                0,
                sw,
                sh,
                dc,
                bounds.left,
                bounds.top,
                w,
                h,
                SRCCOPY,
            )
            .as_bool()
            {
                SetBkMode(src, TRANSPARENT);
                SetTextColor(src, GetTextColor(dc));
                draw_native_run(src, text, rect(0, 0, sw, sh), alignment, align_ink);
                let old_mode = SetStretchBltMode(dc, HALFTONE);
                let mut origin = POINT::default();
                let _ = SetBrushOrgEx(dc, 0, 0, Some(&mut origin));
                painted = StretchBlt(
                    dc,
                    bounds.left,
                    bounds.top,
                    w,
                    h,
                    src,
                    0,
                    0,
                    sw,
                    sh,
                    SRCCOPY,
                )
                .as_bool();
                SetStretchBltMode(dc, STRETCH_BLT_MODE(old_mode));
                let _ = SetBrushOrgEx(dc, origin.x, origin.y, None);
            }
            SelectObject(src, old_image);
            let _ = DeleteObject(bitmap);
        }
        SelectObject(src, old_font);
    }
    if !src.is_invalid() {
        let _ = DeleteDC(src);
    }
    if !large.is_invalid() {
        let _ = DeleteObject(large);
    }
    if !painted {
        draw_native_run(dc, text, bounds, alignment, align_ink);
    }
}

// DT_VCENTER centers the font's line box. Fluent icons, digits and lowercase
// labels have different ink bounds inside that box, even at the same DPI.
unsafe fn draw_native_run(
    dc: HDC,
    text: &mut [u16],
    mut bounds: RECT,
    alignment: DRAW_TEXT_FORMAT,
    align_ink: bool,
) {
    if align_ink {
        let one = FIXED { value: 1, fract: 0 };
        let identity = MAT2 {
            eM11: one,
            eM22: one,
            ..Default::default()
        };
        let mut metrics = TEXTMETRICW::default();
        let mut top = i32::MAX;
        let mut bottom = i32::MIN;
        for &unit in text.iter() {
            let mut glyph = GLYPHMETRICS::default();
            if GetGlyphOutlineW(dc, unit.into(), GGO_METRICS, &mut glyph, 0, None, &identity)
                != u32::MAX
                && glyph.gmBlackBoxY > 0
            {
                let y = -glyph.gmptGlyphOrigin.y;
                top = top.min(y);
                bottom = bottom.max(y + glyph.gmBlackBoxY as i32);
            }
        }
        if top < bottom && GetTextMetricsW(dc, &mut metrics).as_bool() {
            let h = bounds.bottom - bounds.top;
            // Round half pixels up: the last antialiased row can be almost empty.
            let dy = (h - top - bottom + 1) / 2 - metrics.tmAscent - (h - metrics.tmHeight) / 2;
            bounds.top += dy;
            bounds.bottom += dy;
        }
    }
    DrawTextW(
        dc,
        text,
        &mut bounds,
        alignment | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
    );
}

unsafe fn draw_pill(
    dc: HDC,
    pill: &Pill,
    background: COLORREF,
    dpi: i32,
    style: Style,
    fonts: &RowFonts,
    warning: bool,
) {
    let foreground = text_color(background);
    let bounds = pill.bounds;
    let height = bounds.bottom - bounds.top;
    if height < 1 || bounds.right <= bounds.left {
        return;
    }
    let padding = px(2, dpi).min(height / 8);
    let content_top = bounds.top + padding;
    let content_bottom = bounds.bottom - padding;
    SelectObject(dc, fonts.value);
    let value_width = measure_text(dc, &pill.value);
    let spacing = label_gap(&pill.title, dpi);
    let room = bounds.right - bounds.left;
    let pad = pill.pad.min((room - value_width).max(0) / 2);
    let left = bounds.left + pad;
    let right = bounds.right - pad;
    // Center shorter readings within the reserved numeric slot. Keep the
    // icon fixed when the charge or temperature gains another digit.
    let mut split = (right - value_width).max(left);
    if let Some((_, width)) = pill.icon.filter(|_| pill.title.is_empty()) {
        split -= (split - left - width - content_gap(dpi)).max(0) / 2;
    }
    let mut title_bounds = rect(
        left,
        content_top,
        (split - spacing).max(left),
        content_bottom,
    );
    let value_bounds = rect(split, content_top, split + value_width, content_bottom);
    let accent = style.accent(pill.accent);
    let color = if warning || style.design == 7 || accent == rgb(245, 247, 251) {
        foreground
    } else if foreground == rgb(32, 38, 50) {
        mix_color(accent, rgb(0, 0, 0), 45)
    } else {
        accent
    };
    let title_color = mix_color(
        mix_color(foreground, background, 23),
        color,
        if pill.accent == Accent::Clock || style.display == appearance::ICONS {
            48
        } else {
            15
        },
    );
    let style = if warning {
        Style {
            opacity: 255,
            ..style
        }
    } else {
        style
    };
    SetTextColor(
        dc,
        style.blend(
            if pill.accent == Accent::Vpn(Some(true)) {
                color
            } else {
                title_color
            },
            background,
        ),
    );
    if let (Some((glyph, width)), Some(font)) = (pill.icon, fonts.icon) {
        SelectObject(dc, font);
        draw_run(
            dc,
            &mut [glyph as u16],
            rect(left, content_top, left + width, content_bottom),
            true,
        );
        title_bounds.left += width + content_gap(dpi);
    }
    if !pill.title.is_empty() && title_bounds.right > title_bounds.left {
        SelectObject(dc, fonts.title);
        let mut title: Vec<u16> = pill.title.encode_utf16().collect();
        draw_run(dc, &mut title, title_bounds, pill.icon.is_some());
    }

    SelectObject(dc, fonts.value);
    SetTextColor(dc, style.blend(color, background));
    let mut value: Vec<u16> = pill.value.encode_utf16().collect();
    draw_run(dc, &mut value, value_bounds, pill.icon.is_some());
}

unsafe fn paint(hwnd: HWND, panel: Panel) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    panel.with(|view| {
        let view = view.borrow();
        let (w, h) = (
            view.bounds.right - view.bounds.left,
            view.bounds.bottom - view.bounds.top,
        );
        if w <= 0 || h <= 0 {
            return;
        }
        // A wave only invalidates the affected device, never remeasures the
        // taskbar or reads hardware. Keep the offscreen buffer just as small.
        let dirty = ps.rcPaint;
        let (dw, dh) = (dirty.right - dirty.left, dirty.bottom - dirty.top);
        if dw <= 0 || dh <= 0 {
            return;
        }
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, dw, dh);
        let old_bmp = SelectObject(mem, bmp);
        let _ = SetViewportOrgEx(mem, -dirty.left, -dirty.top, None);
        let background = CreateSolidBrush(transparent_key(view.background));
        FillRect(mem, &rect(0, 0, w, h), background);
        // Keep Explorer's taskbar edges visible. Only mask the native clock
        // behind our date and time, including text outside the rounded card.
        if view.clock_mask > 0 && dirty.right > w - view.clock_mask {
            let margin = px(3, view.scale).min(h / 8);
            let width = view.clock_mask;
            if view.clock_strip.len() != width as usize
                || StretchDIBits(
                    mem,
                    w - width,
                    margin,
                    width,
                    h - 2 * margin,
                    0,
                    0,
                    width,
                    1,
                    Some(view.clock_strip.as_ptr().cast()),
                    &strip_info(width),
                    DIB_RGB_COLORS,
                    SRCCOPY,
                ) <= 0
            {
                let mask = CreateSolidBrush(view.background);
                FillRect(mem, &rect(w - width, margin, w, h - margin), mask);
                let _ = DeleteObject(mask);
            }
        }
        draw_row(
            mem,
            &view.labels,
            view.background,
            view.scale,
            view.style,
            view.highlight.then(|| wave_time(view.animate)),
        );
        let _ = BitBlt(
            dc, dirty.left, dirty.top, dw, dh, mem, dirty.left, dirty.top, SRCCOPY,
        );
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(background);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
    });
    let _ = EndPaint(hwnd, &ps);
}

#[cfg(test)]
mod window_message_tests {
    use super::*;

    #[test]
    fn transparent_pixels_blend_with_the_bar_but_never_match_the_clock_mask() {
        for background in [rgb(0, 0, 0), rgb(28, 29, 32), rgb(255, 255, 255)] {
            let key = transparent_key(background);
            assert_ne!(key, background);
            assert_eq!(key.0 & 0xFFFF, background.0 & 0xFFFF);
            assert_eq!((key.0 >> 16).abs_diff(background.0 >> 16), 1);
        }
    }

    #[test]
    fn clock_strip_tracks_local_color_without_transparent_pixels() {
        let mut row = [0xff112233, 0x112234, 0x112232, 0x112233, 0x112233, 0x553320];
        smooth_strip(&mut row, rgb(17, 34, 51));
        assert_eq!(
            row,
            [0x112232, 0x112232, 0x112232, 0x112232, 0x112232, 0x553320]
        );
    }

    #[test]
    fn fullscreen_cover_transition_triggers_visibility_refresh() {
        assert!(fullscreen::should_refresh_hidden(false, false));
        assert!(!fullscreen::should_refresh_hidden(false, true));
        assert!(!fullscreen::should_refresh_hidden(true, false));
    }

    #[test]
    fn sensor_receiver_survives_monitor_changes() {
        let primary = HWND(1 as _);
        for count in [0, 1, 2, 4, 1, 0] {
            let mut bars = vec![(primary, true)];
            bars.extend((0..count).map(|id| (HWND((id + 2) as _), false)));
            ensure_receiver(&mut bars);
            assert_eq!(bars.len(), 1 + count.max(1));
            assert_eq!(bars[1].0.is_invalid(), count == 0);
            assert!(!bars[1].1);
        }
    }
}

unsafe fn create_panel(primary: bool) -> Option<HWND> {
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
        if primary { CLASS } else { mirror::MIRROR_CLASS },
        if primary {
            w!("ComfyTray Battery")
        } else {
            TITLE
        },
        WS_POPUP,
        0,
        0,
        1,
        1,
        None,
        None,
        GetModuleHandleW(None).ok()?,
        None,
    )
    .ok()?;
    Panel(hwnd).with(|_| ());
    Some(hwnd)
}

fn ensure_receiver(bars: &mut Vec<(HWND, bool)>) {
    // Keep an addressable sensor receiver when Explorer has no secondary bar.
    if !bars.iter().any(|(_, primary)| !primary) {
        bars.push((HWND::default(), false));
    }
}

unsafe fn update_panels(force: bool) {
    let mut bars = space::bars();
    ensure_receiver(&mut bars);
    let mut panels = PANELS.with(|p| p.borrow().clone());
    let topology_changed = panels.len() != bars.len()
        || panels
            .iter()
            .any(|&(bar, primary, _)| !bars.contains(&(bar, primary)));
    if topology_changed {
        settings::invalidate();
        space::rescan();
    }
    let force = force || topology_changed;
    panels.retain(|&(_, _, hwnd)| {
        VIEWS.with(|v| v.borrow().contains_key(&(hwnd.0 as usize))) && IsWindow(hwnd).as_bool()
    });
    panels.retain(|&(bar, primary, hwnd)| {
        if bars.contains(&(bar, primary)) {
            return true;
        }
        let _ = DestroyWindow(hwnd);
        false
    });
    for (bar, primary) in bars {
        if !panels.iter().any(|p| p.0 == bar) {
            if let Some(hwnd) = create_panel(primary) {
                panels.push((bar, primary, hwnd));
            }
        }
    }
    PANELS.with(|p| p.replace(panels.clone()));
    let coverage = fullscreen::coverage(panels.iter().map(|(bar, _, _)| {
        if bar.is_invalid() {
            HMONITOR::default()
        } else {
            MonitorFromWindow(*bar, MONITOR_DEFAULTTONEAREST)
        }
    }));
    let mut readings = None;
    for (&(bar, primary, hwnd), covered) in panels.iter().zip(coverage) {
        if bar.is_invalid() {
            continue;
        }
        if covered {
            hide(hwnd);
            continue;
        }
        if force
            || GetParent(hwnd).ok() != Some(bar)
            || fullscreen::should_refresh_hidden(IsWindowVisible(hwnd).as_bool(), covered)
        {
            refresh(
                hwnd,
                bar,
                primary,
                readings.get_or_insert_with(|| mirror::items()),
            );
        } else {
            order::ensure(hwnd, bar);
        }
    }
}

unsafe fn refresh_shell_layout() {
    settings::invalidate();
    tooltip::dismiss();
    COLORS.with(|c| c.borrow_mut().clear());
    space::rescan();
    update_panels(true);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let owner = OWNER.with(|o| o.get());
    if owner == hwnd {
        match msg {
            m if m != 0 && m == SHELL.with(|id| id.get()) => {
                if matches!(
                    wp.0 as u32,
                    HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED | HSHELL_WINDOWREPLACED
                ) {
                    space::rescan();
                }
            }
            WM_DEVICECHANGE
                if matches!(
                    wp.0 as u32,
                    DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE | DBT_DEVNODES_CHANGED
                ) =>
            {
                SetTimer(hwnd, DEVICE_TIMER, 350, None);
                return LRESULT(1);
            }
            WM_TIMER if wp.0 == DEVICE_TIMER => {
                let _ = KillTimer(hwnd, DEVICE_TIMER);
                if let Some(tx) = BATTERY_WAKE.get() {
                    let _ = tx.send(false);
                }
            }
            WM_POWERBROADCAST
                if matches!(
                    wp.0 as u32,
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL
                ) =>
            {
                tooltip::dismiss();
                mirror::resume();
                settings::invalidate();
                battery::resume();
                SetTimer(hwnd, DEVICE_TIMER, 350, None);
                COLORS.with(|c| c.borrow_mut().clear());
                space::rescan();
                update_panels(true);
                return LRESULT(1);
            }
            settings::MENU => {
                tooltip::dismiss();
                settings::popup(hwnd, wp.0 != 0);
            }
            WM_TIMER if wp.0 == tooltip::TIMER => tooltip::tick(),
            BATTERY_UPDATED => {
                update_panels(true);
                if wp.0 != 0 {
                    settings::battery_polled(lp.0 as usize);
                }
            }
            WM_TIMER if wp.0 == fullscreen::TIMER => {
                update_panels(mirror::language_changed());
                tooltip::idle_tick();
            }
            WM_TIMER
                if wp.0 == mirror::CPU_SAMPLE as usize || wp.0 == mirror::GPU_SAMPLE as usize =>
            {
                let _ = KillTimer(hwnd, wp.0);
                update_panels(true);
            }
            // Explorer broadcasts a settings change to several windows.
            // Re-read profiles and sample the desktop once after the burst.
            WM_SETTINGCHANGE => {
                if SetTimer(hwnd, SHELL_TIMER, 60, None) == 0 {
                    refresh_shell_layout();
                }
            }
            WM_TIMER if wp.0 == SHELL_TIMER => {
                let _ = KillTimer(hwnd, SHELL_TIMER);
                refresh_shell_layout();
            }
            WM_TIMER | WM_TIMECHANGE => {
                mirror::schedule_clock(hwnd);
                update_panels(true);
            }
            m if m != 0 && m == TASKBAR_CREATED.with(|id| id.get()) => {
                refresh_shell_layout();
            }
            WM_DISPLAYCHANGE | WM_THEMECHANGED | WM_DPICHANGED | WM_DPICHANGED_AFTERPARENT => {
                refresh_shell_layout();
            }
            mirror::SENSORS_UPDATED => {
                mirror::record_temperatures();
                update_panels(true)
            }
            space::UPDATED => update_panels(true),
            WM_DESTROY => {
                tooltip::dismiss();
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        return LRESULT(0);
    }
    match msg {
        WM_TIMER if wp.0 == WAVE_TIMER => {
            if IsWindowVisible(hwnd).as_bool() {
                Panel(hwnd).with(|cell| {
                    let view = cell.borrow();
                    if view.animate {
                        for p in &view.labels {
                            if alerts::active(p.accent) {
                                let _ = InvalidateRect(hwnd, Some(&p.bounds), false);
                            }
                        }
                    }
                });
            } else {
                let _ = KillTimer(hwnd, WAVE_TIMER);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            paint(hwnd, Panel(hwnd));
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        mirror::CPU_SAMPLE | mirror::GPU_SAMPLE => {
            if mirror::sample(msg, wp.0, lp.0) {
                SetTimer(owner, msg as usize, 10_000, None);
                let _ = PostMessageW(owner, mirror::SENSORS_UPDATED, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_DPICHANGED
        | WM_DPICHANGED_AFTERPARENT
        | WM_DISPLAYCHANGE
        | WM_SETTINGCHANGE
        | WM_TIMECHANGE
        | BATTERY_UPDATED
        | space::UPDATED
        | mirror::SENSORS_UPDATED => {
            let _ = PostMessageW(owner, msg, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }
        WM_NCDESTROY => {
            COLORS.with(|c| c.borrow_mut().remove(&(hwnd.0 as usize)));
            VIEWS.with(|v| v.borrow_mut().remove(&(hwnd.0 as usize)));
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// Serialize the check and creation of the controller within a Windows
// session. Otherwise Startup and a simultaneous shortcut can both win.
struct StartupLock(HANDLE);

impl StartupLock {
    unsafe fn acquire() -> Option<Self> {
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        let handle = CreateMutexW(None, false, w!("Local\\ComfyTray.Startup")).ok()?;
        if matches!(
            WaitForSingleObject(handle, 3000),
            WAIT_OBJECT_0 | WAIT_ABANDONED
        ) {
            Some(Self(handle))
        } else {
            let _ = CloseHandle(handle);
            None
        }
    }
}

impl Drop for StartupLock {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::Threading::ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

fn main() {
    unsafe {
        let arg = std::env::args().nth(1).unwrap_or_default();
        if !matches!(arg.as_str(), "" | "--start" | "--settings" | "--stop") {
            std::process::exit(2);
        }
        let Some(startup) = StartupLock::acquire() else {
            return;
        };
        if let Some(old) = FindWindowW(CONTROLLER, None)
            .or_else(|_| FindWindowW(CLASS, None))
            .ok()
            .or_else(|| {
                let bar = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
                FindWindowExW(bar, None, CLASS, None).ok()
            })
        {
            if arg == "--settings" {
                let _ = PostMessageW(old, settings::MENU, WPARAM(1), LPARAM(0));
            } else if arg != "--start" {
                let _ = PostMessageW(old, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return;
        }
        if arg == "--stop" {
            return;
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let instance: HINSTANCE = module.into();
        for class in [CONTROLLER, CLASS, mirror::MIRROR_CLASS] {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                hInstance: instance,
                hIcon: LoadIconW(instance, PCWSTR(1 as _)).unwrap_or_default(),
                lpfnWndProc: Some(wndproc),
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                return;
            }
        }
        // Explorer can destroy its children. Keep timers and workers on a
        // separate hidden top-level window that survives a shell restart.
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CONTROLLER,
            TITLE,
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            instance,
            None,
        ) else {
            return;
        };
        OWNER.with(|o| o.set(hwnd));
        drop(startup);
        TASKBAR_CREATED.with(|id| id.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
        tooltip::start(instance, hwnd);
        let hook = settings::listen();
        if arg == "--settings" {
            let _ = PostMessageW(hwnd, settings::MENU, WPARAM(1), LPARAM(0));
        }
        update_panels(true);
        // HWND wraps a raw pointer and cannot be moved across threads directly.
        // Copy its numeric handle into the polling thread and reconstruct it only
        // for posting the window-thread notification.
        let notify_hwnd = hwnd.0 as isize;
        if let Ok(mut cache) = READINGS.lock() {
            *cache = load_battery_cache();
        }
        // Show saved peripheral readings immediately, while the first hardware
        // poll is still running on the background thread.
        let _ = PostMessageW(hwnd, BATTERY_UPDATED, WPARAM(0), LPARAM(0));
        let (wake, rx) = std::sync::mpsc::channel();
        let _ = BATTERY_WAKE.set(wake);
        let mut manual = false;
        thread::spawn(move || loop {
            let start = Instant::now();
            let readings = battery::readings();
            let replies = readings.len();
            let snapshot = READINGS.lock().ok().and_then(|mut cache| {
                let previous = cache.clone();
                remember_readings(&mut cache, readings);
                (*cache != previous).then(|| cache.clone())
            });
            let _ = PostMessageW(
                HWND(notify_hwnd as *mut std::ffi::c_void),
                BATTERY_UPDATED,
                WPARAM(manual as usize),
                LPARAM(replies as isize),
            );
            if let Some(cache) = snapshot {
                save_battery_cache(&cache);
            }
            // Coalesce device notifications and clicks. A click during a
            // hardware read always gets a subsequent, fresh poll.
            manual = rx
                .recv_timeout(POLL.checked_sub(start.elapsed()).unwrap_or(POLL))
                .unwrap_or(false);
            for request in rx.try_iter() {
                manual |= request;
            }
        });
        mirror::schedule_clock(hwnd);
        SetTimer(hwnd, fullscreen::TIMER, fullscreen::INTERVAL_MS, None);
        mirror::watch(hwnd);
        let shell = RegisterWindowMessageW(w!("SHELLHOOK"));
        let listening = shell != 0 && RegisterShellHookWindow(hwnd).as_bool();
        if listening {
            SHELL.with(|id| id.set(shell));
        }
        space::watch(hwnd, listening);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Some(hook) = hook {
            let _ = UnhookWindowsHookEx(hook);
        }
        for (_, _, panel) in PANELS.with(|p| p.take()) {
            let _ = DestroyWindow(panel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temperature_update_reuses_only_equivalent_layouts() {
        let temp = |n| ("CPU".into(), format!("{n}°C"), Accent::Cpu(Some(n)));
        for design in 0..settings::DESIGNS.len() as u8 {
            for display in 0..=appearance::ICONS {
                let style = Style {
                    design,
                    display,
                    ..Style::default()
                };
                let layout = |n| unsafe {
                    styled_layout(
                        vec![
                            ("Мышь".into(), "50%".into(), Accent::Battery(50)),
                            temp(n),
                            ("GPU".into(), "42°C".into(), Accent::Gpu(Some(42))),
                        ],
                        920,
                        84,
                        168,
                        style,
                    )
                };
                let (mut original, width) = layout(48);
                assert!(!same_layout(&original[1], &temp(100)));
                assert!(!same_layout(&original[1], &temp(9)));
                let (expected, new_width) = layout(71);
                let mut entries = expected
                    .iter()
                    .map(|p| (p.full_title.clone(), p.value.clone(), p.accent))
                    .collect::<Vec<_>>();
                assert!(original
                    .iter()
                    .zip(&entries)
                    .all(|(p, e)| same_layout(p, e)));
                let dirty = update_values(&mut original, &entries).unwrap();
                assert!(dirty.left > 0 && dirty.right < width);
                assert_eq!(
                    (original.as_slice(), width),
                    (expected.as_slice(), new_width)
                );
                assert!(update_values(&mut original, &entries).is_none());
                entries.swap(1, 2);
                assert!(!same_layout(&original[1], &entries[1]));
            }
        }
    }

    #[test]
    fn metric_cards_keep_their_bounds_as_readings_change() {
        for dpi in [96, 120, 144, 192] {
            let render = |charge: u8, temp: i32| {
                let items = vec![
                    (
                        "Mouse".into(),
                        format!("{charge}%{}", if charge < 20 { "!" } else { "" }),
                        Accent::Battery(charge),
                    ),
                    ("CPU".into(), format!("{temp}°C"), Accent::Cpu(Some(temp))),
                ];
                let (labels, width) = unsafe { layout(items, px(500, dpi), px(48, dpi), dpi) };
                assert_eq!(labels.len(), 2);
                (
                    labels
                        .into_iter()
                        .map(|pill| pill.bounds)
                        .collect::<Vec<_>>(),
                    width,
                )
            };
            assert_eq!(render(9, 8), render(100, 105));
            assert_eq!(render(19, 84), render(80, 95));
        }
    }

    #[test]
    fn device_categories() {
        assert_eq!(device("ATK wireless mouse"), Device::Mouse);
        assert_eq!(device("Wireless keyboard"), Device::Keyboard);
        assert_eq!(device("Беспроводная клавиатура"), Device::Keyboard);
        assert_eq!(device("Игровая беспроводная мышь"), Device::Mouse);
        assert_eq!(device("Игровые наушники"), Device::Headset);
        assert_eq!(device("Logitech G PRO X 2 LIGHTSPEED"), Device::Headset);
        assert_eq!(device("Logitech LIGHTSPEED mouse"), Device::Mouse);
        assert_eq!(device("MX Master 3S"), Device::Mouse);
        assert_eq!(device("MX Keys Mini"), Device::Keyboard);
        assert_eq!(device("Galaxy Buds2 Pro"), Device::Headset);
        assert_eq!(
            device("Logitech G915 LIGHTSPEED (keyboard)"),
            Device::Keyboard
        );
        assert_eq!(device("Other"), Device::Other);
    }

    #[test]
    fn two_mice_keep_their_own_levels_and_tooltips() {
        let mut saved = Vec::new();
        remember_readings(
            &mut saved,
            vec![("MX Master".into(), 40), ("ATK wireless mouse".into(), 40)],
        );
        assert_eq!(
            saved,
            parse_battery_cache("ComfyTray batteries v2\nMX Master\t40\nATK wireless mouse\t40\n")
        );
        remember_readings(&mut saved, vec![("MX Master".into(), 38)]);
        let entries = battery_entries(&saved);
        assert_eq!(entries[0], ("Мышь №1".into(), "ATK wireless mouse", 40));
        assert_eq!(entries[1], ("Мышь №2".into(), "MX Master", 38));
        assert_eq!(battery_base(&entries[1].0), "Мышь");
    }

    #[test]
    fn keyboard_at_17_has_a_visible_warning() {
        let saved = std::mem::replace(
            &mut *READINGS.lock().unwrap(),
            vec![("Wireless keyboard".into(), 17)],
        );
        let items = battery_items();
        *READINGS.lock().unwrap() = saved;
        for dpi in [96, 168] {
            let (labels, _) = unsafe { layout(items.clone(), px(250, dpi), px(48, dpi), dpi) };
            assert_eq!(labels[0].value, "17%!");
        }
    }

    #[test]
    fn battery_readings_remain_visible_after_missing_poll_results() {
        let mut readings = vec![("Wireless keyboard".to_string(), 73)];

        remember_readings(&mut readings, Vec::new());

        assert_eq!(readings, vec![("Wireless keyboard".to_string(), 73)]);
    }

    #[test]
    fn all_battery_devices_fit_within_the_available_taskbar_space() {
        for dpi in [96, 120, 144, 168, 192, 240] {
            let items: Vec<_> = ["Наушники", "Мышь", "Клавиатура"]
                .into_iter()
                .map(|t| (t.into(), "100%".into(), Accent::Battery(100)))
                .collect();
            for room in (0..=400).step_by(5) {
                let available = px(room, dpi);
                let (labels, width) = unsafe { layout(items.clone(), available, px(48, dpi), dpi) };
                assert!(width <= available);
                assert!(labels.is_empty() || labels.len() == 3);
                if room >= 250 {
                    assert_eq!(labels.len(), 3);
                }
                if room < 40 {
                    assert!(labels.is_empty());
                }
            }
        }
    }

    #[test]
    fn narrow_taskbar_preserves_values_when_short_titles_do_not_fit() {
        let items: Vec<_> = ["Мышь №1", "Мышь №2", "Клавиатура"]
            .into_iter()
            .map(|t| (t.into(), "55%".into(), Accent::Battery(55)))
            .collect();
        let style = Style {
            display: 2,
            ..Style::default()
        };
        let (_, width) = unsafe { styled_layout(items.clone(), 500, 48, 96, style) };
        let (cards, _) = unsafe { layout(items.clone(), width, 48, 96) };
        assert_eq!(cards.len(), items.len());
        for (card, original) in cards.iter().zip(items) {
            assert_eq!(card.full_title, original.0);
        }
    }

    #[test]
    fn crowded_clock_can_fall_back_to_time_without_the_date() {
        let items = vec![("26.12.2026".into(), "18:25".into(), Accent::Clock)];
        let (cards, _) = unsafe { layout(items, 55, 48, 96) };
        assert_eq!(cards.len(), 1);
        assert!(cards[0].title.is_empty());
        assert_eq!(cards[0].full_title, "26.12.2026");
    }

    #[test]
    fn narrow_layout_restores_after_buttons_close() {
        let items: Vec<_> = ["Наушники", "Мышь", "Клавиатура"]
            .into_iter()
            .map(|t| (t.into(), "55%".into(), Accent::Battery(55)))
            .collect();
        let render = |w| unsafe { layout(items.clone(), w, 48, 96) };
        let full = render(500);
        let narrow = render(200);
        assert_eq!(narrow.0.len(), 3);
        assert!(narrow.1 < full.1);
        assert!(narrow.0[0].pad < full.0[0].pad);
        assert_eq!(full, render(500));
    }

    #[test]
    fn updating_a_device_preserves_the_last_reading_of_other_devices() {
        let mut readings = vec![
            ("Wireless keyboard".to_string(), 73),
            ("ATK wireless mouse".to_string(), 61),
        ];

        remember_readings(
            &mut readings,
            vec![("Razer wireless keyboard".to_string(), 89)],
        );

        assert_eq!(readings.len(), 2);
        assert!(readings.contains(&("Razer wireless keyboard".to_string(), 89)));
        assert!(readings.contains(&("ATK wireless mouse".to_string(), 61)));
    }

    #[test]
    fn saved_battery_readings_survive_restart_and_ignore_invalid_values() {
        let readings = parse_battery_cache(
            "Беспроводная клавиатура\t73\nATK wireless mouse\t61\nНеверный заряд\t101\nпустая строка\n",
        );

        assert_eq!(
            readings,
            vec![
                ("ATK wireless mouse".to_string(), 61),
                ("Беспроводная клавиатура".to_string(), 73),
            ]
        );
    }

    #[test]
    fn saved_readings_for_the_same_device_are_updated_without_duplicates() {
        let readings = parse_battery_cache("Wireless keyboard\t73\nRazer wireless keyboard\t89\n");

        assert_eq!(readings, vec![("Razer wireless keyboard".to_string(), 89)]);
    }

    #[test]
    fn numeric_windows_palette_mix_blends_channel_values_correctly() {
        assert_eq!(
            mix_color(rgb(20, 40, 60), rgb(220, 140, 100), 50),
            rgb(120, 90, 80)
        );
        assert_eq!(
            mix_color(rgb(10, 20, 30), rgb(210, 120, 90), 0),
            rgb(10, 20, 30)
        );
        assert_eq!(
            mix_color(rgb(10, 20, 30), rgb(210, 120, 90), 100),
            rgb(210, 120, 90)
        );
    }

    #[test]
    fn language_without_caption_renders_in_memory() {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bitmap = CreateBitmap(100, 48, 1, 32, None);
            let old = SelectObject(dc, bitmap);
            let (labels, _) = layout(
                vec![(String::new(), "RU".into(), Accent::Language)],
                100,
                48,
                96,
            );
            draw_row(dc, &labels, rgb(28, 28, 28), 96, Style::default(), None);
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(dc);
        }
    }

    #[test]
    fn compact_rows_keep_equal_horizontal_padding_at_all_scales() {
        for dpi in [96, 120, 144, 168, 192, 240] {
            let items = vec![
                ("Мышь".into(), "9%".into(), Accent::Battery(9)),
                ("Мышь".into(), "100%".into(), Accent::Battery(100)),
                ("CPU".into(), "74°C".into(), Accent::Cpu(Some(74))),
                (String::new(), "RU".into(), Accent::Language),
                ("22.12.2026".into(), "18:01".into(), Accent::Clock),
            ];
            unsafe {
                let (_, exact_width) = measure_row(
                    &items,
                    px(48, dpi),
                    dpi,
                    side_padding(dpi),
                    Style::default(),
                    false,
                );
                let (labels, width) = layout(items, exact_width, px(48, dpi), dpi);
                assert_eq!(width, exact_width);
                assert_eq!(labels.len(), 5);
                let dc = CreateCompatibleDC(None);
                let regular = make_font(px(13, dpi), 400);
                let bold = make_font(px(13, dpi), 600);
                let old = SelectObject(dc, regular);
                for p in labels {
                    let title = measure_text(dc, &p.title);
                    SelectObject(dc, bold);
                    let value = measure_text(dc, &p.value);
                    SelectObject(dc, regular);
                    let extra =
                        p.bounds.right - p.bounds.left - title - value - label_gap(&p.title, dpi);
                    assert_eq!(extra, 2 * px(6, dpi));
                }
                SelectObject(dc, old);
                let _ = DeleteObject(regular);
                let _ = DeleteObject(bold);
                let _ = DeleteDC(dc);
            }
        }
    }

    #[test]
    fn groups_fit_and_status_changes_do_not_shift_the_clock() {
        for dpi in [96, 144, 168, 192] {
            let gap = px(4, dpi);
            let samples = |vpn: &str, lang: &str, online: bool| {
                vec![
                    ("Мышь".into(), "55%".into(), Accent::Battery(55)),
                    ("Клавиатура".into(), "63%".into(), Accent::Battery(63)),
                    ("CPU".into(), "69°C".into(), Accent::Cpu(Some(69))),
                    ("GPU".into(), "53°C".into(), Accent::Gpu(Some(53))),
                    (
                        String::new(),
                        if online {
                            "В сети"
                        } else {
                            "Нет сети"
                        }
                        .into(),
                        Accent::Internet(Some(online)),
                    ),
                    ("VPN".into(), vpn.into(), Accent::Vpn(Some(vpn == "вкл"))),
                    (String::new(), lang.into(), Accent::Language),
                    ("22.12.2026".into(), "02:26".into(), Accent::Clock),
                ]
            };
            for room in [px(5, dpi), px(160, dpi), px(420, dpi), px(1100, dpi)] {
                let (labels, width) =
                    unsafe { layout(samples("вкл", "RU", true), room, px(48, dpi), dpi) };
                let (other, other_width) =
                    unsafe { layout(samples("выкл", "EN", false), room, px(48, dpi), dpi) };
                assert!(other_width <= room);
                if room == px(5, dpi) {
                    assert!(labels.is_empty() && other.is_empty());
                    continue;
                }
                assert_eq!(labels.last().unwrap().accent, Accent::Clock);
                if room == px(1100, dpi) {
                    assert_eq!(labels.len(), 8);
                    assert_eq!(
                        labels[7].bounds.right - width,
                        other[7].bounds.right - other_width
                    );
                    assert_eq!(
                        labels[7].bounds.left - width,
                        other[7].bounds.left - other_width
                    );
                    assert!(other_width > width);
                }
                assert_eq!(labels.last().unwrap().bounds.top, labels[0].bounds.top);
                assert!(width <= room);
                let pad = labels[0].pad;
                assert_eq!(labels[0].bounds.left, pad);
                assert_eq!(labels.last().unwrap().bounds.right + pad, width);
                for pair in labels.windows(2) {
                    let same = pair[0].accent.group() == pair[1].accent.group();
                    assert_eq!(
                        pair[1].bounds.left - pair[0].bounds.right,
                        if same { 0 } else { gap + 2 * pad }
                    );
                }
            }
        }
    }

    #[test]
    fn gradients_are_continuous_and_clamp_at_the_ends() {
        let battery = |n| accent_color(Accent::Battery(n));
        let cpu = |t| accent_color(Accent::Cpu(Some(t)));
        assert_eq!(battery(0), rgb(239, 139, 145));
        assert_eq!(battery(100), rgb(131, 207, 167));
        assert_eq!(cpu(35), rgb(135, 177, 236));
        assert_eq!(cpu(0), cpu(35));
        assert_eq!(cpu(90), battery(0));
        assert_eq!(cpu(120), cpu(90));
        for n in 1..=100 {
            assert_ne!(battery(n), battery(n - 1));
        }
        for t in 36..=90 {
            assert_eq!(cpu(t), accent_color(Accent::Gpu(Some(t))));
            assert_ne!(cpu(t), cpu(t - 1));
            for shift in [0, 8, 16] {
                let channel = |v: COLORREF| (v.0 >> shift) & 255u32;
                assert!(channel(cpu(t)).abs_diff(channel(cpu(t - 1))) <= 7);
            }
        }
    }

    #[test]
    fn online_and_active_vpn_are_green() {
        let normal = accent_color(Accent::Cpu(None));
        for state in [Accent::Vpn(Some(true)), Accent::Internet(Some(true))] {
            assert_eq!(accent_color(state), rgb(131, 207, 167));
        }
        for state in [
            Accent::Vpn(Some(false)),
            Accent::Vpn(None),
            Accent::Internet(None),
        ] {
            assert_eq!(accent_color(state), normal);
        }
        assert_eq!(
            accent_color(Accent::Internet(Some(false))),
            rgb(239, 139, 145)
        );
    }

    #[test]
    fn text_stays_legible_on_light_and_dark_taskbars() {
        assert_eq!(text_color(rgb(248, 248, 248)), rgb(32, 38, 50));
        assert_eq!(text_color(rgb(29, 32, 40)), rgb(245, 247, 251));
    }
}
