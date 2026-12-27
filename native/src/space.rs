use std::{
    sync::{
        mpsc::{sync_channel, SyncSender},
        Mutex, OnceLock,
    },
    thread,
    time::Duration,
};
use windows::{
    core::{w, Result, VARIANT},
    Win32::{
        Foundation::{HWND, LPARAM, RECT, WPARAM},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED,
        },
        UI::{
            Accessibility::*,
            HiDpi::{
                GetDpiForWindow, SetThreadDpiAwarenessContext,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            },
            WindowsAndMessaging::{
                FindWindowExW, FindWindowW, GetForegroundWindow, GetWindowRect, IsWindow,
                PostMessageW, WM_APP,
            },
        },
    },
};

pub const UPDATED: u32 = WM_APP + 5;
static WAKE: OnceLock<SyncSender<()>> = OnceLock::new();

pub fn rescan() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.try_send(());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Span {
    bar: usize,
    bounds: RECT,
    dpi: i32,
    edges: (i32, i32),
}
static LAST: Mutex<Vec<Span>> = Mutex::new(Vec::new());

// Reserve all native tray controls, including combined and split clock/bell
// buttons. A transient UIA scan may report only the bell or no tray at all.
fn secondary_edge(bar: RECT, tray: &[(String, RECT)], dpi: i32) -> i32 {
    let edge = tray.iter().map(|(_, r)| r.left).min().unwrap_or(bar.right);
    if tray
        .iter()
        .any(|(class, _)| class == "SystemTray.OmniButton")
    {
        edge
    } else {
        edge.min(bar.right - crate::px(168, dpi)).max(bar.left)
    }
}

// Keep the panel after the app buttons, before any isolated controls
// docked next to the tray (widgets, overflow). UIA order is not visual order.
fn free_span(mut occupied: Vec<(i32, i32)>, after_apps: i32, tray: i32) -> (i32, i32) {
    let mut cursor = after_apps;
    let mut best = (cursor, cursor);
    occupied.sort_unstable();
    for (left, right) in occupied {
        if left >= tray {
            break;
        }
        if left - cursor > best.1 - best.0 {
            best = (cursor, left);
        }
        cursor = cursor.max(right);
    }
    if tray - cursor >= best.1 - best.0 || best.1 == best.0 {
        (cursor, tray)
    } else {
        best
    }
}

pub fn edges(bar: HWND, bounds: RECT, dpi: i32) -> Option<(i32, i32)> {
    LAST.lock()
        .ok()?
        .iter()
        .find(|s| s.bar == bar.0 as usize && s.bounds == bounds && s.dpi == dpi)
        .map(|s| s.edges)
}

// A hidden taskbar may have a two-pixel activation strip. Avoid UIA
// queries until the bar is back on screen. Wake the existing worker on
// reveal instead of waiting for its two-second idle scan.
pub unsafe fn bar_visible(hwnd: HWND, bar: RECT, dpi: i32) -> bool {
    use windows::Win32::Graphics::Gdi::*;
    let h = bar.bottom - bar.top;
    if h < crate::px(18, dpi) || bar.right - bar.left < h {
        return false;
    }
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    GetMonitorInfoW(
        MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
        &mut monitor,
    )
    .as_bool()
        && bar.top >= monitor.rcMonitor.top
        && bar.bottom <= monitor.rcMonitor.bottom
        && bar.left >= monitor.rcMonitor.left
        && bar.right <= monitor.rcMonitor.right
}

pub fn request_visible_scan() {
    thread_local! {static LAST_WAKE:std::cell::Cell<Option<std::time::Instant>>=const{std::cell::Cell::new(None)};}
    LAST_WAKE.with(|stamp| {
        if stamp
            .get()
            .is_none_or(|t| t.elapsed() >= Duration::from_millis(750))
        {
            stamp.set(Some(std::time::Instant::now()));
            rescan();
        }
    });
}

pub unsafe fn bars() -> Vec<(HWND, bool)> {
    let mut bars = Vec::new();
    if let Ok(bar) = FindWindowW(w!("Shell_TrayWnd"), None) {
        bars.push((bar, true));
    }
    let mut after = HWND::default();
    while let Ok(bar) = FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), None) {
        if bars.contains(&(bar, false)) {
            break;
        }
        bars.push((bar, false));
        after = bar;
    }
    // Explorer changes z-order on focus changes.
    bars.sort_by_key(|(bar, primary)| (!primary, bar.0 as usize));
    bars
}

struct Scanner {
    uia: IUIAutomation,
    filter: IUIAutomationCondition,
    cache: IUIAutomationCacheRequest,
}

impl Scanner {
    unsafe fn new() -> Result<Self> {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        // Search can be exposed as an edit box instead of a button.
        let button = uia.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_ButtonControlTypeId.0),
        )?;
        let edit = uia.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_EditControlTypeId.0),
        )?;
        let controls = uia.CreateOrCondition(&button, &edit)?;
        let visible =
            uia.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))?;
        let filter = uia.CreateAndCondition(&controls, &visible)?;
        let cache = uia.CreateCacheRequest()?;
        cache.SetAutomationElementMode(AutomationElementMode_None)?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId)?;
        cache.AddProperty(UIA_ClassNamePropertyId)?;
        Ok(Self { uia, filter, cache })
    }

    unsafe fn measure(&self, hwnd: HWND, primary: bool) -> Result<Option<Span>> {
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let mut bar = RECT::default();
        GetWindowRect(hwnd, &mut bar)?;
        let mut right = bar.right;
        if primary {
            let notify = FindWindowExW(hwnd, None, w!("TrayNotifyWnd"), None)?;
            let mut rect = RECT::default();
            GetWindowRect(notify, &mut rect)?;
            right = rect.left;
            if right <= bar.left || right > bar.right {
                return Ok(None);
            }
        }

        let buttons = self.uia.ElementFromHandle(hwnd)?.FindAllBuildCache(
            TreeScope_Descendants,
            &self.filter,
            &self.cache,
        )?;
        let mut after_apps = bar.left;
        let mut other = Vec::new();
        let mut tray = Vec::new();
        for i in 0..buttons.Length()? {
            let item = buttons.GetElement(i)?;
            let rect = item.CachedBoundingRectangle()?;
            let class = item.CachedClassName()?.to_string();
            if rect.left >= rect.right
                || rect.top >= rect.bottom
                || rect.bottom <= bar.top
                || rect.top >= bar.bottom
                || rect.right <= bar.left
                || rect.left >= bar.right
            {
                continue;
            }
            if class.starts_with("SystemTray.") {
                if primary {
                    right = right.min(rect.left);
                } else {
                    tray.push((class, rect));
                }
            } else if !primary || rect.left < right {
                let end = rect.right.min(bar.right);
                if class.starts_with("Taskbar.TaskListButton") {
                    after_apps = after_apps.max(end);
                } else {
                    other.push((rect.left, end));
                }
            }
        }
        // Never place a panel before the Start button on a centered taskbar.
        if after_apps == bar.left {
            let Some(end) = other.iter().map(|r| r.1).max() else {
                return Ok(None);
            };
            after_apps = end;
        }
        if !primary {
            right = secondary_edge(bar, &tray, dpi);
        }
        let (left, right) = free_span(other, after_apps, right);
        // A full bar is a valid observation, distinct from a missing UI tree.
        Ok((left > bar.left).then_some(Span {
            bar: hwnd.0 as usize,
            bounds: bar,
            dpi,
            edges: (left, right),
        }))
    }
}

unsafe fn on_worker(run: impl FnOnce()) {
    let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if old.0.is_null() {
        return;
    }
    if CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() {
        run();
        CoUninitialize();
    }
    let _ = SetThreadDpiAwarenessContext(old);
}

// Explorer can temporarily expose an empty UIA tree while showing its menu.
// Only reuse a measurement for the same bar. edges() also checks bounds and DPI.
// A measured full bar always replaces the previous reading immediately.
fn remember(
    cache: &mut Vec<(Span, Option<std::time::Instant>)>,
    bar: usize,
    sample: Option<Span>,
    now: std::time::Instant,
    taskbar_active: bool,
) -> Option<Span> {
    if let Some(span) = sample {
        cache.retain(|(old, _)| old.bar != bar);
        cache.push((span, None));
        return Some(span);
    }
    let (span, missing_since) = cache.iter_mut().find(|(s, _)| s.bar == bar)?;
    // A stable scan interval is itself two seconds. Start the grace period
    // on the first *failed* scan, otherwise a single empty tree hides the bar.
    let first = missing_since.get_or_insert(now);
    if now.duration_since(*first) >= Duration::from_secs(2) {
        return None;
    }
    if taskbar_active {
        *first = now;
    }
    Some(*span)
}

pub fn watch(controller: HWND, shell_events: bool) {
    let target = controller.0 as usize;
    let (tx, rx) = sync_channel(1);
    let _ = WAKE.set(tx);
    thread::spawn(move || unsafe {
        let hwnd = HWND(target as _);
        on_worker(|| {
            let mut scanner = None;
            let mut cache = Vec::new();
            let mut stable = 0u8;
            while IsWindow(hwnd).as_bool() {
                let mut unchanged = false;
                if scanner.is_none() {
                    scanner = Scanner::new().ok();
                }
                if let Some(scan) = &scanner {
                    let mut failed = false;
                    let mut next = Vec::new();
                    let active = bars();
                    cache.retain(|(s, _): &(Span, _)| {
                        active.iter().any(|(bar, _)| bar.0 as usize == s.bar)
                    });
                    let mut complete = !active.is_empty();
                    for (bar, primary) in active {
                        if crate::bounds(bar).is_none_or(|r| {
                            !bar_visible(bar, r, GetDpiForWindow(bar).max(96) as i32)
                        }) {
                            cache.retain(|(s, _)| s.bar != bar.0 as usize);
                            continue;
                        }
                        let sample = scan.measure(bar, primary);
                        failed |= sample.is_err();
                        complete &= matches!(sample, Ok(Some(_)));
                        if let Some(span) = remember(
                            &mut cache,
                            bar.0 as usize,
                            sample.ok().flatten(),
                            std::time::Instant::now(),
                            GetForegroundWindow() == bar,
                        ) {
                            next.push(span);
                        }
                    }
                    if let Ok(mut last) = LAST.lock() {
                        if *last != next {
                            *last = next;
                            let _ = PostMessageW(hwnd, UPDATED, WPARAM(0), LPARAM(0));
                        } else {
                            unchanged = complete;
                        }
                    }
                    if failed {
                        scanner = None;
                    }
                }
                stable = if unchanged {
                    stable.saturating_add(1)
                } else {
                    0
                };
                // Shell notifications wake us during changes. Recheck even if
                // Explorer missed an event (pinned icons, auto-hide, etc.).
                let delay = if shell_events && stable >= 3 {
                    2000
                } else {
                    750
                };
                if rx.recv_timeout(Duration::from_millis(delay)).is_ok() {
                    stable = 0;
                    thread::sleep(Duration::from_millis(120));
                    let _ = rx.try_recv();
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_menu_scan_preserves_geometry_but_full_bar_replaces_it() {
        let now = std::time::Instant::now();
        let span = Span {
            bar: 2,
            bounds: crate::rect(1920, 1516, 4480, 1600),
            dpi: 168,
            edges: (2786, 4480),
        };
        let mut cache = Vec::new();
        remember(&mut cache, 2, Some(span), now, false);
        assert!(remember(&mut cache, 1, None, now, true).is_none());
        assert!(remember(&mut cache, 2, None, now + Duration::from_secs(30), true) == Some(span));
        assert!(remember(&mut cache, 2, None, now + Duration::from_secs(31), false) == Some(span));
        assert!(remember(&mut cache, 2, None, now + Duration::from_secs(33), false).is_none());
        let full = Span {
            edges: (4480, 4480),
            ..span
        };
        assert!(remember(&mut cache, 2, Some(full), now, true) == Some(full));
    }

    #[test]
    fn first_missed_scan_after_idle_does_not_remove_or_revive_the_panel() {
        let now = std::time::Instant::now();
        let span = Span {
            bar: 1,
            bounds: RECT::default(),
            dpi: 96,
            edges: (100, 400),
        };
        let mut cache = Vec::new();
        remember(&mut cache, 1, Some(span), now, false);
        assert!(remember(&mut cache, 1, None, now + Duration::from_secs(3), false) == Some(span));
        assert!(remember(&mut cache, 1, None, now + Duration::from_secs(5), false).is_none());
        assert!(remember(&mut cache, 1, None, now + Duration::from_secs(6), true).is_none());
        assert!(
            remember(
                &mut cache,
                1,
                Some(span),
                now + Duration::from_secs(7),
                false
            ) == Some(span)
        );
    }

    #[test]
    fn native_clock_and_bell_are_always_outside_the_panel() {
        let bar = crate::rect(1920, 1516, 4480, 1600);
        let bell = (
            "SystemTray.OmniButtonRight".into(),
            crate::rect(4424, 1516, 4466, 1600),
        );
        let clock = (
            "SystemTray.OmniButton".into(),
            crate::rect(4305, 1516, 4417, 1600),
        );
        let mut tray = vec![bell, clock];
        assert_eq!(secondary_edge(bar, &tray, 168), 4305);
        assert!(secondary_edge(bar, &tray[..1], 168) < 4305);
        assert!(secondary_edge(bar, &[], 168) < 4305);
        tray.reverse();
        assert_eq!(secondary_edge(bar, &tray, 168), 4305);
        tray.pop();
        assert_eq!(secondary_edge(bar, &tray, 168), 4305);
        tray[0].1.right = 4466;
        assert_eq!(secondary_edge(bar, &tray, 168), 4305);
        tray.push((
            "SystemTray.Other".into(),
            crate::rect(4200, 1516, 4298, 1600),
        ));
        assert_eq!(secondary_edge(bar, &tray, 168), 4200);
    }

    #[test]
    fn centered_left_and_split_controls_leave_only_free_space() {
        assert_eq!(free_span(vec![(0, 50), (50, 120)], 400, 1200), (400, 1200));
        assert_eq!(
            free_span(vec![(1010, 1180), (0, 40), (500, 550)], 550, 1200),
            (550, 1010)
        );
        assert_eq!(
            free_span(vec![(-1300, -1240), (-170, -120)], -600, -120),
            (-600, -170)
        );
        assert_eq!(
            free_span(vec![(710, 760), (700, 730)], 700, 750),
            (760, 750)
        );
    }

    #[test]
    fn spans_follow_each_bar_and_its_geometry() {
        let bounds = crate::rect(-1920, 900, 0, 960);
        for id in 1..=4 {
            LAST.lock().unwrap().push(Span {
                bar: id,
                bounds,
                dpi: 144,
                edges: (-1900 + id as i32, -1),
            });
        }
        for id in 1..=4 {
            let bar = HWND(id as _);
            assert_eq!(edges(bar, bounds, 144), Some((-1900 + id, -1)));
            assert_eq!(edges(bar, bounds, 96), None);
            assert_eq!(edges(bar, RECT::default(), 144), None);
        }
        LAST.lock().unwrap().clear();
    }

    #[test]
    #[ignore = "requires two visible Windows taskbars"]
    fn live_edges() {
        let mut measured = false;
        unsafe {
            on_worker(|| {
                let scan = Scanner::new().unwrap();
                for (bar, primary) in bars() {
                    let (l, r) = scan.measure(bar, primary).unwrap().unwrap().edges;
                    eprintln!("primary={primary}: {l}..{r}");
                    assert!(l < r);
                }
                measured = true;
            });
        }
        assert!(measured);
    }
}
