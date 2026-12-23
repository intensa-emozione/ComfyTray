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
    covers: Option<bool>,
}

// One z-order traversal and at most one DWM lookup per window across all displays.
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
    if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
        return TRUE;
    }
    let screens = &mut *(param.0 as *mut Vec<Search>);
    let mut area = RECT::default();
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        (&mut area as *mut RECT).cast(),
        size_of::<RECT>() as u32,
    )
    .is_err()
        && GetWindowRect(hwnd, &mut area).is_err()
    {
        return TRUE;
    }
    let intersects = |s: &Search| {
        let screen = s.screen;
        let x = screen.left + (screen.right - screen.left) / 2;
        let y = screen.top + (screen.bottom - screen.top) / 2;
        s.covers.is_none() && area.left <= x && area.right > x && area.top <= y && area.bottom > y
    };
    if !screens.iter().any(intersects) {
        return TRUE;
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
    let framed_maximized = style & WS_CAPTION.0 == WS_CAPTION.0 && IsZoomed(hwnd).as_bool();
    // The topmost application at this monitor's center decides, independently of focus.
    for s in screens.iter_mut().filter(|s| intersects(s)) {
        let screen = s.screen;
        s.covers = Some(
            !framed_maximized
                && area.left <= screen.left
                && area.top <= screen.top
                && area.right >= screen.right
                && area.bottom >= screen.bottom,
        );
    }
    BOOL::from(screens.iter().any(|s| s.covers.is_none()))
}

#[cfg(test)]
mod tests {
    use super::*;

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
