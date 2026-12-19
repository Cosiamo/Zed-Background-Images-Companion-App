#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backdrop_window;
mod config;
mod diagnostics;
mod file_dialog;
mod renderer;
mod tracker;
mod tray;

use crate::config::{AppConfig, CliOptions, LayeredConfig};
use crate::renderer::PreparedImage;
use crate::tracker::WindowTracker;
use crate::tray::{TrayCommand, TrayIcon, WM_TRAY_ICON};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{NINF_KEY, NIN_SELECT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetTimer,
    TranslateMessage, CHILDID_SELF, MSG, OBJID_WINDOW, WINDOW_EX_STYLE, WM_CLOSE, WM_COMMAND,
    WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW,
    WS_OVERLAPPED,
};

const CONTROLLER_CLASS_NAME: PCWSTR = w!("ZedBackdropControllerWindow");
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const TIMER_IDLE_ID: usize = 1;
const TIMER_IDLE_ACTIVE_MS: u32 = 250;
const TIMER_IDLE_TRAY_RETRY_MS: u32 = 1000;
const TIMER_IDLE_EMPTY_MS: u32 = 1500;
const TIMER_DRAG_ID: usize = 2;
const TIMER_DRAG_MS: u32 = 8; // ~120 Hz tight sync during active drag/resize only

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
    static DIALOG_OPEN: Cell<bool> = const { Cell::new(false) };
}

struct DialogOpenGuard;

impl DialogOpenGuard {
    fn try_acquire() -> Option<Self> {
        DIALOG_OPEN.with(|flag| {
            if flag.get() {
                None
            } else {
                flag.set(true);
                Some(Self)
            }
        })
    }
}

impl Drop for DialogOpenGuard {
    fn drop(&mut self) {
        DIALOG_OPEN.with(|flag| flag.set(false));
    }
}

struct AppState {
    controller_hwnd: HWND,
    config_path: PathBuf,
    config: LayeredConfig,
    prepared_image: Option<PreparedImage>,
    image_generation: u64,
    tracker: WindowTracker,
    tray: Option<TrayIcon>,
    taskbar_created_msg: u32,
    idle_timer_ms: u32,
}

impl AppState {
    fn effective_config(&self) -> &AppConfig {
        self.config.effective()
    }

    fn load_configured_image(&mut self) {
        self.image_generation = self.image_generation.wrapping_add(1).max(1);
        let cfg = self.config.effective();
        self.prepared_image = match &cfg.image_path {
            Some(path) => {
                match PreparedImage::load_and_prepare(path, cfg.blur_radius, self.image_generation)
                {
                    Ok(img) => {
                        diagnostics::log_info(&format!(
                            "prepared image: {} ({}x{}, blur={}px)",
                            path.display(),
                            img.width,
                            img.height,
                            cfg.blur_radius
                        ));
                        Some(img)
                    }
                    Err(err) => {
                        diagnostics::log_error(&err);
                        None
                    }
                }
            }
            None => None,
        };
    }

    fn save_config(&self) {
        if let Err(err) = self.config.save_file(&self.config_path) {
            diagnostics::log_error(&err);
        }
    }

    fn tooltip_text(&self) -> String {
        let cfg = self.effective_config();
        if !cfg.enabled {
            return "Zed Backdrop (Paused)".to_string();
        }
        let img_label = cfg
            .image_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Solid Color");
        format!("Zed Backdrop — {img_label}")
    }

    fn refresh_tray_tooltip(&self) {
        if let Some(tray) = &self.tray {
            tray.update_tooltip(&self.tooltip_text());
        }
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

    fn ensure_tray_attached(&mut self) {
        let needs_attach = self.tray.as_ref().map(|t| !t.is_added()).unwrap_or(false);
        if needs_attach {
            let tip = self.tooltip_text();
            if let Some(tray) = self.tray.as_mut() {
                if tray.try_add(&tip) {
                    diagnostics::log_info("attached system tray icon");
                }
            }
        }
    }

    fn update_idle_timer(&mut self) {
        let tray_pending = self.tray.as_ref().map(|t| !t.is_added()).unwrap_or(false);
        let desired_ms = if self.effective_config().enabled && self.tracker.tracked_count() > 0 {
            TIMER_IDLE_ACTIVE_MS
        } else if tray_pending {
            TIMER_IDLE_TRAY_RETRY_MS
        } else {
            TIMER_IDLE_EMPTY_MS
        };
        if self.idle_timer_ms != desired_ms {
            self.idle_timer_ms = desired_ms;
            unsafe {
                SetTimer(self.controller_hwnd, TIMER_IDLE_ID, desired_ms, None);
            }
        }
    }

    fn apply_image_path(&mut self, path: PathBuf) {
        self.config.set_image_path(Some(path));
        self.config.set_enabled(true);
        self.load_configured_image();
        self.save_config();
        let cfg = self.effective_config().clone();
        self.tracker.rerender_all(self.prepared_image.as_ref(), &cfg);
        self.refresh_tray_tooltip();
    }

    fn handle_command(&mut self, cmd: TrayCommand) {
        match cmd {
            TrayCommand::ChooseImage => {
                // Handled in `dispatch_command` so APP is not borrowed across the modal dialog.
            }
            TrayCommand::ClearImage => {
                self.config.set_image_path(None);
                self.prepared_image = None;
                self.image_generation = self.image_generation.wrapping_add(1).max(1);
                self.save_config();
                let cfg = self.effective_config().clone();
                self.tracker.rerender_all(self.prepared_image.as_ref(), &cfg);
                self.refresh_tray_tooltip();
            }
            TrayCommand::ToggleEnabled => {
                let next_enabled = !self.effective_config().enabled;
                self.config.set_enabled(next_enabled);
                self.save_config();
                let cfg = self.effective_config().clone();
                if cfg.enabled {
                    self.tracker.rerender_all(self.prepared_image.as_ref(), &cfg);
                } else {
                    self.set_drag_timer(false);
                    self.tracker.hide_all();
                }
                self.refresh_tray_tooltip();
                self.update_idle_timer();
            }
            TrayCommand::SetFit(mode) => {
                self.config.set_fit_mode(mode);
                self.save_config();
                // Pure GPU redraw — no image reload or re-upload needed.
                let cfg = self.effective_config().clone();
                self.tracker.rerender_all(self.prepared_image.as_ref(), &cfg);
            }
            TrayCommand::SetOpacityPct(pct) => {
                self.config.set_image_opacity(pct as f32 / 100.0);
                self.save_config();
                // Pure GPU redraw — no image reload or re-upload needed.
                let cfg = self.effective_config().clone();
                self.tracker.rerender_all(self.prepared_image.as_ref(), &cfg);
            }
            TrayCommand::SetBlur(radius) => {
                self.config.set_blur_radius(radius);
                self.load_configured_image();
                self.save_config();
                let cfg = self.effective_config().clone();
                self.tracker.rerender_all(self.prepared_image.as_ref(), &cfg);
            }
            TrayCommand::OpenConfig => {
                if !self.config_path.exists() {
                    self.save_config();
                }
                tray::open_file_in_shell(&self.config_path);
            }
            TrayCommand::ReloadConfig => match AppConfig::load_or_create(&self.config_path) {
                Ok(new_file_cfg) => {
                    let prev_image = self.effective_config().image_path.clone();
                    let prev_blur = self.effective_config().blur_radius;
                    self.config.reload_file(new_file_cfg);
                    let cfg = self.effective_config().clone();
                    let image_changed = cfg.image_path != prev_image;
                    let blur_changed = cfg.blur_radius != prev_blur;
                    self.tracker.clear_pid_cache();
                    if image_changed || blur_changed {
                        self.load_configured_image();
                    }
                    if cfg.enabled {
                        self.tracker.rerender_all(self.prepared_image.as_ref(), &cfg);
                    } else {
                        self.set_drag_timer(false);
                        self.tracker.hide_all();
                    }
                    self.refresh_tray_tooltip();
                    self.update_idle_timer();
                    diagnostics::log_info(&format!(
                        "reloaded config from {}",
                        self.config_path.display()
                    ));
                }
                Err(err) => {
                    diagnostics::log_error(&err);
                    diagnostics::show_warning_dialog(
                        "Zed Backdrop — Config Reload Failed",
                        &format!(
                            "Could not reload configuration:\n\n{err}\n\nKeeping the previous active settings."
                        ),
                    );
                }
            },
            TrayCommand::Exit => unsafe {
                // Post WM_CLOSE asynchronously so APP.borrow_mut() is released before
                // WM_DESTROY tears down the tray icon and WinEvent hooks while controller_hwnd is still alive.
                let _ = PostMessageW(self.controller_hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            },
        }
    }
}

struct SingleInstanceGuard(HANDLE);

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn acquire_single_instance_guard() -> Option<SingleInstanceGuard> {
    unsafe {
        let handle =
            CreateMutexW(None, false, w!("Local\\ZedBackdropCompanionSingleInstance")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(SingleInstanceGuard(handle))
    }
}

fn main() {
    if let Err(err) = run() {
        diagnostics::log_error(&format!("fatal error: {err}"));
        diagnostics::show_error_dialog(
            "Zed Backdrop — Startup Error",
            &format!(
                "Zed Backdrop encountered a fatal error and had to exit:\n\n{err}\n\nLog file: {}",
                diagnostics::default_log_path().display()
            ),
        );
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let cli = CliOptions::parse(std::env::args())?;
    if cli.show_help {
        println!("{}", CliOptions::help_text());
        return Ok(());
    }

    // Per-Monitor V2 DPI awareness ensures GetWindowRect, MonitorInfo, and SetWindowPos all use physical pixels.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // Prevent duplicate background tray instances unless the user explicitly isolates target/config.
    let _instance_guard = if cli.config_path.is_none() && cli.target_processes.is_empty() {
        match acquire_single_instance_guard() {
            Some(guard) => Some(guard),
            None => {
                diagnostics::log_info("another instance is already running.");
                return Ok(());
            }
        }
    } else {
        None
    };

    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_err() {
            return Err(format!("CoInitializeEx failed: {hr:?}"));
        }
    }

    let result = run_message_loop(cli);

    // Ensure thread-local state (Direct2D COM objects, hooks, tray icon, backdrop windows) drops before CoUninitialize.
    APP.with(|cell| {
        *cell.borrow_mut() = None;
    });

    unsafe {
        CoUninitialize();
    }

    result
}

fn run_message_loop(cli: CliOptions) -> Result<(), String> {
    let config_path = cli
        .config_path
        .clone()
        .unwrap_or_else(AppConfig::default_config_path);

    let file_config = match AppConfig::load_or_create(&config_path) {
        Ok(cfg) => cfg,
        Err(err) => {
            diagnostics::log_error(&format!(
                "config load failed ({err}); falling back to defaults without overwriting {}",
                config_path.display()
            ));
            diagnostics::show_warning_dialog(
                "Zed Backdrop — Configuration Error",
                &format!(
                    "Could not load configuration:\n\n{err}\n\nUsing default settings for this session without overwriting your config file."
                ),
            );
            AppConfig::default()
        }
    };
    let config = LayeredConfig::new(file_config, cli);

    diagnostics::log_info(&format!("config: {}", config_path.display()));
    diagnostics::log_info(&format!(
        "target processes: {:?}",
        config.effective().target_processes
    ));

    let controller_hwnd = create_controller_window()?;
    let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let tracker = WindowTracker::new()?;

    let mut state = AppState {
        controller_hwnd,
        config_path,
        config,
        prepared_image: None,
        image_generation: 0,
        tracker,
        tray: None,
        taskbar_created_msg,
        idle_timer_ms: 0,
    };

    state.load_configured_image();

    let tooltip = state.tooltip_text();
    match TrayIcon::new(controller_hwnd) {
        Ok(mut tray) => {
            if !tray.try_add(&tooltip) {
                diagnostics::log_error(
                    "Shell_NotifyIconW(NIM_ADD) failed at startup; will retry when taskbar is ready",
                );
            }
            state.tray = Some(tray);
        }
        Err(err) => {
            diagnostics::log_error(&format!(
                "could not initialize tray icon handle ({err}); continuing without tray icon"
            ));
        }
    }
    state.tracker.install_hooks(win_event_proc)?;
    state
        .tracker
        .scan_all_windows(state.prepared_image.as_ref(), state.config.effective());
    state.update_idle_timer();

    APP.with(|cell| {
        *cell.borrow_mut() = Some(state);
    });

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
                    app.config.effective(),
                ) {
                    app.set_drag_timer(drag_active);
                }
                app.update_idle_timer();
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
    let is_taskbar_created = APP.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|g| {
                g.as_ref()
                    .map(|a| a.taskbar_created_msg != 0 && msg == a.taskbar_created_msg)
            })
            .unwrap_or(false)
    });
    if is_taskbar_created {
        APP.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                if let Some(app) = guard.as_mut() {
                    let tip = app.tooltip_text();
                    if let Some(tray) = app.tray.as_mut() {
                        tray.mark_detached();
                        if tray.try_add(&tip) {
                            diagnostics::log_info("re-attached system tray icon after TaskbarCreated");
                        }
                    }
                    app.update_idle_timer();
                }
            }
        });
        return LRESULT(0);
    }

    match msg {
        WM_TIMER if wparam.0 == TIMER_DRAG_ID => {
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(app) = guard.as_mut() {
                        if !app
                            .tracker
                            .on_drag_tick(app.prepared_image.as_ref(), app.config.effective())
                        {
                            app.set_drag_timer(false);
                        }
                        app.update_idle_timer();
                    }
                }
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_IDLE_ID => {
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    if let Some(app) = guard.as_mut() {
                        app.ensure_tray_attached();
                        app.tracker
                            .on_idle_tick(app.prepared_image.as_ref(), app.config.effective());
                        if !app.tracker.is_dragging() {
                            app.set_drag_timer(false);
                        }
                        app.update_idle_timer();
                    }
                }
            });
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let tray_event = (lparam.0 as u32) & 0xFFFF;
            let version4 = APP.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().and_then(|a| a.tray.as_ref().map(|t| t.uses_version4())))
                    .unwrap_or(false)
            });

            let open_menu = if version4 {
                tray_event == WM_CONTEXTMENU || tray_event == NIN_KEYSELECT
            } else {
                tray_event == WM_RBUTTONUP || tray_event == WM_CONTEXTMENU
            };

            if open_menu {
                let anchor = if version4 {
                    Some(POINT {
                        x: (wparam.0 & 0xFFFF) as i16 as i32,
                        y: ((wparam.0 >> 16) & 0xFFFF) as i16 as i32,
                    })
                } else {
                    None
                };
                let snapshot = APP.with(|cell| {
                    cell.try_borrow().ok().and_then(|g| {
                        g.as_ref()
                            .map(|a| (a.effective_config().clone(), a.tracker.tracked_count()))
                    })
                });
                if let Some((cfg, count)) = snapshot {
                    let dialog_open = DIALOG_OPEN.with(|flag| flag.get());
                    tray::show_context_menu(hwnd, &cfg, count, anchor, dialog_open);
                }
            } else if tray_event == WM_LBUTTONDBLCLK {
                dispatch_command(TrayCommand::ChooseImage);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd_id = wparam.0 & 0xFFFF;
            if let Some(cmd) = TrayCommand::from_id(cmd_id) {
                dispatch_command(cmd);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if !DIALOG_OPEN.with(|flag| flag.get()) {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_IDLE_ID);
            let _ = KillTimer(hwnd, TIMER_DRAG_ID);
            APP.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    *guard = None;
                }
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Dispatches tray commands without holding `APP` borrowed across modal dialogs (like IFileOpenDialog).
fn dispatch_command(cmd: TrayCommand) {
    if cmd == TrayCommand::ChooseImage {
        let Some(_dialog_guard) = DialogOpenGuard::try_acquire() else {
            return;
        };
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
            Err(err) => {
                diagnostics::log_error(&err);
                diagnostics::show_warning_dialog("Zed Backdrop — File Picker Error", &err);
            }
        }
        return;
    }

    if cmd == TrayCommand::Exit && DIALOG_OPEN.with(|flag| flag.get()) {
        return;
    }

    APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(app) = guard.as_mut() {
                app.handle_command(cmd);
            }
        }
    });
}
