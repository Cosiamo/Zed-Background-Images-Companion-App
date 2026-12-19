use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FitMode {
    Cover,
    Contain,
    Fill,
    Center,
}

impl FitMode {
    pub const ALL: [FitMode; 4] = [
        FitMode::Cover,
        FitMode::Contain,
        FitMode::Fill,
        FitMode::Center,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FitMode::Cover => "Cover (Fill & Crop)",
            FitMode::Contain => "Contain (Fit Inside)",
            FitMode::Fill => "Fill (Stretch)",
            FitMode::Center => "Center (Original Size)",
        }
    }
}

impl Default for FitMode {
    fn default() -> Self {
        FitMode::Cover
    }
}

impl fmt::Display for FitMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FitMode::Cover => write!(f, "cover"),
            FitMode::Contain => write!(f, "contain"),
            FitMode::Fill => write!(f, "fill"),
            FitMode::Center => write!(f, "center"),
        }
    }
}

impl FromStr for FitMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cover" => Ok(FitMode::Cover),
            "contain" => Ok(FitMode::Contain),
            "fill" | "stretch" => Ok(FitMode::Fill),
            "center" => Ok(FitMode::Center),
            other => Err(format!(
                "invalid fit mode '{other}' (expected: cover, contain, fill, center)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const DEFAULT_BG: Self = Self {
        r: 0x1e,
        g: 0x1e,
        b: 0x2e,
    };

    /// Parses `#RGB`, `#RRGGBB`, or `#RRGGBBAA` (leading `#` optional).
    pub fn parse_hex(input: &str) -> Option<Self> {
        let hex = input.trim().strip_prefix('#').unwrap_or(input.trim());
        match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                Some(Self {
                    r: (r << 4) | r,
                    g: (g << 4) | g,
                    b: (b << 4) | b,
                })
            }
            6 | 8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Self { r, g, b })
            }
            _ => None,
        }
    }
}

fn default_enabled() -> bool {
    true
}

fn default_image_opacity() -> f32 {
    0.40
}

fn default_background_color() -> String {
    "#1e1e2e".to_string()
}

fn default_target_processes() -> Vec<String> {
    vec![
        "zed.exe".to_string(),
        "zed-preview.exe".to_string(),
        "zed-nightly.exe".to_string(),
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,

    #[serde(default)]
    pub image_path: Option<PathBuf>,

    #[serde(default)]
    pub fit_mode: FitMode,

    /// Blend strength of the background image over `background_color` (0.0 to 1.0).
    #[serde(default = "default_image_opacity")]
    pub image_opacity: f32,

    /// Blur radius in pixels (0 = disabled, max 40).
    #[serde(default)]
    pub blur_radius: u32,

    /// Base fallback & dimming tint color in hex (e.g. `#1e1e2e`).
    #[serde(default = "default_background_color")]
    pub background_color: String,

    /// Process executable names to attach backdrops behind (case-insensitive).
    #[serde(default = "default_target_processes")]
    pub target_processes: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            image_path: None,
            fit_mode: FitMode::default(),
            image_opacity: default_image_opacity(),
            blur_radius: 0,
            background_color: default_background_color(),
            target_processes: default_target_processes(),
        }
    }
}

impl AppConfig {
    pub fn sanitize(&mut self) {
        if !self.image_opacity.is_finite() {
            self.image_opacity = default_image_opacity();
        }
        self.image_opacity = self.image_opacity.clamp(0.0, 1.0);

        self.blur_radius = self.blur_radius.min(40);

        if RgbColor::parse_hex(&self.background_color).is_none() {
            self.background_color = default_background_color();
        }

        if self.target_processes.is_empty() {
            self.target_processes = default_target_processes();
        }
    }

    pub fn background_rgb(&self) -> RgbColor {
        RgbColor::parse_hex(&self.background_color).unwrap_or(RgbColor::DEFAULT_BG)
    }

    pub fn matches_process(&self, exe_basename: &str) -> bool {
        self.target_processes
            .iter()
            .any(|target| target.eq_ignore_ascii_case(exe_basename))
    }

    pub fn default_config_path() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata)
                .join("zed-backdrop")
                .join("config.json");
        }
        PathBuf::from("zed-backdrop.json")
    }

    pub fn load_or_create(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            let config = Self::default();
            if let Err(err) = config.save(path) {
                eprintln!(
                    "[zed-backdrop] warning: could not create default config at {}: {err}",
                    path.display()
                );
            }
            return Ok(config);
        }

        let raw = fs::read_to_string(path)
            .map_err(|e| format!("failed to read config {}: {e}", path.display()))?;
        let mut config: Self = serde_json::from_str(&raw)
            .map_err(|e| format!("failed to parse config {}: {e}", path.display()))?;
        config.sanitize();
        Ok(config)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    format!("failed to create config directory {}: {e}", parent.display())
                })?;
            }
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("failed to serialize config: {e}"))?;
        fs::write(path, json)
            .map_err(|e| format!("failed to write config {}: {e}", path.display()))
    }
}
