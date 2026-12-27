use super::*;
use windows::Win32::{
    Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND},
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*},
};

const CLASS_NAME: PCWSTR = w!("ComfyTray.Settings");
const WIDTH: i32 = 460;
const HEIGHT: i32 = 570;
const TABS: [&str; 3] = ["Внешний вид", "Карточки", "Общие"];
const TAB: i32 = 700;
const COPY: i32 = 710;
const DONE: i32 = 711;
const CLOSE: i32 = 712;
const REFRESH: i32 = 713;
const PREVIEW_TIMER: usize = 1;
const RESULT_TIMER: usize = 2;
fn warning_area(dpi: i32) -> RECT {
    rect(px(246, dpi), px(164, dpi), px(372, dpi), px(206, dpi))
}

struct Dialog {
    hwnd: HWND,
    warning_row: std::cell::OnceCell<Vec<Pill>>,
    battery: bool,
    poll_result: Option<String>,
    monitor: HMONITOR,
    screen: Screen,
    dpi: i32,
    tab: i32,
    flags: u32,
    available: u32,
    can_copy: bool,
    motion: bool,
    light: bool,
    buttons: Vec<(RECT, i32)>,
    hot: i32,
    down: i32,
    focus: i32,
}

thread_local! {
    static DIALOG: RefCell<Option<Dialog>> = const { RefCell::new(None) };
    static POLLING: Cell<bool> = const { Cell::new(false) };
    static BUSY: Cell<bool> = const {Cell::new(false)};
}

unsafe fn available() -> u32 {
    mirror::items()
        .iter()
        .filter(|v| v.1 != "—")
        .fold(0, |bits, v| bits | item_bit(v))
}

unsafe fn can_copy(s: &Screen) -> bool {
    preferences::saved_profiles()
        .iter()
        .any(|(id, _)| id.as_slice() != &s.name[..s.name.len() - 1])
}

unsafe fn light_theme() -> bool {
    let mut value = 0u32;
    let mut len = 4;
    let _ = RegGetValueW(
        HKEY_CURRENT_USER,
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("AppsUseLightTheme"),
        RRF_RT_REG_DWORD,
        None,
        Some(std::ptr::addr_of_mut!(value).cast()),
        Some(&mut len),
    );
    value != 0
}

fn placement(work: RECT, pt: POINT, requested: i32) -> (RECT, i32) {
    let dpi = requested
        .min((work.right - work.left - 16) * 96 / WIDTH)
        .min((work.bottom - work.top - 16) * 96 / HEIGHT)
        .max(1);
    let (w, h) = (px(WIDTH, dpi), px(HEIGHT, dpi));
    let x = (pt.x - w / 2).min(work.right - w - 8).max(work.left + 8);
    let y = (pt.y - h - 8).min(work.bottom - h - 8).max(work.top + 8);
    (rect(x, y, x + w, y + h), dpi)
}

pub(super) unsafe fn open(owner: HWND, monitor: HMONITOR, pt: POINT, battery: bool) {
    let Some(s) = screen(monitor, None) else {
        return;
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut info).as_bool() {
        return;
    }
    let (mut dx, mut dy) = (96, 96);
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    let (r, dpi) = placement(info.rcWork, pt, dx as i32);
    let Ok(module) = GetModuleHandleW(None) else {
        return;
    };
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        hInstance: module.into(),
        hIcon: LoadIconW(HINSTANCE(module.0), PCWSTR(1 as _)).unwrap_or_default(),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        lpfnWndProc: Some(proc),
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    if RegisterClassExW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return;
    }
    let Ok(hwnd) = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        CLASS_NAME,
        w!("Настройки ComfyTray"),
        WS_POPUP,
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        owner,
        None,
        module,
        None,
    ) else {
        return;
    };
    let corners = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        std::ptr::addr_of!(corners).cast(),
        size_of::<i32>() as u32,
    );
    let state = Dialog {
        hwnd,
        warning_row: Default::default(),
        battery,
        poll_result: None,
        monitor,
        can_copy: can_copy(&s),
        screen: s,
        flags: load(),
        available: available(),
        motion: preferences::waves(),
        light: light_theme(),
        dpi,
        tab: 0,
        buttons: Vec::new(),
        hot: 0,
        down: 0,
        focus: 0,
    };
    DIALOG.with(|d| d.replace(Some(state)));
    OPEN.with(|o| o.set(true));
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
    let _ = SetFocus(hwnd);
    let _ = UpdateWindow(hwnd);
}

// No registry or hardware access while painting. Build the hit regions from
// the same scaled rectangles as the controls, including at fractional DPI.
struct Canvas {
    dc: HDC,
    dpi: i32,
    bg: COLORREF,
    surface: COLORREF,
    ink: COLORREF,
    muted: COLORREF,
    accent: COLORREF,
    fonts: [HFONT; 3],
    buttons: Vec<(RECT, i32)>,
    hot: i32,
    down: i32,
    focus: i32,
}

impl Canvas {
    fn area(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        rect(
            px(x, self.dpi),
            px(y, self.dpi),
            px(x + w, self.dpi),
            px(y + h, self.dpi),
        )
    }

    unsafe fn fill(&self, r: RECT, color: COLORREF, edge: COLORREF, radius: i32) {
        let brush = GetStockObject(DC_BRUSH);
        let pen = GetStockObject(DC_PEN);
        let old_brush = SelectObject(self.dc, brush);
        let old_pen = SelectObject(self.dc, pen);
        SetDCBrushColor(self.dc, color);
        SetDCPenColor(self.dc, edge);
        let d = px(2 * radius, self.dpi);
        let _ = RoundRect(self.dc, r.left, r.top, r.right, r.bottom, d, d);
        SelectObject(self.dc, old_pen);
        SelectObject(self.dc, old_brush);
    }

    unsafe fn text(&self, mut r: RECT, s: &str, font: usize, color: COLORREF, center: bool) {
        if s.is_empty() {
            return;
        }
        let mut units: Vec<_> = s.encode_utf16().collect();
        let old = SelectObject(self.dc, self.fonts[font]);
        SetTextColor(self.dc, color);
        DrawTextW(
            self.dc,
            &mut units,
            &mut r,
            DT_SINGLELINE
                | DT_NOPREFIX
                | DT_VCENTER
                | DT_END_ELLIPSIS
                | if center { DT_CENTER } else { DT_LEFT },
        );
        SelectObject(self.dc, old);
    }

    unsafe fn caption(&self, y: i32, s: &str) {
        self.text(self.area(20, y, 420, 22), s, 1, self.ink, false);
    }

    unsafe fn button(&mut self, r: RECT, id: i32, title: &str, selected: bool) -> COLORREF {
        if id != 0 {
            self.buttons.push((r, id));
        }
        let mut face = if selected {
            mix_color(self.surface, self.accent, 16)
        } else {
            self.surface
        };
        if id != 0 && self.hot == id {
            face = mix_color(face, self.ink, if self.down == id { 16 } else { 8 });
        }
        let edge = if id != 0 && self.focus == id {
            self.ink
        } else if selected {
            self.accent
        } else {
            face
        };
        let ink = if id == 0 {
            mix_color(self.muted, self.bg, 50)
        } else if selected {
            self.accent
        } else {
            self.ink
        };
        self.fill(r, face, edge, 7);
        self.text(r, title, if selected { 1 } else { 0 }, ink, true);
        ink
    }

    unsafe fn toggle(&mut self, x: i32, y: i32, w: i32, h: i32, id: i32, title: &str, on: bool) {
        let r = self.area(x, y, w, h);
        let ink = self.button(r, id, "", false);
        self.text(self.area(x + 12, y, w - 70, h), title, 0, ink, false);
        let track = if on {
            self.accent
        } else {
            mix_color(self.surface, self.muted, 50)
        };
        let track = if id == 0 {
            mix_color(track, self.bg, 55)
        } else {
            track
        };
        let left = x + w - 48;
        let top = y + (h - 18) / 2;
        self.fill(self.area(left, top, 36, 18), track, track, 9);
        let knob = if on { self.bg } else { self.ink };
        self.fill(
            self.area(left + if on { 21 } else { 3 }, top + 3, 12, 12),
            knob,
            knob,
            6,
        );
    }

    unsafe fn preview_layout(&self, r: RECT, style: Style, low: bool) -> Vec<Pill> {
        let entries = if low {
            vec![("Мышь".into(), "12%!".into(), Accent::Battery(12))]
        } else {
            vec![
                ("Наушники".into(), "72%".into(), Accent::Battery(72)),
                ("Мышь".into(), "43%".into(), Accent::Battery(43)),
                ("CPU".into(), "57°C".into(), Accent::Cpu(Some(57))),
                ("GPU".into(), "42°C".into(), Accent::Gpu(Some(42))),
            ]
        };
        let (mut row, width) =
            styled_layout(entries, r.right - r.left, r.bottom - r.top, self.dpi, style);
        let x = r.left + (r.right - r.left - width) / 2;
        for label in &mut row {
            label.bounds.left += x;
            label.bounds.right += x;
            label.bounds.top += r.top;
            label.bounds.bottom += r.top;
        }
        row
    }

    unsafe fn looks(&mut self, s: Style) {
        self.fill(self.area(20, 108, 420, 54), self.surface, self.surface, 10);
        let r = self.area(28, 112, 404, 46);
        self.fill(r, self.bg, self.bg, 9);
        let row = self.preview_layout(r, s, false);
        draw_row(self.dc, &row, self.bg, self.dpi, s, None);
        self.caption(165, "Оформление");
        for (i, title) in DESIGNS.iter().enumerate() {
            let x = 20 + 107 * (i % 4) as i32;
            let y = 191 + 52 * (i / 4) as i32;
            let ink = self.button(
                self.area(x, y, 99, 46),
                200 + i as i32,
                "",
                s.design == i as u8,
            );
            self.text(self.area(x, y + 21, 99, 22), title, 0, ink, true);
            let shade = mix_color(self.surface, ink, 24);
            let spans: &[(i32, i32)] = match i {
                0 | 4 | 7 => &[(11, 47), (62, 25)],
                1 | 6 => &[(11, 23), (38, 23), (65, 23)],
                2 | 5 => &[],
                _ => &[(10, 79)],
            };
            for &(a, b) in spans {
                let face = if i == 4 { self.surface } else { shade };
                let edge = if i == 4 { ink } else { shade };
                let radius = if matches!(i, 3 | 6) { 7 } else { 3 };
                self.fill(self.area(x + a, y + 7, b, 14), face, edge, radius);
            }
            for j in 0..3 {
                let left = x + 16 + 27 * j;
                self.fill(self.area(left, y + 12, 13, 3), ink, ink, 1);
                if i == 5 {
                    self.fill(self.area(left, y + 18, 13, 2), ink, ink, 0);
                } else if i == 7 {
                    self.fill(self.area(left - 4, y + 10, 2, 8), ink, ink, 0);
                }
            }
        }
        self.caption(294, "Подписи");
        for (i, (x, w, name)) in [
            (20, 93, "Обычные"),
            (119, 96, "Короткие"),
            (221, 130, "Только значения"),
            (357, 83, "Значки"),
        ]
        .iter()
        .enumerate()
        {
            self.button(
                self.area(*x, 319, *w, 33),
                210 + i as i32,
                name,
                s.display == i as u8,
            );
        }
        self.caption(359, "Палитра");
        for (i, title) in ["Стандартная", "Холодная", "Тёплая", "Монохром"]
            .iter()
            .enumerate()
        {
            let x = 20 + 107 * i as i32;
            let ink = self.button(
                self.area(x, 386, 99, 55),
                600 + i as i32,
                "",
                s.palette == i as u8,
            );
            self.text(self.area(x, 409, 99, 26), title, 0, ink, true);
            let style = Style {
                palette: i as u8,
                ..s
            };
            for (j, a) in [
                Accent::Cpu(Some(35)),
                Accent::Battery(100),
                Accent::Battery(50),
                Accent::Battery(0),
            ]
            .into_iter()
            .enumerate()
            {
                let c = if i == 3 {
                    mix_color(self.surface, self.ink, 35 + j as u32 * 20)
                } else {
                    style.accent(a)
                };
                self.fill(self.area(x + 20 + 16 * j as i32, 396, 11, 11), c, c, 6);
            }
        }
        let opacity = (s.opacity as i32 * 100 + 127) / 255;
        let alpha = |percent| 300 + (percent * 255 + 50) / 100;
        for (x, label, value, minus, plus) in [
            (
                20,
                "Шрифт",
                s.font.to_string(),
                if s.font > 11 { s.font + 209 } else { 0 },
                if s.font < 16 { s.font + 211 } else { 0 },
            ),
            (
                214,
                "Непрозрачность",
                format!("{opacity}%"),
                if opacity > 50 {
                    alpha((opacity - 5).max(50))
                } else {
                    0
                },
                if opacity < 100 {
                    alpha((opacity + 5).min(100))
                } else {
                    0
                },
            ),
        ] {
            let step = if x == 20 { 80 } else { 324 };
            self.text(self.area(x, 459, step - x, 34), label, 0, self.ink, false);
            self.button(self.area(step, 459, 32, 34), minus, "−", false);
            self.text(self.area(step + 32, 459, 52, 34), &value, 1, self.ink, true);
            self.button(self.area(step + 84, 459, 32, 34), plus, "+", false);
        }
    }

    unsafe fn cards(&mut self, d: &Dialog) {
        self.text(
            self.area(21, 109, 270, 24),
            "Показывать на этом экране",
            1,
            self.ink,
            false,
        );
        self.text(self.area(265, 109, 104, 24), "Порядок", 0, self.muted, true);
        let p = d.screen.profile;
        for (n, &id) in p.order.iter().enumerate() {
            let i = n as i32;
            let y = 140 + i * 40;
            let on = p.cards & (1 << id) != 0;
            let last = on && (p.cards & d.available) == 1 << id;
            let cmd = if last { 0 } else { id as i32 + 1 };
            self.toggle(20, y, 420, 33, cmd, "", on);
            // The three ordering buttons take precedence over the row.
            self.text(
                self.area(32, y, 23, 33),
                &format!("{:02}", i + 1),
                0,
                self.muted,
                false,
            );
            self.text(
                self.area(62, y, 188, 33),
                LABELS[id as usize],
                0,
                if on { self.ink } else { self.muted },
                false,
            );
            for (x, cmd, title) in [
                (266, if i == 0 { 0 } else { 120 + i }, "⇈"),
                (302, if i == 0 { 0 } else { 100 + i }, "↑"),
                (338, if n + 1 == ORDER.len() { 0 } else { 110 + i }, "↓"),
            ] {
                if cmd == 0 {
                    self.buttons.push((self.area(x, y, 34, 33), 0));
                }
                let ink = self.button(self.area(x, y, 34, 33), cmd, "", false);
                self.text(self.area(x, y, 34, 33), title, 2, ink, true);
            }
        }
    }

    unsafe fn general(&mut self, d: &Dialog) {
        self.toggle(
            20,
            114,
            420,
            40,
            13,
            "Подсказки при наведении",
            d.flags & NO_TIPS == 0,
        );
        let enabled = d.flags & NO_ALERTS == 0;
        self.toggle(20, 160, 420, 50, 14, "Подсветка низкого заряда", enabled);
        if enabled {
            self.warning(d);
        }
        self.caption(221, "Пороги заряда");
        for (i, [a, b, c]) in alerts::PRESETS.into_iter().enumerate() {
            self.button(
                self.area(20 + i as i32 * 142, 248, 136, 35),
                5000 + i as i32,
                &format!("{a} / {b} / {c} %"),
                i == preferences::preset(),
            );
        }
        self.button(
            self.area(20, 290, 207, 33),
            preferences::ANIMATED,
            "Волна и рамка",
            d.motion,
        );
        self.button(
            self.area(233, 290, 207, 33),
            preferences::STATIC,
            "Только рамка",
            !d.motion,
        );
        self.caption(334, "Профили и перенос настроек");
        self.button(
            self.area(20, 361, 207, 36),
            preferences::EXPORT,
            "Экспорт…",
            false,
        );
        self.button(
            self.area(233, 361, 207, 36),
            preferences::IMPORT,
            "Импорт…",
            false,
        );
        self.button(
            self.area(20, 404, 420, 36),
            if d.can_copy { COPY } else { 0 },
            "Скопировать профиль другого экрана…",
            false,
        );
        self.button(self.area(20, 459, 420, 37), 12, "Закрыть ComfyTray", false);
    }

    unsafe fn warning(&self, d: &Dialog) {
        let r = warning_area(self.dpi);
        self.fill(r, self.bg, self.bg, 9);
        let style = Style {
            display: appearance::ICONS,
            ..Style::default()
        };
        // At 15 fps only the wave changes. DPI is fixed for this dialog.
        let row = d
            .warning_row
            .get_or_init(|| self.preview_layout(r, style, true));
        draw_row(
            self.dc,
            row,
            self.bg,
            self.dpi,
            style,
            Some(wave_time(d.motion)),
        );
    }

    unsafe fn draw(&mut self, d: &Dialog) {
        self.fill(
            self.area(0, 0, WIDTH, HEIGHT),
            self.bg,
            mix_color(self.bg, self.ink, 18),
            11,
        );
        self.text(self.area(20, 11, 137, 33), "ComfyTray", 2, self.ink, false);
        let screen = match (d.screen.multi, d.screen.primary) {
            (true, true) => "Основной экран",
            (true, false) => "Дополнительный экран",
            _ => "Один экран",
        };
        self.text(self.area(150, 11, 242, 33), screen, 0, self.muted, false);
        self.button(self.area(408, 12, 32, 30), CLOSE, "×", false);
        for (i, name) in TABS.iter().enumerate() {
            self.button(
                self.area(20 + i as i32 * 142, 58, 136, 40),
                TAB + i as i32,
                name,
                d.tab == i as i32,
            );
        }
        match d.tab {
            0 => self.looks(d.screen.profile.style),
            1 => self.cards(d),
            _ => self.general(d),
        }
        self.fill(self.area(20, 510, 420, 1), self.surface, self.surface, 0);
        self.button(self.area(20, 522, 176, 35), 11, "Сбросить профиль", false);
        if d.battery {
            let (id, label) = if POLLING.with(Cell::get) {
                (0, "Обновление…")
            } else {
                (REFRESH, d.poll_result.as_deref().unwrap_or("Обновить"))
            };
            self.button(self.area(204, 522, 118, 35), id, label, false);
        }
        self.button(self.area(330, 522, 110, 35), DONE, "Готово", true);
    }
}

unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    DIALOG.with(|state| {
        let Ok(mut slot) = state.try_borrow_mut() else {
            return;
        };
        let Some(d) = slot.as_mut() else { return };
        let dpi = d.dpi;
        let dirty = ps.rcPaint;
        let (w, h) = (dirty.right - dirty.left, dirty.bottom - dirty.top);
        if w <= 0 || h <= 0 {
            return;
        }
        let preview_only = d.tab == 2 && d.flags & NO_ALERTS == 0 && dirty == warning_area(dpi);
        let mem = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, w, h);
        let old = SelectObject(mem, bitmap);
        let _ = SetViewportOrgEx(mem, -dirty.left, -dirty.top, None);
        SetBkMode(mem, TRANSPARENT);
        let system = theme::current();
        let (bg, surface, ink, muted, accent) = if system.contrast {
            (
                system.window,
                system.window,
                system.ink,
                system.ink,
                system.ink,
            )
        } else if d.light {
            (
                rgb(242, 245, 249),
                rgb(255, 255, 255),
                rgb(26, 35, 49),
                rgb(82, 96, 116),
                rgb(0, 100, 150),
            )
        } else {
            (
                rgb(26, 29, 35),
                rgb(40, 44, 52),
                rgb(240, 243, 250),
                rgb(170, 179, 194),
                rgb(118, 208, 255),
            )
        };
        let mut c = Canvas {
            dc: mem,
            dpi,
            bg,
            surface,
            ink,
            muted,
            accent,
            hot: d.hot,
            down: d.down,
            focus: d.focus,
            fonts: if preview_only {
                [HFONT::default(); 3]
            } else {
                [
                    make_font(px(13, dpi), 400),
                    make_font(px(13, dpi), 600),
                    make_font(px(19, dpi), 600),
                ]
            },
            buttons: std::mem::take(&mut d.buttons),
        };
        if preview_only {
            c.fill(dirty, surface, surface, 0);
            c.warning(d);
        } else {
            c.buttons.clear();
            c.draw(d);
        }
        d.buttons = c.buttons;
        let _ = BitBlt(
            dc, dirty.left, dirty.top, w, h, mem, dirty.left, dirty.top, SRCCOPY,
        );
        SelectObject(mem, old);
        for font in c.fonts {
            if !font.is_invalid() {
                let _ = DeleteObject(font);
            }
        }
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(mem);
    });
    let _ = EndPaint(hwnd, &ps);
}

fn edit<T: Default>(f: impl FnOnce(&mut Dialog) -> T) -> T {
    DIALOG.with(|state| {
        state
            .try_borrow_mut()
            .ok()
            .and_then(|mut slot| slot.as_mut().map(f))
            .unwrap_or_default()
    })
}

impl Dialog {
    fn hit(&self, lp: LPARAM) -> i32 {
        let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
        self.buttons
            .iter()
            .rev()
            .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .map_or(0, |v| v.1)
    }

    fn navigate(&mut self, back: bool) {
        let ids: Vec<_> = self
            .buttons
            .iter()
            .map(|b| b.1)
            .filter(|id| *id != 0)
            .collect();
        if ids.is_empty() {
            return;
        }
        let index = match ids.iter().position(|id| *id == self.focus) {
            Some(i) if back => (i + ids.len() - 1) % ids.len(),
            Some(i) => (i + 1) % ids.len(),
            None if back => ids.len() - 1,
            None => 0,
        };
        self.focus = ids[index];
    }
}

unsafe fn preview_timer(hwnd: HWND) {
    if edit(|d| d.tab == 2 && d.motion && d.flags & NO_ALERTS == 0) {
        SetTimer(hwnd, PREVIEW_TIMER, FRAME_MS, None);
    } else {
        let _ = KillTimer(hwnd, PREVIEW_TIMER);
    }
}

fn reply_count(n: usize) -> String {
    if n == 0 {
        return "Нет ответа".into();
    }
    let word = match (n % 100, n % 10) {
        (11..=14, _) => "ответов",
        (_, 1) => "ответ",
        (_, 2..=4) => "ответа",
        _ => "ответов",
    };
    format!("{n} {word}")
}

#[test]
fn refresh_feedback_distinguishes_cached_and_live_counts() {
    for (count, label) in [
        (0, "Нет ответа"),
        (1, "1 ответ"),
        (3, "3 ответа"),
        (11, "11 ответов"),
        (14, "14 ответов"),
        (21, "21 ответ"),
    ] {
        assert_eq!(reply_count(count), label);
    }
}

pub(crate) unsafe fn battery_polled(replies: usize) {
    if !POLLING.with(|p| p.replace(false)) {
        return;
    }
    if let Some(hwnd) = edit(|d| d.battery.then_some(d.hwnd)) {
        if SetTimer(hwnd, RESULT_TIMER, 1800, None) != 0 {
            edit(|d| d.poll_result = Some(reply_count(replies)));
        }
        let _ = InvalidateRect(hwnd, None, false);
    }
}

unsafe fn apply(hwnd: HWND, id: i32) {
    if id == 0 || BUSY.with(Cell::get) {
        return;
    }
    if id == REFRESH {
        if edit(|d| d.battery)
            && !POLLING.with(Cell::get)
            && BATTERY_WAKE.get().is_some_and(|tx| tx.send(true).is_ok())
        {
            POLLING.with(|p| p.set(true));
            let _ = KillTimer(hwnd, RESULT_TIMER);
            edit(|d| d.poll_result = None);
            let _ = InvalidateRect(hwnd, None, false);
        }
        return;
    }
    if id == CLOSE || id == DONE || id == 12 {
        let _ = DestroyWindow(hwnd);
        if id == 12 {
            let _ = PostMessageW(OWNER.with(Cell::get), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return;
    }
    if (TAB..=TAB + 2).contains(&id) {
        let mask = available();
        edit(|d| {
            d.tab = id - TAB;
            d.available = mask;
            d.hot = 0;
        });
    } else {
        let Some(monitor) = edit(|d| Some(d.monitor)) else {
            return;
        };
        let Some(mut target) = screen(monitor, None) else {
            let _ = DestroyWindow(hwnd);
            return;
        };
        if !edit(|d| d.screen.name == target.name) {
            let _ = DestroyWindow(hwnd);
            return;
        }
        let mask = available();
        if (1..=10).contains(&id) {
            let bit = 1 << (id - 1);
            let cards = target.profile.cards;
            if cards == bit || cards & mask == bit {
                return;
            }
        }
        BUSY.with(|b| b.set(true));
        let _ = KillTimer(hwnd, PREVIEW_TIMER);
        if id >= 5000 {
            preferences::command(hwnd, id);
        } else {
            let save_now = match id {
                11 => {
                    MessageBoxW(
                        hwnd,
                        w!("Вернуть исходный вид, порядок и набор карточек на этом экране?"),
                        TITLE,
                        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                    ) == IDYES
                }
                COPY => {
                    if let Some(source) = copy_from(hwnd, &target, mask) {
                        target.profile = source;
                        true
                    } else {
                        false
                    }
                }
                _ => true,
            };
            if save_now && !save(&target, id) {
                MessageBoxW(
                    hwnd,
                    w!("Не удалось сохранить настройки."),
                    TITLE,
                    MB_ICONERROR,
                );
            }
        }
        BUSY.with(|b| b.set(false));
        invalidate();
        update_panels(true);
        let Some(current) = screen(monitor, None) else {
            let _ = DestroyWindow(hwnd);
            return;
        };
        let flags = load();
        let copy = can_copy(&current);
        edit(|d| {
            d.flags = flags;
            d.motion = preferences::waves();
            d.available = mask;
            d.can_copy = copy;
            d.screen = current;
            if (100..130).contains(&id) {
                d.focus = match id / 10 {
                    10 => id - 1,
                    11 => id + 1,
                    _ => 120,
                };
                d.hot = 0;
            }
        });
    }
    preview_timer(hwnd);
    let _ = InvalidateRect(hwnd, None, false);
    let _ = UpdateWindow(hwnd);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => paint(hwnd),
        WM_TIMER if wp.0 == RESULT_TIMER => {
            let _ = KillTimer(hwnd, RESULT_TIMER);
            edit(|d| d.poll_result = None);
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_TIMER if wp.0 == PREVIEW_TIMER => {
            let area = edit(|d| warning_area(d.dpi));
            let _ = InvalidateRect(hwnd, Some(&area), false);
        }
        WM_ACTIVATE if wp.0 as u16 == 0 && !BUSY.with(Cell::get) => {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        WM_THEMECHANGED | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE if !BUSY.with(Cell::get) => {
            theme::refresh();
            let light = light_theme();
            edit(|d| d.light = light);
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED if !BUSY.with(Cell::get) => {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE => {
            let changed = edit(|d| {
                let next = if msg == WM_MOUSELEAVE { 0 } else { d.hit(lp) };
                let change = next != d.hot;
                d.hot = next;
                change
            });
            if changed {
                if msg == WM_MOUSEMOVE {
                    let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    });
                }
                let _ = InvalidateRect(hwnd, None, false);
            }
        }
        WM_LBUTTONDOWN => {
            edit(|d| {
                d.down = d.hit(lp);
                d.focus = 0;
                d.hot = d.down;
            });
            SetCapture(hwnd);
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_LBUTTONUP => {
            let id = edit(|d| {
                let start = std::mem::take(&mut d.down);
                if start == d.hit(lp) {
                    start
                } else {
                    0
                }
            });
            let _ = ReleaseCapture();
            let _ = InvalidateRect(hwnd, None, false);
            apply(hwnd, id);
        }
        WM_CAPTURECHANGED => {
            if edit(|d| std::mem::take(&mut d.down)) != 0 {
                edit(|d| d.hot = 0);
                let _ = InvalidateRect(hwnd, None, false);
            }
        }
        WM_KEYDOWN => {
            let key = VIRTUAL_KEY(wp.0 as u16);
            match key {
                VK_ESCAPE => apply(hwnd, CLOSE),
                VK_SPACE | VK_RETURN => apply(
                    hwnd,
                    edit(|d| {
                        if d.buttons.iter().any(|b| b.1 == d.focus) {
                            d.focus
                        } else {
                            0
                        }
                    }),
                ),
                VK_LEFT | VK_RIGHT
                    if edit(|d| d.focus == 0 || (TAB..=TAB + 2).contains(&d.focus)) =>
                {
                    let id = edit(|d| {
                        d.focus = TAB + (d.tab + if key == VK_LEFT { 2 } else { 1 }) % 3;
                        d.focus
                    });
                    apply(hwnd, id);
                }
                VK_TAB | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT => {
                    let back = key == VK_LEFT
                        || key == VK_UP
                        || (key == VK_TAB && GetKeyState(VK_SHIFT.0 as i32) < 0);
                    edit(|d| d.navigate(back));
                    let _ = InvalidateRect(hwnd, None, false);
                }
                _ => return DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
        WM_NCDESTROY => {
            DIALOG.with(|d| d.take());
            OPEN.with(|o| o.set(false));
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

#[test]
fn settings_fit_above_taskbar_at_mixed_dpi() {
    for &(width, height, dpi) in crate::display_tests::DISPLAYS {
        let work = rect(-width, -height, 0, -px(48, dpi));
        for work in [work, rect(1920, 0, 1920 + width, height - px(48, dpi))] {
            check_settings_bounds(work, dpi);
        }
    }
}

#[cfg(test)]
fn check_settings_bounds(work: RECT, dpi: i32) {
    for x in [work.left, work.right - 1] {
        let (r, scale) = placement(
            work,
            POINT {
                x,
                y: work.bottom + 1,
            },
            dpi,
        );
        assert!(
            scale <= dpi
                && r.left >= work.left
                && r.right <= work.right
                && r.top >= work.top
                && r.bottom <= work.bottom
        );
        assert_eq!(r.right - r.left, px(WIDTH, scale));
        assert_eq!(r.bottom - r.top, px(HEIGHT, scale));
    }
}
