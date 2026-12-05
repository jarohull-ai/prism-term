<div align="center">

<img src="assets/prism-term.svg" width="96" alt="PRISM Terminal logo" />

# PRISM Terminal

**Native 3D beveled-glass terminal in Rust & Vulkan** — because flat tabs are so 2005 and your GPU deserves more than idling at 2% while you run `git status`.

[![CI](https://img.shields.io/github/actions/workflow/status/jarohull-ai/prism-term/ci.yml?branch=main&style=flat-square&label=CI&logo=githubactions&logoColor=white)](https://github.com/jarohull-ai/prism-term/actions/workflows/ci.yml)
[![Release](https://img.shields.io/badge/Release-v0.4.0-00c896?style=flat-square&logo=github&logoColor=white)](https://github.com/jarohull-ai/prism-term/releases/latest)
[![License](https://img.shields.io/badge/License-MIT-00c896?style=flat-square)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-stable-f97316?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Vulkan](https://img.shields.io/badge/Vulkan-wgpu%200.19-0ea5e9?style=flat-square&logo=vulkan&logoColor=white)](https://wgpu.rs/)
[![Wayland](https://img.shields.io/badge/Wayland-Hyprland-38bdf8?style=flat-square&logo=wayland&logoColor=white)](https://hyprland.org/)

[Demo](#-live-demo) · [Features](#features) · [Quick Start](#quick-start) · [Wiki](https://github.com/jarohull-ai/prism-term/wiki) · [Views](#the-four-views) · [Architecture](#architecture) · [Shortcuts](#shortcuts--gestures) · [Hyprland & Omarchy](#hyprland--omarchy)

</div>

---

**A terminal that actually wakes your GPU up.** Real 3D beveled-glass panels, real PTYs, real Fresnel reflections. No Electron. No WebView. No 2 GB Chromium tab pretending to be a shell. Just **17 MB of native Rust** that makes `htop` feel like you're hacking a starship's warp core.

## 🎬 Live Demo

### Current build — v0.4.0 Personal Glass Profiles

40 seconds of the latest local build — colored terminal output, stronger glass bevels, Orbit 3D, Focus mode, and the shortcuts overlay:

<div align="center">
  <a href="https://github.com/jarohull-ai/prism-term/releases/download/v0.4.0/demo-prism-term-v0.4.0-10mb.mp4">
    <img src="docs/demo-prism-term-v0.4.0-preview.webp" width="840" alt="PRISM Terminal v0.4.0 Personal Glass Profiles Demo" />
  </a>
  <br />
  <sub>Click the preview to watch / download the current <b>1600×854 @ 30 FPS MP4</b> (8.2 MB)</sub>
</div>

### Previous release — v0.3.2

The original 40-second Vulkan glass demo — Orbit 3D carousel rotation, real Fresnel edge glints, and focus snapping:

<div align="center">
  <a href="https://github.com/jarohull-ai/prism-term/releases/download/v0.3.2/demo-prism-term.mp4">
    <img src="docs/demo-preview.webp" width="840" alt="PRISM Terminal 3D Vulkan Glass Live Demo" />
  </a>
  <br />
  <sub>Click the preview above to watch / download the full <b>1920×1024 @ 60 FPS MP4</b> (22 MB)</sub>
</div>

---

## The Four Views

Because sometimes you want a 3D glass orbit, and sometimes you just need to stare down a 400-line Rust compiler error in fullscreen.

| **View** | **Screenshot** | **What You Get** |
|----------|----------------|-----------------|
| **Orbit 3D** (`F1`) | ![Orbit 3D](docs/screenshots/orbit-3d.png) | A floating ring of glass panels orbiting in 3D space. Right-drag (or swipe) to spin with smooth inertia; the active panel snaps dead-center at `0°` for crisp legibility. |
| **Flip 3D** (`F2`) | ![Flip 3D](docs/screenshots/flip-3d.png) | Remember Windows Vista Flip 3D? Same energy, except it runs at 60+ FPS on native Vulkan instead of melting your laptop fan. |
| **Grid Mode** (`F3`) | ![Grid Mode](docs/screenshots/grid-mode.png) | Classic tiled overview — still rendered as chamfered 3D glass slabs with live Fresnel edges, for when you need eyes on logs, builds, and shells at once. |
| **Focus Mode** (`F4`) | ![Focus Mode](docs/screenshots/focus-help.png) | Active panel expands to ~95% viewport with dynamic PTY resize while background panels fade out. Toggle with `F4`, `Alt+Enter`, double-click on the tab bar, or pinch-out. |

---

## What It Is **NOT**

| | PRISM Terminal | Browser-in-a-Trenchcoat Terminal |
|---|---|---|
| **Runtime** | Native Rust + Vulkan (`wgpu`) | Bundles an entire web browser to print ASCII |
| **Binary size** | ~17 MB | *"Hope you have fiber internet"* |
| **Idle panels** | 0 GPU Pass 1 work (dirty-cached by PTY generation) | Quietly reheating your coffee |
| **3D glass** | Real 45° beveled mesh + WGSL Fresnel & Blinn-Phong shader | CSS `backdrop-filter` and a prayer |

---

## Features

| **Subsystem** | **What It Actually Does** |
|---------------|--------------------------|
| **2-Pass Vulkan Glass** | **Pass 1:** offscreen 2D terminal text (`glyphon 0.5` + dirty cache). **Pass 2:** 3D beveled glass slabs with Fresnel grazing reflections, dual specular glints, and Wayland `PreMultiplied` alpha for real Hyprland blur. |
| **Real PTY Engine** | Powered by `alacritty_terminal 0.24` — full scrollback with GPU scrollbar, 24-bit TrueColor ANSI, TUI mouse tracking (vim/htop safe), bracketed paste, clean auto-close on `exit`, and proper `AltGr` UTF-8 (`ą ć ę ł ń ó ś ź ż ä ö ü ß é è ç ñ`). |
| **Daily Driver Tools** | Mouse text selection (LMB drag / double-click word / triple-click line), Wayland clipboard (`wl-copy` / `wl-paste` + MMB primary), scrollback search (`Ctrl+Shift+F`), clickable `Ctrl+Click` URLs (`xdg-open`), drag-and-drop shell-quoted file paths, live Git branch per panel, and Bell/activity dots. |
| **5-Language i18n** | Zero-dependency localization in **English, Polski, Deutsch, Español, Français**. Auto-detects `~/.config/omarchy/language` or `LANG`, and switches live via `[EN]` HUD pill or `Ctrl+Shift+L`. |
| **Native Multi-Touch** | Full `WindowEvent::Touch` state machine: tap HUD/tabs, double-tap tab bar for Focus, horizontal swipe to spin Orbit 3D with inertia, vertical swipe to scroll history, and 2-finger pinch-out/in for Focus ↔ 3D. |
| **Persistent Config** | `~/.config/prism-term/config.toml` remembers your language, font size, glass density, default view, startup panel count, and auto-panel toggle. |
| **Live Omarchy Theme** | Watches `~/.local/state/omarchy/current/theme/colors.toml` and tints edge reflections, active rim glow, selection highlights, and HUD accents live. |

---

## Architecture

*Yes, your terminal now has a 2-pass Vulkan render pipeline with chamfered 3D normals. No, we are not sorry.*

```mermaid
flowchart LR
    PTY["PTY Engine<br/>alacritty_terminal"]
    P1["<b>Pass 1: Offscreen 2D</b><br/>glyphon 0.5 text + selection<br/>dirty-cached per panel"]
    P2["<b>Pass 2: 3D Bevel Glass</b><br/>Fresnel WGSL shader<br/>Depth32Float + HUD"]
    Surface["Wayland PreMultiplied<br/>+ Hyprland Blur"]

    PTY --> P1
    P1 --> P2
    P2 --> Surface
```

1. **PTY (`alacritty_terminal`)**: Spawns your real `$SHELL`, tracks `/proc/<pid>/cwd` and `.git/HEAD`, and increments a lock-free atomic `generation()` counter on output.
2. **Pass 1 (Offscreen 2D)**: Renders tab bar, ANSI cells, selection, search matches, scrollbar, and `glyphon` text into a per-panel RGBA8 texture — skipped completely when a panel is idle.
3. **Pass 2 (3D Glass Scene)**: Maps each panel texture onto a procedural watertight 45° beveled slab mesh. `bevel_glass.wgsl` handles Fresnel edge sheen, dual specular glints, and active-panel rim glow while snapping the active panel to `0°`.
4. **Compositing**: Transparent Wayland `PreMultiplied` surface lets Hyprland blur whatever chaos is on your desktop behind the glass.

---

## Quick Start

### Dependencies (Linux / Wayland)
- Vulkan-capable GPU driver (Mesa RADV, NVIDIA, Intel ANV)
- `wl-clipboard` (`wl-copy`, `wl-paste`) for Wayland clipboard sync
- `xdg-utils` (`xdg-open`) for `Ctrl+Click` URLs
- Rust toolchain (`stable`), only if you build from source

Pick your poison — all three roads lead to the same glass:

#### 1. Prebuilt Linux x86_64 binary (fastest)

Grab `prism-term-v0.4.0-linux-x86_64.tar.gz` and `SHA256SUMS.txt` from [Releases](https://github.com/jarohull-ai/prism-term/releases/latest):

```bash
sha256sum -c SHA256SUMS.txt
tar xzf prism-term-v0.4.0-linux-x86_64.tar.gz
cd prism-term-v0.4.0-linux-x86_64
./prism-term
```

#### 2. Arch Linux (`packaging/PKGBUILD`)

Builds the tagged release from source and installs it system-wide, including the desktop launcher and icon:

```bash
git clone https://github.com/jarohull-ai/prism-term.git
cd prism-term/packaging
makepkg -si
```

#### 3. Build from source (`./bin/install`)

```bash
git clone https://github.com/jarohull-ai/prism-term.git
cd prism-term

# Builds a fresh release binary, then installs it to ~/.local/bin + desktop launcher (zero sudo required!)
./bin/install

# Or just build and run right away without installing
cargo build --release
./bin/run
```

`./bin/install` always runs `cargo build --release` first, so a `git pull` can never sneak a stale binary onto your `$PATH`. Pass `--no-build` only if you really want to install whatever is already in `target/release/`.

### GPU & CI Note

The 2-pass renderer test (`tests/gpu_pipeline.rs`) compiles both WGSL shaders and asserts non-zero pixels. It prefers a hardware Vulkan GPU and falls back to a software ICD such as Mesa Lavapipe. GitHub CI and Release workflows install `mesa-vulkan-drivers` and run that test (plus `cargo test --lib --bins`) before a release binary is built.

### CLI Flags

```bash
prism-term --single           # Start with 1 panel instead of 3
prism-term --cwd ~/Work       # Start in a specific directory
prism-term --lang pl          # Override UI language (en / pl / de / es / fr)
prism-term --theme <name>     # Launch with a built-in or custom glass theme
```

### Configuration

Edit `~/.config/prism-term/config.toml` (also auto-updated when you switch language live):

```toml
language = "en"                        # en, pl, de, es, fr
font_size = 15.0                       # 10.0 – 28.0 px
glass_density = 0.78                   # 0.45 – 0.98
default_view = "Orbit3D"               # Orbit3D, Flip3D, Grid, Focus
startup_panels = 3                     # 1 – 16
auto_panel_on_project_change = false   # Spawn a new panel when cd'ing into a new Git repo
```

### Sample Themes

Three ready-to-import glass profiles ship in `themes/` — each is plain TOML you can read, tweak, or fork:

| File | Profile | Vibe |
|------|---------|------|
| `themes/dracula.toml` | **Dracula Glass** | Purple-tinted neon on deep charcoal |
| `themes/nord.toml` | **Nord Frost** | Cool arctic blues with a soft glass sheen |
| `themes/catppuccin-mocha.toml` | **Catppuccin Mocha** | Warm pastel mocha with muted accents |

Copy them into your config directory and launch straight into one:

```bash
mkdir -p ~/.config/prism-term/themes
cp themes/*.toml ~/.config/prism-term/themes/
prism-term --theme dracula        # or: nord, catppuccin-mocha
```

Prefer a live preview? Open the `Ctrl+,` Settings Panel and pick or import any profile without restarting.

Full field-by-field reference — `[ui]`, `[ansi]`, `[glass]`, `base = "<preset>"` inheritance, and range clamping — lives in the [Themes & Glass Profiles wiki guide](https://github.com/jarohull-ai/prism-term/wiki/Themes-and-Glass-Profiles).

---

## Shortcuts & Gestures

### View Modes

| **Keys** | **Action** |
|----------|-----------|
| `F1` / `Alt+1` | Orbit 3D carousel |
| `F2` / `Alt+2` | Flip 3D depth stack |
| `F3` / `Alt+3` | Grid mode |
| `F4` / `Alt+Enter` | Toggle Focus mode (fullscreen active panel) |

### Panels & Tabs

| **Keys** | **Action** |
|----------|-----------|
| `Alt+←` / `Alt+→` | Previous / next panel |
| `Ctrl+Shift+N` | New panel (inherits active CWD) |
| `Ctrl+Shift+T` | New tab in active panel |
| `Ctrl+Shift+W` | Close active tab (or panel if last tab) |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab in panel |
| `Ctrl+Shift+A` | Toggle auto-panel on Git repo change |
| `Ctrl+Shift+Q` | Quit cleanly |

### Text, Search & Appearance

| **Keys** | **Action** |
|----------|-----------|
| `Ctrl+Shift+C` / `V` | Copy selection / Bracketed Paste (Wayland clipboard) |
| `Ctrl+Shift+F` | Search scrollback (`Enter` / `Shift+Enter` / `Esc`) |
| `Shift+PgUp` / `PgDn` / `Home` / `End` | Scroll terminal history |
| `Ctrl+Click` | Open URL under cursor (`xdg-open`) |
| `Ctrl+=` / `-` / `0` | Font zoom in / out / reset (auto-resizes PTY) |
| `Ctrl+Shift+[` / `]` | Glass density down / up |
| `Ctrl+,` | Toggle glass Settings Panel |
| `Ctrl+Shift+P` | Cycle glass theme preset |
| `Ctrl+Shift+L` | Cycle UI language (`EN → PL → DE → ES → FR`) |
| `F12` / `Ctrl+Shift+H` | Toggle shortcuts help overlay |

### Mouse & Multi-Touch

| **Gesture** | **Action** |
|-------------|-----------|
| **LMB drag** | Select text in active panel |
| **Double-click** | Select word/URL *(in terminal)* · Toggle Focus *(on tab bar)* |
| **Triple-click** | Select entire line |
| **RMB short click** (`<6 px`) | Glass context menu (Copy, Paste, Search, New Tab/Panel, Focus, Close) |
| **RMB drag** (`>=6 px`) | Rotate 3D carousel (protected when TUI mouse-tracking is active) |
| **MMB click** | Paste Wayland primary selection |
| **Mouse wheel** / `Alt+Wheel` | Scroll history / cycle panels |
| **File Drag & Drop** | Inserts shell-quoted path into active PTY |
| **1-finger swipe** (H / V) | Spin 3D carousel with inertia / scroll history |
| **2-finger pinch** (out / in) | Enter Focus mode / return to 3D view |

---

## Hyprland & Omarchy

PRISM Terminal renders with `decorations = false` and Wayland `PreMultiplied` alpha so the glass panels float cleanly over your desktop blur.

**Omarchy (Lua config — `~/.config/hypr/hyprland.lua`):**
```lua
o.window("^prism-term$", {
  border_size = 0,
  no_shadow = true,
  no_blur = false,
})
```

**Standard Hyprland 0.55+ (Lua config — `~/.config/hypr/hyprland.lua`):**
```lua
hl.window_rule({
  name = "prism-term-glass",
  match = { class = "^prism-term$" },
  border_size = 0,
  no_shadow = true,
  no_blur = false,
})
```

**Standard Hyprland (`hyprland.conf`, hyprlang — deprecated since Hyprland 0.55):**
```ini
windowrule = match:class ^(prism-term)$, border_size 0, no_shadow on, no_blur off
```

After editing, run `hyprctl reload` and then `hyprctl configerrors` to confirm the rules loaded cleanly.

**Live accent color sync** via [Omarchy](https://omarchy.org): PRISM automatically reads `~/.local/state/omarchy/current/theme/colors.toml` and adapts glass rim glow, active tab accents, and HUD highlights whenever you switch themes — zero restarts needed.

---

## License

MIT — do cool stuff with it, just don't blame us if you spend 20 minutes spinning your `cargo test` window in Orbit 3D. See [LICENSE](LICENSE).

---

**Built with:** Rust (`stable`), `winit 0.30`, `wgpu 0.19` (Vulkan), `glyphon 0.5`, `alacritty_terminal 0.24`, `glam 0.28`.

**Tested on:** Hyprland + Wayland on AMD Radeon RX 9060 XT (RADV Vulkan). If your GPU was manufactured after the Obama administration and speaks Vulkan, you're good.
