use super::*;
use std::cell::Cell;
use std::sync::{
    mpsc::{sync_channel, SyncSender},
    OnceLock,
};

pub const TIMER: usize = 102;
const CLASS_NAME: PCWSTR = w!("ComfyTray.Tooltip");
const DELAY: Duration = Duration::from_millis(450);
const CPU_ROWS: i32 = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Battery,
    Cpu,
    Gpu,
    Internet,
    Vpn,
    Language,
    Clock,
}

impl From<Accent> for Kind {
    fn from(a: Accent) -> Self {
        match a {
            Accent::Battery(_) | Accent::SavedBattery(_) => Self::Battery,
            Accent::Cpu(_) => Self::Cpu,
            Accent::Gpu(_) => Self::Gpu,
            Accent::Internet(_) => Self::Internet,
            Accent::Vpn(_) => Self::Vpn,
            Accent::Language => Self::Language,
            Accent::Clock => Self::Clock,
        }
    }
}

struct Target {
    panel: HWND,
    pill: Pill,
    index: usize,
    bounds: RECT,
    dpi: i32,
    background: COLORREF,
}

struct Hover {
    id: (HWND, usize, Kind),
    since: Instant,
    next_request: Duration,
}

impl Hover {
    fn request_due(&mut self, elapsed: Duration) -> bool {
        let kind = self.id.2;
        if elapsed < self.next_request
            || (elapsed < DELAY && !matches!(kind, Kind::Cpu | Kind::Gpu))
        {
            return false;
        }
        // Use the hover delay for the first two CPU counter readings. PDH
        // needs at least 200 ms between samples; later queries stay at 1 Hz.
        let prime_cpu = kind == Kind::Cpu && self.next_request.is_zero();
        self.next_request = elapsed
            + if prime_cpu {
                Duration::from_millis(250)
            } else {
                Duration::from_secs(1)
            };
        true
    }
}

#[derive(PartialEq, Clone)]
struct Content {
    text: String,
    color: COLORREF,
    bg: COLORREF,
    area: RECT,
    dpi: i32,
    panel_dpi: i32,
    origin: (i32, i32),
    chart: Option<history::Chart>,
    sampled: Instant,
}

thread_local! {
    static WINDOW: Cell<HWND> = Cell::new(HWND::default());
    static HOVER: RefCell<Option<Hover>> = const {RefCell::new(None)};
    static CONTENT: RefCell<Option<Content>> = const {RefCell::new(None)};
    static PEAKS: Cell<[i32;2]> = const {Cell::new([0;2])};
}

pub fn reset_peak(cpu: bool) {
    PEAKS.with(|slot| {
        let mut peaks = slot.get();
        peaks[usize::from(!cpu)] = 0;
        slot.set(peaks);
    });
}

pub fn temperature(cpu: bool, value: i32) {
    PEAKS.with(|slot| {
        let mut peaks = slot.get();
        let index = usize::from(!cpu);
        peaks[index] = peaks[index].max(value);
        slot.set(peaks);
    });
}

// The UI never waits for a hardware query. No background polling when idle.
static RESULT: Mutex<Option<(Kind, String, Instant)>> = Mutex::new(None);
fn extra(kind: Kind, request: bool) -> String {
    static TX: OnceLock<SyncSender<Kind>> = OnceLock::new();
    if kind == Kind::Gpu {
        match mirror::gpu_source() {
            Some(gpu::Source::Nvidia) => {}
            Some(other) => return other.details(),
            None => return String::new(),
        }
    }
    if kind == Kind::Internet {
        return details::internet();
    }
    if kind == Kind::Vpn {
        return details::vpn();
    }
    if !matches!(kind, Kind::Cpu | Kind::Gpu) {
        return String::new();
    }
    if request {
        let tx = TX.get_or_init(|| {
            let (tx, rx) = sync_channel(1);
            thread::spawn(move || {
                while let Ok(k) = rx.recv() {
                    let value = match k {
                        Kind::Cpu => details::cpu(),
                        Kind::Gpu => details::gpu(),
                        _ => continue,
                    };
                    if let Ok(mut slot) = RESULT.lock() {
                        *slot = Some((k, value, Instant::now()));
                    }
                }
            });
            tx
        });
        let _ = tx.try_send(kind);
    }
    RESULT
        .lock()
        .ok()
        .and_then(|r| {
            r.as_ref()
                .filter(|(k, _, at)| *k == kind && at.elapsed() < Duration::from_secs(3))
                .map(|(_, s, _)| s.clone())
        })
        .unwrap_or_default()
}

fn battery_text(title: &str, percent: u8) -> String {
    let readings = battery::levels();
    let name = battery_entries(&readings)
        .into_iter()
        .find(|(label, _, p)| label == title && *p == percent)
        .map(|(_, name, _)| name.to_owned())
        .unwrap_or_else(|| title.to_owned());
    let mut text = format!("{title} · {percent}%");
    if percent <= alerts::low() && battery::fresh(&name, percent) {
        text.push_str(" · Низкий заряд");
    }
    let display = device_display_name(&name);
    if display != title && display != "Wireless keyboard" {
        text.push_str(&format!("\n{}", display.replace(['\r', '\n', '\t'], " ")));
    }
    match battery::last_seen(&name, percent) {
        Some(info) => text.push_str(&format!("\n{info}")),
        None => text.push_str("\nПоследнее сохранённое значение"),
    }
    text
}

fn device_display_name(name: &str) -> &str {
    [" (mouse)", " (keyboard)", " (headset)"]
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .filter(|s| !s.is_empty())
        .unwrap_or(name)
}

#[test]
fn hide_only_trailing_device_categories() {
    assert_eq!(device_display_name("Razer Viper (mouse)"), "Razer Viper");
    assert_eq!(device_display_name("MX Keys (keyboard)"), "MX Keys");
    assert_eq!(
        device_display_name("Cloud (2023) (headset)"),
        "Cloud (2023)"
    );
    assert_eq!(device_display_name("Cloud (2023)"), "Cloud (2023)");
}

fn append_cpu_power(text: &mut String, power: i32) {
    // Power comes from a separate sensor. Keep it on the last row
    // while the first load and clock samples are still in flight.
    for _ in text.lines().count() as i32..CPU_ROWS - 1 {
        text.push('\n');
    }
    text.push_str(&format!("\nМощность CPU: {},{} Вт", power / 10, power % 10));
}

fn describe(pill: &Pill, request: bool) -> String {
    // Do not display a cached adapter name after a disconnect.
    let more = match pill.accent {
        Accent::Vpn(Some(false) | None) => String::new(),
        _ => extra(pill.accent.into(), request),
    };
    let mut text = match pill.accent {
        Accent::Battery(p) | Accent::SavedBattery(p) => return battery_text(&pill.full_title, p),
        Accent::Cpu(_) | Accent::Gpu(_) => {
            let i = usize::from(matches!(pill.accent, Accent::Gpu(_)));
            let peak = PEAKS.with(Cell::get)[i];
            let mut s = format!("{} · {}", pill.full_title, pill.value.replace("°C", " °C"));
            if i == 0 {
                s.push_str(" · горячая точка");
            }
            if peak > 0 {
                s.push_str(&format!("\nМаксимум с запуска: {peak} °C"));
            }
            s
        }
        Accent::Internet(_) => format!("Интернет · {}", pill.value),
        Accent::Vpn(state) => format!(
            "VPN · {}",
            match state {
                Some(true) => "Подключён",
                Some(false) => "Выключен",
                None => "Нет данных",
            }
        ),
        Accent::Language => format!("Раскладка · {}\nЯзык ввода активного окна", pill.value),
        Accent::Clock => {
            let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            let days = [
                "Воскресенье",
                "Понедельник",
                "Вторник",
                "Среда",
                "Четверг",
                "Пятница",
                "Суббота",
            ];
            format!(
                "{} · {:02}.{:02}.{}\nМестное время  {:02}:{:02}:{:02}",
                days[now.wDayOfWeek as usize],
                now.wDay,
                now.wMonth,
                now.wYear,
                now.wHour,
                now.wMinute,
                now.wSecond
            )
        }
    };
    if !more.is_empty() {
        text.push('\n');
        text.push_str(&more);
    }
    if matches!(pill.accent, Accent::Cpu(_)) {
        if let Some(power) = mirror::cpu_deciwatts() {
            append_cpu_power(&mut text, power);
        }
    }
    if pill.accent == Accent::Internet(Some(true)) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
        let shift = unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } < 0;
        text.push_str(&probe::lines(shift));
    }
    text
}

unsafe fn target() -> Option<Target> {
    let mut pt = POINT::default();
    GetCursorPos(&mut pt).ok()?;
    if !settings::tips_enabled() {
        return None;
    }
    target_at(pt, None)
}

pub(super) unsafe fn battery_at(pt: POINT, bar: HWND) -> bool {
    target_at(pt, Some(bar))
        .is_some_and(|t| matches!(t.pill.accent, Accent::Battery(_) | Accent::SavedBattery(_)))
}

unsafe fn target_at(pt: POINT, clicked: Option<HWND>) -> Option<Target> {
    // Most ticks are outside every panel. Check the last layout first,
    // without cloning the window list or borrowing it across Win32 calls.
    for index in 0.. {
        let (bar, _, panel) = PANELS.with(|p| p.try_borrow().ok()?.get(index).copied())?;
        if bar.is_invalid() || clicked.is_some_and(|b| b != bar) {
            continue;
        }
        if clicked.is_none()
            && !VIEWS.with(|views| {
                views.borrow().get(&(panel.0 as usize)).is_some_and(|view| {
                    view.try_borrow().is_ok_and(|v| {
                        let r = v.bounds;
                        pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom
                    })
                })
            })
        {
            continue;
        }
        let Some(area) = bounds(panel) else {
            continue;
        };
        if pt.x < area.left || pt.x >= area.right || pt.y < area.top || pt.y >= area.bottom {
            continue;
        }
        if clicked.is_none() {
            let root = GetAncestor(WindowFromPoint(pt), GA_ROOT);
            if root != bar && root != panel {
                return None;
            }
        }
        return Panel(panel).with(|v| {
            let view = v.try_borrow().ok()?;
            let (index, pill) = view.labels.iter().enumerate().min_by_key(|(_, p)| {
                let x = pt.x - area.left;
                (p.bounds.left - x).max(x - p.bounds.right + 1).max(0)
            })?;
            Some(Target {
                panel,
                index,
                pill: pill.clone(),
                bounds: area,
                dpi: view.scale,
                background: view.background,
            })
        });
    }
    None
}

pub unsafe fn dismiss() {
    if HOVER.with(|h| h.take()).is_some() {
        let _ = KillTimer(OWNER.with(Cell::get), TIMER);
    }
    if CONTENT.with(|c| c.take()).is_some() {
        let hwnd = WINDOW.with(Cell::get);
        hide(hwnd);
        let _ = SetWindowTextW(hwnd, TITLE);
    }
}

pub unsafe fn idle_tick() {
    if HOVER.with(|h| h.borrow().is_none()) {
        tick();
    }
}

pub unsafe fn tick() {
    let Some(t) = target() else {
        dismiss();
        return;
    };
    let id = (t.panel, t.index, t.pill.accent.into());
    if !HOVER.with(|h| h.borrow().as_ref().is_some_and(|s| s.id == id)) {
        dismiss();
        HOVER.with(|h| {
            h.replace(Some(Hover {
                id,
                since: Instant::now(),
                next_request: Duration::ZERO,
            }))
        });
        SetTimer(OWNER.with(Cell::get), TIMER, 100, None);
        return;
    }
    let poll = HOVER.with(|h| {
        let mut hover = h.borrow_mut();
        let state = hover.as_mut()?;
        let elapsed = state.since.elapsed();
        Some((elapsed >= DELAY, state.request_due(elapsed)))
    });
    let Some((ready, request)) = poll else {
        return;
    };
    if !ready {
        if request {
            extra(id.2, true);
        }
        return;
    }
    let text = describe(&t.pill, request);
    let mid = t.bounds.left + (t.pill.bounds.left + t.pill.bounds.right) / 2;
    show(
        t.panel,
        t.bounds,
        mid,
        t.dpi,
        t.background,
        t.pill.accent,
        text,
    );
}

// Size thermal tips for the full set of readings even if a driver is slow.
// The graph stays anchored below these rows across asynchronous updates.
fn thermal_rows(accent: Accent) -> Option<i32> {
    match accent {
        Accent::Cpu(_) => Some(CPU_ROWS),
        Accent::Gpu(_) => Some(match mirror::gpu_source() {
            Some(gpu::Source::Wddm(_)) => 5,
            Some(gpu::Source::Hwinfo(_)) => 6,
            Some(gpu::Source::Sensor(_)) => 6,
            _ => 7,
        }),
        _ => None,
    }
}

// High scaling on HD displays can leave less room than a full thermal chart.
// Use the largest fitting DPI, with exactly the same per-row rounding as paint_tip.
fn popup_scale(
    screen: RECT,
    anchor: RECT,
    requested: i32,
    min_width: i32,
    base_height: i32,
    rows: i32,
) -> Option<(i32, i32)> {
    let room = (anchor.top - screen.top).max(screen.bottom - anchor.bottom);
    let width = screen.right - screen.left;
    (96..=requested).rev().find_map(|dpi| {
        let h = px(base_height, dpi) + rows * px(21, dpi);
        (h + px(7, dpi) <= room && px(min_width, dpi) <= width).then_some((dpi, h))
    })
}

unsafe fn show(
    panel: HWND,
    anchor: RECT,
    mid: i32,
    dpi: i32,
    background: COLORREF,
    accent: Accent,
    text: String,
) {
    let bg = mix_color(background, text_color(background), 8);
    let mut color = Panel(panel).with(|v| v.borrow().style.accent(accent));
    if color == rgb(245, 247, 251) {
        color = text_color(bg);
    }
    if text_color(bg) == rgb(32, 38, 50) {
        color = mix_color(color, rgb(0, 0, 0), 55);
    }
    let hwnd = WINDOW.with(Cell::get);
    if hwnd.is_invalid() {
        return;
    }
    let origin = (mid, anchor.top);
    let now = Instant::now();
    let graph = matches!(
        accent,
        Accent::Cpu(_) | Accent::Gpu(_) | Accent::Internet(_)
    );
    let visible = IsWindowVisible(hwnd).as_bool();
    let (previous_layout, same_origin, same_text, unchanged) = CONTENT.with(|c| {
        let content = c.borrow();
        let Some(old) = content
            .as_ref()
            .filter(|old| visible && old.panel_dpi == dpi)
        else {
            return (None, false, false, false);
        };
        let same_text = old.text == text;
        let same_origin = old.origin == origin;
        let unchanged = same_text
            && same_origin
            && old.bg == bg
            && old.color == color
            && (!graph || now.duration_since(old.sampled) < Duration::from_secs(1));
        (Some((old.area, old.dpi)), same_origin, same_text, unchanged)
    });
    if unchanged {
        return;
    }
    // Keep the accessible name of the custom-drawn popup in sync with its text.
    if !same_text {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide(&text).as_ptr()));
    }
    let reserved = thermal_rows(accent);
    let chart = history::chart(accent);
    let rows = (text.lines().count() as i32).max(reserved.unwrap_or(0));
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(
        MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST),
        &mut info,
    )
    .as_bool()
    {
        dismiss();
        return;
    }
    let screen = info.rcMonitor;
    let min_width = match accent {
        Accent::Cpu(_) | Accent::Gpu(_) => 344,
        Accent::Internet(_) => 300,
        _ => 178,
    };
    let panel_dpi = dpi;
    let base_height = chart.as_ref().map_or(20, |c| c.height() + 26);
    let Some((dpi, h)) = popup_scale(screen, anchor, panel_dpi, min_width, base_height, rows)
    else {
        dismiss();
        return;
    };
    // CONTENT is cleared on a change of target. During a hover, changes to
    // digits or optional readings must not move or reshape the visible popup.
    if same_origin
        && previous_layout.is_some_and(|(area, old_dpi)| area.bottom == h && old_dpi == dpi)
        && (reserved.is_some() || same_text)
    {
        CONTENT.with(|c| {
            if let Some(old) = c.borrow_mut().as_mut() {
                old.text = text;
                old.color = color;
                old.bg = bg;
                old.chart = chart;
                old.sampled = now;
            }
        });
        let _ = InvalidateRect(hwnd, None, false);
        return;
    }
    let dc = CreateCompatibleDC(None);
    let font = make_font(px(14, dpi), 600);
    let old = SelectObject(dc, font);
    let width = text.lines().map(|s| measure_text(dc, s)).max().unwrap_or(0) + px(30, dpi);
    SelectObject(dc, old);
    let _ = DeleteObject(font);
    let _ = DeleteDC(dc);
    let w = width
        .clamp(px(min_width, dpi), px(420, dpi))
        .min(screen.right - screen.left);
    let x = (mid - w / 2).clamp(screen.left, screen.right - w);
    let y = if anchor.top - h - px(7, dpi) >= screen.top {
        anchor.top - h - px(7, dpi)
    } else {
        anchor.bottom + px(7, dpi)
    };
    if y < screen.top || y + h > screen.bottom {
        dismiss();
        return;
    }
    let area = rect(0, 0, w, h);
    CONTENT.with(|c| {
        c.replace(Some(Content {
            text,
            color,
            bg,
            area,
            dpi,
            panel_dpi,
            origin,
            chart,
            sampled: now,
        }))
    });
    let resized = previous_layout != Some((area, dpi));
    if resized {
        let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, px(16, dpi), px(16, dpi));
        if SetWindowRgn(hwnd, region, false) == 0 {
            let _ = DeleteObject(region);
        }
    }
    if (resized || !same_origin)
        && (SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
        .is_err()
            || bounds(hwnd).is_none())
    {
        dismiss();
        return;
    }
    let _ = InvalidateRect(hwnd, None, false);
    let _ = UpdateWindow(hwnd);
}

#[test]
fn thermal_popups_fit_above_or_below_the_taskbar() {
    for &(w, h, dpi) in crate::display_tests::DISPLAYS {
        let screen = rect(-w, -h, 0, 0);
        let bar = px(48, dpi);
        for anchor in [rect(-w, -bar, 0, 0), rect(-w, -h, 0, -h + bar)] {
            let (scale, height) = popup_scale(screen, anchor, dpi, 344, 148, 8).unwrap();
            assert!(scale <= dpi && px(344, scale) <= w);
            assert!(height + px(7, scale) + bar <= h);
            if px(344, dpi) <= w && px(148, dpi) + 8 * px(21, dpi) + px(7, dpi) + bar <= h {
                assert_eq!(scale, dpi);
            }
        }
    }
}

fn text_rows(text: &str) -> impl Iterator<Item = (usize, &str)> {
    // Keep the reserved row indices, but never pass an empty slice to
    // DrawTextW: USER32 may read the first UTF-16 unit even for a zero count.
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.is_empty())
}

unsafe fn paint_tip(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    if let Some(c) = CONTENT.with(|c| c.borrow().clone()) {
        let (w, h, dpi) = (c.area.right, c.area.bottom, c.dpi);
        let mem = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, w, h);
        let old = SelectObject(mem, bmp);
        let brush = CreateSolidBrush(c.bg);
        FillRect(mem, &c.area, brush);
        SetBkMode(mem, TRANSPARENT);
        let head = make_font(px(14, dpi), 600);
        let body = make_font(px(13, dpi), 400);
        let previous = SelectObject(mem, head);
        for (i, line) in text_rows(&c.text) {
            SetTextColor(mem, if i == 0 { c.color } else { text_color(c.bg) });
            let top = px(10, dpi) + i as i32 * px(21, dpi);
            let row = rect(px(14, dpi), top, w - px(14, dpi), top + px(21, dpi));
            let mut units: Vec<_> = line.encode_utf16().collect();
            draw_native_run(mem, &mut units, row, DT_LEFT, false);
            if i == 0 {
                SelectObject(mem, body);
            }
        }
        if let Some(chart) = &c.chart {
            SelectObject(mem, body);
            chart.draw(
                mem,
                rect(
                    px(14, dpi),
                    h - px(chart.height() + 14, dpi),
                    w - px(14, dpi),
                    h - px(14, dpi),
                ),
                dpi,
                c.bg,
                c.color,
            );
        }
        let _ = BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        SelectObject(mem, previous);
        SelectObject(mem, old);
        for obj in [head, body] {
            let _ = DeleteObject(obj);
        }
        let _ = DeleteObject(brush);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
    }
    let _ = EndPaint(hwnd, &ps);
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_tip(h);
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

pub unsafe fn start(instance: HINSTANCE, owner: HWND) {
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        hInstance: instance,
        lpfnWndProc: Some(proc),
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    if RegisterClassExW(&class) == 0 {
        return;
    }
    if let Ok(hwnd) = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
        CLASS_NAME,
        TITLE,
        WS_POPUP,
        0,
        0,
        0,
        0,
        owner,
        None,
        instance,
        None,
    ) {
        WINDOW.with(|slot| slot.set(hwnd));
    }
}

#[test]
fn cold_cpu_tip_skips_unavailable_rows_without_moving_power() {
    for details in [
        "",
        "\nCPU name",
        "\nCPU name\nLoad",
        "\nCPU name\nLoad\nClock",
    ] {
        let mut text = format!("CPU\nPeak{details}");
        append_cpu_power(&mut text, 395);
        assert!(text_rows(&text).all(|(_, line)| !line.is_empty()));
        assert_eq!(text_rows(&text).last(), Some((5, "Мощность CPU: 39,5 Вт")));
    }
}

#[test]
fn thermal_queries_fit_in_hover_delay_without_idle_polling() {
    for (kind, expected) in [
        (Kind::Cpu, vec![100, 400, 1400]),
        (Kind::Gpu, vec![100, 1100]),
        (Kind::Vpn, vec![500, 1500]),
        (Kind::Internet, vec![500, 1500]),
    ] {
        let mut hover = Hover {
            id: (HWND::default(), 0, kind),
            since: Instant::now(),
            next_request: Duration::ZERO,
        };
        let requests: Vec<_> = (100..=2000)
            .step_by(100)
            .filter(|&ms| hover.request_due(Duration::from_millis(ms)))
            .collect();
        assert_eq!(requests, expected);
    }
}

#[test]
fn disconnected_vpn_never_shows_a_cached_tunnel() {
    let mut pill = Pill {
        accent: Accent::Vpn(Some(false)),
        bounds: RECT::default(),
        icon: None,
        pad: 0,
        title: String::new(),
        full_title: String::new(),
        value: String::new(),
    };
    assert_eq!(describe(&pill, true), "VPN · Выключен");
    pill.accent = Accent::Vpn(None);
    assert_eq!(describe(&pill, true), "VPN · Нет данных");
}

#[test]
fn peaks_are_independent() {
    temperature(true, 71);
    temperature(false, 53);
    temperature(true, 50);
    assert_eq!(PEAKS.with(Cell::get), [71, 53]);
}
