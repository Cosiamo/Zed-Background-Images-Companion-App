use crate::backdrop_window::{create_d2d_factory, BackdropWindow, TargetPlacement};
use crate::config::AppConfig;
use crate::renderer::PreparedImage;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::Path;
use std::time::{Duration, Instant};
use windows::core::PWSTR;
use windows::Win32::Foundation::{
    CloseHandle, BOOL, ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, HWND, LPARAM, RECT,
};
use windows::Win32::Graphics::Direct2D::ID2D1Factory;
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetGUIThreadInfo, GetWindow, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, EVENT_OBJECT_CREATE,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_REORDER,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART,
    GUITHREADINFO, GUI_INMOVESIZE, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

const MIN_WINDOW_SIZE: i32 = 120;
/// Maximum believable invisible Windows resize border thickness (even at 250% DPI).
const MAX_FRAME_INSET: i32 = 24;
const INSET_REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const FULL_SCAN_INTERVAL: Duration = Duration::from_millis(1500);
const MAX_PROCESS_PATH_CHARS: usize = 32_768;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PidCacheEntry {
    /// Process creation time from `GetProcessTimes` (100-ns intervals since 1601).
    /// `None` for processes that could not be opened/queried (e.g. elevated/protected).
    creation_time: Option<u64>,
    matches: bool,
}

pub type WinEventCallback = unsafe extern "system" fn(
    h_win_event_hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    id_event_thread: u32,
    dwms_event_time: u32,
);

pub struct WindowTracker {
    d2d_factory: ID2D1Factory,
    /// Keyed by target HWND raw pointer value (`hwnd.0 as isize`).
    backdrops: HashMap<isize, BackdropWindow>,
    /// Tracks the PID associated with each tracked target HWND for cache invalidation.
    tracked_pids: HashMap<isize, u32>,
    /// PID-reuse-safe cache validated against process creation time (`GetProcessTimes`).
    pid_cache: HashMap<u32, PidCacheEntry>,
    /// Global lifecycle/focus/reorder hooks (excludes global LOCATIONCHANGE noise).
    global_hooks: Vec<HWINEVENTHOOK>,
    /// Per-PID LOCATIONCHANGE hooks installed only for active Zed processes.
    pid_location_hooks: HashMap<u32, HWINEVENTHOOK>,
    callback: Option<WinEventCallback>,
    active_drag_hwnd: Option<isize>,
    last_inset_refresh: Instant,
    last_full_scan: Instant,
}

impl WindowTracker {
    pub fn new() -> Result<Self, String> {
        let d2d_factory = create_d2d_factory()?;
        let now = Instant::now();
        Ok(Self {
            d2d_factory,
            backdrops: HashMap::new(),
            tracked_pids: HashMap::new(),
            pid_cache: HashMap::new(),
            global_hooks: Vec::new(),
            pid_location_hooks: HashMap::new(),
            callback: None,
            active_drag_hwnd: None,
            last_inset_refresh: now,
            last_full_scan: now,
        })
    }

    pub fn install_hooks(&mut self, callback: WinEventCallback) -> Result<(), String> {
        self.callback = Some(callback);

        // Subscribe globally only to window lifecycle, focus, move/size, and reorder events.
        // High-frequency EVENT_OBJECT_LOCATIONCHANGE is scoped per Zed PID to avoid OS-wide noise.
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_REORDER),
        ];

        for (min_ev, max_ev) in ranges {
            let hook = unsafe {
                SetWinEventHook(
                    min_ev,
                    max_ev,
                    None,
                    Some(callback),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if hook.is_invalid() {
                return Err(format!(
                    "SetWinEventHook failed for event range {min_ev:#x}..={max_ev:#x}"
                ));
            }
            self.global_hooks.push(hook);
        }

        Ok(())
    }

    pub fn tracked_count(&self) -> usize {
        self.backdrops.len()
    }

    pub fn is_dragging(&self) -> bool {
        self.active_drag_hwnd.is_some()
    }

    pub fn clear_pid_cache(&mut self) {
        self.pid_cache.clear();
    }

    pub fn is_own_backdrop(&self, hwnd: HWND) -> bool {
        self.backdrops.values().any(|b| b.hwnd() == hwnd)
    }

    /// Processes a WinEvent. Returns `Some(true)` if drag mode started, `Some(false)` if ended.
    pub fn handle_win_event(
        &mut self,
        event: u32,
        hwnd: HWND,
        image: Option<&PreparedImage>,
        config: &AppConfig,
    ) -> Option<bool> {
        if hwnd.is_invalid() || self.is_own_backdrop(hwnd) {
            return None;
        }

        let key = hwnd_key(hwnd);

        if event == EVENT_OBJECT_DESTROY {
            if self.remove_backdrop(key) {
                return Some(false);
            }
            return None;
        }

        // Fast path: event belongs to an already-tracked target window.
        if self.backdrops.contains_key(&key) {
            match event {
                EVENT_OBJECT_HIDE | EVENT_SYSTEM_MINIMIZESTART => {
                    if let Some(backdrop) = self.backdrops.get_mut(&key) {
                        backdrop.hide();
                    }
                    if self.active_drag_hwnd == Some(key) {
                        self.active_drag_hwnd = None;
                        return Some(false);
                    }
                }
                EVENT_SYSTEM_MOVESIZESTART => {
                    self.active_drag_hwnd = Some(key);
                    self.sync_target_window(hwnd, false, false, image, config);
                    return Some(true);
                }
                EVENT_SYSTEM_MOVESIZEEND => {
                    let was_dragging = self.active_drag_hwnd.take().is_some();
                    // Re-validate frame insets and exact position when drag/resize finishes.
                    self.sync_target_window(hwnd, true, true, image, config);
                    return if was_dragging { Some(false) } else { None };
                }
                EVENT_OBJECT_LOCATIONCHANGE => {
                    // Ultra-fast drag path: zero DWM IPC, uses cached frame insets + GetWindowRect.
                    self.sync_target_window(hwnd, false, false, image, config);
                }
                _ => {
                    self.sync_target_window(hwnd, true, false, image, config);
                }
            }
            return None;
        }

        // Another window changed foreground or Z-order: check if it's a new target window,
        // and re-sync Z-order of currently tracked backdrops.
        if event == EVENT_SYSTEM_FOREGROUND || event == EVENT_OBJECT_REORDER {
            if config.enabled && self.is_target_window(hwnd, config) {
                self.sync_target_window(hwnd, true, true, image, config);
            }
            if !self.backdrops.is_empty() && !self.is_dragging() {
                self.sync_all_tracked(false, false, image, config);
            }
            return None;
        }

        // Potential newly created / revealed target window.
        if matches!(
            event,
            EVENT_OBJECT_CREATE | EVENT_OBJECT_SHOW | EVENT_SYSTEM_MINIMIZEEND
        ) && config.enabled
            && self.is_target_window(hwnd, config)
        {
            self.sync_target_window(hwnd, true, true, image, config);
        }

        None
    }

    /// High-frequency (~120Hz) sync invoked only while a tracked Zed window is actively dragged/resized.
    /// Returns `true` if drag mode is still active, or `false` if drag has ended and the timer should stop.
    pub fn on_drag_tick(&mut self, image: Option<&PreparedImage>, config: &AppConfig) -> bool {
        let Some(key) = self.active_drag_hwnd else {
            return false;
        };

        let hwnd = key_to_hwnd(key);
        if !self.backdrops.contains_key(&key) || !unsafe { IsWindow(hwnd).as_bool() } {
            self.remove_backdrop(key);
            return false;
        }

        // Guard against missed EVENT_SYSTEM_MOVESIZEEND notifications by checking the target
        // thread's GUI move/size modal loop flag.
        if matches!(is_window_in_movesize(hwnd), Some(false)) {
            self.active_drag_hwnd = None;
            self.sync_target_window(hwnd, true, true, image, config);
            return false;
        }

        self.sync_target_window(hwnd, false, false, image, config);
        self.active_drag_hwnd.is_some()
    }

    pub fn scan_all_windows(&mut self, image: Option<&PreparedImage>, config: &AppConfig) {
        if !config.enabled {
            self.hide_all();
            return;
        }

        let top_level = enumerate_top_level_windows();
        for hwnd in top_level {
            if self.is_own_backdrop(hwnd) {
                continue;
            }
            if self.is_target_window(hwnd, config) {
                self.sync_target_window(hwnd, true, true, image, config);
            }
        }

        self.prune_dead_windows(config);
    }

    pub fn sync_all_tracked(
        &mut self,
        refresh_insets: bool,
        verify_actual_rect: bool,
        image: Option<&PreparedImage>,
        config: &AppConfig,
    ) {
        let keys: Vec<isize> = self.backdrops.keys().copied().collect();
        for key in keys {
            let hwnd = key_to_hwnd(key);
            self.sync_target_window(hwnd, refresh_insets, verify_actual_rect, image, config);
        }
    }

    pub fn rerender_all(&mut self, image: Option<&PreparedImage>, config: &AppConfig) {
        if !config.enabled {
            self.hide_all();
            return;
        }
        for backdrop in self.backdrops.values_mut() {
            backdrop.force_rerender(image, config);
        }
        self.scan_all_windows(image, config);
    }

    pub fn hide_all(&mut self) {
        self.active_drag_hwnd = None;
        for backdrop in self.backdrops.values_mut() {
            backdrop.hide();
        }
    }

    /// Periodic maintenance tick (~250ms when tracking windows, ~1500ms when idle/empty).
    pub fn on_idle_tick(&mut self, image: Option<&PreparedImage>, config: &AppConfig) {
        let now = Instant::now();

        // Guard against stuck drag state if a MOVESIZEEND or DESTROY event was lost.
        if let Some(key) = self.active_drag_hwnd {
            let hwnd = key_to_hwnd(key);
            if !self.backdrops.contains_key(&key)
                || !unsafe { IsWindow(hwnd).as_bool() }
                || matches!(is_window_in_movesize(hwnd), Some(false))
            {
                self.active_drag_hwnd = None;
            }
        }

        // Verify tracked windows, virtual-desktop cloaking, and exact rect alignment.
        self.prune_dead_windows(config);
        if config.enabled && !self.is_dragging() {
            let refresh_insets =
                now.duration_since(self.last_inset_refresh) >= INSET_REFRESH_INTERVAL;
            if refresh_insets {
                self.last_inset_refresh = now;
            }
            self.sync_all_tracked(refresh_insets, true, image, config);
        }

        // Every ~1.5s, expire negative/unqueryable PID entries, scan for newly opened Zed windows,
        // and prune unused per-PID hooks.
        if now.duration_since(self.last_full_scan) >= FULL_SCAN_INTERVAL {
            self.last_full_scan = now;
            // Drop negative/unqueryable entries each scan so elevated/transient failures never stick,
            // and cap total cache size.
            self.pid_cache
                .retain(|_, entry| entry.creation_time.is_some() && entry.matches);
            if self.pid_cache.len() > 256 {
                self.pid_cache.clear();
            }
            if config.enabled {
                self.scan_all_windows(image, config);
            }
            self.prune_unused_pid_hooks();
        }
    }

    /// Removes a tracked backdrop and invalidates drag/PID cache state if no other tracked window uses that PID.
    /// Returns `true` if `active_drag_hwnd` was cleared.
    fn remove_backdrop(&mut self, key: isize) -> bool {
        self.backdrops.remove(&key);
        if let Some(pid) = self.tracked_pids.remove(&key) {
            if !self.tracked_pids.values().any(|&p| p == pid) {
                self.pid_cache.remove(&pid);
            }
        }
        if self.active_drag_hwnd == Some(key) {
            self.active_drag_hwnd = None;
            true
        } else {
            false
        }
    }

    fn ensure_pid_location_hook(&mut self, pid: u32) {
        if pid == 0 || self.pid_location_hooks.contains_key(&pid) {
            return;
        }
        let Some(callback) = self.callback else {
            return;
        };

        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_LOCATIONCHANGE,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(callback),
                pid,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if !hook.is_invalid() {
            self.pid_location_hooks.insert(pid, hook);
        }
    }

    fn prune_unused_pid_hooks(&mut self) {
        let mut active_pids = HashSet::new();
        for &key in self.backdrops.keys() {
            let hwnd = key_to_hwnd(key);
            let mut pid = 0u32;
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
            }
            if pid != 0 {
                active_pids.insert(pid);
            }
        }

        let stale_pids: Vec<u32> = self
            .pid_location_hooks
            .keys()
            .copied()
            .filter(|pid| !active_pids.contains(pid))
            .collect();

        for pid in stale_pids {
            if let Some(hook) = self.pid_location_hooks.remove(&pid) {
                unsafe {
                    let _ = UnhookWinEvent(hook);
                }
            }
        }
    }

    fn prune_dead_windows(&mut self, config: &AppConfig) {
        let keys: Vec<isize> = self.backdrops.keys().copied().collect();
        let dead_keys: Vec<isize> = keys
            .into_iter()
            .filter(|&key| {
                let hwnd = key_to_hwnd(key);
                !unsafe { IsWindow(hwnd).as_bool() } || !self.matches_target_process(hwnd, config)
            })
            .collect();

        for key in dead_keys {
            self.remove_backdrop(key);
        }
    }

    fn sync_target_window(
        &mut self,
        target_hwnd: HWND,
        refresh_insets: bool,
        verify_actual_rect: bool,
        image: Option<&PreparedImage>,
        config: &AppConfig,
    ) {
        let key = hwnd_key(target_hwnd);

        if !unsafe { IsWindow(target_hwnd).as_bool() } {
            self.remove_backdrop(key);
            return;
        }

        if !config.enabled {
            if self.active_drag_hwnd == Some(key) {
                self.active_drag_hwnd = None;
            }
            if let Some(backdrop) = self.backdrops.get_mut(&key) {
                backdrop.hide();
            }
            return;
        }

        let visible =
            unsafe { IsWindowVisible(target_hwnd).as_bool() && !IsIconic(target_hwnd).as_bool() }
                && !is_window_cloaked(target_hwnd);

        if !visible {
            if self.active_drag_hwnd == Some(key) {
                self.active_drag_hwnd = None;
            }
            if let Some(backdrop) = self.backdrops.get_mut(&key) {
                backdrop.hide();
            }
            return;
        }

        let maximized = unsafe { IsZoomed(target_hwnd).as_bool() };

        if !self.backdrops.contains_key(&key) {
            match BackdropWindow::create(self.d2d_factory.clone(), config) {
                Ok(win) => {
                    self.backdrops.insert(key, win);
                    let mut pid = 0u32;
                    unsafe {
                        GetWindowThreadProcessId(target_hwnd, Some(&mut pid));
                    }
                    if pid != 0 {
                        self.tracked_pids.insert(key, pid);
                    }
                    self.ensure_pid_location_hook(pid);
                }
                Err(err) => {
                    crate::diagnostics::log_error(&err);
                    return;
                }
            }
        }

        let cached_insets = self.backdrops.get(&key).and_then(|b| b.frame_insets());

        // Refresh invisible border insets when not maximized (only if sane / non-animated).
        let insets = if !maximized && (refresh_insets || cached_insets.is_none()) {
            if let Some(measured) = measure_sane_frame_insets(target_hwnd) {
                if let Some(backdrop) = self.backdrops.get_mut(&key) {
                    backdrop.set_frame_insets(measured);
                }
                measured
            } else {
                cached_insets.unwrap_or((0, 0, 0, 0))
            }
        } else {
            cached_insets.unwrap_or((0, 0, 0, 0))
        };

        let Some(rect) = compute_target_bounds(target_hwnd, maximized, insets) else {
            return;
        };

        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width < MIN_WINDOW_SIZE || height < MIN_WINDOW_SIZE {
            if let Some(backdrop) = self.backdrops.get_mut(&key) {
                backdrop.hide();
            }
            return;
        }

        let topmost = is_window_topmost(target_hwnd);

        if let Some(backdrop) = self.backdrops.get_mut(&key) {
            backdrop.sync_to_target(
                TargetPlacement {
                    hwnd: target_hwnd,
                    rect,
                    maximized,
                    topmost,
                    verify_actual_rect: verify_actual_rect || maximized,
                },
                image,
                config,
            );
        }
    }

    fn is_target_window(&mut self, hwnd: HWND, config: &AppConfig) -> bool {
        if hwnd.is_invalid() || !unsafe { IsWindow(hwnd).as_bool() } {
            return false;
        }

        if !unsafe { IsWindowVisible(hwnd).as_bool() } {
            return false;
        }

        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        if (style & WS_CHILD.0) != 0 {
            return false;
        }

        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return false;
        }

        if let Ok(owner) = unsafe { GetWindow(hwnd, GW_OWNER) } {
            if !owner.is_invalid() {
                return false;
            }
        }

        if !self.matches_target_process(hwnd, config) {
            return false;
        }

        let class_name = get_window_class_name(hwnd);
        if matches!(
            class_name.as_str(),
            "IME" | "MSCTFIME UI" | "Default IME" | "tooltips_class32"
        ) {
            return false;
        }

        let mut wr = RECT::default();
        !(unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok()
            && ((wr.right - wr.left) < MIN_WINDOW_SIZE || (wr.bottom - wr.top) < MIN_WINDOW_SIZE))
    }

    fn matches_target_process(&mut self, hwnd: HWND, config: &AppConfig) -> bool {
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return false;
        }

        if let Some(entry) = self.pid_cache.get(&pid).copied() {
            match entry.creation_time {
                Some(cached_ct) => {
                    if query_pid_creation_time(pid) == Some(cached_ct) {
                        return entry.matches;
                    }
                    // Process exited or PID was recycled by a newer process: invalidate and re-query.
                    self.pid_cache.remove(&pid);
                }
                None => {
                    // Temporarily cached negative result (cleared on each periodic scan).
                    return false;
                }
            }
        }

        let entry = match query_process_info(pid) {
            Some((creation_time, basename)) => PidCacheEntry {
                creation_time,
                matches: config.matches_process(&basename),
            },
            None => PidCacheEntry {
                creation_time: None,
                matches: false,
            },
        };

        self.pid_cache.insert(pid, entry);
        entry.matches
    }
}

impl Drop for WindowTracker {
    fn drop(&mut self) {
        for hook in self.global_hooks.drain(..) {
            if !hook.is_invalid() {
                unsafe {
                    let _ = UnhookWinEvent(hook);
                }
            }
        }
        for (_, hook) in self.pid_location_hooks.drain() {
            if !hook.is_invalid() {
                unsafe {
                    let _ = UnhookWinEvent(hook);
                }
            }
        }
        self.backdrops.clear();
    }
}

fn hwnd_key(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

fn key_to_hwnd(key: isize) -> HWND {
    HWND(key as *mut c_void)
}

fn is_window_topmost(hwnd: HWND) -> bool {
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    (ex_style & WS_EX_TOPMOST.0) != 0
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let res = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    res.is_ok() && cloaked != 0
}

/// Computes target visible bounds instantly using `GetWindowRect` (zero DWM IPC lag,
/// immune to Windows 11 DWM maximize/unmaximize intermediate animation frames).
fn compute_target_bounds(
    hwnd: HWND,
    maximized: bool,
    insets: (i32, i32, i32, i32),
) -> Option<RECT> {
    let mut wr = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() {
        return None;
    }

    let work_area = if maximized {
        // When maximized, GetWindowRect includes the off-screen ~8px resize frame.
        // Intersecting with the monitor's work area gives the exact visible maximized rect immediately,
        // without waiting on Windows 11's DWM maximize animation.
        let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if !hmon.is_invalid() {
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
                Some(mi.rcWork)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    compute_target_bounds_from_rects(wr, work_area, maximized, insets)
}

fn compute_target_bounds_from_rects(
    wr: RECT,
    work_area: Option<RECT>,
    maximized: bool,
    insets: (i32, i32, i32, i32),
) -> Option<RECT> {
    if maximized {
        if let Some(work) = work_area {
            let clamped = RECT {
                left: wr.left.max(work.left),
                top: wr.top.max(work.top),
                right: wr.right.min(work.right),
                bottom: wr.bottom.min(work.bottom),
            };
            if clamped.right > clamped.left && clamped.bottom > clamped.top {
                return Some(clamped);
            }
        }
    }

    let rect = RECT {
        left: wr.left + insets.0,
        top: wr.top + insets.1,
        right: wr.right - insets.2,
        bottom: wr.bottom - insets.3,
    };

    if rect.right > rect.left && rect.bottom > rect.top {
        Some(rect)
    } else if wr.right > wr.left && wr.bottom > wr.top {
        Some(wr)
    } else {
        None
    }
}

/// Measures the invisible Windows 10/11 frame border insets `(left, top, right, bottom)`
/// by comparing `DWMWA_EXTENDED_FRAME_BOUNDS` against `GetWindowRect`.
/// Rejects wild values that occur during DWM zoom animations.
fn measure_sane_frame_insets(hwnd: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut wr = RECT::default();
    let mut dwm = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() {
        return None;
    }
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut dwm as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        )
    };
    if hr.is_err() {
        return None;
    }

    measure_sane_frame_insets_from_rects(wr, dwm)
}

fn measure_sane_frame_insets_from_rects(wr: RECT, dwm: RECT) -> Option<(i32, i32, i32, i32)> {
    let l = dwm.left - wr.left;
    let t = dwm.top - wr.top;
    let r = wr.right - dwm.right;
    let b = wr.bottom - dwm.bottom;

    if (0..=MAX_FRAME_INSET).contains(&l)
        && (0..=MAX_FRAME_INSET).contains(&t)
        && (0..=MAX_FRAME_INSET).contains(&r)
        && (0..=MAX_FRAME_INSET).contains(&b)
    {
        Some((l, t, r, b))
    } else {
        None
    }
}

fn is_window_in_movesize(hwnd: HWND) -> Option<bool> {
    let tid = unsafe { GetWindowThreadProcessId(hwnd, None) };
    if tid == 0 {
        return None;
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(tid, &mut info) }
        .ok()
        .map(|()| (info.flags.0 & GUI_INMOVESIZE.0) != 0)
}

fn get_window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn query_handle_creation_time(handle: HANDLE) -> Option<u64> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }
        .ok()
        .map(|()| filetime_to_u64(creation))
}

fn query_pid_creation_time(pid: u32) -> Option<u64> {
    let handle =
        OwnedHandle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    query_handle_creation_time(handle.0)
}

fn query_process_info(pid: u32) -> Option<(Option<u64>, String)> {
    let handle =
        OwnedHandle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let creation_time = query_handle_creation_time(handle.0);

    let mut cap = 512usize;
    loop {
        let mut buf = vec![0u16; cap];
        let mut len = buf.len() as u32;
        match unsafe {
            QueryFullProcessImageNameW(
                handle.0,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        } {
            Ok(()) if len > 0 => {
                let full_path = String::from_utf16_lossy(&buf[..len as usize]);
                let basename = Path::new(&full_path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_string())?;
                return Some((creation_time, basename));
            }
            Err(err)
                if err.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult()
                    && cap < MAX_PROCESS_PATH_CHARS =>
            {
                cap = (cap * 2).min(MAX_PROCESS_PATH_CHARS);
            }
            _ => return None,
        }
    }
}

fn enumerate_top_level_windows() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let vec = &mut *(lparam.0 as *mut Vec<HWND>);
        vec.push(hwnd);
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(
            Some(enum_proc),
            LPARAM(&mut list as *mut Vec<HWND> as isize),
        );
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_bounds_subtracts_frame_insets_for_normal_window() {
        let wr = RECT {
            left: 93,
            top: 100,
            right: 1107,
            bottom: 807,
        };
        let rect =
            compute_target_bounds_from_rects(wr, None, false, (7, 0, 7, 7)).expect("valid bounds");
        assert_eq!(
            rect,
            RECT {
                left: 100,
                top: 100,
                right: 1100,
                bottom: 800
            }
        );
    }

    #[test]
    fn target_bounds_clamps_maximized_window_to_work_area() {
        let wr = RECT {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1048,
        };
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let rect = compute_target_bounds_from_rects(wr, Some(work), true, (7, 0, 7, 7))
            .expect("clamped maximized bounds");
        assert_eq!(rect, work);
    }

    #[test]
    fn target_bounds_falls_back_or_rejects_degenerate_rects() {
        let tiny = RECT {
            left: 10,
            top: 10,
            right: 20,
            bottom: 20,
        };
        // Insets larger than the rect fall back to raw window rect
        assert_eq!(
            compute_target_bounds_from_rects(tiny, None, false, (10, 10, 10, 10)),
            Some(tiny)
        );
        // Zero-area raw rect returns None
        let empty = RECT {
            left: 50,
            top: 50,
            right: 50,
            bottom: 50,
        };
        assert_eq!(
            compute_target_bounds_from_rects(empty, None, false, (0, 0, 0, 0)),
            None
        );
    }

    #[test]
    fn frame_insets_accepts_normal_borders_and_rejects_dwm_animation_glitches() {
        let wr = RECT {
            left: 100,
            top: 100,
            right: 1100,
            bottom: 800,
        };
        let dwm_normal = RECT {
            left: 107,
            top: 100,
            right: 1093,
            bottom: 793,
        };
        assert_eq!(
            measure_sane_frame_insets_from_rects(wr, dwm_normal),
            Some((7, 0, 7, 7))
        );

        let dwm_animation = RECT {
            left: 150,
            top: 100,
            right: 1050,
            bottom: 750,
        };
        assert_eq!(
            measure_sane_frame_insets_from_rects(wr, dwm_animation),
            None
        );

        let dwm_negative = RECT {
            left: 95,
            top: 100,
            right: 1100,
            bottom: 800,
        };
        assert_eq!(measure_sane_frame_insets_from_rects(wr, dwm_negative), None);
    }

    #[test]
    fn query_process_info_returns_creation_time_and_exe_name_for_self() {
        let pid = std::process::id();
        let (creation_time, basename) =
            query_process_info(pid).expect("should query current test process");
        assert!(creation_time.is_some());
        assert_eq!(query_pid_creation_time(pid), creation_time);
        assert!(basename.to_ascii_lowercase().ends_with(".exe"));
    }
}
