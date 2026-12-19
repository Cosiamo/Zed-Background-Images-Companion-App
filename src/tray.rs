use crate::config::{AppConfig, FitMode};
use crate::file_dialog::{as_pcwstr, to_wide_null};
use std::ffi::c_void;
use std::path::Path;
use std::ptr;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    LoadIconW, PostMessageW, SetForegroundWindow, TrackPopupMenuEx, HICON, HMENU, ICONINFO,
    IDI_APPLICATION, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED,
    SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WM_APP, WM_NULL,
};

pub const WM_TRAY_ICON: u32 = WM_APP + 1;
const TRAY_ICON_ID: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    ChooseImage,
    ClearImage,
    ToggleEnabled,
    SetFit(FitMode),
    SetOpacityPct(u32),
    SetBlur(u32),
    OpenConfig,
    ReloadConfig,
    Exit,
}

impl TrayCommand {
    pub fn to_id(self) -> usize {
        match self {
            TrayCommand::ChooseImage => 1001,
            TrayCommand::ClearImage => 1002,
            TrayCommand::ToggleEnabled => 1003,
            TrayCommand::SetFit(FitMode::Cover) => 1101,
            TrayCommand::SetFit(FitMode::Contain) => 1102,
            TrayCommand::SetFit(FitMode::Fill) => 1103,
            TrayCommand::SetFit(FitMode::Center) => 1104,
            TrayCommand::SetOpacityPct(pct) => 1200 + pct as usize,
            TrayCommand::SetBlur(radius) => 1400 + radius as usize,
            TrayCommand::OpenConfig => 1501,
            TrayCommand::ReloadConfig => 1502,
            TrayCommand::Exit => 1999,
        }
    }

    pub fn from_id(id: usize) -> Option<Self> {
        match id {
            1001 => Some(TrayCommand::ChooseImage),
            1002 => Some(TrayCommand::ClearImage),
            1003 => Some(TrayCommand::ToggleEnabled),
            1101 => Some(TrayCommand::SetFit(FitMode::Cover)),
            1102 => Some(TrayCommand::SetFit(FitMode::Contain)),
            1103 => Some(TrayCommand::SetFit(FitMode::Fill)),
            1104 => Some(TrayCommand::SetFit(FitMode::Center)),
            1200..=1300 => Some(TrayCommand::SetOpacityPct((id - 1200) as u32)),
            1400..=1440 => Some(TrayCommand::SetBlur((id - 1400) as u32)),
            1501 => Some(TrayCommand::OpenConfig),
            1502 => Some(TrayCommand::ReloadConfig),
            1999 => Some(TrayCommand::Exit),
            _ => None,
        }
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
    owns_icon: bool,
    added: bool,
    version4: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Result<Self, String> {
        let (icon, owns_icon) = match create_custom_tray_icon() {
            Some(custom) => (custom, true),
            None => {
                let fallback = unsafe { LoadIconW(None, IDI_APPLICATION) }
                    .map_err(|e| format!("LoadIconW failed: {e}"))?;
                (fallback, false)
            }
        };

        Ok(Self {
            hwnd,
            icon,
            owns_icon,
            added: false,
            version4: false,
        })
    }

    pub fn is_added(&self) -> bool {
        self.added
    }

    pub fn uses_version4(&self) -> bool {
        self.version4
    }

    pub fn mark_detached(&mut self) {
        self.added = false;
        self.version4 = false;
    }

    pub fn try_add(&mut self, tooltip: &str) -> bool {
        let mut nid = self.build_nid(tooltip, false);
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
        if !ok.as_bool() {
            return false;
        }
        self.added = true;

        // Upgrade to NOTIFYICON_VERSION_4 so keyboard activation (Shift+F10 / Enter)
        // delivers WM_CONTEXTMENU and NIN_KEYSELECT with icon anchor coordinates.
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        self.version4 = unsafe { Shell_NotifyIconW(NIM_SETVERSION, &nid).as_bool() };
        if self.version4 {
            // Ensure standard hover tooltip remains enabled under version 4.
            let tip_nid = self.build_nid(tooltip, true);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &tip_nid);
            }
        }
        true
    }

    pub fn update_tooltip(&self, tooltip: &str) {
        if !self.added {
            return;
        }
        let nid = self.build_nid(tooltip, self.version4);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn build_nid(&self, tooltip: &str, show_tip: bool) -> NOTIFYICONDATAW {
        let mut flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        if show_tip {
            flags |= NIF_SHOWTIP;
        }
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uFlags: flags,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: self.icon,
            ..Default::default()
        };

        let wide: Vec<u16> = tooltip.encode_utf16().collect();
        let max_chars = nid.szTip.len().saturating_sub(1);
        let copy_len = wide.len().min(max_chars);
        nid.szTip[..copy_len].copy_from_slice(&wide[..copy_len]);
        nid.szTip[copy_len] = 0;

        nid
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ICON_ID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.added = false;
        }
        if self.owns_icon && !self.icon.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

pub fn show_context_menu(
    hwnd: HWND,
    config: &AppConfig,
    tracked_count: usize,
    anchor: Option<POINT>,
    dialog_open: bool,
) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };

        let status_text = if !config.enabled {
            "Zed Backdrop (Paused)".to_string()
        } else if tracked_count == 0 {
            "Zed Backdrop — Waiting for Zed...".to_string()
        } else if tracked_count == 1 {
            "Zed Backdrop — Tracking 1 window".to_string()
        } else {
            format!("Zed Backdrop — Tracking {tracked_count} windows")
        };
        append_string(menu, MF_STRING | MF_GRAYED, 0, &status_text);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        let choose_flags = if dialog_open {
            MF_STRING | MF_GRAYED
        } else {
            MF_STRING
        };
        append_string(
            menu,
            choose_flags,
            TrayCommand::ChooseImage.to_id(),
            "Choose Background Image...",
        );

        let clear_flags = if config.image_path.is_some() {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        append_string(
            menu,
            clear_flags,
            TrayCommand::ClearImage.to_id(),
            "Clear Image (Solid Color)",
        );

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        let enabled_flag = if config.enabled {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        append_string(
            menu,
            enabled_flag,
            TrayCommand::ToggleEnabled.to_id(),
            "Enabled",
        );

        // Fit Mode submenu
        if let Ok(fit_menu) = CreatePopupMenu() {
            for mode in FitMode::ALL {
                let flag = if config.fit_mode == mode {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING | MF_UNCHECKED
                };
                append_string(
                    fit_menu,
                    flag,
                    TrayCommand::SetFit(mode).to_id(),
                    mode.label(),
                );
            }
            append_submenu(menu, fit_menu, "Fit Mode");
        }

        // Image Visibility (opacity) submenu
        if let Ok(opacity_menu) = CreatePopupMenu() {
            let current_pct = (config.image_opacity * 100.0).round() as u32;
            for pct in [15u32, 25, 40, 60, 80, 100] {
                let checked = current_pct.abs_diff(pct) <= 3;
                let flag = if checked {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING | MF_UNCHECKED
                };
                let label = format!("{pct}%");
                append_string(
                    opacity_menu,
                    flag,
                    TrayCommand::SetOpacityPct(pct).to_id(),
                    &label,
                );
            }
            append_submenu(menu, opacity_menu, "Image Visibility");
        }

        // Blur submenu
        if let Ok(blur_menu) = CreatePopupMenu() {
            let presets: [(u32, &str); 4] = [
                (0, "Off"),
                (4, "Light (4px)"),
                (10, "Medium (10px)"),
                (20, "Heavy (20px)"),
            ];
            for (radius, label) in presets {
                let flag = if config.blur_radius == radius {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING | MF_UNCHECKED
                };
                append_string(blur_menu, flag, TrayCommand::SetBlur(radius).to_id(), label);
            }
            append_submenu(menu, blur_menu, "Blur");
        }

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());

        append_string(
            menu,
            MF_STRING,
            TrayCommand::OpenConfig.to_id(),
            "Open Config File",
        );
        append_string(
            menu,
            MF_STRING,
            TrayCommand::ReloadConfig.to_id(),
            "Reload Config",
        );

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let exit_flags = if dialog_open {
            MF_STRING | MF_GRAYED
        } else {
            MF_STRING
        };
        append_string(menu, exit_flags, TrayCommand::Exit.to_id(), "Exit");

        let pt = match anchor {
            Some(p) if p.x != 0 || p.y != 0 => p,
            _ => {
                let mut cursor = POINT::default();
                let _ = GetCursorPos(&mut cursor);
                cursor
            }
        };

        // Required by Win32 so clicking outside the popup menu dismisses it immediately.
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenuEx(
            menu,
            (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
    }
}

pub fn open_file_in_shell(path: &Path) {
    let path_str = path.to_string_lossy();
    let wide_path = to_wide_null(&path_str);
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            as_pcwstr(&wide_path),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

unsafe fn append_string(
    menu: HMENU,
    flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS,
    id: usize,
    text: &str,
) {
    let wide = to_wide_null(text);
    let _ = AppendMenuW(menu, flags, id, as_pcwstr(&wide));
}

unsafe fn append_submenu(parent: HMENU, sub: HMENU, text: &str) {
    let wide = to_wide_null(text);
    let _ = AppendMenuW(parent, MF_POPUP, sub.0 as usize, as_pcwstr(&wide));
}

/// Generates a clean 32x32 ARGB system tray icon in memory (no external .ico file required).
fn create_custom_tray_icon() -> Option<HICON> {
    const SIZE: i32 = 32;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Rounded square SDF centered at (16, 16), half-size 14, corner radius 6.
            let dx = (fx - 16.0).abs() - 8.0;
            let dy = (fy - 16.0).abs() - 8.0;
            let dist = (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - 6.0;

            let idx = ((y * SIZE + x) * 4) as usize;
            if dist > 0.5 {
                // Transparent outside rounded square
                pixels[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
                continue;
            }

            let alpha = ((0.5 - dist).clamp(0.0, 1.0) * 255.0).round() as u8;

            // Subtle twilight gradient background
            let t = (fy / SIZE as f32).clamp(0.0, 1.0);
            let mut r = (30.0 + 18.0 * t) as u8;
            let mut g = (30.0 + 26.0 * t) as u8;
            let mut b = (48.0 + 42.0 * t) as u8;

            // Crisp border accent
            if dist > -1.4 {
                r = 116;
                g = 199;
                b = 236;
            } else {
                // Glowing accent circle (sun/moon) top-right
                let sun_d = (fx - 21.5).hypot(fy - 10.5);
                if sun_d < 3.4 {
                    r = 249;
                    g = 226;
                    b = 175;
                }

                // Stylized twin mountain silhouette (wallpaper motif)
                let peak1 = 23.0 - (fx - 11.5).abs() * 0.85;
                let peak2 = 24.5 - (fx - 20.5).abs() * 0.72;
                let ridge = peak1.min(peak2);
                if fy >= ridge && fy <= 27.0 {
                    r = 137;
                    g = 180;
                    b = 250;
                }
            }

            // BGRA premultiplied-friendly layout
            pixels[idx] = b;
            pixels[idx + 1] = g;
            pixels[idx + 2] = r;
            pixels[idx + 3] = alpha;
        }
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE,
            biHeight: -SIZE,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    unsafe {
        let mut bits: *mut c_void = ptr::null_mut();
        let color_bmp: HBITMAP =
            CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() || color_bmp.is_invalid() {
            if !color_bmp.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(color_bmp.0));
            }
            return None;
        }
        ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());

        // Monochrome mask bitmap (all zeros -> alpha channel in 32-bit DIB governs transparency)
        let mask_bytes = vec![0u8; ((SIZE * SIZE) / 8) as usize];
        let mask_bmp = CreateBitmap(SIZE, SIZE, 1, 1, Some(mask_bytes.as_ptr() as *const c_void));

        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };

        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(HGDIOBJ(color_bmp.0));
        if !mask_bmp.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(mask_bmp.0));
        }
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_command_ids_round_trip_without_overlap() {
        let commands = [
            TrayCommand::ChooseImage,
            TrayCommand::ClearImage,
            TrayCommand::ToggleEnabled,
            TrayCommand::SetFit(FitMode::Cover),
            TrayCommand::SetFit(FitMode::Contain),
            TrayCommand::SetFit(FitMode::Fill),
            TrayCommand::SetFit(FitMode::Center),
            TrayCommand::SetOpacityPct(15),
            TrayCommand::SetOpacityPct(100),
            TrayCommand::SetBlur(0),
            TrayCommand::SetBlur(20),
            TrayCommand::OpenConfig,
            TrayCommand::ReloadConfig,
            TrayCommand::Exit,
        ];
        for cmd in commands {
            assert_eq!(TrayCommand::from_id(cmd.to_id()), Some(cmd));
        }
    }
}
