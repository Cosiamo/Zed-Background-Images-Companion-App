use crate::file_dialog::{as_pcwstr, to_wide_null};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MESSAGEBOX_STYLE,
};

const MAX_LOG_BYTES: u64 = 256 * 1024;

pub fn default_log_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata)
            .join("zed-backdrop")
            .join("zed-backdrop.log");
    }
    PathBuf::from("zed-backdrop.log")
}

pub fn log_info(msg: &str) {
    eprintln!("[zed-backdrop] {msg}");
    append_log_line("INFO", msg);
}

pub fn log_error(msg: &str) {
    eprintln!("[zed-backdrop] ERROR: {msg}");
    append_log_line("ERROR", msg);
}

pub fn show_error_dialog(title: &str, message: &str) {
    show_message_box(title, message, MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
}

pub fn show_warning_dialog(title: &str, message: &str) {
    show_message_box(title, message, MB_OK | MB_ICONWARNING | MB_SETFOREGROUND);
}

fn show_message_box(title: &str, message: &str, style: MESSAGEBOX_STYLE) {
    let title_w = to_wide_null(title);
    let msg_w = to_wide_null(message);
    unsafe {
        let _ = MessageBoxW(None, as_pcwstr(&msg_w), as_pcwstr(&title_w), style);
    }
}

fn append_log_line(level: &str, msg: &str) {
    let path = default_log_path();
    let _ = append_log_line_to(&path, level, msg, MAX_LOG_BYTES);
}

fn append_log_line_to(
    path: &PathBuf,
    level: &str,
    msg: &str,
    max_bytes: u64,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    if let Ok(meta) = fs::metadata(path) {
        if meta.len() >= max_bytes {
            let mut rotated = path.as_os_str().to_os_string();
            rotated.push(".old");
            let _ = fs::rename(path, PathBuf::from(rotated));
        }
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(file, "[{ts}] [{level}] {msg}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_rotates_when_exceeding_max_bytes() {
        let dir =
            std::env::temp_dir().join(format!("zed_backdrop_log_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let log_path = dir.join("app.log");
        let rotated_path = dir.join("app.log.old");

        append_log_line_to(
            &log_path,
            "INFO",
            "first entry that fills the tiny limit",
            20,
        )
        .expect("first write");
        assert!(log_path.exists());
        assert!(!rotated_path.exists());

        append_log_line_to(&log_path, "ERROR", "second entry triggers rotation", 20)
            .expect("second write");
        assert!(rotated_path.exists());
        let active = fs::read_to_string(&log_path).expect("read active log");
        assert!(active.contains("second entry triggers rotation"));

        let _ = fs::remove_dir_all(&dir);
    }
}
