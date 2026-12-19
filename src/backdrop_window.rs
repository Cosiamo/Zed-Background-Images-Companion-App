use std::sync::Once;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindow, GetWindowRect, RegisterClassExW,
    SetWindowPos, ShowWindow, GW_HWNDNEXT, HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOPMOST,
    MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_HIDE, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

const BACKDROP_CLASS_NAME: PCWSTR = w!("ZedBackdropOverlayWindow");

static REGISTER_BACKDROP_CLASS: Once = Once::new();

pub struct BackdropWindow {
    hwnd: HWND,
    visible: bool,
    last_rect: Option<RECT>,
    last_topmost: bool,
    /// Cached invisible Windows frame borders `(left, top, right, bottom)` for the target window.
    frame_insets: Option<(i32, i32, i32, i32)>,
}

impl BackdropWindow {
    pub fn create() -> Result<Self, String> {
        ensure_class_registered()?;

        let hinstance = unsafe { GetModuleHandleW(None) }
            .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;

        let ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                BACKDROP_CLASS_NAME,
                w!("Zed Backdrop"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                hinstance,
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW for backdrop failed: {e}"))?;

        Ok(Self {
            hwnd,
            visible: false,
            last_rect: None,
            last_topmost: false,
            frame_insets: None,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn frame_insets(&self) -> Option<(i32, i32, i32, i32)> {
        self.frame_insets
    }

    pub fn set_frame_insets(&mut self, insets: (i32, i32, i32, i32)) {
        self.frame_insets = Some(insets);
    }

    pub fn sync_to_target(
        &mut self,
        target_hwnd: HWND,
        rect: RECT,
        topmost: bool,
        verify_actual_rect: bool,
    ) {
        if topmost != self.last_topmost {
            let band = if topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    band,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
            self.last_topmost = topmost;
        }

        let width = (rect.right - rect.left).max(1);
        let height = (rect.bottom - rect.top).max(1);

        let z_order_ok = unsafe {
            GetWindow(target_hwnd, GW_HWNDNEXT)
                .map(|next| next == self.hwnd)
                .unwrap_or(false)
        };

        let mut rect_ok = self.last_rect == Some(rect);
        if rect_ok && verify_actual_rect {
            let mut actual = RECT::default();
            if unsafe { GetWindowRect(self.hwnd, &mut actual) }.is_ok() && actual != rect {
                rect_ok = false;
            }
        }

        let size_changed = !rect_ok
            && self
                .last_rect
                .map(|r| (r.right - r.left) != width || (r.bottom - r.top) != height)
                .unwrap_or(true);

        let was_visible = self.visible;
        if !was_visible || !z_order_ok || !rect_ok {
            let mut flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            if !was_visible {
                flags |= SWP_SHOWWINDOW;
            }
            if z_order_ok {
                flags |= SWP_NOZORDER;
            }
            if rect_ok {
                flags |= SWP_NOMOVE | SWP_NOSIZE;
            } else if !size_changed {
                flags |= SWP_NOSIZE;
            }

            let insert_after = if z_order_ok {
                HWND::default()
            } else {
                target_hwnd
            };

            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    insert_after,
                    rect.left,
                    rect.top,
                    width,
                    height,
                    flags,
                );
            }

            self.visible = true;
            self.last_rect = Some(rect);
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }
}

impl Drop for BackdropWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn ensure_class_registered() -> Result<(), String> {
    let mut register_err: Option<String> = None;

    REGISTER_BACKDROP_CLASS.call_once(|| {
        let hinstance = match unsafe { GetModuleHandleW(None) } {
            Ok(h) => h,
            Err(e) => {
                register_err = Some(format!("GetModuleHandleW failed: {e}"));
                return;
            }
        };

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(backdrop_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: BACKDROP_CLASS_NAME,
            ..Default::default()
        };

        if unsafe { RegisterClassExW(&wc) } == 0 {
            register_err = Some("RegisterClassExW for backdrop window failed".to_string());
        }
    });

    if let Some(err) = register_err {
        Err(err)
    } else {
        Ok(())
    }
}

unsafe extern "system" fn backdrop_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
