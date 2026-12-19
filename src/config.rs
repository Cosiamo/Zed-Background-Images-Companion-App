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
        let trimmed = input.trim();
        let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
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
                crate::diagnostics::log_error(&format!(
                    "warning: could not create default config at {}: {err}",
                    path.display()
                ));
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

        let tmp_path = temp_config_path(path);
        if let Err(err) = fs::write(&tmp_path, &json) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "failed to write temporary config {}: {err}",
                tmp_path.display()
            ));
        }

        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "failed to replace config {}: {err}",
                path.display()
            ));
        }

        Ok(())
    }
}

fn temp_config_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(format!(".tmp.{}", std::process::id()));
    PathBuf::from(os)
}

/// Canonicalizes an image path to an absolute path (stripping Windows' `\\?\` verbatim prefix
/// so saved JSON paths stay readable and work regardless of working directory).
pub fn normalize_image_path(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return strip_verbatim_prefix(&canon);
    }
    if path.is_relative() {
        if let Ok(cwd) = std::env::current_dir() {
            return strip_verbatim_prefix(&cwd.join(path));
        }
    }
    strip_verbatim_prefix(path)
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// Separates persisted `config.json` settings from ephemeral CLI overrides so tray edits never
/// leak CLI flags onto disk and *Reload Config* preserves active CLI overrides.
#[derive(Debug, Clone)]
pub struct LayeredConfig {
    file: AppConfig,
    overrides: CliOptions,
    effective: AppConfig,
}

impl LayeredConfig {
    pub fn new(mut file: AppConfig, overrides: CliOptions) -> Self {
        file.sanitize();
        let effective = Self::compute_effective(&file, &overrides);
        Self {
            file,
            overrides,
            effective,
        }
    }

    fn compute_effective(file: &AppConfig, overrides: &CliOptions) -> AppConfig {
        let mut eff = file.clone();
        overrides.apply_to(&mut eff);
        eff
    }

    fn recompute(&mut self) {
        self.file.sanitize();
        self.effective = Self::compute_effective(&self.file, &self.overrides);
    }

    pub fn effective(&self) -> &AppConfig {
        &self.effective
    }

    pub fn save_file(&self, path: &Path) -> Result<(), String> {
        self.file.save(path)
    }

    pub fn reload_file(&mut self, new_file: AppConfig) {
        self.file = new_file;
        self.recompute();
    }

    pub fn set_image_path(&mut self, path: Option<PathBuf>) {
        self.file.image_path = path.map(|p| normalize_image_path(&p));
        self.overrides.image_path = None;
        self.recompute();
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.file.enabled = enabled;
        self.recompute();
    }

    pub fn set_fit_mode(&mut self, mode: FitMode) {
        self.file.fit_mode = mode;
        self.overrides.fit_mode = None;
        self.recompute();
    }

    pub fn set_image_opacity(&mut self, opacity: f32) {
        self.file.image_opacity = opacity.clamp(0.0, 1.0);
        self.overrides.image_opacity = None;
        self.recompute();
    }

    pub fn set_blur_radius(&mut self, radius: u32) {
        self.file.blur_radius = radius.min(40);
        self.overrides.blur_radius = None;
        self.recompute();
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
        // Non-ASCII 3-byte strings must not panic on UTF-8 char boundaries.
        assert_eq!(RgbColor::parse_hex("#é1"), None);
        assert_eq!(RgbColor::parse_hex("ééé"), None);
        // Reject leading signs accepted by u8::from_str_radix.
        assert_eq!(RgbColor::parse_hex("#+f+f+f"), None);
        assert_eq!(RgbColor::parse_hex("#12"), None);
        assert_eq!(RgbColor::parse_hex("#12345"), None);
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

    #[test]
    fn cli_parse_rejects_invalid_and_missing_arguments() {
        for bad in [
            vec!["zed-backdrop", "--config"],
            vec!["zed-backdrop", "--image"],
            vec!["zed-backdrop", "--fit"],
            vec!["zed-backdrop", "--fit", "diagonal"],
            vec!["zed-backdrop", "--opacity"],
            vec!["zed-backdrop", "--opacity", "abc"],
            vec!["zed-backdrop", "--opacity", "-0.1"],
            vec!["zed-backdrop", "--opacity", "1.2"],
            vec!["zed-backdrop", "--opacity", "NaN"],
            vec!["zed-backdrop", "--blur"],
            vec!["zed-backdrop", "--blur", "-3"],
            vec!["zed-backdrop", "--target"],
            vec!["zed-backdrop", "--unknown-flag"],
        ] {
            assert!(
                CliOptions::parse(bad.clone()).is_err(),
                "expected error for args: {bad:?}"
            );
        }
    }

    #[test]
    fn layered_config_preserves_cli_overrides_without_leaking_to_file() {
        let file_cfg = AppConfig {
            fit_mode: FitMode::Cover,
            image_opacity: 0.4,
            ..Default::default()
        };
        let cli = CliOptions::parse([
            "zed-backdrop",
            "--image",
            "C:\\cli-only.png",
            "--target",
            "notepad.exe",
        ])
        .expect("valid cli");

        let mut layered = LayeredConfig::new(file_cfg, cli);
        assert_eq!(
            layered.effective().image_path,
            Some(PathBuf::from("C:\\cli-only.png"))
        );
        assert!(layered.effective().matches_process("notepad.exe"));

        // Changing Fit Mode updates file config without leaking CLI --image or --target.
        layered.set_fit_mode(FitMode::Contain);
        assert_eq!(layered.file.fit_mode, FitMode::Contain);
        assert_eq!(layered.file.image_path, None);
        assert!(layered.file.matches_process("zed.exe"));
        assert_eq!(
            layered.effective().image_path,
            Some(PathBuf::from("C:\\cli-only.png"))
        );
        assert!(layered.effective().matches_process("notepad.exe"));

        // Reloading from disk preserves active CLI overrides.
        let reloaded = AppConfig {
            fit_mode: FitMode::Fill,
            blur_radius: 10,
            ..Default::default()
        };
        layered.reload_file(reloaded);
        assert_eq!(layered.effective().fit_mode, FitMode::Fill);
        assert_eq!(layered.effective().blur_radius, 10);
        assert_eq!(
            layered.effective().image_path,
            Some(PathBuf::from("C:\\cli-only.png"))
        );
        assert!(layered.effective().matches_process("notepad.exe"));

        // Explicitly choosing an image in the tray overrides CLI --image while keeping --target.
        layered.set_image_path(Some(PathBuf::from("C:\\chosen.png")));
        assert_eq!(
            layered.effective().image_path,
            Some(PathBuf::from("C:\\chosen.png"))
        );
        assert!(layered.effective().matches_process("notepad.exe"));
    }

    #[test]
    fn atomic_save_replaces_existing_file_without_leaving_temp_file() {
        let dir = std::env::temp_dir().join(format!(
            "zed_backdrop_atomic_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let cfg_path = dir.join("config.json");

        let first = AppConfig {
            blur_radius: 4,
            ..Default::default()
        };
        first.save(&cfg_path).expect("first save");

        let second = AppConfig {
            blur_radius: 20,
            fit_mode: FitMode::Center,
            ..Default::default()
        };
        second.save(&cfg_path).expect("second atomic save");

        let loaded = AppConfig::load_or_create(&cfg_path).expect("reload");
        assert_eq!(loaded.blur_radius, 20);
        assert_eq!(loaded.fit_mode, FitMode::Center);
        assert!(!temp_config_path(&cfg_path).exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn strips_windows_verbatim_path_prefixes() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\Images\bg.png")),
            PathBuf::from(r"C:\Images\bg.png")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share\bg.png")),
            PathBuf::from(r"\\server\share\bg.png")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"C:\Images\bg.png")),
            PathBuf::from(r"C:\Images\bg.png")
        );
    }
}
