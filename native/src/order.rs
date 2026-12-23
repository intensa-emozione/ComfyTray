use super::*;

// A child follows the taskbar in the desktop z-order. Only modify our own windows.
pub unsafe fn attach(hwnd: HWND, bar: HWND) -> bool {
    if !IsWindow(bar).as_bool() || !IsWindow(hwnd).as_bool() {
        return false;
    }
    if GetParent(hwnd).ok() == Some(bar) {
        return true;
    }
    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    SetWindowLongW(hwnd, GWL_STYLE, ((style & !WS_POPUP.0) | WS_CHILD.0) as i32);
    // A previous NULL parent is also returned on success. Check the actual parent.
    let _ = SetParent(hwnd, bar);
    if GetParent(hwnd).ok() == Some(bar) {
        return true;
    }
    // Explorer can leave an orphan with WS_CHILD after a shell restart.
    // Restore a usable popup until the next successful attachment.
    let fallback = if GetParent(hwnd).is_err() {
        (style & !WS_CHILD.0) | WS_POPUP.0
    } else {
        style
    };
    SetWindowLongW(hwnd, GWL_STYLE, fallback as i32);
    false
}

pub unsafe fn ensure(hwnd: HWND, bar: HWND) {
    if !IsWindowVisible(hwnd).as_bool() {
        return;
    }
    let child = GetParent(hwnd).ok() == Some(bar);
    let mut current = hwnd;
    for _ in 0..256 {
        let Ok(above) = GetWindow(current, GW_HWNDPREV) else {
            break;
        };
        if (child && IsWindowVisible(above).as_bool()) || above == bar {
            let _ = SetWindowPos(
                hwnd,
                if child { HWND_TOP } else { HWND_TOPMOST },
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOMOVE | SWP_NOSIZE,
            );
            break;
        }
        current = above;
    }
}
