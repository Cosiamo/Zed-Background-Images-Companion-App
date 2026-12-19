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

fn default_window_opacity() -> f32 {
    1.0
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

    /// Overall backdrop window opacity (0.05 to 1.0). Usually kept at 1.0.
    #[serde(default = "default_window_opacity")]
    pub window_opacity: f32,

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
            window_opacity: default_window_opacity(),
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

        if !self.window_opacity.is_finite() {
            self.window_opacity = default_window_opacity();
        }
        self.window_opacity = self.window_opacity.clamp(0.05, 1.0);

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

#[derive(Debug, Default, Clone, PartialEq)]
pub struct CliOptions {
    pub config_path: Option<PathBuf>,
    pub image_path: Option<PathBuf>,
    pub fit_mode: Option<FitMode>,
    pub image_opacity: Option<f32>,
    pub blur_radius: Option<u32>,
    pub target_processes: Vec<String>,
    pub show_help: bool,
}

impl CliOptions {
    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut opts = Self::default();
        let mut iter = args.into_iter().map(Into::into);
        // Skip executable name
        let _ = iter.next();

        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "-h" | "--help" => {
                    opts.show_help = true;
                    return Ok(opts);
                }
                "--config" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "--config requires a file path".to_string())?;
                    opts.config_path = Some(PathBuf::from(val));
                }
                "--image" => {
                    let val = iter
                        .next()
                        .ok_or_else(|| "--image requires a file path".to_string())?;
                    opts.image_path = Some(PathBuf::from(val));
                }
                "--fit" => {
                    let val = iter.next().ok_or_else(|| {
                        "--fit requires a value (cover|contain|fill|center)".to_string()
                    })?;
                    opts.fit_mode = Some(FitMode::from_str(&val)?);
                }
                "--opacity" => {
                    let val = iter.next().ok_or_else(|| {
                        "--opacity requires a float between 0.0 and 1.0".to_string()
                    })?;
                    let parsed: f32 = val
                        .parse()
                        .map_err(|_| format!("invalid --opacity value '{val}'"))?;
                    if !parsed.is_finite() || !(0.0..=1.0).contains(&parsed) {
                        return Err(format!("--opacity must be between 0.0 and 1.0 (got {val})"));
                    }
                    opts.image_opacity = Some(parsed);
                }
                "--blur" => {
                    let val = iter.next().ok_or_else(|| {
                        "--blur requires an integer between 0 and 40".to_string()
                    })?;
                    let parsed: u32 = val
                        .parse()
                        .map_err(|_| format!("invalid --blur value '{val}'"))?;
                    opts.blur_radius = Some(parsed.min(40));
                }
                "--target" => {
                    let val = iter.next().ok_or_else(|| {
                        "--target requires an executable name (e.g. zed.exe)".to_string()
                    })?;
                    opts.target_processes.push(val);
                }
                other => {
                    return Err(format!(
                        "unknown argument '{other}'. Run with --help for usage."
                    ));
                }
            }
        }

        Ok(opts)
    }

    pub fn apply_to(&self, config: &mut AppConfig) {
        if let Some(path) = &self.image_path {
            config.image_path = Some(path.clone());
        }
        if let Some(fit) = self.fit_mode {
            config.fit_mode = fit;
        }
        if let Some(opacity) = self.image_opacity {
            config.image_opacity = opacity;
        }
        if let Some(blur) = self.blur_radius {
            config.blur_radius = blur;
        }
        if !self.target_processes.is_empty() {
            config.target_processes = self.target_processes.clone();
        }
        config.sanitize();
    }

    pub fn help_text() -> &'static str {
        "\
zed-backdrop - Custom background image companion for Zed on Windows

USAGE:
    zed-backdrop [OPTIONS]

OPTIONS:
    --image <PATH>       Override background image path (PNG, JPEG, WebP, BMP, GIF)
    --fit <MODE>         Fit mode: cover | contain | fill | center
    --opacity <0.0-1.0>  Image visibility blended over background color
    --blur <0-40>        Blur radius in pixels
    --target <EXE>       Override target process executable (repeatable, e.g. zed.exe)
    --config <PATH>      Path to JSON config file (default: %APPDATA%\\zed-backdrop\\config.json)
    -h, --help           Print this help message"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colors() {
        assert_eq!(
            RgbColor::parse_hex("#1e1e2e"),
            Some(RgbColor {
                r: 0x1e,
                g: 0x1e,
                b: 0x2e
            })
        );
        assert_eq!(
            RgbColor::parse_hex("0f8"),
            Some(RgbColor {
                r: 0x00,
                g: 0xff,
                b: 0x88
            })
        );
        assert_eq!(
            RgbColor::parse_hex("#ff8040cc"),
            Some(RgbColor {
                r: 0xff,
                g: 0x80,
                b: 0x40
            })
        );
        assert_eq!(RgbColor::parse_hex("not-a-color"), None);
    }

    #[test]
    fn config_sanitize_clamps_values() {
        let mut cfg = AppConfig {
            image_opacity: 2.5,
            blur_radius: 99,
            window_opacity: 0.0,
            background_color: "invalid".into(),
            target_processes: vec![],
            ..Default::default()
        };
        cfg.sanitize();
        assert_eq!(cfg.image_opacity, 1.0);
        assert_eq!(cfg.blur_radius, 40);
        assert_eq!(cfg.window_opacity, 0.05);
        assert_eq!(cfg.background_color, "#1e1e2e");
        assert!(cfg.matches_process("Zed.exe"));
        assert!(cfg.matches_process("zed-nightly.exe"));
        assert!(!cfg.matches_process("notepad.exe"));
    }

    #[test]
    fn cli_parsing_and_overrides() {
        let opts = CliOptions::parse([
            "zed-backdrop",
            "--image",
            "C:\\wall.png",
            "--fit",
            "contain",
            "--opacity",
            "0.75",
            "--blur",
            "12",
            "--target",
            "notepad.exe",
        ])
        .expect("valid cli args");

        let mut cfg = AppConfig::default();
        opts.apply_to(&mut cfg);
        assert_eq!(cfg.image_path, Some(PathBuf::from("C:\\wall.png")));
        assert_eq!(cfg.fit_mode, FitMode::Contain);
        assert!((cfg.image_opacity - 0.75).abs() < 1e-6);
        assert_eq!(cfg.blur_radius, 12);
        assert!(cfg.matches_process("Notepad.exe"));
        assert!(!cfg.matches_process("zed.exe"));
    }

    #[test]
    fn config_json_round_trip() {
        let cfg = AppConfig {
            enabled: false,
            image_path: Some(PathBuf::from("C:\\images\\bg.webp")),
            fit_mode: FitMode::Fill,
            image_opacity: 0.55,
            blur_radius: 8,
            background_color: "#11111b".to_string(),
            window_opacity: 0.95,
            target_processes: vec!["zed.exe".to_string()],
        };
        let serialized = serde_json::to_string(&cfg).expect("serialize");
        let deserialized: AppConfig = serde_json::from_str(&serialized).expect("deserialize");
        assert_eq!(deserialized.enabled, cfg.enabled);
        assert_eq!(deserialized.image_path, cfg.image_path);
        assert_eq!(deserialized.fit_mode, cfg.fit_mode);
        assert_eq!(deserialized.blur_radius, cfg.blur_radius);
        assert_eq!(deserialized.background_color, cfg.background_color);
    }
}
