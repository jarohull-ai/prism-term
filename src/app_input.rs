//! Keyboard, mouse (LMB selection/double/triple-click/Ctrl+URL, RMB drag/menu,
//! MMB primary paste, scroll wheel), and `WindowEvent::Touch` gesture handlers
//! for `PrismTerminalApp`.

use crate::input::{key_event_to_vt_bytes, open_url_detached};
use crate::PrismTerminalApp;
use log::info;
use prism_term::panel_pass::{PANEL_TEX_HEIGHT, PANEL_TEX_WIDTH, TAB_BAR_HEIGHT};
use prism_term::scene_pass::{HUD_BAR_HEIGHT, HUD_BOTTOM_MARGIN};
use prism_term::{
    is_point_in_settings_panel, pick_context_menu_index, pick_context_menu_item,
    pick_hud_button_in_viewport, pick_settings_action, pick_settings_slider_drag,
    pick_tab_index_for_size, select_line_at, select_word_at, settings_panel_rect, tr, url_at_cell,
    uv_to_cell, ContextMenuView, GridPoint, TextKey, TextSelection, TouchGesture, ViewMode,
};
use std::time::Instant;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, Touch, TouchPhase};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, KeyCode, PhysicalKey};

struct TabBarHitInfo {
    tex_w: u32,
    tex_h: u32,
    label: String,
    branch: Option<String>,
    tab_count: usize,
}

impl PrismTerminalApp {
    pub(crate) fn on_keyboard_event(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }

        let ctrl = self.mods.control_key();
        let shift = self.mods.shift_key();
        let alt = self.mods.alt_key();

        // Intercept keyboard input while glass search bar is open
        if self.search_open {
            if ctrl && !alt && matches!(event.physical_key, PhysicalKey::Code(KeyCode::Comma)) {
                self.close_search();
                self.toggle_settings();
                return;
            }
            self.on_search_keyboard_event(event, ctrl, alt, shift);
            return;
        }

        // Ctrl+, toggles Personal Glass Profiles settings panel
        if ctrl
            && !alt
            && (matches!(event.physical_key, PhysicalKey::Code(KeyCode::Comma))
                || matches!(&event.logical_key, Key::Character(s) if s.as_str() == ","))
        {
            self.toggle_settings();
            return;
        }

        // Close context menu on Escape
        if self.context_menu.is_some()
            && matches!(event.physical_key, PhysicalKey::Code(KeyCode::Escape))
        {
            self.context_menu = None;
            self.needs_redraw = true;
            return;
        }

        // Close settings panel on Escape
        if self.show_settings && matches!(event.physical_key, PhysicalKey::Code(KeyCode::Escape)) {
            self.close_settings();
            return;
        }

        match event.physical_key {
            PhysicalKey::Code(KeyCode::F1) => {
                self.set_view_mode(ViewMode::Orbit3D);
                return;
            }
            PhysicalKey::Code(KeyCode::F2) => {
                self.set_view_mode(ViewMode::Flip3D);
                return;
            }
            PhysicalKey::Code(KeyCode::F3) => {
                self.set_view_mode(ViewMode::Grid);
                return;
            }
            PhysicalKey::Code(KeyCode::F4) => {
                self.toggle_focus_mode();
                return;
            }
            PhysicalKey::Code(KeyCode::F12) => {
                self.show_help = !self.show_help;
                if self.show_help {
                    self.show_settings = false;
                    self.dragging_settings_slider = false;
                }
                self.needs_redraw = true;
                return;
            }
            PhysicalKey::Code(KeyCode::KeyH) if ctrl && shift => {
                self.show_help = !self.show_help;
                if self.show_help {
                    self.show_settings = false;
                    self.dragging_settings_slider = false;
                }
                self.needs_redraw = true;
                return;
            }
            PhysicalKey::Code(KeyCode::Escape) if self.show_help => {
                self.show_help = false;
                self.needs_redraw = true;
                return;
            }
            PhysicalKey::Code(KeyCode::Digit1) if alt => {
                self.set_view_mode(ViewMode::Orbit3D);
                return;
            }
            PhysicalKey::Code(KeyCode::Digit2) if alt => {
                self.set_view_mode(ViewMode::Flip3D);
                return;
            }
            PhysicalKey::Code(KeyCode::Digit3) if alt => {
                self.set_view_mode(ViewMode::Grid);
                return;
            }
            PhysicalKey::Code(KeyCode::Enter) if alt => {
                self.toggle_focus_mode();
                return;
            }
            PhysicalKey::Code(KeyCode::ArrowLeft) if alt => {
                self.workspace.cycle_panel(-1);
                self.layout_engine
                    .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
                self.clear_panel_interactive_state();
                self.needs_redraw = true;
                return;
            }
            PhysicalKey::Code(KeyCode::ArrowRight) if alt => {
                self.workspace.cycle_panel(1);
                self.layout_engine
                    .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
                self.clear_panel_interactive_state();
                self.needs_redraw = true;
                return;
            }
            PhysicalKey::Code(KeyCode::PageUp) if shift => {
                let page_rows = self.active_panel_rows().max(6) as i32;
                if let Some(session) = self.active_session() {
                    if session.in_alt_screen() {
                        let _ = session.write_bytes(b"\x1b[5;2~");
                    } else {
                        session.scroll_display(page_rows);
                    }
                    self.needs_redraw = true;
                }
                return;
            }
            PhysicalKey::Code(KeyCode::PageDown) if shift => {
                let page_rows = self.active_panel_rows().max(6) as i32;
                if let Some(session) = self.active_session() {
                    if session.in_alt_screen() {
                        let _ = session.write_bytes(b"\x1b[6;2~");
                    } else {
                        session.scroll_display(-page_rows);
                    }
                    self.needs_redraw = true;
                }
                return;
            }
            PhysicalKey::Code(KeyCode::Home) if shift => {
                if let Some(session) = self.active_session() {
                    session.scroll_to_top();
                    self.needs_redraw = true;
                }
                return;
            }
            PhysicalKey::Code(KeyCode::End) if shift => {
                if let Some(session) = self.active_session() {
                    session.scroll_to_bottom();
                    self.needs_redraw = true;
                }
                return;
            }
            PhysicalKey::Code(KeyCode::KeyN) if ctrl && shift => {
                self.create_new_panel_from_active_cwd();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyT) if ctrl && shift => {
                self.create_new_tab_in_active_panel();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyW) if ctrl && shift => {
                self.close_active_tab_or_panel(event_loop);
                return;
            }
            PhysicalKey::Code(KeyCode::KeyQ) if ctrl && shift => {
                info!("Exiting PRISM Terminal");
                event_loop.exit();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyF) if ctrl && shift => {
                self.open_search();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyL) if ctrl && shift => {
                self.cycle_language();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyP) if ctrl && shift => {
                self.cycle_theme();
                return;
            }
            PhysicalKey::Code(KeyCode::Tab) if ctrl => {
                self.cycle_active_tab(shift);
                return;
            }
            PhysicalKey::Code(KeyCode::BracketLeft) if ctrl && shift => {
                self.adjust_glass_density(-0.05);
                return;
            }
            PhysicalKey::Code(KeyCode::BracketRight) if ctrl && shift => {
                self.adjust_glass_density(0.05);
                return;
            }
            PhysicalKey::Code(KeyCode::KeyA) if ctrl && shift => {
                self.toggle_auto_panel_on_project_change();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyC) if ctrl && shift => {
                self.handle_copy_to_clipboard();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyV) if ctrl && shift => {
                self.handle_paste_from_clipboard(false);
                return;
            }
            PhysicalKey::Code(KeyCode::Equal) | PhysicalKey::Code(KeyCode::NumpadAdd) if ctrl => {
                self.adjust_font_size(1.5);
                return;
            }
            PhysicalKey::Code(KeyCode::Minus) | PhysicalKey::Code(KeyCode::NumpadSubtract)
                if ctrl =>
            {
                self.adjust_font_size(-1.5);
                return;
            }
            PhysicalKey::Code(KeyCode::Digit0) if ctrl => {
                self.reset_font_size();
                return;
            }
            _ => {}
        }

        if self.show_settings {
            return;
        }

        // Forward VT/ANSI/UTF-8 bytes to active PTY
        if let Some(bytes) = key_event_to_vt_bytes(event, ctrl, alt, shift) {
            self.selection = None;
            self.write_to_active_pty(&bytes);
            self.needs_redraw = true;
        }
    }

    fn on_search_keyboard_event(&mut self, event: &KeyEvent, ctrl: bool, alt: bool, shift: bool) {
        match event.physical_key {
            PhysicalKey::Code(KeyCode::Escape) => {
                self.close_search();
            }
            PhysicalKey::Code(KeyCode::Enter) | PhysicalKey::Code(KeyCode::NumpadEnter) => {
                self.step_search_match(shift);
            }
            PhysicalKey::Code(KeyCode::Backspace) => {
                self.search_query.pop();
                self.recompute_search();
            }
            PhysicalKey::Code(KeyCode::KeyF) if ctrl && shift => {
                self.close_search();
            }
            _ => {
                if !ctrl && !alt {
                    if let Some(ref text) = event.text {
                        let filtered: String = text.chars().filter(|c| !c.is_control()).collect();
                        if !filtered.is_empty() {
                            self.search_query.push_str(&filtered);
                            self.recompute_search();
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn active_panel_cell_at_uv(&mut self, u: f32, v: f32) -> Option<GridPoint> {
        let active_idx = self.workspace.active_panel;
        let panel_id = self.workspace.panels.get(active_idx)?.id;
        let (tex_w, tex_h, metrics) = {
            let gpu = self.gpu.as_mut()?;
            let (tw, th) = gpu
                .panel_caches
                .get(&panel_id)
                .map(|c| c.size())
                .unwrap_or((PANEL_TEX_WIDTH, PANEL_TEX_HEIGHT));
            let metrics = gpu.panel_renderer.cell_metrics_for(
                self.font_size,
                self.font_family.as_deref(),
                self.line_height,
            );
            (tw, th, metrics)
        };

        let px = u * tex_w as f32;
        let py = v * tex_h as f32;
        if py < metrics.tab_bar_h + metrics.pad_y {
            return None;
        }
        let (cols, rows) = if let Some(Some(ref snap)) = self.cached_snapshots.get(active_idx) {
            let r = snap.lines.len();
            let c = snap.lines.first().map(|l| l.len()).unwrap_or(0);
            if r > 0 && c > 0 {
                (c, r)
            } else {
                let (gc, gr) = metrics.grid_size(tex_w, tex_h);
                (gc as usize, gr as usize)
            }
        } else {
            let (gc, gr) = metrics.grid_size(tex_w, tex_h);
            (gc as usize, gr as usize)
        };

        uv_to_cell(px, py, tex_w, tex_h, metrics, cols, rows)
    }

    pub(crate) fn viewport_dimensions(&self) -> (u32, u32) {
        self.gpu
            .as_ref()
            .map(|gpu| (gpu.config.width, gpu.config.height))
            .unwrap_or((1280, 720))
    }

    fn try_consume_overlay_pointer(
        &mut self,
        pos: (f32, f32),
        allow_slider_drag: bool,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        let (vw, vh) = self.viewport_dimensions();

        // 1. Context menu item if open (else close menu)
        if let Some(menu) = self.context_menu.take() {
            let action = pick_context_menu_item(&menu, vw, vh, self.lang, pos.0, pos.1);
            self.needs_redraw = true;
            if let Some(act) = action {
                self.handle_context_menu_action(act, event_loop);
            }
            return true;
        }

        // 2. HUD button
        if let Some(action) = pick_hud_button_in_viewport(vw, vh, self.lang, pos.0, pos.1) {
            self.handle_hud_action(action);
            return true;
        }

        // 3. Settings panel controls or outside click
        if self.show_settings {
            if !is_point_in_settings_panel(vw, vh, pos.0, pos.1) {
                self.close_settings();
                return true;
            }
            let (px, _, pw, _) = settings_panel_rect(vw, vh);
            let inner_w = (pw - 36.0).max(200.0);
            let label_w = (inner_w * 0.30).clamp(130.0, 196.0);
            let track_start_x = px + 18.0 + label_w + 40.0;
            let track_end_x = (px + pw - 18.0 - 94.0).max(track_start_x + 80.0);
            let (action, hit_slider_track) = {
                let view = self.settings_panel_view();
                let act = pick_settings_action(&view, vw, vh, pos.0, pos.1);
                let on_track = allow_slider_drag
                    && pos.0 >= track_start_x
                    && pos.0 <= track_end_x
                    && pick_settings_slider_drag(&view, vw, vh, pos.0, pos.1).is_some();
                (act, on_track)
            };
            self.dragging_settings_slider = hit_slider_track;
            if let Some(act) = action {
                self.apply_settings_action(act);
            }
            return true;
        }

        // 4. Help modal outside click
        if self.show_help {
            let inside_modal = self.gpu.as_ref().is_some_and(|gpu| {
                gpu.scene_pass
                    .is_point_in_help_modal(self.lang, pos.0, pos.1)
            });
            if !inside_modal {
                self.show_help = false;
                self.needs_redraw = true;
            }
            return true;
        }

        false
    }

    fn panel_tab_bar_hit_info(&self, panel_idx: usize) -> Option<TabBarHitInfo> {
        let panel = self.workspace.panels.get(panel_idx)?;
        let (tex_w, tex_h) = self
            .gpu
            .as_ref()
            .and_then(|gpu| gpu.panel_caches.get(&panel.id))
            .map(|c| c.size())
            .unwrap_or((PANEL_TEX_WIDTH, PANEL_TEX_HEIGHT));
        Some(TabBarHitInfo {
            tex_w,
            tex_h,
            label: panel.display_label.clone(),
            branch: panel.git_branch.clone(),
            tab_count: panel.tabs.len(),
        })
    }

    fn handle_tab_bar_click(&mut self, uv: (f32, f32), info: &TabBarHitInfo, is_double: bool) {
        if is_double {
            self.toggle_focus_mode();
        } else if let Some(tab_idx) = pick_tab_index_for_size(
            uv,
            &info.label,
            info.branch.as_deref(),
            info.tab_count,
            info.tex_w,
            info.tex_h,
        ) {
            let _ = self.workspace.select_tab(tab_idx);
            self.workspace.clear_active_tab_activity();
            self.clear_panel_interactive_state();
            self.needs_redraw = true;
        }
    }

    fn pick_panel_uv_at(&self, pos: (f32, f32)) -> Option<(usize, f32, f32)> {
        self.gpu.as_ref().and_then(|gpu| {
            gpu.scene_pass.pick_panel_uv(
                pos.0,
                pos.1,
                &self.layout_engine.transforms,
                self.view_mode,
            )
        })
    }

    pub(crate) fn handle_tap_at(
        &mut self,
        pos: (f32, f32),
        is_double: bool,
        event_loop: &ActiveEventLoop,
    ) {
        if self.try_consume_overlay_pointer(pos, false, event_loop) {
            return;
        }

        if let Some((panel_idx, u, v)) = self.pick_panel_uv_at(pos) {
            if panel_idx == self.workspace.active_panel {
                let Some(info) = self.panel_tab_bar_hit_info(panel_idx) else {
                    return;
                };
                if v * info.tex_h as f32 <= TAB_BAR_HEIGHT {
                    self.handle_tab_bar_click((u, v), &info, is_double);
                }
            } else if self.workspace.select_panel(panel_idx).is_ok() {
                self.workspace.clear_active_tab_activity();
                self.layout_engine
                    .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
                self.clear_panel_interactive_state();
                self.needs_redraw = true;
            }
        }
    }

    pub(crate) fn on_mouse_button(
        &mut self,
        button: MouseButton,
        state: ElementState,
        event_loop: &ActiveEventLoop,
    ) {
        let pos = self.cursor_pos;
        let now = Instant::now();
        match button {
            MouseButton::Middle if state == ElementState::Pressed => {
                if !self.show_settings {
                    self.context_menu = None;
                    self.handle_paste_from_clipboard(true);
                }
            }
            MouseButton::Right => {
                if !self.show_settings {
                    self.on_right_mouse_button(pos, state);
                }
            }
            MouseButton::Left if state == ElementState::Pressed => {
                self.on_left_mouse_press(pos, now, event_loop);
            }
            MouseButton::Left if state == ElementState::Released => {
                if self.dragging_settings_slider {
                    self.dragging_settings_slider = false;
                    self.save_config();
                    self.needs_redraw = true;
                }
                if self.lmb_dragging_selection {
                    self.lmb_dragging_selection = false;
                    if let Some(ref mut sel) = self.selection {
                        sel.dragging = false;
                        if sel.anchor == sel.head {
                            self.selection = None;
                        }
                    }
                    self.needs_redraw = true;
                }
            }
            _ => {}
        }
    }

    fn on_right_mouse_button(&mut self, pos: (f32, f32), state: ElementState) {
        if state == ElementState::Pressed {
            self.rmb_pressed = true;
            self.rmb_press_pos = Some(pos);
            self.context_menu = None;
            let on_chrome = self.is_cursor_on_chrome_or_outside(pos);
            let modifier_override = self.mods.alt_key() || self.mods.super_key();
            self.layout_engine.on_rmb_press_with_state(
                pos,
                self.mouse_tracking,
                modifier_override,
                on_chrome,
            );
        } else {
            self.rmb_pressed = false;
            let was_dragging = self.layout_engine.is_rmb_dragging();
            let short_click = self
                .rmb_press_pos
                .take()
                .is_some_and(|start| (pos.0 - start.0).hypot(pos.1 - start.1) < 6.0);
            if let Some(new_panel) = self
                .layout_engine
                .on_rmb_release(self.workspace.panels.len(), self.workspace.active_panel)
            {
                let _ = self.workspace.select_panel(new_panel);
                self.workspace.clear_active_tab_activity();
                self.clear_panel_interactive_state();
            }
            if !was_dragging && short_click {
                let on_chrome = self.is_cursor_on_chrome_or_outside(pos);
                let modifier_override = self.mods.alt_key() || self.mods.super_key();
                if !self.mouse_tracking || modifier_override || on_chrome {
                    self.context_menu = Some(ContextMenuView {
                        x: pos.0,
                        y: pos.1,
                        hovered_idx: None,
                    });
                }
            }
            self.needs_redraw = true;
        }
    }

    fn on_left_mouse_press(&mut self, pos: (f32, f32), now: Instant, event_loop: &ActiveEventLoop) {
        if self.try_consume_overlay_pointer(pos, true, event_loop) {
            return;
        }

        let Some((panel_idx, u, v)) = self.pick_panel_uv_at(pos) else {
            self.selection = None;
            self.needs_redraw = true;
            return;
        };

        // Multi-click detection (<350ms, <8px)
        let is_consecutive = if let Some((last_x, last_y, last_time)) = self.last_lmb_click {
            let dt = now.duration_since(last_time).as_millis();
            dt < 350 && (pos.0 - last_x).abs() < 8.0 && (pos.1 - last_y).abs() < 8.0
        } else {
            false
        };
        self.lmb_click_count = if is_consecutive {
            (self.lmb_click_count % 3) + 1
        } else {
            1
        };
        self.last_lmb_click = Some((pos.0, pos.1, now));

        if panel_idx == self.workspace.active_panel {
            let Some(info) = self.panel_tab_bar_hit_info(panel_idx) else {
                return;
            };
            if v * info.tex_h as f32 <= TAB_BAR_HEIGHT {
                self.handle_tab_bar_click((u, v), &info, self.lmb_click_count >= 2);
            } else if let Some(cell) = self.active_panel_cell_at_uv(u, v) {
                let lines = self.ensure_active_snapshot_lines().unwrap_or_default();
                if self.mods.control_key() {
                    if let Some((url, _, _)) = url_at_cell(&lines, cell) {
                        open_url_detached(url);
                        self.show_toast(tr(self.lang, TextKey::ToastUrlOpened));
                        return;
                    }
                }
                match self.lmb_click_count {
                    1 => {
                        self.selection = Some(TextSelection::new(cell, cell, true));
                        self.lmb_dragging_selection = true;
                    }
                    2 => {
                        self.selection = select_word_at(&lines, cell);
                        self.lmb_dragging_selection = false;
                    }
                    _ => {
                        self.selection = select_line_at(&lines, cell.row);
                        self.lmb_dragging_selection = false;
                    }
                }
                self.needs_redraw = true;
            }
        } else if self.workspace.select_panel(panel_idx).is_ok() {
            self.workspace.clear_active_tab_activity();
            self.layout_engine
                .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
            self.clear_panel_interactive_state();
            self.needs_redraw = true;
        }
    }

    pub(crate) fn is_cursor_on_chrome_or_outside(&self, pos: (f32, f32)) -> bool {
        let Some(gpu) = self.gpu.as_ref() else {
            return true;
        };
        let vh = gpu.config.height as f32;
        if pos.1 >= vh - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN {
            return true;
        }
        let hit = gpu.scene_pass.pick_panel_uv(
            pos.0,
            pos.1,
            &self.layout_engine.transforms,
            self.view_mode,
        );
        match hit {
            None => true,
            Some((panel_idx, _u, v)) => {
                if panel_idx != self.workspace.active_panel {
                    return true;
                }
                let tex_h = self
                    .workspace
                    .panels
                    .get(panel_idx)
                    .and_then(|p| gpu.panel_caches.get(&p.id))
                    .map(|c| c.size().1)
                    .unwrap_or(PANEL_TEX_HEIGHT);
                (v * tex_h as f32) <= TAB_BAR_HEIGHT
            }
        }
    }

    pub(crate) fn on_mouse_move(&mut self, position: (f32, f32)) {
        self.cursor_pos = position;

        // Live slider dragging & hover highlights inside the Personal Glass Profiles settings panel
        if self.show_settings {
            if self.dragging_settings_slider {
                let (vw, vh) = self.viewport_dimensions();
                let drag_action = {
                    let view = self.settings_panel_view();
                    pick_settings_slider_drag(&view, vw, vh, position.0, position.1)
                };
                if let Some(act) = drag_action {
                    self.apply_settings_action(act);
                }
            } else {
                self.needs_redraw = true;
            }
            return;
        }

        // Update hovered item in glass context menu
        if let Some(ref mut menu) = self.context_menu {
            if let Some(gpu) = self.gpu.as_ref() {
                let new_hover = pick_context_menu_index(
                    menu,
                    gpu.config.width,
                    gpu.config.height,
                    self.lang,
                    position.0,
                    position.1,
                );
                if menu.hovered_idx != new_hover {
                    menu.hovered_idx = new_hover;
                    self.needs_redraw = true;
                }
            }
        }

        if self.rmb_pressed {
            self.layout_engine.on_rmb_drag(
                position,
                self.workspace.panels.len(),
                self.workspace.active_panel,
            );
            self.needs_redraw = true;
        }

        if self.lmb_dragging_selection {
            if let Some((panel_idx, u, v)) = self.pick_panel_uv_at(position) {
                if panel_idx == self.workspace.active_panel {
                    if let Some(cell) = self.active_panel_cell_at_uv(u, v) {
                        if let Some(ref mut sel) = self.selection {
                            if sel.head != cell {
                                sel.head = cell;
                                self.needs_redraw = true;
                            }
                        }
                    }
                }
            }
            return;
        }

        // Update hovered URL underline when Ctrl is held over active panel
        if self.mods.control_key() && self.context_menu.is_none() && !self.show_help {
            let mut next_hover = None;
            if let Some((panel_idx, u, v)) = self.pick_panel_uv_at(position) {
                if panel_idx == self.workspace.active_panel {
                    if let Some(cell) = self.active_panel_cell_at_uv(u, v) {
                        if let Some(lines) = self.ensure_active_snapshot_lines() {
                            if let Some((_, s_col, e_col)) = url_at_cell(&lines, cell) {
                                next_hover = Some((cell.row, s_col, e_col));
                            }
                        }
                    }
                }
            }
            if self.hovered_url != next_hover {
                self.hovered_url = next_hover;
                self.needs_redraw = true;
            }
        } else if self.hovered_url.is_some() {
            self.hovered_url = None;
            self.needs_redraw = true;
        }
    }

    pub(crate) fn on_scroll(&mut self, delta: MouseScrollDelta) {
        if self.show_settings {
            return;
        }
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => (p.y as f32) / 18.0,
        };
        if dy.abs() < 0.01 {
            return;
        }

        let pos = self.cursor_pos;
        let picked = self.pick_panel_uv_at(pos);
        let on_active_panel = picked.is_some_and(|(idx, _, _)| idx == self.workspace.active_panel);

        let should_cycle =
            self.mods.alt_key() || (!on_active_panel && self.view_mode != ViewMode::Focus);

        if should_cycle {
            let step = if dy > 0.0 { -1 } else { 1 };
            self.workspace.cycle_panel(step);
            self.workspace.clear_active_tab_activity();
            self.layout_engine
                .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
            self.clear_panel_interactive_state();
            self.needs_redraw = true;
            return;
        }

        let cell = if on_active_panel {
            picked
                .and_then(|(_, u, v)| self.active_panel_cell_at_uv(u, v))
                .map(|pt| (pt.col as u16, pt.row as u16))
        } else {
            None
        };
        let shift = self.mods.shift_key();
        let alt = self.mods.alt_key();
        let ctrl = self.mods.control_key();
        if let Some(session) = self.active_session() {
            let wheel_steps = dy.abs().round().clamp(1.0, 5.0) as usize;
            let mut lines = (dy * 3.0).round() as i32;
            if lines == 0 {
                lines = if dy > 0.0 { 1 } else { -1 };
            }
            session.handle_scroll(lines, wheel_steps, cell, shift, alt, ctrl);
            self.needs_redraw = true;
        }
    }

    pub(crate) fn on_touch(&mut self, touch: Touch, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let x = touch.location.x as f32;
        let y = touch.location.y as f32;

        let gestures = match touch.phase {
            TouchPhase::Started => {
                self.last_touch_swipe_dx = 0.0;
                self.flip_swipe_accum = 0.0;
                self.orbit_inertia.stop();
                self.touch_manager.on_touch_start(touch.id, x, y, now);
                Vec::new()
            }
            TouchPhase::Moved => self.touch_manager.on_touch_move(touch.id, x, y, now),
            TouchPhase::Ended => self.touch_manager.on_touch_end(touch.id, x, y, now),
            TouchPhase::Cancelled => {
                self.touch_manager.on_touch_cancel(touch.id);
                self.last_touch_swipe_dx = 0.0;
                self.flip_swipe_accum = 0.0;
                Vec::new()
            }
        };

        for gesture in gestures {
            match gesture {
                TouchGesture::Tap { x, y } => {
                    self.handle_tap_at((x, y), false, event_loop);
                }
                TouchGesture::DoubleTap { x, y } => {
                    self.handle_tap_at((x, y), true, event_loop);
                }
                TouchGesture::HorizontalSwipe { dx, velocity_x: _ } => {
                    let delta_x = dx - self.last_touch_swipe_dx;
                    self.last_touch_swipe_dx = dx;
                    match self.view_mode {
                        ViewMode::Orbit3D => {
                            self.layout_engine.orbit_offset_rad += delta_x * 0.0065;
                            self.layout_engine.update_targets(
                                self.workspace.panels.len(),
                                self.workspace.active_panel,
                            );
                            self.needs_redraw = true;
                        }
                        ViewMode::Flip3D => {
                            self.flip_swipe_accum += delta_x;
                            if self.flip_swipe_accum.abs() >= 90.0 {
                                let step = if self.flip_swipe_accum > 0.0 { -1 } else { 1 };
                                self.flip_swipe_accum = 0.0;
                                self.workspace.cycle_panel(step);
                                self.workspace.clear_active_tab_activity();
                                self.layout_engine.update_targets(
                                    self.workspace.panels.len(),
                                    self.workspace.active_panel,
                                );
                                self.clear_panel_interactive_state();
                                self.needs_redraw = true;
                            }
                        }
                        _ => {}
                    }
                }
                TouchGesture::HorizontalSwipeEnd { velocity_x } => {
                    self.last_touch_swipe_dx = 0.0;
                    self.flip_swipe_accum = 0.0;
                    match self.view_mode {
                        ViewMode::Orbit3D => {
                            if self.reduced_motion {
                                self.orbit_inertia.stop();
                                self.snap_orbit_to_nearest_panel();
                            } else {
                                let initial_vel = (velocity_x * 0.00035).clamp(-0.28, 0.28);
                                if initial_vel.abs() > 0.015 {
                                    self.orbit_inertia.kick(initial_vel);
                                } else {
                                    self.snap_orbit_to_nearest_panel();
                                }
                            }
                            self.needs_redraw = true;
                        }
                        ViewMode::Flip3D if velocity_x.abs() > 120.0 => {
                            let step = if velocity_x > 0.0 { -1 } else { 1 };
                            self.workspace.cycle_panel(step);
                            self.workspace.clear_active_tab_activity();
                            self.layout_engine.update_targets(
                                self.workspace.panels.len(),
                                self.workspace.active_panel,
                            );
                            self.clear_panel_interactive_state();
                            self.needs_redraw = true;
                        }
                        _ => {}
                    }
                }
                TouchGesture::VerticalSwipeScroll { delta_lines } => {
                    if let Some(session) = self.active_session() {
                        session.handle_scroll(
                            delta_lines,
                            delta_lines.unsigned_abs().clamp(1, 5) as usize,
                            None,
                            false,
                            false,
                            false,
                        );
                        self.needs_redraw = true;
                    }
                }
                TouchGesture::PinchOut => {
                    if self.view_mode != ViewMode::Focus {
                        self.toggle_focus_mode();
                    }
                }
                TouchGesture::PinchIn => {
                    if self.view_mode == ViewMode::Focus {
                        self.toggle_focus_mode();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cursor_on_chrome_without_gpu_defaults_true() {
        let app = PrismTerminalApp::new();
        assert!(app.is_cursor_on_chrome_or_outside((200.0, 200.0)));
    }

    #[test]
    fn test_right_mouse_short_click_opens_context_menu() {
        let mut app = PrismTerminalApp::new();
        app.on_mouse_move((120.0, 140.0));
        app.on_right_mouse_button((120.0, 140.0), ElementState::Pressed);
        app.on_right_mouse_button((122.0, 141.0), ElementState::Released);
        let menu = app
            .context_menu
            .expect("short RMB click should open context menu");
        assert_eq!((menu.x, menu.y), (122.0, 141.0));
    }
}
