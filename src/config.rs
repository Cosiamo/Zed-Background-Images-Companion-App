use std::path::PathBuf;

fn default_target_processes() -> Vec<String> {
    vec![
        "zed.exe".to_string(),
        "zed-preview.exe".to_string(),
        "zed-nightly.exe".to_string(),
    ]
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub enabled: bool,
    pub image_path: Option<PathBuf>,
    /// Process executable names to attach backdrops behind (case-insensitive).
    pub target_processes: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            image_path: None,
            target_processes: default_target_processes(),
        }
    }
}

impl AppConfig {
    pub fn matches_process(&self, exe_basename: &str) -> bool {
        self.target_processes
            .iter()
            .any(|target| target.eq_ignore_ascii_case(exe_basename))
    }
}
