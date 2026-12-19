mod backdrop_window;
mod config;
mod file_dialog;
mod renderer;
mod tracker;

use crate::config::AppConfig;
use crate::renderer::PreparedImage;
use crate::tracker::WindowTracker;
use std::cell::RefCell;
use std::path::PathBuf;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, KillTimer, PostQuitMessage,
    RegisterClassExW, SetTimer, TranslateMessage, CHILDID_SELF, MSG, OBJID_WINDOW, WINDOW_EX_STYLE,
    WM_APP, WM_DESTROY, WM_TIMER, WNDCLASSEXW, WS_OVERLAPPED,
};

const CONTROLLER_CLASS_NAME: PCWSTR = w!("ZedBackdropControllerWindow");
const TIMER_IDLE_ID: usize = 1;
const TIMER_IDLE_MS: u32 = 250;
const TIMER_DRAG_ID: usize = 2;
const TIMER_DRAG_MS: u32 = 8; // ~120 Hz tight sync during active drag/resize only
const WM_CHOOSE_IMAGE: u32 = WM_APP + 2;
const WM_CLEAR_IMAGE: u32 = WM_APP + 3;

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

struct AppState {
    controller_hwnd: HWND,
    config: AppConfig,
    prepared_image: Option<PreparedImage>,
    image_generation: u64,
    tracker: WindowTracker,
}

impl AppState {
    fn load_configured_image(&mut self) {
        self.image_generation = self.image_generation.wrapping_add(1).max(1);
        self.prepared_image = match &self.config.image_path {
            Some(path) => match PreparedImage::load_and_prepare(path, self.image_generation) {
                Ok(img) => {
                    eprintln!(
                        "[zed-backdrop] prepared image: {} ({}x{})",
                        path.display(),
                        img.width,
                        img.height
                    );
                    Some(img)
                }
                Err(err) => {
                    eprintln!("[zed-backdrop] {err}");
                    None
                }
            },
            None => None,
        };
    }

    fn set_drag_timer(&self, active: bool) {
        unsafe {
            if active {
                SetTimer(self.controller_hwnd, TIMER_DRAG_ID, TIMER_DRAG_MS, None);
            } else {
                let _ = KillTimer(self.controller_hwnd, TIMER_DRAG_ID);
            }
        }
    }

    fn apply_image_path(&mut self, path: PathBuf) {
        self.config.image_path = Some(path);
        self.config.enabled = true;
        self.load_configured_image();
        self.tracker
            .rerender_all(self.prepared_image.as_ref(), &self.config);
    }

    fn clear_image(&mut self) {
        self.config.image_path = None;
        self.prepared_image = None;
        self.image_generation = self.image_generation.wrapping_add(1).max(1);
        self.tracker
            .rerender_all(self.prepared_image.as_ref(), &self.config);
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("[zed-backdrop] fatal error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_err() {
            return Err(format!("CoInitializeEx failed: {hr:?}"));
        }
    }

    let result = run_message_loop();

    unsafe {
        CoUninitialize();
    }

    result
}

fn run_message_loop() -> Result<(), String> {
    let config = AppConfig::default();
    let controller_hwnd = create_controller_window()?;
    let tracker = WindowTracker::new()?;

    let mut state = AppState {
        controller_hwnd,
        config,
        prepared_image: None,
        image_generation: 0,
        tracker,
    };

    state.load_configured_image();
    state.tracker.install_hooks(win_event_proc)?;
    state
        .tracker
        .scan_all_windows(state.prepared_image.as_ref(), &state.config);

    APP.with(|cell| {
        *cell.borrow_mut() = Some(state);
    });

    unsafe {
        SetTimer(controller_hwnd, TIMER_IDLE_ID, TIMER_IDLE_MS, None);
    }

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    Ok(())
}

fn create_controller_window() -> Result<HWND, String> {
    let hinstance =
        unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW failed: {e}"))?;

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(controller_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: CONTROLLER_CLASS_NAME,
        ..Default::default()
    };

    if unsafe { RegisterClassExW(&wc) } == 0 {
        return Err("RegisterClassExW for controller window failed".to_string());
    }

    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CONTROLLER_CLASS_NAME,
            w!("Zed Backdrop Controller"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            hinstance,
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW for controller failed: {e}"))
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 || hwnd.is_invalid() {
        return;
    }

    APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(app) = guard.as_mut() {
                if let Some(drag_active) = app.tracker.handle_win_event(
                    event,
                    hwnd,
                    app.prepared_image.as_ref(),
                    &app.config,
                ) {
                    app.set_drag_timer(drag_active);
                }
            }
        }
    });
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER if wparam.0 == TIMER_DRAG_ID => {
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(app) = guard.as_mut() {
                        if app.tracker.is_dragging() {
                            app.tracker
                                .on_drag_tick(app.prepared_image.as_ref(), &app.config);
                        } else {
                            app.set_drag_timer(false);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_IDLE_ID => {
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(app) = guard.as_mut() {
                        app.tracker
                            .on_idle_tick(app.prepared_image.as_ref(), &app.config);
                    }
                }
            });
            LRESULT(0)
        }
        WM_CHOOSE_IMAGE => {
            choose_image_via_dialog();
            LRESULT(0)
        }
        WM_CLEAR_IMAGE => {
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(app) = guard.as_mut() {
                        app.clear_image();
                    }
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_IDLE_ID);
            let _ = KillTimer(hwnd, TIMER_DRAG_ID);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Opens the native image picker without holding `APP` borrowed across the modal dialog.
fn choose_image_via_dialog() {
    let owner = APP.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|a| a.controller_hwnd))
            .unwrap_or_default()
    });

    match file_dialog::pick_image_file(owner) {
        Ok(Some(path)) => {
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(app) = guard.as_mut() {
                        app.apply_image_path(path);
                    }
                }
            });
        }
        Ok(None) => {}
        Err(err) => eprintln!("[zed-backdrop] {err}"),
    }
}
