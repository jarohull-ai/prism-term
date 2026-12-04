# Changelog

All notable changes to this project will be documented in this file.

## [0.3.0] - 2026-12-04

### Added
- Complete 2-pass Vulkan renderer (PanelRenderer + ScenePass)
- 4 render modes: Orbit3D, Flip3D, Grid, Focus
- Frosted beveled-glass visual design with Fresnel specular highlights
- Multi-language HUD support (English, German, Polish)
- Context menus and search bar overlays
- Dynamic help modal overlay (F12 / UI pill)
- Rich text selection, search highlights, URL detection, tab activity indicators
- GPU-accelerated scrollbar rendering
- Full i18n infrastructure
- Comprehensive GPU integration tests

### Changed
- Updated license to MIT (from MIT OR Apache-2.0)
- Enhanced metadata and project description
- Improved repository structure for public release

## [0.2.0] - 2026-11-01

### Added
- Complete 3D layout engine with smooth exponential-damping animations
- ViewMode implementations: Orbit3D, Flip3D, Grid
- RMB drag detection with 6px threshold and modifier overrides
- Snap-to-nearest-panel on release
- Procedural beveled glass slab mesh generation with proper normals
- Full workspace manager with panel/tab lifecycle

## [0.1.0] - 2026-10-15

### Added
- Initial project scaffolding
- PTY engine with Git detection (branch/SHA parsing)
- Terminal snapshot generation with dirty tracking
- Workspace panel and tab manager
- Core math library integration (glam)
- Base project structure and dependencies
