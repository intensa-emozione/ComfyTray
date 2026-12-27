//! Windows theme snapshot for the UI thread. Refresh on shell events, never
//! read the registry or query system settings while painting a card.
use super::*;
use std::cell::Cell;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};

#[derive(Clone, Copy, Default)]
pub struct Theme {
    light: bool,
    pub contrast: bool,
    pub window: COLORREF,
    pub ink: COLORREF,
}

thread_local! {
    static CURRENT: Cell<Theme> = Cell::new(Theme::default());
}

pub fn current() -> Theme {
    CURRENT.with(Cell::get)
}

pub unsafe fn refresh() {
    let mut light = 0u32;
    let mut len = 4;
    let _ = RegGetValueW(
        HKEY_CURRENT_USER,
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("SystemUsesLightTheme"),
        RRF_RT_REG_DWORD,
        None,
        Some(std::ptr::addr_of_mut!(light).cast()),
        Some(&mut len),
    );
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let contrast = SystemParametersInfoW(
        SPI_GETHIGHCONTRAST,
        hc.cbSize,
        Some(std::ptr::addr_of_mut!(hc).cast()),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    )
    .is_ok()
        && hc.dwFlags.contains(HCF_HIGHCONTRASTON);
    CURRENT.with(|t| {
        t.set(Theme {
            light: light != 0,
            contrast,
            window: COLORREF(GetSysColor(COLOR_WINDOW)),
            ink: COLORREF(GetSysColor(COLOR_WINDOWTEXT)),
        })
    });
}

impl Theme {
    pub fn fallback(self) -> COLORREF {
        if self.contrast {
            self.window
        } else if self.light {
            rgb(242, 242, 242)
        } else {
            rgb(28, 28, 28)
        }
    }

    pub fn panel(self, style: Style) -> Style {
        if self.contrast {
            // A solid surface keeps the chosen system colors intact. The saved
            // profile (including its opacity) remains untouched.
            Style {
                design: 3,
                palette: 3,
                opacity: 255,
                ..style
            }
        } else {
            style
        }
    }
}

// Linear sRGB, evaluated for card colors only, never on a per-pixel path.
fn luminance(color: COLORREF) -> f32 {
    static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let lut = TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let v = i as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let c = |shift: u32| lut[((color.0 >> shift) & 255) as usize];
    0.2126 * c(0) + 0.7152 * c(8) + 0.0722 * c(16)
}

pub fn light_surface(color: COLORREF) -> bool {
    luminance(color) >= 0.179
}

// Preserve the palette if it already contrasts with the actual card surface.
// Tinted backgrounds can be much lighter than the Windows taskbar beneath.
pub fn legible(ink: COLORREF, surface: COLORREF, min: f32) -> COLORREF {
    let bg = luminance(surface);
    let ok = |color| {
        let fg = luminance(color);
        fg.max(bg) + 0.05 >= min * (fg.min(bg) + 0.05)
    };
    if ok(ink) {
        return ink;
    }
    let end = if bg >= 0.179 {
        rgb(0, 0, 0)
    } else {
        rgb(255, 255, 255)
    };
    let (mut low, mut high) = (0, 100);
    while high - low > 1 {
        let mid = (low + high) / 2;
        if ok(mix_color(ink, end, mid)) {
            high = mid
        } else {
            low = mid
        }
    }
    mix_color(ink, end, high)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contrast_override_does_not_change_profiles() {
        let original = Style {
            design: 5,
            display: 3,
            font: 14,
            palette: 1,
            opacity: 128,
        };
        let hc = Theme {
            contrast: true,
            window: rgb(24, 16, 36),
            ..Theme::default()
        };
        let result = hc.panel(original);
        assert_eq!(result.opacity, 255);
        assert_eq!(result.design, 3);
        assert_eq!(result.display, 3);
        assert_eq!(hc.fallback(), hc.window);
        assert_eq!(Theme::default().panel(original), original);
    }

    #[test]
    fn high_contrast_battery_warning_uses_system_outline() {
        let hc = Theme {
            contrast: true,
            window: rgb(26, 13, 30),
            ink: rgb(252, 240, 106),
            ..Theme::default()
        };
        let style = hc.panel(Style::default());
        let previous = CURRENT.with(|state| state.replace(hc));
        let samples = unsafe {
            let (row, width) = styled_layout(
                vec![("Мышь".into(), "4%!".into(), Accent::Battery(4))],
                500,
                48,
                96,
                style,
            );
            let area = row[0].bounds;
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(screen);
            let bmp = CreateCompatibleBitmap(screen, width, 48);
            ReleaseDC(None, screen);
            let old = SelectObject(dc, bmp);
            let colors = [0, 500, u64::MAX].map(|time| {
                draw_row(dc, &row, hc.window, 96, style, Some(time));
                GetPixel(dc, area.left, area.top)
            });
            SelectObject(dc, old);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(dc);
            colors
        };
        CURRENT.with(|state| state.set(previous));
        assert_eq!(samples, [hc.ink; 3]);
    }

    #[test]
    fn text_remains_distinct_on_accent_and_neutral_surfaces() {
        for n in 0..=255 {
            for bg in [
                rgb(n, n, n),
                rgb(0, n, 190),
                rgb(255, n, 32),
                rgb(n, 45, 165),
            ] {
                for ink in [
                    rgb(245, 247, 251),
                    rgb(131, 207, 167),
                    rgb(239, 139, 145),
                    rgb(32, 38, 50),
                ] {
                    let a = luminance(bg) + 0.05;
                    let result = legible(ink, bg, 4.5);
                    let b = luminance(result) + 0.05;
                    assert!(a.max(b) / a.min(b) >= 4.499);
                    assert_eq!(legible(result, bg, 4.5), result);
                }
            }
        }
    }
}
