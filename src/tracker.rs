use crate::backdrop_window::BackdropWindow;
use crate::config::AppConfig;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, RECT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsWindow, IsWindowVisible, GWL_EXSTYLE, GWL_STYLE, GW_OWNER,
    WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

const MIN_WINDOW_SIZE: i32 = 120;
const MAX_PID_CACHE_ENTRIES: usize = 256;

pub struct WindowTracker {
    /// Keyed by target HWND raw pointer value (`hwnd.0 as isize`).
    backdrops: HashMap<isize, BackdropWindow>,
    /// Cache mapping PID -> whether process matches `config.target_processes`.
    pid_cache: HashMap<u32, bool>,
}

impl WindowTracker {
    pub fn new() -> Self {
        Self {
            backdrops: HashMap::new(),
            pid_cache: HashMap::new(),
        }
    }

    pub fn tracked_count(&self) -> usize {
        self.backdrops.len()
    }

    pub fn is_own_backdrop(&self, hwnd: HWND) -> bool {
        self.backdrops.values().any(|b| b.hwnd() == hwnd)
    }

    pub fn scan_all_windows(&mut self, config: &AppConfig) {
        if !config.enabled {
            self.hide_all();
            return;
        }

        if self.pid_cache.len() > MAX_PID_CACHE_ENTRIES {
            self.pid_cache.clear();
        }

        let top_level = enumerate_top_level_windows();
        for hwnd in top_level {
            if self.is_own_backdrop(hwnd) {
                continue;
            }
            if self.is_target_window(hwnd, config) {
                self.attach_backdrop(hwnd);
            }
        }

        self.prune_dead_windows(config);
    }

    pub fn hide_all(&mut self) {
        for backdrop in self.backdrops.values_mut() {
            backdrop.hide();
        }
    }

    fn attach_backdrop(&mut self, target_hwnd: HWND) {
        let key = hwnd_key(target_hwnd);

        if !self.backdrops.contains_key(&key) {
            match BackdropWindow::create() {
                Ok(win) => {
                    self.backdrops.insert(key, win);
                }
                Err(err) => {
                    eprintln!("[zed-backdrop] {err}");
                    return;
                }
            }
        }

        let mut rect = RECT::default();
        if unsafe { GetWindowRect(target_hwnd, &mut rect) }.is_err() {
            return;
        }

        let topmost = is_window_topmost(target_hwnd);
        if let Some(backdrop) = self.backdrops.get_mut(&key) {
            backdrop.sync_to_target(target_hwnd, rect, topmost);
        }
    }

    fn prune_dead_windows(&mut self, config: &AppConfig) {
        let keys: Vec<isize> = self.backdrops.keys().copied().collect();
        for key in keys {
            let hwnd = key_to_hwnd(key);
            if !unsafe { IsWindow(hwnd).as_bool() } || !self.matches_target_process(hwnd, config) {
                self.backdrops.remove(&key);
            }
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
        if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok()
            && ((wr.right - wr.left) < MIN_WINDOW_SIZE || (wr.bottom - wr.top) < MIN_WINDOW_SIZE)
        {
            return false;
        }

        true
    }

    fn matches_target_process(&mut self, hwnd: HWND, config: &AppConfig) -> bool {
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return false;
        }

        if let Some(&cached) = self.pid_cache.get(&pid) {
            return cached;
        }

        let matches = query_process_basename(pid)
            .map(|name| config.matches_process(&name))
            .unwrap_or(false);

        self.pid_cache.insert(pid, matches);
        matches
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

fn get_window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn query_process_basename(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = vec![0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    if ok.is_err() || len == 0 {
        return None;
    }

    let full_path = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&full_path)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
}

fn enumerate_top_level_windows() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let vec = &mut *(lparam.0 as *mut Vec<HWND>);
        vec.push(hwnd);
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut list as *mut Vec<HWND> as isize));
    }
    list
}
