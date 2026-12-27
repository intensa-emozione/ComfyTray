use super::*;
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};

pub const TIMER: usize = 2;
pub const INTERVAL_MS: u32 = 250;

/// Refresh an overlay on the next fast fullscreen tick after its cover disappears.
pub fn should_refresh_hidden(is_visible: bool, covered: bool) -> bool {
    !is_visible && !covered
}

struct Search {
    screen: RECT,
    work: RECT,
    covers: Option<bool>,
}

impl Search {
    fn at_center(&self, area: RECT) -> bool {
        let r = self.screen;
        let x = r.left + (r.right - r.left) / 2;
        let y = r.top + (r.bottom - r.top) / 2;
        self.covers.is_none()
            && area.left <= x
            && area.right > x
            && area.top <= y
            && area.bottom > y
    }

    fn fits(&self, area: RECT) -> bool {
        let r = self.screen;
        area.left <= r.left && area.top <= r.top && area.right >= r.right && area.bottom >= r.bottom
    }
}

// One z-order traversal for all displays.
pub unsafe fn coverage(monitors: impl IntoIterator<Item = HMONITOR>) -> impl Iterator<Item = bool> {
    let mut screens: Vec<_> = monitors
        .into_iter()
        .map(|monitor| {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let valid = !monitor.is_invalid() && GetMonitorInfoW(monitor, &mut info).as_bool();
            Search {
                screen: info.rcMonitor,
                work: info.rcWork,
                covers: (!valid).then_some(false),
            }
        })
        .collect();
    let _ = EnumWindows(
        Some(inspect),
        LPARAM((&mut screens as *mut Vec<Search>) as isize),
    );
    screens.into_iter().map(|s| s.covers.unwrap_or(false))
}

unsafe extern "system" fn inspect(hwnd: HWND, param: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return TRUE;
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    // Transparent click-through desktop layers, capture outlines and
    // notifications must not hide a taskbar or obscure a fullscreen window
    // in the z-order search. A focused tool window can be a video player.
    if ex & WS_EX_NOACTIVATE.0 != 0
        || ex & WS_EX_TOOLWINDOW.0 != 0 && hwnd != GetForegroundWindow()
        || ex & WS_EX_LAYERED.0 != 0 && ex & WS_EX_TRANSPARENT.0 != 0
    {
        return TRUE;
    }
    let screens = &mut *(param.0 as *mut Vec<Search>);
    let mut area = RECT::default();
    // The per-monitor aware outer rect includes invisible resize borders.
    // Reject windows that miss every center before querying the compositor.
    if GetWindowRect(hwnd, &mut area).is_err() || !screens.iter().any(|s| s.at_center(area)) {
        return TRUE;
    }
    if ex & WS_EX_LAYERED.0 != 0 {
        let mut alpha = 255;
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS::default();
        if GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok()
            && flags.contains(LWA_ALPHA)
            && alpha == 0
        {
            return TRUE;
        }
    }
    let mut class = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut class) as usize;
    if [
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
    ]
    .iter()
    .any(|name| name.encode_utf16().eq(class[..len].iter().copied()))
    {
        return TRUE;
    }
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        (&mut cloaked as *mut u32).cast(),
        size_of::<u32>() as u32,
    );
    if cloaked != 0 {
        return TRUE;
    }
    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    let zoomed = IsZoomed(hwnd).as_bool();
    let framed_maximized = style & WS_CAPTION.0 == WS_CAPTION.0 && zoomed;
    // Only a possible fullscreen window or a center in the invisible
    // resize border needs exact frame bounds.
    if screens.iter().any(|s| {
        s.at_center(area)
            && ((!framed_maximized && s.fits(area))
                || !s.at_center(rect(
                    area.left + 32,
                    area.top + 32,
                    area.right - 32,
                    area.bottom - 32,
                )))
    }) {
        let mut frame = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut frame as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
        .is_ok()
        {
            area = frame;
        }
    }
    for s in screens.iter_mut().filter(|s| s.at_center(area)) {
        // Maximized frameless windows also occupy the full work area
        // when auto-hide is on. Let Explorer reveal its own child normally.
        s.covers = Some(!framed_maximized && !(zoomed && s.work == s.screen) && s.fits(area));
    }
    BOOL::from(screens.iter().any(|s| s.covers.is_none()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_origin_and_adjacent_windows_are_independent() {
        let mut search = Search {
            screen: rect(-1920, -180, 0, 900),
            work: rect(-1920, -180, 0, 855),
            covers: None,
        };
        assert!(!search.at_center(rect(0, 0, 1920, 1080)));
        assert!(search.at_center(rect(-1920, -180, 0, 855)));
        assert!(!search.fits(rect(-1920, -180, 0, 855)));
        assert!(search.fits(rect(-1920, -180, 0, 900)));
        search.covers = Some(false);
        assert!(!search.at_center(rect(-1920, -180, 0, 900)));
    }

    #[test]
    fn hidden_overlay_is_restored_immediately_after_fullscreen_closes() {
        assert!(should_refresh_hidden(false, false));
    }

    #[test]
    fn visible_overlay_does_not_refresh_on_every_fullscreen_tick() {
        assert!(!should_refresh_hidden(true, false));
    }

    #[test]
    fn full_screen_keeps_overlay_hidden() {
        assert!(!should_refresh_hidden(false, true));
    }
}
