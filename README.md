<div align="center">

<img src="assets/prism-term.svg" width="96" alt="PRISM Terminal logo" />

# PRISM Terminal

**Native 3D beveled-glass terminal in Rust & Vulkan** — because flat tabs are so 2005 and your GPU deserves more than idling at 2% while you run `git status`.

[![CI](https://github.com/jarohull-ai/prism-term/actions/workflows/ci.yml/badge.svg)](https://github.com/jarohull-ai/prism-term/actions/workflows/ci.yml)
[![Release](https://img.shields.io/badge/release-v0.3.0-%2331f7a5)](https://github.com/jarohull-ai/prism-term/releases/tag/v0.3.0)
[![License](https://img.shields.io/badge/license-MIT-%2331f7a5)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.70%2B-%23ff6600)](https://www.rust-lang.org/)
[![Vulkan](https://img.shields.io/badge/vulkan%2F%2Fwgpu-0.19-%234fc3ff)](https://wgpu.rs/)
[![Wayland](https://img.shields.io/badge/wayland%2Fhyprland-native-%234fc3ff)](https://hyprland.org/)

[Gallery](#the-four-views) · [Features](#features) · [Architecture](#architecture) · [Quick Start](#quick-start) · [Shortcuts](#shortcuts--gestures) · [Hyprland & Omarchy](#hyprland--omarchy)

</div>

---

## 🎬 Live Demo

**40-second interactive demo showing:**
- Orbit 3D carousel with real glass reflections
- 3D rotation and panel focus snapping
- Real Vulkan rendering (not CSS fakes)

**[📺 Watch Demo Video](https://github.com/jarohull-ai/prism-term/releases/download/v0.3.1-demo/demo-prism-term.mp4)** (22.1 MB MP4 — plays in browser or download)

> See [Gallery](https://github.com/jarohull-ai/prism-term/wiki/Gallery) in the Wiki for more interactive demos and screenshots.

**A terminal that actually uses your GPU.** Real 3D panels, real PTYs, real glass reflections. No Electron. No WebView. Just 17 MB of native Rust that makes `htop` feel like it belongs in a sci-fi movie.

---

## The Four Views

| **View** | **Screenshot** | **What You Get** |
|----------|----------------|-----------------|
| **Orbit 3D** | ![Orbit](docs/screenshots/orbit-3d.png) | Carousel ring of glass panels orbiting in 3D space. Drag with right-mouse to rotate, active panel snaps to front for razor focus. Inertia coasting on release. |
| **Flip 3D** | ![Flip](docs/screenshots/flip-3d.png) | Windows Flip 3D reimagined in glass. Diagonal depth stack with Alt-Tab-style cycling. Smooth exponential animations between panels. |
| **Grid Mode** | ![Grid](docs/screenshots/grid-mode.png) | Traditional tiled layout—but rendered as 3D glass slabs with Fresnel reflections. Maximize one panel to 95% viewport with pinch-out. |
| **Focus Mode** | ![Focus](docs/screenshots/focus-help.png) | Active panel zooms to fullscreen with help overlay. Inactive panels fade to shadows. For when you're in the zone. Toggle with `Alt+Enter`, `F4`, or double-tap. |

---

## Features

| **Subsystem** | **What It Actually Does** |
|---------------|--------------------------|
| **2-Pass Vulkan Glass** | Pass 1: offscreen 2D terminal text (glyphon + dirty cache). Pass 2: 3D beveled glass slabs with Fresnel shader, specular glints, Wayland PreMultiplied surface for Hyprland blur. |
| **Real PTY Engine** | Full alacritty_terminal 0.24 integration with scrollback, 24-bit ANSI colors, mouse tracking, bracketed paste, AltGr UTF-8 (ą ć ę ł ń ó ś ź ż ä ö ü ß é è ç ñ). |
| **Daily Driver Tools** | URL detection & `xdg-open`, text selection (LMB drag / double-click / triple-click), live Git branch per panel, activity dots, clipboard sync via `wl-copy`/`wl-paste`. |
| **5-Language i18n** | English, Polish, Deutsch, Español, Français. Full keyboard shortcut localization. Cycle with `Ctrl+Shift+L`. |
| **Multi-Touch** | Tap (select), double-tap (toggle focus), horizontal swipe (rotate with inertia), vertical swipe (scroll), pinch (zoom/switch modes). |
| **Persistent Config** | `~/.config/prism-term/config.toml` stores font size (10–28px), glass density (0.45–0.98), language, view mode, auto-panel preference. |
| **Omarchy Integration** | Reads live accent color from `~/.local/state/omarchy/current/theme/colors.toml` for theme-aware glass reflections. |

---

## What It Is **NOT**

- ❌ **Not Electron.** No 2 GB memory footprint. This is 17 MB.
- ❌ **Not a browser.** No CSS mockup pretending to be a terminal. This renders actual PTY output with real Vulkan glass.
- ❌ **Not flat.** Every pixel reflects light. Glass density is adjustable in real-time.
- ❌ **Not locked to one layout.** Four distinct 3D view modes. Rotate freely or snap to grid.

---

## Architecture

```mermaid
flowchart LR
    PTY["PTY<br/>alacritty_terminal"]
    P1["<b>Pass 1: Offscreen 2D</b><br/>glyphon text rendering<br/>+ dirty cache"]
    P2["<b>Pass 2: 3D Bevel Glass</b><br/>Fresnel WGSL shader<br/>Depth32Float<br/>HUD overlay"]
    Surface["Wayland PreMultiplied<br/>+ Hyprland Blur"]
    
    PTY --> P1
    P1 --> P2
    P2 --> Surface
```

**Pipeline detail:**
1. **PTY** (`alacritty_terminal`): Runs real shell, captures grid + scrollback
2. **Pass 1** (offscreen 2D): Render terminal text to `1024×640` RGBA8 texture using glyphon. Only re-render on content change (dirty tracking).
3. **Pass 2** (3D glass): Render beveled slabs with Pass 1 texture mapped to front face. Fresnel WGSL shader applies:
   - Front: transparent glass + vertical sheen + specular highlight
   - Beveled edges: 45° chamfered with dynamic Fresnel grazing reflection + dual Blinn-Phong specular glints
   - Back/rim: dark smoked edge + accent rim glow on active panel
   - Active panel snaps to 0° rotation for razor-sharp legibility at center screen
4. **Wayland surface**: PreMultiplied alpha → Hyprland blur behind glass

---

## Quick Start

```bash
# Build from source
cargo build --release

# Run
./bin/run

# Or install system-wide
./bin/install

# CLI flags
prism-term --single           # Single-panel mode (no multi-panel UI)
prism-term --cwd /path       # Start in specific directory
prism-term --lang de         # Start with German (en/pl/de/es/fr)
```

### Configuration

Edit `~/.config/prism-term/config.toml`:

```toml
language = "en"              # en, pl, de, es, fr
font_size = 15.0             # 10–28px
glass_density = 0.78         # 0.45–0.98
default_view = "Orbit3D"     # Orbit3D, Flip3D, Grid, Focus
auto_panel = false           # Auto-create panels on git repo change
```

---

## Shortcuts & Gestures

### View Modes

| **Keys** | **Action** |
|----------|-----------|
| `F1` | Orbit 3D layout |
| `F2` | Flip 3D layout |
| `F3` | Grid mode |
| `F4` / `Alt+Enter` | Toggle Focus mode |

### Panel & Tab Control

| **Keys** | **Action** |
|----------|-----------|
| `Alt+←` / `→` | Previous / next panel |
| `Ctrl+Shift+N` | New panel |
| `Ctrl+Shift+T` | New tab in active panel |
| `Ctrl+Shift+W` | Close tab |
| `Ctrl+Tab` | Cycle active tab |
| `Ctrl+Shift+Q` | Quit |

### Text & Input

| **Keys** | **Action** |
|----------|-----------|
| `Ctrl+Click` | Open URL under cursor |
| `Ctrl+Shift+C` / `V` | Copy / paste (Wayland clipboard) |
| `Ctrl+Shift+F` | Search terminal history |
| `Ctrl+=` / `-` / `0` | Font zoom in / out / reset |
| `Ctrl+Shift+[` / `]` | Glass density down / up |

### Gestures & HUD

| **Gesture / Keys** | **Action** |
|-------------------|-----------|
| **LMB drag** | Select text |
| **Double-click** | Select word (tab) / Toggle Focus mode (panel) |
| **Triple-click** | Select line |
| **RMB** | Context menu (copy, paste, search, new tab/panel, close) |
| **MMB** | Paste primary selection |
| **Scroll** / `Shift+PgUp/Dn` | Scroll active panel |
| **RMB drag** | Rotate panels (Orbit/Flip mode) |
| **Horizontal swipe** | Rotate with inertia coasting |
| **Vertical swipe** | Scroll active panel |
| **Pinch out** | Switch to Focus mode |
| **Pinch in** | Return to Orbit3D/Flip3D |
| `Ctrl+Shift+L` | Cycle language |
| `F12` / `Ctrl+Shift+H` | Toggle help overlay |
| `Ctrl+Shift+A` | Toggle auto-panel |

---

## Hyprland & Omarchy

PRISM Terminal is built for **Hyprland** with native Wayland integration. The transparent glass benefits from Hyprland's optional background blur:

```lua
-- hyprland.conf
o.window("PRISM Terminal", {
  opacity = 0.95,
  animation = "fade 0.3"
})
```

**Accent color sync** via [Omarchy](https://github.com/jarohull-ai/ASTRA-2.0):

PRISM reads live theme colors from `~/.local/state/omarchy/current/theme/colors.toml` and applies them to glass reflections, HUD pills, and active panel rim glow. No config needed—just run Omarchy.

---

## License

MIT. See [LICENSE](LICENSE).

---

**Built with:** Rust 1.70+, wgpu 0.19 (Vulkan), glyphon 0.5, alacritty_terminal 0.24, wayland-client, smithay-client-toolkit.

**Tested on:** Hyprland + Wayland, AMD RDNA2+, NVIDIA RTX series.
