//! Bounded histories of real samples. Repaints never add points.
use super::*;
use std::collections::VecDeque;

const MINUTES: u32 = 10;
const THERMAL_WINDOW: Duration = Duration::from_secs(MINUTES as u64 * 60);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Series {
    Cpu,
    Gpu,
    Traffic,
}

impl Series {
    fn window(self) -> Duration {
        if self == Self::Traffic {
            Duration::from_secs(60)
        } else {
            THERMAL_WINDOW
        }
    }

    fn limit(self) -> usize {
        // Normally 301 thermal readings or 61 traffic readings, including both ends.
        if self == Self::Traffic {
            64
        } else {
            320
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Chart {
    series: Series,
    points: Vec<(u32, [u64; 2])>,
}

struct Trace {
    series: Series,
    samples: VecDeque<(Instant, [u64; 2])>,
}

impl Trace {
    const fn new(series: Series) -> Self {
        Self {
            series,
            samples: VecDeque::new(),
        }
    }

    fn add(&mut self, now: Instant, values: [u64; 2]) {
        while self.samples.len() >= self.series.limit()
            || self
                .samples
                .front()
                .is_some_and(|(t, _)| now.duration_since(*t) > self.series.window())
        {
            self.samples.pop_front();
        }
        self.samples.push_back((now, values));
    }

    fn chart(&self, now: Instant) -> Option<Chart> {
        let series = self.series;
        let points: Vec<_> = self
            .samples
            .iter()
            .filter_map(|(at, v)| {
                let age = now.saturating_duration_since(*at);
                (age <= series.window()).then_some((age.as_millis() as u32, *v))
            })
            .collect();
        (!points.is_empty()).then_some(Chart { series, points })
    }
}

static DATA: Mutex<[Trace; 3]> = Mutex::new([
    Trace::new(Series::Cpu),
    Trace::new(Series::Gpu),
    Trace::new(Series::Traffic),
]);

pub fn add(series: Series, values: [u64; 2]) {
    if let Ok(mut data) = DATA.lock() {
        data[series as usize].add(Instant::now(), values);
    }
}

pub fn clear(series: Series) {
    if let Ok(mut data) = DATA.lock() {
        data[series as usize].samples.clear();
    }
}

pub fn chart(accent: Accent) -> Option<Chart> {
    let series = match accent {
        Accent::Cpu(_) => Series::Cpu,
        Accent::Gpu(_) => Series::Gpu,
        Accent::Internet(_) => Series::Traffic,
        _ => return None,
    };
    DATA.lock().ok()?[series as usize].chart(Instant::now())
}

// Four equal intervals. Leave at least one degree above and below the trace,
// and keep a steady temperature from expanding to fill the whole graph.
fn temperature_scale(low: u64, high: u64) -> (u64, u64) {
    let needed = (high - low + 2).div_ceil(4).max(2);
    let step = if needed <= 5 {
        needed
    } else {
        needed.div_ceil(5) * 5
    };
    let centered = ((low + high + step) / (2 * step)).saturating_sub(2) * step;
    let min = centered.clamp((high + 1).saturating_sub(4 * step), low.saturating_sub(1));
    (min, min + 4 * step)
}

fn time_x(plot: RECT, age_ms: u32, window: Duration) -> i32 {
    let span = i64::from(plot.right - plot.left);
    let millis = window.as_millis() as i64;
    plot.right - ((span * i64::from(age_ms) + millis / 2) / millis) as i32
}

unsafe fn label(dc: HDC, mut area: RECT, s: &str, color: COLORREF, align: DRAW_TEXT_FORMAT) {
    let mut units: Vec<_> = s.encode_utf16().collect();
    SetTextColor(dc, color);
    DrawTextW(
        dc,
        &mut units,
        &mut area,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | align,
    );
}

impl Chart {
    pub fn height(&self) -> i32 {
        if self.series == Series::Traffic {
            62
        } else {
            122
        }
    }

    fn range(&self) -> (u64, u64) {
        if self.series == Series::Traffic {
            return (
                0,
                self.points
                    .iter()
                    .flat_map(|(_, v)| *v)
                    .max()
                    .unwrap_or(0)
                    .max(1),
            );
        }
        let low = self.points.iter().map(|(_, v)| v[0]).min().unwrap_or(0);
        let high = self.points.iter().map(|(_, v)| v[0]).max().unwrap_or(0);
        (low, high)
    }

    unsafe fn temperature_grid(
        dc: HDC,
        area: RECT,
        dpi: i32,
        bg: COLORREF,
        scale: (u64, u64),
    ) -> RECT {
        let fg = text_color(bg);
        let plot = rect(
            area.left + px(36, dpi),
            area.top + px(31, dpi),
            area.right - px(3, dpi),
            area.bottom - px(21, dpi),
        );
        let muted = mix_color(bg, fg, 72);
        let font = make_font(px(12, dpi), 400);
        let old = SelectObject(dc, font);
        let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
        let previous = SetDCBrushColor(dc, mix_color(bg, fg, 9));
        for minute in 0..=MINUTES {
            let x = time_x(plot, minute * 60_000, THERMAL_WINDOW);
            let major = minute % 5 == 0;
            SetDCBrushColor(dc, mix_color(bg, fg, if major { 17 } else { 8 }));
            FillRect(dc, &rect(x, plot.top, x + 1, plot.bottom), brush);
            SetDCBrushColor(dc, mix_color(bg, fg, 38));
            FillRect(
                dc,
                &rect(
                    x,
                    plot.bottom,
                    x + 1,
                    plot.bottom + px(if major { 5 } else { 3 }, dpi),
                ),
                brush,
            );
        }
        let half = px(9, dpi);
        for i in 0..=4 {
            let y = plot.bottom - ((plot.bottom - plot.top) * i + 2) / 4;
            let value = scale.0 + (scale.1 - scale.0) * i as u64 / 4;
            SetDCBrushColor(dc, mix_color(bg, fg, 14));
            FillRect(dc, &rect(plot.left, y, plot.right + 1, y + 1), brush);
            SetDCBrushColor(dc, mix_color(bg, fg, 42));
            FillRect(
                dc,
                &rect(plot.left - px(4, dpi), y, plot.left, y + 1),
                brush,
            );
            label(
                dc,
                rect(area.left, y - half, plot.left - px(7, dpi), y + half),
                &format!("{value}°"),
                muted,
                DT_RIGHT,
            );
        }
        let axis = rect(
            plot.left,
            plot.bottom + px(5, dpi),
            plot.right + 1,
            area.bottom,
        );
        label(dc, axis, "10 мин назад", muted, DT_LEFT);
        label(dc, axis, "5 мин", muted, DT_CENTER);
        label(dc, axis, "Сейчас", muted, DT_RIGHT);
        SetDCBrushColor(dc, previous);
        SelectObject(dc, old);
        let _ = DeleteObject(font);
        plot
    }

    pub unsafe fn draw(&self, dc: HDC, area: RECT, dpi: i32, bg: COLORREF, accent: COLORREF) {
        let net = self.series == Series::Traffic;
        let fg = text_color(bg);
        let (low, high) = self.range();
        let top = area.top + px(22, dpi);
        let header = rect(area.left, area.top, area.right, top);
        let colors = if net {
            if fg == rgb(32, 38, 50) {
                [rgb(12, 99, 160), rgb(165, 76, 15)]
            } else {
                [rgb(123, 195, 251), rgb(244, 181, 114)]
            }
        } else {
            [accent, accent]
        };
        let (plot, (min, max)) = if net {
            label(dc, header, "↓ Загрузка · 60 с", colors[0], DT_LEFT);
            label(dc, header, "↑ Отдача", colors[1], DT_RIGHT);
            let grid = CreateSolidBrush(mix_color(bg, fg, 14));
            for i in 0..=2 {
                let y = top + (area.bottom - top) * i / 2;
                FillRect(dc, &rect(area.left, y, area.right, y + 1), grid);
            }
            let _ = DeleteObject(grid);
            (
                rect(area.left, top, area.right - 1, area.bottom),
                (low, high),
            )
        } else {
            label(
                dc,
                header,
                "Температура · 10 мин",
                mix_color(fg, bg, 22),
                DT_LEFT,
            );
            let range = if low == high {
                format!("{low} °C")
            } else {
                format!("{low}–{high} °C")
            };
            label(dc, header, &range, accent, DT_RIGHT);
            let scale = temperature_scale(low, high);
            (Self::temperature_grid(dc, area, dpi, bg, scale), scale)
        };
        let window = self.series.window();
        for (index, color) in colors.iter().enumerate().take(if net { 2 } else { 1 }) {
            let pen = CreatePen(PS_SOLID, px(2, dpi), *color);
            let old = SelectObject(dc, pen);
            let mut previous = None;
            for &(age, values) in &self.points {
                let x = time_x(plot, age, window);
                let y = plot.bottom
                    - ((values[index] - min) as f64 / (max - min) as f64
                        * (plot.bottom - plot.top) as f64)
                        .round() as i32;
                if previous.is_none_or(|last: u32| {
                    last.saturating_sub(age) > if net { 1750 } else { 3300 }
                }) {
                    let _ = MoveToEx(dc, x - 1, y, None);
                }
                let _ = LineTo(dc, x, y);
                previous = Some(age);
            }
            if !net && previous.is_some_and(|age| age <= 3300) {
                let mut end = POINT::default();
                if GetCurrentPositionEx(dc, &mut end).as_bool() {
                    let r = px(2, dpi);
                    let brush = GetStockObject(DC_BRUSH);
                    let saved = SelectObject(dc, brush);
                    let prev = SetDCBrushColor(dc, *color);
                    let _ = Ellipse(dc, end.x - r, end.y - r, end.x + r + 1, end.y + r + 1);
                    SetDCBrushColor(dc, prev);
                    SelectObject(dc, saved);
                }
            }
            SelectObject(dc, old);
            let _ = DeleteObject(pen);
        }
    }
}

#[test]
fn history_expires_and_cannot_grow_after_days_of_samples() {
    let start = Instant::now();
    for (series, period, count) in [
        (Series::Cpu, 2, 301),
        (Series::Gpu, 2, 301),
        (Series::Traffic, 1, 61),
    ] {
        let mut trace = Trace::new(series);
        for i in 0..200_000 {
            trace.add(start + Duration::from_secs(i * period), [65, 0]);
        }
        let now = start + Duration::from_secs(199_999 * period);
        let chart = trace.chart(now).unwrap();
        assert_eq!(chart.points.len(), count);
        assert_eq!(
            chart.points[0].0,
            if series == Series::Traffic {
                60_000
            } else {
                600_000
            }
        );
        assert_eq!(chart.points.last().unwrap().0, 0);
        assert_eq!(
            trace
                .chart(now + Duration::from_millis(1))
                .unwrap()
                .points
                .len(),
            count - 1
        );
        for _ in 0..1000 {
            trace.add(now, [0, 0]);
        }
        assert_eq!(trace.samples.len(), series.limit());
        if series == Series::Traffic {
            assert_eq!(trace.chart(now).unwrap().range(), (0, 1));
        }
        assert!(trace
            .chart(now + series.window() + Duration::from_millis(1))
            .is_none());
    }
}

#[test]
fn temperature_ticks_cover_all_sensor_ranges() {
    for low in 1..=125 {
        for high in low..=125 {
            let (min, max) = temperature_scale(low, high);
            assert!(min < low && high < max);
            assert_eq!((max - min) % 4, 0);
            assert!(max - min >= 8);
        }
    }
    let plot = rect(50, 0, 330, 70);
    for minute in 0..=10 {
        assert_eq!(
            time_x(plot, minute * 60_000, THERMAL_WINDOW),
            330 - minute as i32 * 28
        );
    }
}

#[test]
fn thermal_plot_keeps_peaks_and_gaps() {
    let mut trace = Trace::new(Series::Cpu);
    let start = Instant::now();
    for i in 0..=300 {
        if (120..150).contains(&i) {
            continue;
        }
        let value = if i == 60 { 80 } else { 60 };
        trace.add(start + Duration::from_secs(i * 2), [value, 0]);
    }
    let chart = trace.chart(start + THERMAL_WINDOW).unwrap();
    assert_eq!(chart.range(), (60, 80));
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bmp = CreateBitmap(344, 150, 1, 32, None);
        let old = SelectObject(dc, bmp);
        let bg = rgb(45, 45, 45);
        let accent = rgb(220, 205, 158);
        let brush = CreateSolidBrush(bg);
        FillRect(dc, &rect(0, 0, 344, 150), brush);
        SetBkMode(dc, TRANSPARENT);
        let font = make_font(13, 400);
        let prev = SelectObject(dc, font);
        chart.draw(dc, rect(14, 14, 330, 136), 96, bg, accent);
        // Plot is x=50..327 and y=45..115; a missing minute stays empty.
        let peak = (45..80).any(|y| GetPixel(dc, 105, y) == accent);
        let gap = (45..=115).all(|y| GetPixel(dc, 174, y) != accent);
        let ticks = (0..=10).all(|minute| {
            let x = time_x(rect(50, 45, 327, 115), minute * 60_000, THERMAL_WINDOW);
            GetPixel(dc, x, 117) != bg && GetPixel(dc, x + 2, 117) == bg
        });
        SelectObject(dc, prev);
        SelectObject(dc, old);
        let _ = DeleteObject(font);
        let _ = DeleteObject(brush);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(dc);
        assert!(
            peak && gap && ticks,
            "peak={peak}, gap={gap}, ticks={ticks}"
        );
    }
}

#[test]
#[ignore = "run alone to isolate process-wide GDI object counts"]
fn chart_paint_stress() {
    use windows::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS};
    let start = Instant::now();
    let mut cpu = Trace::new(Series::Cpu);
    let mut traffic = Trace::new(Series::Traffic);
    for i in 0..=600 {
        let t = start + Duration::from_secs(i);
        if i % 2 == 0 {
            cpu.add(t, [65 + i % 10, 0]);
        }
        traffic.add(t, [65 + i % 10, i % 4]);
    }
    let at = start + THERMAL_WINDOW;
    let thermal = cpu.chart(at).unwrap();
    let network = traffic.chart(at).unwrap();
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bmp = CreateBitmap(900, 350, 1, 32, None);
        assert!(!dc.is_invalid() && !bmp.is_invalid());
        let old = SelectObject(dc, bmp);
        let count = || GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
        let draw = |i: usize| {
            let dpi = [96, 120, 144, 168, 192, 240][i % 6];
            let area = |chart: &Chart| rect(10, 10, px(300, dpi), 10 + px(chart.height(), dpi));
            let bg = if i % 2 == 0 {
                rgb(35, 35, 35)
            } else {
                rgb(240, 240, 240)
            };
            thermal.draw(dc, area(&thermal), dpi, bg, rgb(120, 180, 215));
            network.draw(dc, area(&network), dpi, bg, rgb(120, 180, 215));
        };
        draw(0);
        let before = count();
        for i in 0..1000 {
            draw(i);
        }
        let after = count();
        SelectObject(dc, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(dc);
        eprintln!("2000 graph renders: GDI {before} -> {after}");
        assert!(before > 0 && after <= before + 4);
    }
}
