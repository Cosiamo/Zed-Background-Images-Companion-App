use crate::config::{AppConfig, FitMode, RgbColor};
use crate::renderer::{compute_draw_layout, PreparedImage, RectF};
use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, COLORREF, D2DERR_RECREATE_TARGET, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_IMMEDIATELY, D2D1_RENDER_TARGET_PROPERTIES,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, ValidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindow, GetWindowLongPtrW,
    GetWindowLongW, GetWindowRect, RegisterClassExW, SetLayeredWindowAttributes, SetWindowLongPtrW,
    SetWindowLongW, SetWindowPos, ShowWindow, GWLP_USERDATA, GWL_EXSTYLE, GW_HWNDNEXT,
    HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, MA_NOACTIVATE, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_HIDE, WM_DPICHANGED, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

const BACKDROP_CLASS_NAME: PCWSTR = w!("ZedBackdropOverlayWindow");

static REGISTER_BACKDROP_CLASS: OnceLock<Result<(), String>> = OnceLock::new();

pub fn create_d2d_factory() -> Result<ID2D1Factory, String> {
    unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
        .map_err(|e| format!("D2D1CreateFactory failed: {e}"))
}

struct D2dPaintState {
    factory: ID2D1Factory,
    target: Option<ID2D1HwndRenderTarget>,
    bitmap: Option<ID2D1Bitmap>,
    bitmap_generation: u64,
    img_w: u32,
    img_h: u32,
    bg_color: RgbColor,
    image_opacity: f32,
    fit_mode: FitMode,
}

impl D2dPaintState {
    fn new(factory: ID2D1Factory, config: &AppConfig) -> Self {
        Self {
            factory,
            target: None,
            bitmap: None,
            bitmap_generation: 0,
            img_w: 0,
            img_h: 0,
            bg_color: config.background_rgb(),
            image_opacity: config.image_opacity,
            fit_mode: config.fit_mode,
        }
    }

    fn ensure_target(&mut self, hwnd: HWND, width: u32, height: u32) -> bool {
        let w = width.max(1);
        let h = height.max(1);

        if let Some(rt) = &self.target {
            let cur = unsafe { rt.GetPixelSize() };
            if cur.width != w || cur.height != h {
                let res = unsafe {
                    rt.Resize(&D2D_SIZE_U {
                        width: w,
                        height: h,
                    })
                };
                if res.is_err() {
                    self.target = None;
                    self.bitmap = None;
                    self.bitmap_generation = 0;
                } else {
                    return true;
                }
            } else {
                return true;
            }
        }

        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };

        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: w,
                height: h,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
        };

        match unsafe { self.factory.CreateHwndRenderTarget(&rt_props, &hwnd_props) } {
            Ok(rt) => {
                unsafe {
                    rt.SetDpi(96.0, 96.0);
                }
                self.target = Some(rt);
                self.bitmap = None;
                self.bitmap_generation = 0;
                true
            }
            Err(err) => {
                crate::diagnostics::log_error(&format!("CreateHwndRenderTarget failed: {err}"));
                false
            }
        }
    }

    fn sync_resources(
        &mut self,
        hwnd: HWND,
        width: u32,
        height: u32,
        image: Option<&PreparedImage>,
    ) {
        if !self.ensure_target(hwnd, width, height) {
            return;
        }

        let Some(prep) = image else {
            self.bitmap = None;
            self.bitmap_generation = 0;
            self.img_w = 0;
            self.img_h = 0;
            return;
        };

        if self.bitmap.is_some() && self.bitmap_generation == prep.generation {
            return;
        }

        let Some(rt) = &self.target else {
            return;
        };

        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };

        match unsafe {
            rt.CreateBitmap(
                D2D_SIZE_U {
                    width: prep.width,
                    height: prep.height,
                },
                Some(prep.pbgra.as_ptr() as *const c_void),
                prep.width * 4,
                &props,
            )
        } {
            Ok(bmp) => {
                self.bitmap = Some(bmp);
                self.bitmap_generation = prep.generation;
                self.img_w = prep.width;
                self.img_h = prep.height;
            }
            Err(err) => {
                crate::diagnostics::log_error(&format!("Direct2D CreateBitmap failed: {err}"));
                self.bitmap = None;
                self.bitmap_generation = 0;
            }
        }
    }

    /// Draws the current GPU bitmap onto `hwnd`. Returns `false` if the D2D target was lost.
    fn draw_frame(&mut self, hwnd: HWND) -> bool {
        let mut client = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut client) }.is_err() {
            return true;
        }
        let cw = (client.right - client.left).max(1) as u32;
        let ch = (client.bottom - client.top).max(1) as u32;

        if !self.ensure_target(hwnd, cw, ch) {
            return true;
        }

        let Some(rt) = &self.target else {
            return true;
        };

        let clear = D2D1_COLOR_F {
            r: self.bg_color.r as f32 / 255.0,
            g: self.bg_color.g as f32 / 255.0,
            b: self.bg_color.b as f32 / 255.0,
            a: 1.0,
        };

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&clear));

            if let Some(bmp) = &self.bitmap {
                if self.image_opacity > 0.001 && self.img_w > 0 && self.img_h > 0 {
                    let layout = compute_draw_layout(
                        self.img_w as f32,
                        self.img_h as f32,
                        cw as f32,
                        ch as f32,
                        self.fit_mode,
                    );
                    let src = to_d2d_rect(layout.src);
                    let dst = to_d2d_rect(layout.dst);
                    rt.DrawBitmap(
                        bmp,
                        Some(&dst),
                        self.image_opacity,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        Some(&src),
                    );
                }
            }

            match rt.EndDraw(None, None) {
                Ok(()) => true,
                Err(err) if err.code() == D2DERR_RECREATE_TARGET => {
                    self.target = None;
                    self.bitmap = None;
                    self.bitmap_generation = 0;
                    false
                }
                Err(_) => true,
            }
        }
    }
}

pub struct TargetPlacement {
    pub hwnd: HWND,
    pub rect: RECT,
    pub maximized: bool,
    pub topmost: bool,
    pub verify_actual_rect: bool,
}

pub struct BackdropWindow {
    hwnd: HWND,
    paint_state: *mut RefCell<D2dPaintState>,
    visible: bool,
    last_rect: Option<RECT>,
    last_rounded: Option<bool>,
    last_topmost: bool,
    layered_enabled: bool,
    last_window_alpha: u8,
    /// Cached invisible Windows frame borders `(left, top, right, bottom)` for the target window.
    frame_insets: Option<(i32, i32, i32, i32)>,
}

impl BackdropWindow {
    pub fn create(factory: ID2D1Factory, config: &AppConfig) -> Result<Self, String> {
        ensure_class_registered()?;

        let hinstance = unsafe { GetModuleHandleW(None) }
            .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;

        let alpha = opacity_to_u8(config.window_opacity);
        let want_layered = alpha < 255;
        let mut ex_style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        if want_layered {
            ex_style |= WS_EX_LAYERED;
        }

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

        disable_dwm_transitions(hwnd);

        let paint_state =
            Box::into_raw(Box::new(RefCell::new(D2dPaintState::new(factory, config))));
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, paint_state as isize);
        }

        if want_layered {
            unsafe {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
            }
        }

        Ok(Self {
            hwnd,
            paint_state,
            visible: false,
            last_rect: None,
            last_rounded: None,
            last_topmost: false,
            layered_enabled: want_layered,
            last_window_alpha: alpha,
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

    pub fn set_window_opacity(&mut self, opacity: f32) {
        let alpha = opacity_to_u8(opacity);
        let want_layered = alpha < 255;

        if want_layered != self.layered_enabled {
            unsafe {
                let cur_ex = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
                let new_ex = if want_layered {
                    cur_ex | WS_EX_LAYERED.0
                } else {
                    cur_ex & !WS_EX_LAYERED.0
                };
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, new_ex as i32);
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
            self.layered_enabled = want_layered;
            self.last_window_alpha = if want_layered { 0 } else { 255 };
        }

        if want_layered && alpha != self.last_window_alpha {
            unsafe {
                let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), alpha, LWA_ALPHA);
            }
            self.last_window_alpha = alpha;
        }
    }

    pub fn sync_to_target(
        &mut self,
        target: TargetPlacement,
        image: Option<&PreparedImage>,
        config: &AppConfig,
    ) {
        let TargetPlacement {
            hwnd: target_hwnd,
            rect,
            maximized,
            topmost,
            verify_actual_rect,
        } = target;
        self.set_window_opacity(config.window_opacity);

        let want_rounded = !maximized;
        if self.last_rounded != Some(want_rounded) {
            apply_corner_preference(self.hwnd, want_rounded);
            self.last_rounded = Some(want_rounded);
        }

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
        let state_needs_redraw = self.update_paint_params(image, config);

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

        // Paint immediately on GPU whenever shown, resized, or appearance changed (avoids WM_PAINT starvation).
        if !was_visible || size_changed || state_needs_redraw || (verify_actual_rect && !rect_ok) {
            self.paint_now(image, config);
        }
    }

    pub fn force_rerender(&mut self, image: Option<&PreparedImage>, config: &AppConfig) {
        self.set_window_opacity(config.window_opacity);
        self.update_paint_params(image, config);
        if self.visible {
            self.paint_now(image, config);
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

    fn update_paint_params(&mut self, image: Option<&PreparedImage>, config: &AppConfig) -> bool {
        let bg = config.background_rgb();
        let wanted_gen = image.map(|i| i.generation).unwrap_or(0);
        let state_cell = unsafe { &*self.paint_state };
        let mut state = state_cell.borrow_mut();
        let changed = state.bg_color != bg
            || (state.image_opacity - config.image_opacity).abs() > 1e-4
            || state.fit_mode != config.fit_mode
            || state.bitmap_generation != wanted_gen
            || (image.is_some() && state.bitmap.is_none());

        state.bg_color = bg;
        state.image_opacity = config.image_opacity;
        state.fit_mode = config.fit_mode;
        changed
    }

    fn paint_now(&mut self, image: Option<&PreparedImage>, config: &AppConfig) {
        let mut client = RECT::default();
        let (cw, ch) = if unsafe { GetClientRect(self.hwnd, &mut client) }.is_ok() {
            (
                (client.right - client.left).max(1) as u32,
                (client.bottom - client.top).max(1) as u32,
            )
        } else if let Some(r) = self.last_rect {
            (
                (r.right - r.left).max(1) as u32,
                (r.bottom - r.top).max(1) as u32,
            )
        } else {
            (1, 1)
        };

        let state_cell = unsafe { &*self.paint_state };
        let mut state = state_cell.borrow_mut();
        state.bg_color = config.background_rgb();
        state.image_opacity = config.image_opacity;
        state.fit_mode = config.fit_mode;

        state.sync_resources(self.hwnd, cw, ch, image);
        if !state.draw_frame(self.hwnd) {
            // Render target was lost (e.g. GPU reset/display switch); recreate and retry once.
            state.sync_resources(self.hwnd, cw, ch, image);
            let _ = state.draw_frame(self.hwnd);
        }
        unsafe {
            let _ = ValidateRect(self.hwnd, None);
        }
    }
}

impl Drop for BackdropWindow {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            if !self.paint_state.is_null() {
                drop(Box::from_raw(self.paint_state));
                self.paint_state = ptr::null_mut();
            }
        }
    }
}

fn to_d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn opacity_to_u8(opacity: f32) -> u8 {
    (opacity.clamp(0.05, 1.0) * 255.0).round() as u8
}

fn disable_dwm_transitions(hwnd: HWND) {
    let disable = BOOL(1);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &disable as *const BOOL as *const c_void,
            std::mem::size_of::<BOOL>() as u32,
        );
    }
}

fn apply_corner_preference(hwnd: HWND, rounded: bool) {
    let pref = if rounded {
        DWMWCP_ROUND
    } else {
        DWMWCP_DONOTROUND
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const _ as *const c_void,
            std::mem::size_of_val(&pref) as u32,
        );
    }
}

fn ensure_class_registered() -> Result<(), String> {
    REGISTER_BACKDROP_CLASS
        .get_or_init(|| {
            let hinstance = unsafe { GetModuleHandleW(None) }
                .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;

            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(backdrop_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: BACKDROP_CLASS_NAME,
                ..Default::default()
            };

            if unsafe { RegisterClassExW(&wc) } == 0 {
                return Err("RegisterClassExW for backdrop window failed".to_string());
            }
            Ok(())
        })
        .clone()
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
        WM_DPICHANGED => LRESULT(0),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_invalid() {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<D2dPaintState>;
                if !ptr.is_null() {
                    if let Ok(mut state) = (*ptr).try_borrow_mut() {
                        let _ = state.draw_frame(hwnd);
                    }
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
