# Changelog

All notable changes to PRISM Terminal are documented in this file.

## [0.3.2] - 2026-12-05

### Added
- Automated 2-pass Vulkan GPU testing on Mesa Lavapipe in both CI and Release workflows, with accurate `wgpu::DeviceType` hardware vs. software adapter classification
- Git worktree and submodule branch detection (`gitdir:` file indirection) in workspace/PTY path tracking
- Pinned `packaging/PKGBUILD` source tarball checksum workflow and `makepkg` build-artifact `.gitignore` rules

### Changed
- Modularized the codebase by splitting `main.rs`, `scene_pass.rs`, and `panel_pass.rs` into focused submodules with zero behavior change
- Hardened `config.toml` parsing and atomic persistence (`temp` write + rename) against partial writes and malformed inputs

## [0.3.1] - 2026-12-05

### Added
- Automated Linux x86_64 release builds: pushing a `v*` tag runs `.github/workflows/release.yml`, which builds a stripped binary and attaches `prism-term-<tag>-linux-x86_64.tar.gz` and `SHA256SUMS.txt` to the GitHub Release
- Arch Linux packaging in `packaging/PKGBUILD`, which builds from the tagged source tarball and installs the binary, desktop entry, icon, and license system-wide

### Changed
- `bin/install` now always runs `cargo build --release` before installing, so a `git pull` can never leave a stale binary behind (pass `--no-build` to skip the build explicitly)
- README Hyprland section uses current window rule syntax and separates the Omarchy Lua config from standard Hyprland config
- README Quick Start lists prebuilt binaries, Arch Linux packaging, and building from source, and adds a GPU & CI note

## [0.3.0] - 2026-12-04

### Added
- 5-language zero-dependency i18n (`en`, `pl`, `de`, `es`, `fr`) with live switching (`Ctrl+Shift+L` / HUD pill) and Omarchy/system language auto-detection
- Mouse text selection (LMB drag, double-click word/URL, triple-click line), Wayland clipboard (`wl-copy`/`wl-paste` + MMB primary), and Bracketed Paste
- Glass right-click context menu (`<6 px` click) while preserving RMB-drag (`>=6 px`) 3D carousel rotation
- Full PTY scrollback (`MouseWheel`, `Shift+PgUp/PgDn/Home/End`), GPU scrollbar, and scrollback search (`Ctrl+Shift+F`)
- Clickable `Ctrl+Click` URLs (`xdg-open`), drag-and-drop shell-quoted file paths (`DroppedFile`), and Bell/activity dots on inactive tabs & panels
- Native Multi-Touch gesture state machine (`WindowEvent::Touch`: tap, double-tap, inertial horizontal swipe, vertical scrollback swipe, 2-finger pinch Focus ↔ 3D)
- Persistent `~/.config/prism-term/config.toml` and CLI flags (`--single`, `--cwd`, `--lang`)
- User-level Omarchy launcher integration (`assets/prism-term.svg`, `assets/prism-term.desktop`, `bin/install`)

### Fixed
- `AltGr` UTF-8 diacritics handling (no spurious `ESC` prefix on non-ASCII characters)
- Clean auto-closing of exited tabs/panels (`exit` / `Ctrl+D`) and proper child process reaping for `wl-copy` / `xdg-open`
- Unified `CellMetrics` between Pass 1 rendering, PTY grid calculation, and UV-to-cell hit-testing
- Dirty-cache gating to skip `session.snapshot()` on idle panels

## [0.2.0] - 2026-12-04

### Added
- `ViewMode::Focus` (`F4`, `Alt+Enter`, tab-bar double-click) with dynamic Pass 1 texture & PTY resize
- Borderless floating glass window (`decorations = false`) with Hyprland/Omarchy blur support
- Clickable glass bottom HUD pills, live font zoom (`Ctrl+=`/`-`/`0`), and centered `F12` help modal

## [0.1.0] - 2026-12-04

### Added
- Native 2-pass Rust + Vulkan (`wgpu 0.19` + `glyphon 0.5`) beveled-glass terminal renderer
- Real `alacritty_terminal` PTY engine with `/proc/<pid>/cwd` and Git branch detection
- Three animated 3D layouts (`Orbit3D`, `Flip3D`, `Grid`), procedural 45° beveled glass slab mesh, and Fresnel WGSL shader
- Live Omarchy accent color sync (`~/.local/state/omarchy/current/theme/colors.toml`)
