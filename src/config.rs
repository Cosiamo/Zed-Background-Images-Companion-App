use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub enabled: bool,
    pub image_path: Option<PathBuf>,
    pub fit_mode: FitMode,
    /// Blend strength of the background image over `background_color` (0.0 to 1.0).
    pub image_opacity: f32,
    /// Base fallback & dimming tint color in hex (e.g. `#1e1e2e`).
    pub background_color: String,
    /// Process executable names to attach backdrops behind (case-insensitive).
    pub target_processes: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            image_path: None,
            fit_mode: FitMode::default(),
            image_opacity: default_image_opacity(),
            background_color: default_background_color(),
            target_processes: default_target_processes(),
        }
    }
}

impl AppConfig {
    pub fn background_rgb(&self) -> RgbColor {
        RgbColor::parse_hex(&self.background_color).unwrap_or(RgbColor::DEFAULT_BG)
    }

    pub fn matches_process(&self, exe_basename: &str) -> bool {
        self.target_processes
            .iter()
            .any(|target| target.eq_ignore_ascii_case(exe_basename))
    }
}
