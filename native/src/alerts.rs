use super::*;

pub const PRESETS: [[u8; 3]; 3] = [[20, 10, 5], [30, 20, 10], [15, 10, 5]];

pub fn low() -> u8 {
    PRESETS[preferences::preset()][0]
}

pub fn active(kind: Accent) -> bool {
    matches!(kind, Accent::Battery(percent) if percent <= low())
}

fn period_ms(percent: u8, [low, urgent, critical]: [u8; 3]) -> Option<u64> {
    if percent <= critical {
        Some(1200)
    } else if percent <= urgent {
        Some(2000)
    } else if percent <= low {
        Some(3200)
    } else {
        None
    }
}

// Start and finish completely off the card so wrapping the clock is invisible.
fn wave(x: f32, phase: f32) -> u32 {
    const HALF_WIDTH: f32 = 0.32;
    let center = phase * (1.0 + 2.0 * HALF_WIDTH) - HALF_WIDTH;
    let t = (1.0 - (x - center).abs() / HALF_WIDTH).max(0.0);
    (100.0 * t * t * (3.0 - 2.0 * t)).round() as u32
}

// Batch adjacent columns with the same shade and corner inset. The stock
// brush needs no allocation, and FillRect respects the caller's clip region.
unsafe fn rounded_fill(dc: HDC, area: RECT, radius: i32, color: impl Fn(i32) -> COLORREF) {
    let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
    let column = |x: i32| {
        let edge = (x - area.left).min(area.right - 1 - x);
        let inset = if edge < radius {
            let r = radius as f32;
            let dx = r - edge as f32 - 0.5;
            (r - (r * r - dx * dx).sqrt()).round() as i32
        } else {
            0
        };
        (inset, color(x))
    };
    let mut left = area.left;
    while left < area.right {
        let (inset, shade) = column(left);
        let mut right = left + 1;
        while right < area.right && column(right) == (inset, shade) {
            right += 1;
        }
        SetDCBrushColor(dc, shade);
        FillRect(
            dc,
            &rect(left, area.top + inset, right, area.bottom - inset),
            brush,
        );
        left = right;
    }
}

/// Paint into the panel's back buffer before drawing this device's text.
pub unsafe fn paint(dc: HDC, pill: &Pill, background: COLORREF, dpi: i32, elapsed_ms: u64) {
    let Accent::Battery(percent) = pill.accent else {
        return;
    };
    let Some(period) = period_ms(percent, PRESETS[preferences::preset()]) else {
        return;
    };
    let b = pill.bounds;
    let short = (b.right - b.left).min(b.bottom - b.top);
    if short < 3 {
        return;
    }
    let stroke = px(2, dpi).max(1).min((short - 1) / 2);
    let radius = px(7, dpi).clamp(stroke, short / 2);
    let inner = rect(
        b.left + stroke,
        b.top + stroke,
        b.right - stroke,
        b.bottom - stroke,
    );

    // Match draw_pill's choice of foreground even on mid-tone taskbars.
    let (base, glow) = if text_color(background) == rgb(32, 38, 50) {
        (rgb(255, 220, 223), rgb(255, 253, 250))
    } else {
        (rgb(40, 15, 21), rgb(105, 36, 44))
    };
    let base = mix_color(base, background, 15);
    let glow = mix_color(glow, background, 15);
    let phase = if elapsed_ms == u64::MAX {
        0.0
    } else {
        (elapsed_ms % period) as f32 / period as f32
    };
    let key = transparent_key(background);
    let opaque = |color| if color == key { background } else { color };
    let previous = GetDCBrushColor(dc);
    rounded_fill(dc, b, radius, |_| opaque(rgb(255, 32, 45)));
    rounded_fill(dc, inner, radius - stroke, |x| {
        let position = (x - inner.left) as f32 + 0.5;
        let intensity = wave(position / (inner.right - inner.left) as f32, phase);
        opaque(mix_color(base, glow, intensity))
    });
    SetDCBrushColor(dc, previous);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_low_batteries_are_active() {
        assert!(active(Accent::Battery(0)));
        assert!(active(Accent::Battery(low())));
        assert!(!active(Accent::Battery(low() + 1)));
        assert!(!active(Accent::Cpu(Some(5))));
        assert!(!active(Accent::SavedBattery(1)));
    }

    #[test]
    fn each_preset_speeds_up_at_its_own_thresholds() {
        for levels @ [first, second, third] in PRESETS {
            let period = |p| period_ms(p, levels);
            assert_eq!(period(first + 1), None);
            let slow = period(first).unwrap();
            let medium = period(second).unwrap();
            let fast = period(third).unwrap();
            assert!(slow > medium && medium > fast);
            assert_eq!(period(second + 1), Some(slow));
            assert_eq!(period(third + 1), Some(medium));
            assert_eq!(period(0), Some(fast));
        }
    }

    #[test]
    fn wave_moves_right_and_wraps_without_a_flash() {
        assert_eq!(wave(0.5, 0.5), 100);
        assert!(wave(0.25, 0.35) > wave(0.75, 0.35));
        assert!(wave(0.25, 0.65) < wave(0.75, 0.65));
        for i in 0..=100 {
            let x = i as f32 / 100.0;
            assert_eq!(wave(x, 0.0), 0);
            assert_eq!(wave(x, 1.0), 0);
        }
    }

    #[test]
    fn gdi_preserves_neighbors_corners_and_brush_color() {
        let mut pill = Pill {
            icon: None,
            full_title: String::new(),
            pad: 6,
            title: String::new(),
            value: "5%".into(),
            accent: Accent::Battery(5),
            bounds: rect(8, 4, 108, 34),
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bitmap = CreateBitmap(116, 38, 1, 32, None);
            let old = SelectObject(dc, bitmap);
            let marker = rgb(12, 132, 212);
            let brush = CreateSolidBrush(marker);
            FillRect(dc, &rect(0, 0, 116, 38), brush);
            let _ = DeleteObject(brush);
            SetDCBrushColor(dc, marker);
            for bg in [rgb(24, 24, 24), rgb(240, 240, 240)] {
                paint(dc, &pill, bg, 96, u64::MAX);
                let base = GetPixel(dc, 58, 19);
                assert_ne!(base, marker);
                assert_eq!(text_color(base), text_color(bg));
                assert_eq!(GetPixel(dc, 32, 19), base);
                let period = period_ms(5, PRESETS[preferences::preset()]).unwrap();
                paint(dc, &pill, bg, 96, period / 2);
                let peak = GetPixel(dc, 58, 19);
                assert_ne!(peak, base);
                assert_eq!(text_color(peak), text_color(bg));
                assert_eq!(GetPixel(dc, 8, 19), rgb(255, 32, 45));
                assert_eq!(GetPixel(dc, 58, 4), rgb(255, 32, 45));
                for (x, y) in [(7, 19), (108, 19), (58, 3), (58, 34), (8, 4), (107, 33)] {
                    assert_eq!(GetPixel(dc, x, y), marker);
                }
                assert_eq!(GetDCBrushColor(dc), marker);
            }
            pill.accent = Accent::Battery(100);
            pill.bounds = rect(0, 0, 116, 38);
            paint(dc, &pill, rgb(0, 0, 0), 96, 0);
            assert_eq!(GetPixel(dc, 0, 19), marker);
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(dc);
        }
    }
}
