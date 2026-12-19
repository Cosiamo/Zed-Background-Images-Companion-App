# zed-backdrop

A lightweight Windows companion app written in Rust that renders custom background images directly behind **Zed** editor windows—no custom Zed fork required.

---

## Prerequisites

- **Windows 10 or Windows 11**
- **Zed for Windows** (`zed.exe`, `zed-preview.exe`, or `zed-nightly.exe`)
- **Rust toolchain** (`rustup` with the MSVC toolchain + Visual Studio C++ Build Tools) if building from source

---

## First-Time Setup Guide

Because Zed does not natively support background images, setup takes two quick parts: making Zed's window transparent, and running `zed-backdrop` in your system tray to render the image directly behind it.

### Step 1: Turn On Windows Transparency Effects

Make sure Windows allows translucent window surfaces:

1. Open **Windows Settings → Personalization → Colors**.
2. Toggle **Transparency effects** to **On**.

---

### Step 2: Configure Zed's `settings.json`

Open Zed's settings file using either method:
- Inside Zed, press `Ctrl+Shift+P` and run **`zed: open settings file`**
- Or open `%APPDATA%\Zed\settings.json` directly in any editor

To let `zed-backdrop` show through, you need two things in `settings.json`:
1. `"background.appearance": "transparent"` *(use `"transparent"` rather than `"blurred"`—Windows 11 Mica blur samples your desktop wallpaper and ignores windows behind Zed; use `zed-backdrop`'s tray menu if you want blur)*.
2. **8-digit hex colors (`#RRGGBBAA`)** where the last two hex digits set opacity. Set your root `"background"` to a low opacity (e.g. `40` ≈ 25%) and inner surfaces (`editor.background`, `panel.background`, etc.) to `#00000000` so layers don't double-darken. Dropdowns (`elevated_surface.background`) are intentionally left untouched so menus and the command palette stay solid and readable.

#### Option A: Override specific theme(s) (`theme_overrides`)

Replace `"One Dark"` (or `"Gruvbox Dark"`) below with the exact theme name shown in your `"theme"` setting:

```json
{
  "theme": {
    "mode": "system",
    "light": "Gruvbox Light",
    "dark": "Gruvbox Dark"
  },
  "theme_overrides": {
    "Gruvbox Dark": {
      "background.appearance": "transparent",
      "background": "#28282840",
      "surface.background": "#00000000",
      "editor.background": "#00000000",
      "editor.gutter.background": "#00000000",
      "panel.background": "#00000000",
      "terminal.background": "#00000000",
      "tab_bar.background": "#00000000",
      "tab.inactive_background": "#00000000",
      "tab.active_background": "#28282840",
      "toolbar.background": "#00000000",
      "title_bar.background": "#00000000",
      "status_bar.background": "#00000000"
    }
  }
}
```

#### Option B: Apply to every theme (`experimental.theme_overrides`)

If you switch themes often and want transparency to apply to all of them automatically:

```json
{
  "experimental.theme_overrides": {
    "background.appearance": "transparent",
    "background": "#1e1e2e40",
    "surface.background": "#00000000",
    "editor.background": "#00000000",
    "editor.gutter.background": "#00000000",
    "panel.background": "#00000000",
    "terminal.background": "#00000000",
    "tab_bar.background": "#00000000",
    "tab.inactive_background": "#00000000",
    "tab.active_background": "#1e1e2e40",
    "toolbar.background": "#00000000",
    "title_bar.background": "#00000000",
    "status_bar.background": "#00000000"
  }
}
```

#### Hex Opacity Cheat Sheet (last 2 digits of `#RRGGBBAA`)

| Hex | Opacity | Effect |
|---|---|---|
| `00` | 0% | Fully transparent (control dimming via `zed-backdrop`'s tray menu) |
| `26` | ~15% | Very light theme tint |
| `40` | ~25% | Balanced tint (recommended starting point) |
| `66` | ~40% | Medium tint |
| `80` | ~50% | Half opaque |
| `b3` | ~70% | Strong tint, subtle background image |
| `ff` | 100% | Solid (no transparency) |

> **Important:** After saving `settings.json`, **fully close and reopen Zed** so Windows recreates the window with transparency enabled.

---

### Step 3: Build & Run `zed-backdrop`

Build the **release** binary (recommended—runs silently in the system tray with full GPU/compiler optimizations):

```powershell
cargo build --release
.\target\release\zed-backdrop.exe
```

*(For development with terminal logs visible, you can run `cargo run` instead, though the release binary is faster and hides the console window.)*

---

### Step 4: Choose Your Background Image

1. Find the **Zed Backdrop** icon in your Windows system tray (near the clock; check the `^` overflow arrow if hidden).
2. **Double-click** the tray icon—or right-click it and choose **Choose Background Image...**
3. Pick any `PNG`, `JPEG`, `WebP`, `BMP`, or `GIF` file.
4. Right-click the tray icon anytime to adjust **Fit Mode**, **Image Visibility** (dimming for code readability), and **Blur**.

### Optional: Launch Automatically at Windows Startup

1. Press `Win+R`, type `shell:startup`, and press Enter.
2. Create a shortcut to `target\release\zed-backdrop.exe` inside that Startup folder.

---

## System Tray Controls

Right-click the **Zed Backdrop** tray icon:

- **Choose Background Image...** — Opens the native Windows file picker (`PNG`, `JPEG`, `WebP`, `BMP`, `GIF`)
- **Clear Image (Solid Color)** — Reverts to solid `background_color`
- **Enabled** — Pause/resume backdrops without closing the app
- **Fit Mode** — `Cover`, `Contain`, `Fill`, `Center`
- **Image Visibility** — `15%`, `25%`, `40%`, `60%`, `80%`, `100%`
- **Blur** — `Off`, `Light (4px)`, `Medium (10px)`, `Heavy (20px)`
- **Open Config File / Reload Config** — Edit and hot-reload `%APPDATA%\zed-backdrop\config.json`
- **Exit** — Closes the tray app and removes all backdrop overlays

---

## CLI Options

```text
zed-backdrop [OPTIONS]

OPTIONS:
    --image <PATH>       Override background image path
    --fit <MODE>         Fit mode: cover | contain | fill | center
    --opacity <0.0-1.0>  Image visibility blended over background color
    --blur <0-40>        Blur radius in pixels
    --target <EXE>       Override target process executable (repeatable, e.g. zed.exe)
    --config <PATH>      Path to JSON config file (default: %APPDATA%\zed-backdrop\config.json)
    -h, --help           Print help message
```

---

## Configuration (`config.json`)

Settings are saved automatically to `%APPDATA%\zed-backdrop\config.json`:

```json
{
  "enabled": true,
  "image_path": "C:\\path\\to\\wallpaper.png",
  "fit_mode": "cover",
  "image_opacity": 0.4,
  "blur_radius": 0,
  "background_color": "#1e1e2e",
  "window_opacity": 1.0,
  "target_processes": [
    "zed.exe",
    "zed-preview.exe",
    "zed-nightly.exe"
  ]
}
```

- `background_color` — Hex tint color behind the image (`image_opacity` blends the image against this color; matching your Zed theme's base color, e.g. `#282828` for Gruvbox Dark, looks seamless).
- `window_opacity` — Overall opacity of the backdrop window itself (`0.05`–`1.0`; keep at `1.0` for best performance).
- `target_processes` — Case-insensitive executable names to track.

---

## How It Works

1. **Event-driven Win32 window tracking (`SetWinEventHook`):** Uses per-PID `EVENT_OBJECT_LOCATIONCHANGE` hooks, inset-cached `GetWindowRect` positioning, animation-proof maximized monitor-work-area clamping, and an 8ms (~120Hz) boost timer during active drag/resize.
2. **Per-window click-through backdrop overlay:** Spawns a borderless, focus-safe (`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT`) window locked directly behind each Zed window's Z-order and visible bounds, matching Windows 11 rounded corners automatically.
3. **Direct2D GPU rendering:** Decodes PNG, JPEG, WebP, BMP, and GIF once, uploads a single premultiplied BGRA texture (`ID2D1Bitmap`) to the GPU, and handles resize, maximize, fit modes (`cover`, `contain`, `fill`, `center`), and opacity blending in hardware (`< 0.3ms` per frame).

---

## Troubleshooting

- **Zed still looks completely solid:** Make sure you fully closed and reopened Zed after editing `settings.json`, that the theme name inside `theme_overrides` matches your active theme (exact spelling/case), and that Windows **Transparency effects** is enabled.
- **I see my desktop wallpaper instead of my chosen image:** Check the system tray icon to confirm `zed-backdrop.exe` is running, **Enabled** is checked, and an image is selected (and that the tray tooltip says `Tracking N window(s)`).
- **Zed is running as Administrator:** Windows UIPI prevents a non-elevated app from syncing Z-order with an elevated window—run Zed normally (not as Administrator), or run `zed-backdrop.exe` at the same privilege level.
- **Image is too bright or makes code hard to read:** Lower **Image Visibility** (e.g. `25%` or `40%`) or turn on **Blur** from the tray menu, or raise the alpha hex suffix on `"background"` in Zed's `settings.json`.
