use std::collections::HashSet;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use glam::Vec3;
use winit::application::ApplicationHandler;
use winit::event::{
    DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

use crate::args::random_seed;
use crate::bench::Bench;
use crate::inventory::{BACKPACK_SLOTS, GameMode, HOTBAR_SLOTS, Inventory, ItemStack};
use crate::player::{
    Camera, FLY_SPEED, GRAVITY, HOTBAR_BLOCKS, HOTBAR_NAMES, JUMP_SPEED, MAX_FALL,
    MOUSE_SENSITIVITY, PLAYER_HALF_WIDTH, PLAYER_HEIGHT, REACH, SPRINT_SPEED, WALK_SPEED,
    find_spawn_column, player_collides, raycast_block,
};
use crate::renderer::{DrawStats, GlState};
use crate::settings::Settings;
use crate::terrain::{column, set_world_seed, world_seed};
use crate::ui::Ui;
use crate::world::{AIR, CHUNK_X, CHUNK_Y, CHUNK_Z};
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuAction {
    Resume,
    OpenSettings,
    SettingsBack,
    ToggleFly,
    ToggleCull,
    ToggleFullscreen,
    CycleFov,
    CycleRenderDistance,
    CycleSensitivity,
    ResetSettings,
    CycleGameMode,
    Quit,
}

/// Geometry of the Esc pause menu (screen physical pixels).
const MENU_W: f32 = 360.0;
const MENU_PAD: f32 = 22.0;
const MENU_TITLE_H: f32 = 68.0;
const MENU_BTN_W: f32 = 300.0;
const MENU_BTN_H: f32 = 44.0;
const MENU_BTN_GAP: f32 = 10.0;

/// Geometry of the Settings screen opened from the pause menu (physical pixels).
const SETTINGS_W: f32 = 484.0;
const SETTINGS_PAD: f32 = 22.0;
const SETTINGS_TITLE_H: f32 = 62.0;
const SETTINGS_BTN_W: f32 = 214.0;
const SETTINGS_BTN_H: f32 = 38.0;
const SETTINGS_BTN_GAP: f32 = 12.0;
const SETTINGS_FOOTER_H: f32 = 30.0;

/// Geometry of the E inventory screen (physical pixels).
const INV_PANEL_W: f32 = 484.0;
const INV_PANEL_H: f32 = 316.0;
const INV_PAD_X: f32 = 28.0;
const INV_SLOT: f32 = 44.0;
const INV_SLOT_GAP: f32 = 4.0;
const INV_TAB_W: f32 = 110.0;
const INV_TAB_H: f32 = 26.0;
const INV_TAB_GAP: f32 = 6.0;
const INV_TITLE_Y: f32 = 15.0;
const INV_LABEL_Y: f32 = 50.0;
const INV_GRID_Y: f32 = 66.0;
const INV_HOTBAR_LABEL_Y: f32 = 217.0;
const INV_HOTBAR_Y: f32 = 232.0;
const INV_FOOTER_Y: f32 = 294.0;

/// A click on the inventory screen, resolved from the current mouse position.
#[derive(Clone, Copy)]
enum InventoryHit {
    Tab(GameMode),
    Backpack(usize),
    Creative(usize),
    Hotbar(usize),
}

pub(crate) struct App {
    window: Option<Window>,
    state: Option<GlState>,
    camera: Camera,
    keys: HashSet<KeyCode>,
    last_frame: Instant,
    last_title: Instant,
    /// Last measured frame rate, shown in the title bar.
    fps: f32,
    fps_frames: u32,
    fps_time: Instant,
    /// Whether frustum culling is enabled (toggle with C in game).
    cull: bool,
    /// Terminal benchmark state (--bench mode).
    bench: Option<Bench>,
    /// Draw stats for the previous frame, used by the HUD and title bar.
    last_stats: DrawStats,
    /// Reused GUI vertex buffer; handing it back after drawing avoids reallocating it every frame.
    ui_cache: Ui,
    /// Whether the mouse is locked to the window (first-person view).
    grabbed: bool,
    /// Fallback when mouse grab fails: hold the left button and drag to look around.
    left_pressed: bool,
    last_cursor: Option<(f64, f64)>,
    /// Flying mode (toggle with F); off means walking + gravity + jumping.
    fly: bool,
    /// Vertical velocity in metres per second.
    velocity_y: f32,
    /// Whether we are standing on a block.
    on_ground: bool,
    /// Whether a good spawn position has been chosen yet (done after chunk data has loaded).
    spawn_placed: bool,
    /// Whether the F3 debug panel is shown.
    debug: bool,
    /// F1 hides/shows the whole HUD and hotbar.
    hide_hud: bool,
    /// Whether the Tab shortcut help panel is shown.
    show_help: bool,
    /// Whether the Esc pause menu is open (it shows the cursor and stops player physics).
    paused: bool,
    /// Selected hotbar slot (0..HOTBAR_BLOCKS.len()), changed by number keys 1-7 / the mouse wheel.
    hotbar: usize,
    /// Mouse position inside the window (physical pixels), used for menu hover/click.
    mouse: (f32, f32),
    /// F11 fullscreen state.
    fullscreen: bool,
    /// Field of view, render distance and mouse sensitivity changed from the Settings screen.
    settings: Settings,
    /// Whether the Settings screen (opened from the pause menu) is showing.
    settings_open: bool,
    /// Survival or Creative. The mode is chosen from the pause menu or the inventory tabs.
    mode: GameMode,
    /// Backpack contents (36 slots: the hotbar first, then 3 rows of storage).
    inventory: Inventory,
    /// Whether the E inventory screen is open (it shows the cursor and stops player physics).
    inventory_open: bool,
}

impl App {
    pub(crate) fn new(cull: bool, bench_seconds: Option<f32>) -> Self {
        let now = Instant::now();
        Self {
            window: None,
            state: None,
            camera: Camera::new(),
            keys: HashSet::new(),
            last_frame: now,
            last_title: now,
            fps: 0.0,
            fps_frames: 0,
            fps_time: now,
            cull,
            bench: bench_seconds.map(|seconds| Bench::new(seconds, cull)),
            last_stats: DrawStats::default(),
            ui_cache: Ui::new(0, 0),
            grabbed: false,
            left_pressed: false,
            last_cursor: None,
            fly: false,
            velocity_y: 0.0,
            on_ground: false,
            spawn_placed: false,
            debug: false,
            hide_hud: false,
            show_help: false,
            paused: false,
            hotbar: 0,
            mouse: (-1.0, -1.0),
            fullscreen: false,
            settings: Settings::default(),
            settings_open: false,
            mode: GameMode::Survival,
            inventory: Inventory::starter(),
            inventory_open: false,
        }
    }

    /// Assemble HUD text (plain ASCII; the HUD font only has uppercase letters, digits and a few symbols).
    fn hud_lines(&self, stats: DrawStats) -> Vec<String> {
        let pos = self.camera.position;
        let mut lines = vec![
            format!(
                "FPS {:.0}  POS {:.0} {:.0} {:.0}  {}  CULL {}",
                self.fps,
                pos.x,
                pos.y,
                pos.z,
                if self.fly { "FLY" } else { "WALK" },
                if self.cull { "ON" } else { "OFF" }
            ),
            format!(
                "CHUNKS {}/{}  SEED {}",
                stats.visible,
                stats.total,
                world_seed()
            ),
        ];
        if let Some(bench) = &self.bench {
            match bench.measured_elapsed() {
                Some(elapsed) => {
                    lines.push(format!("BENCH {:.1} / {:.0} S", elapsed, bench.seconds))
                }
                None => lines.push("BENCH WARMUP".to_string()),
            }
        }
        lines
    }

    /// Window size in physical pixels (GUI coordinates are in physical pixels).
    fn screen_size(&self) -> (u32, u32) {
        self.state
            .as_ref()
            .map_or((900, 640), |s| (s.width, s.height))
    }

    /// Horizontal facing name shown in F3.
    fn facing(&self) -> &'static str {
        let f = self.camera.forward();
        if f.x.abs() > f.z.abs() {
            if f.x > 0.0 { "EAST" } else { "WEST" }
        } else if f.z < 0.0 {
            "NORTH"
        } else {
            "SOUTH"
        }
    }

    /// Text for the F3 debug panel (the bitmap font is ASCII only, so it is all uppercase English).
    fn debug_lines(&self, stats: DrawStats) -> Vec<String> {
        let pos = self.camera.position;
        let bx = pos.x.floor() as i32;
        let by = pos.y.floor() as i32;
        let bz = pos.z.floor() as i32;
        let cx = bx.div_euclid(CHUNK_X as i32);
        let cy = by.div_euclid(CHUNK_Y as i32);
        let cz = bz.div_euclid(CHUNK_Z as i32);
        let data = self.state.as_ref().map_or(0, |s| s.world.chunks.len());
        let (w, h) = self.screen_size();
        let renderer = self
            .state
            .as_ref()
            .map_or("UNKNOWN".to_string(), |s| s.renderer.clone());
        vec![
            "RUSTCRAFT DEBUG".to_string(),
            format!(
                "FPS {:.0}   FRAME {:.2} MS",
                self.fps,
                if self.fps > 0.0 {
                    1000.0 / self.fps
                } else {
                    0.0
                }
            ),
            format!("XYZ {:.2} / {:.2} / {:.2}", pos.x, pos.y, pos.z),
            format!("BLOCK {} {} {}   CHUNK {} {} {}", bx, by, bz, cx, cy, cz),
            format!(
                "FACING {}   YAW {:.1}   PITCH {:.1}",
                self.facing(),
                self.camera.yaw.to_degrees().rem_euclid(360.0),
                self.camera.pitch.to_degrees()
            ),
            format!("BIOME {}", column(bx, bz).biome.ascii_name()),
            format!("SEED {}", world_seed()),
            format!(
                "CHUNKS {} VISIBLE / {} TOTAL   DATA {} LOADED",
                stats.visible, stats.total, data
            ),
            format!(
                "CULL {}   MODE {}   ON GROUND {}   VY {:.1}",
                if self.cull { "ON" } else { "OFF" },
                if self.fly { "FLY" } else { "WALK" },
                if self.on_ground { "YES" } else { "NO" },
                self.velocity_y
            ),
            format!(
                "GAME MODE {}   WINDOW {} X {}   {} HOTBAR",
                self.mode.name(),
                w,
                h,
                HOTBAR_NAMES[self.hotbar]
            ),
            format!("GL {}", renderer),
        ]
    }

    /// Build the whole GUI for this frame from the current state: debug info, crosshair, hotbar, help panel, pause menu.
    fn build_ui(&mut self, stats: DrawStats) -> Ui {
        let (w, h) = self.screen_size();
        let mut ui = std::mem::replace(&mut self.ui_cache, Ui::new(0, 0));
        ui.reset(w, h);
        let wf = w as f32;
        let hf = h as f32;

        // In benchmark mode the view stays fixed; show only the same progress text at the top-left as before.
        if self.bench.is_some() {
            for (i, line) in self.hud_lines(stats).iter().enumerate() {
                ui.text_shadow(
                    12.0,
                    10.0 + i as f32 * 20.0,
                    2.0,
                    [1.0, 1.0, 1.0, 1.0],
                    line,
                );
            }
            return ui;
        }

        if self.paused {
            if self.settings_open {
                self.build_settings_screen(&mut ui, wf, hf);
            } else {
                self.build_pause_menu(&mut ui, wf, hf);
            }
            return ui;
        }
        if self.inventory_open {
            self.build_inventory_screen(&mut ui, wf, hf);
            return ui;
        }

        if !self.hide_hud {
            if self.debug {
                let lines = self.debug_lines(stats);
                let line_h = 15.0f32;
                let scale = 1.5f32;
                let text_w = lines
                    .iter()
                    .map(|l| Ui::text_width(l, scale))
                    .fold(0.0f32, f32::max);
                let x = 8.0f32;
                let y = 8.0f32;
                ui.rect(
                    x,
                    y,
                    text_w + 14.0,
                    lines.len() as f32 * line_h + 14.0,
                    [0.02, 0.03, 0.05, 0.72],
                );
                for (i, line) in lines.iter().enumerate() {
                    ui.text(
                        x + 7.0,
                        y + 7.0 + i as f32 * line_h,
                        scale,
                        [0.93, 0.96, 0.94, 1.0],
                        line,
                    );
                }
            } else {
                ui.text_shadow(
                    12.0,
                    10.0,
                    1.5,
                    [1.0, 1.0, 1.0, 0.95],
                    &format!("FPS {:.0}", self.fps),
                );
            }

            self.build_crosshair(&mut ui, wf, hf);
            self.build_hotbar(&mut ui, wf, hf);
        }

        if self.show_help && !self.hide_hud {
            self.build_help_panel(&mut ui, wf, hf);
        }

        ui
    }

    /// Crosshair in the middle of the screen (dark base + bright lines, visible on both light and dark backgrounds).
    fn build_crosshair(&self, ui: &mut Ui, w: f32, h: f32) {
        let cx = (w * 0.5).floor();
        let cy = (h * 0.5).floor();
        let dark = [0.0, 0.0, 0.0, 0.55];
        let light = [1.0, 1.0, 1.0, 0.9];
        ui.rect(cx - 11.0, cy - 2.0, 22.0, 4.0, dark);
        ui.rect(cx - 2.0, cy - 11.0, 4.0, 22.0, dark);
        ui.rect(cx - 9.0, cy - 1.0, 18.0, 2.0, light);
        ui.rect(cx - 1.0, cy - 9.0, 2.0, 18.0, light);
    }

    /// Draw one inventory slot: a recessed square, a real block texture icon and an optional stack count.
    #[allow(clippy::too_many_arguments)]
    fn build_item_slot(
        &self,
        ui: &mut Ui,
        x: f32,
        y: f32,
        size: f32,
        item: Option<ItemStack>,
        show_count: bool,
        selected: bool,
        hovered: bool,
    ) {
        if selected {
            ui.rect(
                x - 2.0,
                y - 2.0,
                size + 4.0,
                size + 4.0,
                [1.0, 1.0, 1.0, 0.9],
            );
        }
        let bg = if selected {
            [0.15, 0.19, 0.18, 0.9]
        } else {
            [0.075, 0.08, 0.095, 0.95]
        };
        ui.rect(x, y, size, size, bg);
        ui.frame(x, y, size, size, 1.5, [0.36, 0.39, 0.45, 0.95]);
        if let Some(stack) = item {
            if let Some(icon_index) = HOTBAR_BLOCKS.iter().position(|&b| b == stack.kind) {
                let icon = 32.0f32;
                ui.block_icon(
                    x + (size - icon) * 0.5,
                    y + (size - icon) * 0.5,
                    icon,
                    icon_index,
                );
            }
            if show_count && stack.count > 1 {
                let txt = format!("{}", stack.count);
                let ts = 1.25f32;
                let tw = Ui::text_width(&txt, ts);
                ui.text_shadow(
                    x + size - 5.0 - tw,
                    y + size - 14.0,
                    ts,
                    [1.0, 1.0, 1.0, 1.0],
                    &txt,
                );
            }
        }
        if hovered {
            ui.frame(
                x + 1.0,
                y + 1.0,
                size - 2.0,
                size - 2.0,
                2.0,
                [1.0, 1.0, 1.0, 0.86],
            );
        }
    }

    /// 9-slot hotbar at the bottom of the screen; the selected slot has a white highlight frame.
    fn build_hotbar(&self, ui: &mut Ui, w: f32, h: f32) {
        let count = HOTBAR_BLOCKS.len();
        let slot = 46.0f32;
        let gap = 4.0f32;
        let total = count as f32 * slot + (count - 1) as f32 * gap;
        let x0 = ((w - total) * 0.5).floor();
        let y0 = h - 58.0f32;
        for i in 0..count {
            let sx = x0 + i as f32 * (slot + gap);
            let item = if self.mode == GameMode::Survival {
                self.inventory.hotbar(i)
            } else {
                Some(ItemStack {
                    kind: HOTBAR_BLOCKS[i],
                    count: 1,
                })
            };
            self.build_item_slot(
                ui,
                sx,
                y0,
                slot,
                item,
                self.mode == GameMode::Survival,
                i == self.hotbar,
                false,
            );
            ui.text_shadow(
                sx + 5.0,
                y0 + 4.0,
                1.0,
                [1.0, 1.0, 1.0, 0.9],
                &format!("{}", i + 1),
            );
        }
        ui.text_centered(
            w * 0.5,
            y0 - 22.0,
            1.6,
            [1.0, 1.0, 1.0, 0.95],
            HOTBAR_NAMES[self.hotbar],
        );
    }

    /// Tab shortcut help panel.
    fn build_help_panel(&self, ui: &mut Ui, w: f32, h: f32) {
        let rows: [(&str, &str); 16] = [
            ("W A S D", "MOVE"),
            ("SPACE", "JUMP / FLY UP"),
            ("SHIFT", "SPRINT / FLY DOWN"),
            ("F", "TOGGLE FLY"),
            ("E", "OPEN INVENTORY"),
            ("1-9 / WHEEL", "SELECT HOTBAR BLOCK"),
            ("LEFT CLICK", "BREAK BLOCK"),
            ("RIGHT CLICK", "PLACE BLOCK"),
            ("MIDDLE CLICK", "PICK BLOCK"),
            ("C", "TOGGLE CULL"),
            ("R", "NEW RANDOM SEED"),
            ("F1", "HIDE HUD"),
            ("F3", "DEBUG OVERLAY"),
            ("F11", "FULLSCREEN"),
            ("TAB", "CLOSE THIS HELP"),
            ("ESC", "PAUSE MENU / SETTINGS"),
        ];
        let panel_w = 480.0f32;
        let pad = 18.0f32;
        let title_h = 30.0f32;
        let row_h = 19.0f32;
        let panel_h = pad * 2.0 + title_h + rows.len() as f32 * row_h;
        let x = ((w - panel_w) * 0.5).floor();
        let y = ((h - panel_h) * 0.5).floor();
        ui.rect(x, y, panel_w, panel_h, [0.07, 0.09, 0.12, 0.92]);
        ui.frame(x, y, panel_w, panel_h, 2.0, [0.62, 0.66, 0.72, 0.9]);
        ui.text_shadow(
            x + pad,
            y + pad - 2.0,
            1.8,
            [0.98, 0.88, 0.45, 1.0],
            "CONTROLS",
        );
        for (i, (key, desc)) in rows.iter().enumerate() {
            let ry = y + pad + title_h + i as f32 * row_h;
            ui.text(x + pad, ry, 1.4, [0.98, 0.84, 0.42, 1.0], key);
            ui.text(x + pad + 160.0, ry, 1.4, [0.90, 0.93, 0.96, 1.0], desc);
        }
    }

    /// Whether the last known mouse position is inside a rectangle.
    fn pointer_over(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.mouse.0 >= x && self.mouse.0 <= x + w && self.mouse.1 >= y && self.mouse.1 <= y + h
    }

    /// Screen position (x, y, w, h) of the Esc pause menu panel.
    fn menu_layout(&self, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let count = 4.0f32;
        let hgt = MENU_TITLE_H + count * MENU_BTN_H + (count - 1.0) * MENU_BTN_GAP + MENU_PAD;
        (
            ((w - MENU_W) * 0.5).floor(),
            ((h - hgt) * 0.5).floor(),
            MENU_W,
            hgt,
        )
    }

    /// The 4 buttons of the pause menu: (action, x, y, w, h, label).
    fn menu_buttons(&self, w: f32, h: f32) -> Vec<(MenuAction, f32, f32, f32, f32, String)> {
        let (px, py, _, _) = self.menu_layout(w, h);
        let bx = px + (MENU_W - MENU_BTN_W) * 0.5;
        let labels = [
            (MenuAction::Resume, "RESUME".to_string()),
            (
                MenuAction::CycleGameMode,
                format!("GAME MODE: {}", self.mode.name()),
            ),
            (MenuAction::OpenSettings, "SETTINGS".to_string()),
            (MenuAction::Quit, "QUIT GAME".to_string()),
        ];
        labels
            .into_iter()
            .enumerate()
            .map(|(i, (action, label))| {
                let by = py + MENU_TITLE_H + i as f32 * (MENU_BTN_H + MENU_BTN_GAP);
                (action, bx, by, MENU_BTN_W, MENU_BTN_H, label)
            })
            .collect()
    }

    /// Geometry of the Settings screen panel.
    fn settings_layout(&self, w: f32, h: f32) -> (f32, f32, f32, f32) {
        let rows = 4.0f32;
        let hgt = SETTINGS_TITLE_H
            + rows * SETTINGS_BTN_H
            + (rows - 1.0) * SETTINGS_BTN_GAP
            + SETTINGS_FOOTER_H;
        (
            ((w - SETTINGS_W) * 0.5).floor(),
            ((h - hgt) * 0.5).floor(),
            SETTINGS_W,
            hgt,
        )
    }

    /// The 8 buttons of the Settings screen, two per row: (action, x, y, w, h, label).
    fn settings_buttons(&self, w: f32, h: f32) -> Vec<(MenuAction, f32, f32, f32, f32, String)> {
        let (px, py, _, _) = self.settings_layout(w, h);
        let labels: [(MenuAction, String); 8] = [
            (
                MenuAction::CycleFov,
                format!("FOV: {:.0}", self.settings.fov_degrees()),
            ),
            (
                MenuAction::CycleRenderDistance,
                format!("RENDER DISTANCE: {}", self.settings.render_distance()),
            ),
            (
                MenuAction::CycleSensitivity,
                format!("SENSITIVITY: {:.0}%", self.settings.sensitivity() * 100.0),
            ),
            (
                MenuAction::ToggleFullscreen,
                format!("FULLSCREEN: {}", if self.fullscreen { "ON" } else { "OFF" }),
            ),
            (
                MenuAction::ToggleFly,
                format!("FLY MODE: {}", if self.fly { "ON" } else { "OFF" }),
            ),
            (
                MenuAction::ToggleCull,
                format!("FRUSTUM CULLING: {}", if self.cull { "ON" } else { "OFF" }),
            ),
            (MenuAction::ResetSettings, "RESET DEFAULTS".to_string()),
            (MenuAction::SettingsBack, "BACK".to_string()),
        ];
        labels
            .into_iter()
            .enumerate()
            .map(|(i, (action, label))| {
                let col = i % 2;
                let row = i / 2;
                let bx = px + SETTINGS_PAD + col as f32 * (SETTINGS_BTN_W + SETTINGS_BTN_GAP);
                let by = py + SETTINGS_TITLE_H + row as f32 * (SETTINGS_BTN_H + SETTINGS_BTN_GAP);
                (action, bx, by, SETTINGS_BTN_W, SETTINGS_BTN_H, label)
            })
            .collect()
    }

    /// Pause menu: translucent backdrop + panel + clickable gray block buttons (highlighted on hover).
    fn build_pause_menu(&self, ui: &mut Ui, w: f32, h: f32) {
        ui.rect(0.0, 0.0, w, h, [0.01, 0.015, 0.03, 0.55]);
        let (px, py, pw, ph) = self.menu_layout(w, h);
        ui.rect(px, py, pw, ph, [0.08, 0.10, 0.13, 0.95]);
        ui.frame(px, py, pw, ph, 2.0, [0.62, 0.68, 0.76, 0.9]);
        ui.text_centered(
            px + pw * 0.5,
            py + 20.0,
            2.4,
            [0.98, 0.95, 0.85, 1.0],
            "GAME PAUSED",
        );
        for (_, bx, by, bw, bh, label) in self.menu_buttons(w, h) {
            let hover = self.pointer_over(bx, by, bw, bh);
            ui.block_button(bx, by, bw, bh, hover);
            let ty = by + (bh - 7.0 * 1.7) * 0.5;
            ui.text_centered(bx + bw * 0.5, ty, 1.7, [0.98, 0.98, 0.98, 1.0], &label);
        }
        ui.text_centered(
            px + pw * 0.5,
            py + ph - MENU_PAD - 4.0 + 12.0,
            1.0,
            [0.7, 0.74, 0.8, 0.9],
            "ESC RESUME",
        );
    }

    /// Settings screen: a two-column grid of gray buttons that cycle or toggle game options.
    fn build_settings_screen(&self, ui: &mut Ui, w: f32, h: f32) {
        ui.rect(0.0, 0.0, w, h, [0.01, 0.015, 0.03, 0.55]);
        let (px, py, pw, ph) = self.settings_layout(w, h);
        ui.rect(px, py, pw, ph, [0.10, 0.105, 0.115, 0.95]);
        ui.frame(px, py, pw, ph, 2.0, [0.66, 0.68, 0.72, 0.9]);
        ui.text_centered(
            px + pw * 0.5,
            py + 16.0,
            2.4,
            [0.98, 0.95, 0.85, 1.0],
            "SETTINGS",
        );
        for (_, bx, by, bw, bh, label) in self.settings_buttons(w, h) {
            let hover = self.pointer_over(bx, by, bw, bh);
            ui.block_button(bx, by, bw, bh, hover);
            let ty = by + (bh - 7.0 * 1.4) * 0.5;
            ui.text_centered(bx + bw * 0.5, ty, 1.4, [0.99, 0.99, 0.99, 1.0], &label);
        }
        ui.text_centered(
            px + pw * 0.5,
            py + ph - 21.0,
            1.0,
            [0.80, 0.82, 0.85, 0.95],
            "CLICK A VALUE TO CYCLE IT   ESC: BACK",
        );
    }

    /// Screen position (x, y, w, h) of the E inventory panel.
    fn inventory_layout(&self, w: f32, h: f32) -> (f32, f32, f32, f32) {
        (
            ((w - INV_PANEL_W) * 0.5).floor(),
            ((h - INV_PANEL_H) * 0.5).floor(),
            INV_PANEL_W,
            INV_PANEL_H,
        )
    }

    /// The two mode tabs in the top-right corner of the inventory panel.
    fn inventory_tabs(&self, w: f32, h: f32) -> [(GameMode, f32, f32, f32, f32); 2] {
        let (px, py, pw, _) = self.inventory_layout(w, h);
        let x0 = px + pw - INV_PAD_X - (2.0 * INV_TAB_W + INV_TAB_GAP);
        [
            (
                GameMode::Survival,
                x0,
                py + INV_TITLE_Y,
                INV_TAB_W,
                INV_TAB_H,
            ),
            (
                GameMode::Creative,
                x0 + INV_TAB_W + INV_TAB_GAP,
                py + INV_TITLE_Y,
                INV_TAB_W,
                INV_TAB_H,
            ),
        ]
    }

    /// Left edge of the 9-column slot grid.
    fn inventory_grid_x(&self, w: f32, h: f32) -> f32 {
        let grid_w = HOTBAR_SLOTS as f32 * INV_SLOT + (HOTBAR_SLOTS - 1) as f32 * INV_SLOT_GAP;
        let (px, _, pw, _) = self.inventory_layout(w, h);
        px + (pw - grid_w).floor() * 0.5
    }

    /// Label for a stack, shown in the hover tooltip.
    fn item_label(&self, stack: ItemStack, show_count: bool) -> String {
        let name = HOTBAR_BLOCKS
            .iter()
            .position(|&b| b == stack.kind)
            .map_or("BLOCK", |i| HOTBAR_NAMES[i]);
        if show_count && stack.count > 1 {
            format!("{name} X{}", stack.count)
        } else {
            name.to_string()
        }
    }

    /// Full-screen backpack: mode tabs, 3 rows of storage and the hotbar row with real block icons.
    /// Survival shows the actual stacks and their counts; Creative shows an unlimited block palette.
    fn build_inventory_screen(&self, ui: &mut Ui, w: f32, h: f32) {
        ui.rect(0.0, 0.0, w, h, [0.01, 0.015, 0.03, 0.62]);
        let (px, py, pw, ph) = self.inventory_layout(w, h);
        ui.rect(px, py, pw, ph, [0.085, 0.095, 0.115, 0.97]);
        ui.frame(px, py, pw, ph, 2.0, [0.62, 0.68, 0.76, 0.92]);
        ui.text_shadow(
            px + 24.0,
            py + INV_TITLE_Y,
            2.2,
            [0.98, 0.95, 0.85, 1.0],
            "INVENTORY",
        );

        for (mode, tx, ty, tw, th) in self.inventory_tabs(w, h) {
            let hovered = self.pointer_over(tx, ty, tw, th);
            ui.block_button(tx, ty, tw, th, hovered);
            let active = self.mode == mode;
            let color = if active {
                [1.0, 0.9, 0.55, 1.0]
            } else {
                [0.72, 0.74, 0.78, 0.95]
            };
            let ty_text = ty + (th - 7.0 * 1.4) * 0.5;
            ui.text_centered(tx + tw * 0.5, ty_text, 1.4, color, mode.name());
            if active {
                ui.frame(tx, ty, tw, th, 2.0, [1.0, 0.9, 0.55, 0.95]);
            }
        }

        let gx = self.inventory_grid_x(w, h);
        let step = INV_SLOT + INV_SLOT_GAP;
        let (label, hint) = if self.mode == GameMode::Survival {
            (
                "BACKPACK",
                "E / ESC: CLOSE   CLICK A STACK TO SELECT IT IN THE HOTBAR",
            )
        } else {
            (
                "BLOCKS - UNLIMITED",
                "E / ESC: CLOSE   CLICK A BLOCK TO SELECT IT IN THE HOTBAR",
            )
        };
        ui.text_shadow(
            px + INV_PAD_X,
            py + INV_LABEL_Y,
            1.3,
            [0.98, 0.88, 0.45, 1.0],
            label,
        );

        let mut hover_info: Option<(f32, f32, String)> = None;
        let grid_y = py + INV_GRID_Y;
        for i in 0..BACKPACK_SLOTS {
            let col = (i % HOTBAR_SLOTS) as f32;
            let row = (i / HOTBAR_SLOTS) as f32;
            let sx = gx + col * step;
            let sy = grid_y + row * step;
            let (item, show_count) = if self.mode == GameMode::Survival {
                (self.inventory.backpack(i), true)
            } else if i < HOTBAR_BLOCKS.len() {
                (
                    Some(ItemStack {
                        kind: HOTBAR_BLOCKS[i],
                        count: 1,
                    }),
                    false,
                )
            } else {
                (None, false)
            };
            let hovered = self.pointer_over(sx, sy, INV_SLOT, INV_SLOT);
            self.build_item_slot(ui, sx, sy, INV_SLOT, item, show_count, false, hovered);
            if hovered {
                if let Some(stack) = item {
                    hover_info = Some((sx, sy, self.item_label(stack, show_count)));
                }
            }
        }

        ui.text_shadow(
            px + INV_PAD_X,
            py + INV_HOTBAR_LABEL_Y,
            1.3,
            [0.98, 0.88, 0.45, 1.0],
            "HOTBAR",
        );
        let hotbar_y = py + INV_HOTBAR_Y;
        for i in 0..HOTBAR_SLOTS {
            let sx = gx + i as f32 * step;
            let item = if self.mode == GameMode::Survival {
                self.inventory.hotbar(i)
            } else {
                Some(ItemStack {
                    kind: HOTBAR_BLOCKS[i],
                    count: 1,
                })
            };
            let hovered = self.pointer_over(sx, hotbar_y, INV_SLOT, INV_SLOT);
            self.build_item_slot(
                ui,
                sx,
                hotbar_y,
                INV_SLOT,
                item,
                self.mode == GameMode::Survival,
                i == self.hotbar,
                hovered,
            );
            ui.text_shadow(
                sx + 4.0,
                hotbar_y + 3.0,
                0.9,
                [1.0, 1.0, 1.0, 0.85],
                &format!("{}", i + 1),
            );
            if hovered {
                if let Some(stack) = item {
                    hover_info = Some((
                        sx,
                        hotbar_y,
                        self.item_label(stack, self.mode == GameMode::Survival),
                    ));
                }
            }
        }

        ui.text_centered(
            px + pw * 0.5,
            py + INV_FOOTER_Y,
            1.2,
            [0.80, 0.84, 0.88, 0.95],
            hint,
        );

        if let Some((sx, sy, label)) = hover_info {
            let ts = 1.2f32;
            let tw = Ui::text_width(&label, ts) + 14.0;
            let mut tx = sx + INV_SLOT + 6.0;
            if tx + tw > w - 6.0 {
                tx = (sx - tw - 6.0).max(6.0);
            }
            let mut ty = sy - 24.0;
            if ty < 6.0 {
                ty = sy + INV_SLOT + 4.0;
            }
            ui.rect(tx, ty, tw, 19.0, [0.015, 0.02, 0.03, 0.97]);
            ui.frame(tx, ty, tw, 19.0, 1.0, [0.75, 0.78, 0.84, 0.95]);
            ui.text(tx + 7.0, ty + 5.0, ts, [1.0, 1.0, 1.0, 1.0], &label);
        }
    }

    /// Resolve which inventory tab or slot is under the mouse.
    fn inventory_hit(&self) -> Option<InventoryHit> {
        let (w, h) = self.screen_size();
        let (wf, hf) = (w as f32, h as f32);
        for (mode, tx, ty, tw, th) in self.inventory_tabs(wf, hf) {
            if self.pointer_over(tx, ty, tw, th) {
                return Some(InventoryHit::Tab(mode));
            }
        }
        let gx = self.inventory_grid_x(wf, hf);
        let (_, py, _, _) = self.inventory_layout(wf, hf);
        let step = INV_SLOT + INV_SLOT_GAP;
        for i in 0..BACKPACK_SLOTS {
            let col = (i % HOTBAR_SLOTS) as f32;
            let row = (i / HOTBAR_SLOTS) as f32;
            let sx = gx + col * step;
            let sy = py + INV_GRID_Y + row * step;
            if self.pointer_over(sx, sy, INV_SLOT, INV_SLOT) {
                return match self.mode {
                    GameMode::Survival => Some(InventoryHit::Backpack(i)),
                    GameMode::Creative if i < HOTBAR_BLOCKS.len() => {
                        Some(InventoryHit::Creative(i))
                    }
                    GameMode::Creative => None,
                };
            }
        }
        let hotbar_y = py + INV_HOTBAR_Y;
        for i in 0..HOTBAR_SLOTS {
            let sx = gx + i as f32 * step;
            if self.pointer_over(sx, hotbar_y, INV_SLOT, INV_SLOT) {
                return Some(InventoryHit::Hotbar(i));
            }
        }
        None
    }

    /// Left click inside the inventory: switch mode with the tabs, select a hotbar slot or a creative block.
    fn inventory_click(&mut self) {
        let Some(hit) = self.inventory_hit() else {
            return;
        };
        match hit {
            InventoryHit::Tab(mode) => self.set_game_mode(mode),
            InventoryHit::Hotbar(i) => {
                if self.hotbar != i {
                    self.hotbar = i;
                    println!("Hotbar: {} {}", i + 1, HOTBAR_NAMES[i]);
                }
            }
            InventoryHit::Creative(i) => {
                if self.hotbar != i {
                    self.hotbar = i;
                    println!("Selected block: {}", HOTBAR_NAMES[i]);
                }
            }
            InventoryHit::Backpack(i) => {
                if let Some(stack) = self.inventory.backpack(i) {
                    if let Some(index) = HOTBAR_BLOCKS.iter().position(|&b| b == stack.kind) {
                        if self.hotbar != index {
                            self.hotbar = index;
                            println!("Selected block: {}", HOTBAR_NAMES[index]);
                        }
                    }
                }
            }
        }
    }

    /// Which menu button the mouse is currently hovering / clicking.
    fn menu_action_at(&self) -> Option<MenuAction> {
        let (w, h) = self.screen_size();
        let (wf, hf) = (w as f32, h as f32);
        let buttons = if self.settings_open {
            self.settings_buttons(wf, hf)
        } else {
            self.menu_buttons(wf, hf)
        };
        buttons.into_iter().find_map(|(action, x, y, bw, bh, _)| {
            if self.pointer_over(x, y, bw, bh) {
                Some(action)
            } else {
                None
            }
        })
    }

    /// Run the action of the pause-menu button that was clicked.
    fn run_menu_action(&mut self, action: MenuAction, event_loop: &ActiveEventLoop) {
        match action {
            MenuAction::Resume => self.close_menu(),
            MenuAction::OpenSettings => {
                self.settings_open = true;
                println!("Settings screen opened");
            }
            MenuAction::SettingsBack => {
                self.settings_open = false;
                println!("Settings screen closed");
            }
            MenuAction::ToggleFly => self.toggle_fly(),
            MenuAction::CycleGameMode => self.cycle_game_mode(),
            MenuAction::ToggleCull => {
                self.cull = !self.cull;
                println!("Frustum culling: {}", if self.cull { "on" } else { "off" });
            }
            MenuAction::ToggleFullscreen => self.toggle_fullscreen(),
            MenuAction::CycleFov => {
                self.settings.cycle_fov();
                println!("Setting: FOV {:.0}", self.settings.fov_degrees());
            }
            MenuAction::CycleRenderDistance => {
                self.settings.cycle_render_distance();
                println!(
                    "Setting: render distance {}",
                    self.settings.render_distance()
                );
            }
            MenuAction::CycleSensitivity => {
                self.settings.cycle_sensitivity();
                println!(
                    "Setting: sensitivity {:.0}%",
                    self.settings.sensitivity() * 100.0
                );
            }
            MenuAction::ResetSettings => {
                self.settings.reset();
                self.cull = true;
                self.fly = false;
                self.velocity_y = 0.0;
                self.on_ground = false;
                if self.fullscreen {
                    self.toggle_fullscreen();
                }
                println!("Settings reset to defaults");
            }
            MenuAction::Quit => {
                self.release_cursor();
                event_loop.exit();
            }
        }
    }

    /// Esc: open the pause menu and release the mouse cursor.
    fn open_menu(&mut self) {
        self.paused = true;
        self.keys.clear();
        self.left_pressed = false;
        self.show_help = false;
        self.settings_open = false;
        self.inventory_open = false;
        self.mouse = (-1.0, -1.0);
        self.release_cursor();
        println!("Pause menu opened");
    }

    /// Close the pause menu, return to the game and grab the mouse again.
    fn close_menu(&mut self) {
        if !self.paused {
            return;
        }
        self.paused = false;
        self.settings_open = false;
        self.grab_cursor();
    }

    /// F key / menu: toggle walking <-> flying.
    fn toggle_fly(&mut self) {
        self.fly = !self.fly;
        self.velocity_y = 0.0;
        self.on_ground = false;
        println!("Fly mode: {}", if self.fly { "on" } else { "off" });
    }

    /// Switch between Survival and Creative (the inventory tabs and pause menu use this).
    fn cycle_game_mode(&mut self) {
        self.mode = self.mode.next();
        println!("Game mode: {}", self.mode.name());
    }

    fn set_game_mode(&mut self, mode: GameMode) {
        if self.mode != mode {
            self.mode = mode;
            println!("Game mode: {}", self.mode.name());
        }
    }

    /// E: open the inventory screen and release the cursor, or close it and grab the mouse again.
    fn open_inventory(&mut self) {
        if self.inventory_open {
            return;
        }
        self.inventory_open = true;
        self.keys.clear();
        self.left_pressed = false;
        self.show_help = false;
        self.mouse = (-1.0, -1.0);
        self.release_cursor();
        println!("Inventory opened ({})", self.mode.name());
    }

    fn close_inventory(&mut self) {
        if !self.inventory_open {
            return;
        }
        self.inventory_open = false;
        self.grab_cursor();
        println!("Inventory closed");
    }

    /// F11 toggles borderless fullscreen.
    fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        if let Some(window) = &self.window {
            if self.fullscreen {
                window.set_fullscreen(Some(Fullscreen::Borderless(None)));
            } else {
                window.set_fullscreen(None);
            }
        }
        println!("Fullscreen: {}", if self.fullscreen { "on" } else { "off" });
    }

    /// Left click: break the block pointed at within 6 m of the crosshair.
    fn break_target(&mut self) {
        let Some(state) = &mut self.state else {
            return;
        };
        let Some((hit, _)) = raycast_block(
            &state.world,
            self.camera.eye(),
            self.camera.forward(),
            REACH,
        ) else {
            return;
        };
        let broken_kind = state.world.block(hit.0, hit.1, hit.2);
        if state.world.edit_block(&state.gl, hit.0, hit.1, hit.2, AIR) {
            println!("Broke block: {} {} {}", hit.0, hit.1, hit.2);
            if self.mode == GameMode::Survival && !self.inventory.add_block(broken_kind) {
                println!("Inventory full; block not collected");
            }
        }
    }

    /// Right click: place the selected hotbar block on the outside of the face pointed at.
    fn place_selected(&mut self) {
        if self.mode == GameMode::Survival
            && self
                .inventory
                .hotbar(self.hotbar)
                .map_or(true, |stack| stack.count == 0)
        {
            println!(
                "No {} left in the selected hotbar slot",
                HOTBAR_NAMES[self.hotbar]
            );
            return;
        }
        let kind = HOTBAR_BLOCKS[self.hotbar];
        let Some(state) = &mut self.state else {
            return;
        };
        let Some((_, (x, y, z))) = raycast_block(
            &state.world,
            self.camera.eye(),
            self.camera.forward(),
            REACH,
        ) else {
            return;
        };
        if y < 0 || y >= CHUNK_Y as i32 {
            return;
        }
        if state.world.block(x, y, z) != AIR {
            return;
        }
        // Never place a block inside the player's own body.
        let feet = self.camera.position;
        let overlap_x =
            feet.x + PLAYER_HALF_WIDTH > x as f32 && feet.x - PLAYER_HALF_WIDTH < x as f32 + 1.0;
        let overlap_z =
            feet.z + PLAYER_HALF_WIDTH > z as f32 && feet.z - PLAYER_HALF_WIDTH < z as f32 + 1.0;
        let overlap_y = feet.y + PLAYER_HEIGHT > y as f32 && feet.y < y as f32 + 1.0;
        if overlap_x && overlap_y && overlap_z {
            return;
        }
        if state.world.edit_block(&state.gl, x, y, z, kind) {
            println!("Placed block: {} {} {}", x, y, z);
            if self.mode == GameMode::Survival {
                self.inventory.take_from_hotbar(self.hotbar);
            }
        }
    }

    /// Middle click: copy the type of the block pointed at into the hotbar.
    fn pick_target(&mut self) {
        let Some(state) = &self.state else {
            return;
        };
        let Some((hit, _)) = raycast_block(
            &state.world,
            self.camera.eye(),
            self.camera.forward(),
            REACH,
        ) else {
            return;
        };
        let kind = state.world.block(hit.0, hit.1, hit.2);
        if let Some(index) = HOTBAR_BLOCKS.iter().position(|&b| b == kind) {
            self.hotbar = index;
            println!("Picked block: {}", HOTBAR_NAMES[index]);
        }
    }

    /// First-person movement: WASD walks horizontally, Space jumps (or flies up),
    /// Shift sprints (or flies down), F toggles flying.
    fn update_player(&mut self, dt: f32) {
        let Some(state) = self.state.as_ref() else {
            return;
        };
        let world = &state.world;

        // Don't move until the chunk the player is in has data, otherwise we might fall into unloaded terrain.
        let chunk = (
            (self.camera.position.x.floor() as i32).div_euclid(CHUNK_X as i32),
            (self.camera.position.z.floor() as i32).div_euclid(CHUNK_Z as i32),
        );
        if !world.chunk_loaded(chunk.0, chunk.1) {
            return;
        }

        // Once chunk data is loaded, pick a clean patch of ground to spawn on and avoid getting stuck in a tree.
        if !self.spawn_placed {
            if let Some((sx, sz)) = find_spawn_column(world, self.camera.position, 12) {
                let h = column(sx, sz).height;
                self.camera.position = Vec3::new(sx as f32 + 0.5, h as f32 + 1.05, sz as f32 + 0.5);
                self.velocity_y = 0.0;
            }
            self.spawn_placed = true;
        }

        // If we still ended up inside a block (e.g. a tree grew at the spawn), slowly push up out of it.
        let mut unstick = 0;
        while player_collides(world, self.camera.position) && unstick < 40 {
            self.camera.position.y += 0.5;
            unstick += 1;
        }

        let yaw = self.camera.yaw;
        let forward = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
        let right = Vec3::new(yaw.cos(), 0.0, -yaw.sin());

        let mut wish = Vec3::ZERO;
        if self.keys.contains(&KeyCode::KeyW) {
            wish += forward;
        }
        if self.keys.contains(&KeyCode::KeyS) {
            wish -= forward;
        }
        if self.keys.contains(&KeyCode::KeyD) {
            wish += right;
        }
        if self.keys.contains(&KeyCode::KeyA) {
            wish -= right;
        }

        let sprint =
            self.keys.contains(&KeyCode::ShiftLeft) || self.keys.contains(&KeyCode::ShiftRight);
        let jumping = self.keys.contains(&KeyCode::Space);

        if self.fly {
            if jumping {
                wish += Vec3::Y;
            }
            if sprint {
                wish -= Vec3::Y;
            }
            if wish.length_squared() > 0.0 {
                self.camera.position += wish.normalize() * FLY_SPEED * dt;
            }
            return;
        }

        // Horizontal movement: handle each axis separately so a wall only blocks that one axis.
        let speed = if sprint { SPRINT_SPEED } else { WALK_SPEED };
        if wish.length_squared() > 0.0 {
            let delta = wish.normalize() * speed * dt;
            let mut pos = self.camera.position;
            pos.x += delta.x;
            if player_collides(world, pos) {
                pos.x -= delta.x;
            }
            pos.z += delta.z;
            if player_collides(world, pos) {
                pos.z -= delta.z;
            }
            self.camera.position = pos;
        }

        // Jumping + gravity.
        if self.on_ground && jumping {
            self.velocity_y = JUMP_SPEED;
            self.on_ground = false;
        }
        self.velocity_y = (self.velocity_y - GRAVITY * dt).max(-MAX_FALL);
        let dy = self.velocity_y * dt;
        let mut pos = self.camera.position;
        pos.y += dy;
        if player_collides(world, pos) {
            // Hit ground/ceiling: revert to the old position and zero vertical velocity.
            pos.y = self.camera.position.y;
            if self.velocity_y < 0.0 {
                self.on_ground = true;
            }
            self.velocity_y = 0.0;
        } else {
            self.on_ground = false;
        }
        self.camera.position = pos;

        // When not moving, probe just below the feet so standing on a block isn't mistaken for being airborne.
        if !self.on_ground && self.velocity_y <= 0.0 {
            self.on_ground = player_collides(world, pos + Vec3::new(0.0, -0.05, 0.0));
        }
    }

    /// Relative mouse movement -> look around.
    fn look(&mut self, dx: f32, dy: f32) {
        let sensitivity = MOUSE_SENSITIVITY * self.settings.sensitivity();
        self.camera.yaw -= dx * sensitivity;
        self.camera.pitch = (self.camera.pitch + dy * sensitivity).clamp(-1.55, 1.55);
    }

    /// Grab the mouse into the window (for first person); on failure fall back to holding the left button and dragging.
    fn grab_cursor(&mut self) {
        let Some(window) = &self.window else {
            return;
        };
        let locked = window.set_cursor_grab(CursorGrabMode::Locked).is_ok()
            || window.set_cursor_grab(CursorGrabMode::Confined).is_ok();
        self.grabbed = locked;
        if locked {
            let _ = window.set_cursor_visible(false);
        } else {
            eprintln!("Mouse grab failed; hold the left button and drag to look around");
        }
    }

    /// Release the mouse (on window close / focus loss).
    fn release_cursor(&mut self) {
        if let Some(window) = &self.window {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            let _ = window.set_cursor_visible(true);
        }
        self.grabbed = false;
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Rust + OpenGL Endless World")
            .with_inner_size(winit::dpi::LogicalSize::new(900.0, 640.0));

        let window = match event_loop.create_window(attrs) {
            Ok(window) => window,
            Err(e) => {
                eprintln!("failed to create window: {e}");
                event_loop.exit();
                return;
            }
        };

        match GlState::new(&window) {
            Ok(state) => {
                window.request_redraw();
                self.window = Some(window);
                self.state = Some(state);
            }
            Err(e) => {
                eprintln!("OpenGL init failed: {e}");
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        // In benchmark mode only exit, resize and redraw are kept, so the view stays fixed and results are reproducible.
        if self.bench.is_some()
            && !matches!(
                &event,
                WindowEvent::RedrawRequested
                    | WindowEvent::Resized(_)
                    | WindowEvent::CloseRequested
            )
        {
            if let WindowEvent::KeyboardInput { event, .. } = &event {
                if event.physical_key == PhysicalKey::Code(KeyCode::Escape) {
                    event_loop.exit();
                }
            }
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                self.release_cursor();
                event_loop.exit();
            }
            WindowEvent::Focused(false) => {
                self.keys.clear();
                // When focus is lost the system releases the mouse grab by itself.
                self.grabbed = false;
            }
            WindowEvent::Focused(true) => {
                if !self.grabbed && !self.paused && !self.inventory_open {
                    self.grab_cursor();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    if event.state == ElementState::Pressed {
                        if event.repeat {
                            return;
                        }
                        // Esc: close the menu when paused, open it while in game (in benchmark the upper branch exits directly).
                        if code == KeyCode::Escape {
                            if self.inventory_open {
                                self.close_inventory();
                            } else if self.paused {
                                if self.settings_open {
                                    self.settings_open = false;
                                    println!("Settings screen closed");
                                } else {
                                    self.close_menu();
                                }
                            } else {
                                self.open_menu();
                            }
                            return;
                        }
                        if self.paused {
                            return;
                        }
                        if self.inventory_open {
                            if code == KeyCode::KeyE {
                                self.close_inventory();
                            }
                            return;
                        }
                        match code {
                            KeyCode::F1 => {
                                self.hide_hud = !self.hide_hud;
                                println!("HUD: {}", if self.hide_hud { "hidden" } else { "shown" });
                            }
                            KeyCode::F3 => {
                                self.debug = !self.debug;
                                println!(
                                    "F3 debug info: {}",
                                    if self.debug { "on" } else { "off" }
                                );
                            }
                            KeyCode::F11 => self.toggle_fullscreen(),
                            KeyCode::Tab => {
                                self.show_help = !self.show_help;
                            }
                            KeyCode::KeyC => {
                                self.cull = !self.cull;
                                println!(
                                    "Frustum culling: {}",
                                    if self.cull { "on" } else { "off" }
                                );
                            }
                            KeyCode::KeyF => self.toggle_fly(),
                            KeyCode::KeyE => self.open_inventory(),
                            KeyCode::KeyR => {
                                let new_seed = random_seed();
                                set_world_seed(new_seed);
                                println!("New world seed: {new_seed}");
                                if let Some(state) = &mut self.state {
                                    state.world.reset(&state.gl);
                                }
                            }
                            KeyCode::Digit1
                            | KeyCode::Digit2
                            | KeyCode::Digit3
                            | KeyCode::Digit4
                            | KeyCode::Digit5
                            | KeyCode::Digit6
                            | KeyCode::Digit7
                            | KeyCode::Digit8
                            | KeyCode::Digit9 => {
                                let n = match code {
                                    KeyCode::Digit1 => 0,
                                    KeyCode::Digit2 => 1,
                                    KeyCode::Digit3 => 2,
                                    KeyCode::Digit4 => 3,
                                    KeyCode::Digit5 => 4,
                                    KeyCode::Digit6 => 5,
                                    KeyCode::Digit7 => 6,
                                    KeyCode::Digit8 => 7,
                                    _ => 8,
                                };
                                self.hotbar = n;
                                println!("Hotbar: {} {}", n + 1, HOTBAR_NAMES[n]);
                            }
                            _ => {
                                self.keys.insert(code);
                            }
                        }
                    } else {
                        self.keys.remove(&code);
                    }
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(state) = &mut self.state {
                    if let (Some(w), Some(h)) =
                        (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                    {
                        state.resize(w, h);
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - self.last_frame).as_secs_f32().min(0.1);
                self.last_frame = now;

                if self.bench.is_some() {
                    // Benchmark keeps a fixed view so two runs compare the same image.
                    self.camera = Camera::new();
                } else if !self.paused && !self.inventory_open {
                    self.update_player(dt);
                }

                // FPS stats: average over 0.5 second intervals.
                self.fps_frames += 1;
                let fps_elapsed = now.duration_since(self.fps_time).as_secs_f32();
                if fps_elapsed >= 0.5 {
                    self.fps = self.fps_frames as f32 / fps_elapsed;
                    self.fps_frames = 0;
                    self.fps_time = now;
                }

                let pos = self.camera.position;
                let mut stats = DrawStats::default();
                let fov = self.settings.fov_degrees();
                let render_distance = self.settings.render_distance();
                if let Some(state) = &mut self.state {
                    state.world.update(&state.gl, pos, render_distance);
                    stats = state.render_world(&self.camera, self.cull, fov, render_distance);
                }
                self.last_stats = stats;

                // GUI goes on top of the 3D scene.
                let ui = self.build_ui(stats);
                if let Some(state) = &self.state {
                    state.draw_ui(&ui);
                    state.present();
                }
                self.ui_cache = ui;

                if let Some(bench) = &mut self.bench {
                    let screen = self.state.as_ref().map_or((0, 0), |s| (s.width, s.height));
                    if bench.tick(now, dt, stats, event_loop, screen) {
                        self.bench = None;
                    }
                }

                if let Some(window) = &self.window {
                    if now.duration_since(self.last_title) > Duration::from_millis(250) {
                        let meshes = self.state.as_ref().map_or(0, |s| s.world.mesh_count());
                        let biome = column(pos.x.floor() as i32, pos.z.floor() as i32).biome;
                        window.set_title(&format!(
                            "Rust + OpenGL Endless World | Pos ({:.0}, {:.0}, {:.0}) | {} chunks | {} | Seed {} | {:.0} FPS | Cull {}",
                            pos.x,
                            pos.y,
                            pos.z,
                            meshes,
                            biome.name(),
                            world_seed(),
                            self.fps,
                            if self.cull { "on" } else { "off" }
                        ));
                        self.last_title = now;
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => {
                if self.inventory_open {
                    if button == MouseButton::Left {
                        self.inventory_click();
                    }
                    return;
                }
                if self.paused {
                    if button == MouseButton::Left {
                        if let Some(action) = self.menu_action_at() {
                            self.run_menu_action(action, event_loop);
                        }
                    }
                    return;
                }
                match button {
                    MouseButton::Left => {
                        self.left_pressed = true;
                        // Only grab the mouse when the window has focus and is clicked, so we don't lock the cursor while in the background.
                        if !self.grabbed
                            && self
                                .window
                                .as_ref()
                                .is_some_and(|window| window.has_focus())
                        {
                            self.grab_cursor();
                        } else if self.grabbed {
                            self.break_target();
                        }
                    }
                    MouseButton::Right => {
                        if self.grabbed {
                            self.place_selected();
                        }
                    }
                    MouseButton::Middle => {
                        if self.grabbed {
                            self.pick_target();
                        }
                    }
                    _ => {}
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.left_pressed = false;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.bench.is_some() || self.paused || self.inventory_open {
                    return;
                }
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => pos.y as f32,
                };
                let n = HOTBAR_BLOCKS.len();
                if y > 0.0 {
                    self.hotbar = (self.hotbar + n - 1) % n;
                } else if y < 0.0 {
                    self.hotbar = (self.hotbar + 1) % n;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = (position.x as f32, position.y as f32);
                // Once the mouse is grabbed, DeviceEvent::MouseMotion provides relative motion;
                // if the grab failed, hold the left button and drag to look around.
                if !self.grabbed && self.left_pressed {
                    if let Some((lx, ly)) = self.last_cursor {
                        let dx = (position.x - lx) as f32;
                        let dy = (position.y - ly) as f32;
                        self.look(dx, dy);
                    }
                }
                self.last_cursor = Some((position.x, position.y));
            }
            _ => {}
        }
    }

    /// Relative mouse motion while grabbed (first-person look).
    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: DeviceEvent,
    ) {
        if self.bench.is_some() || !self.grabbed {
            return;
        }
        if let DeviceEvent::MouseMotion { delta } = event {
            self.look(delta.0 as f32, delta.1 as f32);
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}
