# zed-backdrop

A native Windows companion application written in Rust that renders custom background images directly behind **Zed** editor windows without modifying or forking Zed.

---

## Zed Transparency & Windows Compositor Contract

Because Zed's sandboxed WASM extension API cannot inject background images into its GPUI surface, `zed-backdrop` places a hardware-accelerated, click-through Direct2D backdrop overlay directly behind each Zed window and relies on Windows transparency plus transparent Zed theme overrides.

### 1. Enable Windows Transparency Effects

Make sure Windows allows translucent window surfaces:

1. Open **Windows Settings → Personalization → Colors**.
2. Toggle **Transparency effects** to **On**.

### 2. Configure Zed's `settings.json`

Open Zed's settings file using either method:
- Inside Zed, press `Ctrl+Shift+P` and run **`zed: open settings file`**
- Or open `%APPDATA%\Zed\settings.json` directly in any editor

To let `zed-backdrop` show cleanly through Zed without obscuring menus or showing the Windows desktop wallpaper through Mica blur, configure two things:

1. `"background.appearance": "transparent"` *(use `"transparent"` rather than `"blurred"` — Windows 11 Mica blur samples your desktop wallpaper and ignores windows behind Zed)*.
2. **8-digit hex colors (`#RRGGBBAA`)** where the last two hex digits set opacity. Set your root `"background"` to a low opacity (e.g. `40` ≈ 25%) and inner pane surfaces (`surface.background`, `editor.background`, `editor.gutter.background`, `panel.background`, `terminal.background`, `tab_bar.background`, `tab.inactive_background`, `toolbar.background`, `title_bar.background`, `status_bar.background`) to `#00000000` so layers do not double-darken. Leave `elevated_surface.background` untouched so dropdowns and the command palette stay solid and readable.

#### Option A: Per-theme overrides (`theme_overrides`)

Replace `"Gruvbox Dark"` with the exact theme name shown in your `"theme"` setting:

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

#### Option B: Global overrides (`experimental.theme_overrides`)

To apply transparency across every theme automatically:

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
| `00` | 0% | Fully transparent |
| `26` | ~15% | Very light theme tint |
| `40` | ~25% | Balanced tint (recommended starting point) |
| `66` | ~40% | Medium tint |
| `80` | ~50% | Half opaque |
| `b3` | ~70% | Strong tint, subtle background image |
| `ff` | 100% | Solid (no transparency) |

> **Important:** After saving `settings.json`, **fully close and reopen Zed** so Windows recreates the window with transparency enabled.
