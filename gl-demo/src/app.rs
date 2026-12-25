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
use crate::inventory::{
    APPLE, BACKPACK_SLOTS, GameMode, HOTBAR_SLOTS, Inventory, ItemStack, item_icon, item_name,
};
use crate::player::{
    Camera, FLY_SPEED, GRAVITY, HOTBAR_BLOCKS, HOTBAR_NAMES, JUMP_SPEED, MAX_FALL,
    MOUSE_SENSITIVITY, PLAYER_HALF_WIDTH, PLAYER_HEIGHT, REACH, SPRINT_SPEED, WALK_SPEED,
    find_spawn_column, player_collides, raycast_block,
};
use crate::renderer::{DrawStats, GlState};
use crate::settings::Settings;
use crate::survival::{
    APPLE_HUNGER, DamageReason, MAX_AIR, MAX_HEALTH, MAX_HUNGER, Survival, fall_damage,
};
use crate::terrain::{column, set_world_seed, world_seed};
use crate::ui::Ui;
use crate::world::{
    AIR, CHUNK_X, CHUNK_Y, CHUNK_Z, COBBLESTONE, DIRT, GRASS, LEAVES, PLANKS, SAND, SNOW, STONE,
    WATER, WOOD,
};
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

/// A click on the death screen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DeathAction {
    Respawn,
    Quit,
}

/// The survival block currently being mined (left mouse button held).
#[derive(Clone, Copy)]
struct MiningProgress {
    pos: (i32, i32, i32),
    progress: f32,
}

/// Seven-row pixel heart used by the survival HUD.
const HEART_PATTERN: [&str; 7] = [
    ".##.##.", "#######", "#######", "#######", ".#####.", "..###..", "...#...",
];
/// Seven-row bubble ring shown while the player is underwater.
const BUBBLE_PATTERN: [&str; 7] = [
    "..###..", ".#...#.", "#.....#", "#.....#", "#.....#", ".#...#.", "..###..",
];

/// Seconds of holding the left mouse button needed to break one block in Survival.
fn block_break_time(kind: u8) -> f32 {
    match kind {
        GRASS => 0.75,
        DIRT => 0.6,
        SAND => 0.5,
        SNOW => 0.25,
        LEAVES => 0.3,
        WOOD => 2.0,
        PLANKS => 1.8,
        COBBLESTONE => 4.5,
        STONE => 5.0,
        _ => 1.0,
    }
}

/// The item a broken block leaves behind when playing Survival.
fn block_drop(kind: u8) -> u8 {
    match kind {
        GRASS => DIRT,
        STONE => COBBLESTONE,
        _ => kind,
    }
}

/// Draw a small pixel-art shape from a '#' map using solid UI rectangles.
fn draw_pixel_shape(ui: &mut Ui, x: f32, y: f32, cell: f32, rows: &[&str], color: [f32; 4]) {
    for (row, line) in rows.iter().enumerate() {
        for (col, ch) in line.chars().enumerate() {
            if ch == '#' {
                ui.rect(
                    x + col as f32 * cell,
                    y + row as f32 * cell,
                    cell,
                    cell,
                    color,
                );
            }
        }
    }
}

/// Draw one heart: state 0 = empty, 1 = half, 2 = full.
fn draw_heart(ui: &mut Ui, x: f32, y: f32, cell: f32, state: i32) {
    // A slightly inflated dark silhouette gives the heart a crisp outline on any background.
    for (row, line) in HEART_PATTERN.iter().enumerate() {
        for (col, ch) in line.chars().enumerate() {
            if ch == '#' {
                ui.rect(
                    x + col as f32 * cell - 1.0,
                    y + row as f32 * cell - 1.0,
                    cell + 2.0,
                    cell + 2.0,
                    [0.05, 0.015, 0.02, 0.92],
                );
            }
        }
    }
    for (row, line) in HEART_PATTERN.iter().enumerate() {
        for (col, ch) in line.chars().enumerate() {
            if ch != '#' {
                continue;
            }
            let lit = state == 2 || (state == 1 && col <= 3);
            let color = if lit {
                [0.88, 0.16, 0.19, 1.0]
            } else {
                [0.24, 0.055, 0.07, 0.92]
            };
            ui.rect(
                x + col as f32 * cell,
                y + row as f32 * cell,
                cell,
                cell,
                color,
            );
        }
    }
    if state >= 1 {
        let shine = [1.0, 0.52, 0.52, 1.0];
        ui.rect(x + cell, y + cell, cell, cell, shine);
        if state == 2 {
            ui.rect(x + cell, y + 2.0 * cell, cell, cell, [1.0, 0.66, 0.64, 1.0]);
        }
    }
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
    /// Health, hunger, air supply and their timers (used in Survival mode).
    survival: Survival,
    /// Whether the player is on the You Died screen.
    dead: bool,
    /// Where the player is placed after a respawn.
    spawn_point: Vec3,
    /// Distance fallen since leaving the ground/jump apex, for fall damage.
    fall_distance: f32,
    /// Survival block breaking progress while the left mouse button is held.
    mining: Option<MiningProgress>,
    /// Small deterministic random generator used for leaf drops.
    rng_state: u32,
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
            survival: Survival::new(),
            dead: false,
            spawn_point: Vec3::ZERO,
            fall_distance: 0.0,
            mining: None,
            rng_state: random_seed(),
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
            format!(
                "HEALTH {}/{}   HUNGER {}/{}   AIR {:.1}/{:.0}",
                self.survival.health,
                MAX_HEALTH,
                self.survival.hunger,
                MAX_HUNGER,
                self.survival.air,
                MAX_AIR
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

        if self.dead {
            self.build_death_screen(&mut ui, wf, hf);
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

            if self.mode == GameMode::Survival {
                let flash = self.survival.hurt_flash.min(1.0);
                if flash > 0.0 {
                    ui.rect(0.0, 0.0, wf, hf, [0.82, 0.05, 0.04, flash * 0.32]);
                }
                self.build_survival_hud(&mut ui, wf, hf);
                self.build_mining_overlay(&mut ui, wf, hf);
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
            if let Some(icon_index) = item_icon(stack.kind) {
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
            self.selected_item_name(),
        );
    }

    /// Name of the item in the selected hotbar slot for the current mode.
    fn selected_item_name(&self) -> &'static str {
        match self.mode {
            GameMode::Survival => self
                .inventory
                .hotbar(self.hotbar)
                .map_or("EMPTY", |stack| item_name(stack.kind)),
            GameMode::Creative => HOTBAR_NAMES[self.hotbar],
        }
    }

    /// Survival status icons: ten hearts on the left and ten apples (hunger) on the right.
    fn build_survival_hud(&self, ui: &mut Ui, w: f32, h: f32) {
        let slot = 46.0f32;
        let gap = 4.0f32;
        let total = HOTBAR_SLOTS as f32 * slot + (HOTBAR_SLOTS - 1) as f32 * gap;
        let x0 = ((w - total) * 0.5).floor();
        let row_y = h - 58.0 - 20.0;
        let hearts = MAX_HEALTH / 2;
        let health = self.survival.health.clamp(0, MAX_HEALTH);
        for i in 0..hearts {
            let value = health - i * 2;
            let state = if value >= 2 {
                2
            } else if value == 1 {
                1
            } else {
                0
            };
            draw_heart(ui, x0 + i as f32 * 16.0, row_y, 2.0, state);
        }

        let icon = 14.0f32;
        let step = 16.0f32;
        let food_x = x0 + total - (hearts as f32 * step - 2.0);
        for i in 0..hearts {
            let threshold = (i as i32 + 1) * 2;
            let full = self.survival.hunger >= threshold;
            let color = if full {
                [1.0, 1.0, 1.0, 1.0]
            } else {
                [0.36, 0.36, 0.40, 0.42]
            };
            ui.block_icon_tinted(food_x + i as f32 * step, row_y, icon, 9, color);
        }

        // Bubble row above the hunger icons while the air supply is not full.
        if self.survival.air < MAX_AIR - 0.05 {
            let bubbles = 10;
            let ratio = self.survival.air / MAX_AIR;
            let remaining = (ratio * bubbles as f32).ceil() as usize;
            let by = row_y - 15.0;
            for i in 0..bubbles {
                let bx = food_x + i as f32 * step;
                let color = if i < remaining {
                    [0.62, 0.86, 1.0, 0.95]
                } else {
                    [0.20, 0.25, 0.30, 0.55]
                };
                draw_pixel_shape(ui, bx + 1.5, by, 1.4, &BUBBLE_PATTERN, color);
            }
        }
    }

    /// A small progress bar under the crosshair while a survival block is being mined.
    fn build_mining_overlay(&self, ui: &mut Ui, w: f32, h: f32) {
        let Some(mining) = self.mining else {
            return;
        };
        let progress = mining.progress.clamp(0.0, 1.0);
        let bw = 96.0f32;
        let bh = 5.0f32;
        let bx = ((w - bw) * 0.5).floor();
        let by = (h * 0.5).floor() + 30.0;
        ui.rect(
            bx - 1.0,
            by - 1.0,
            bw + 2.0,
            bh + 2.0,
            [0.02, 0.02, 0.03, 0.85],
        );
        ui.rect(bx, by, bw * progress, bh, [0.98, 0.84, 0.42, 0.95]);
    }

    /// The two clickable buttons on the You Died screen.
    fn death_buttons(
        &self,
        w: f32,
        h: f32,
    ) -> [(DeathAction, f32, f32, f32, f32, &'static str); 2] {
        let bw = 280.0f32;
        let bh = 44.0f32;
        let gap = 12.0f32;
        let x = ((w - bw) * 0.5).floor();
        let y = (h * 0.5).floor() - 8.0;
        [
            (DeathAction::Respawn, x, y, bw, bh, "RESPAWN"),
            (DeathAction::Quit, x, y + bh + gap, bw, bh, "QUIT GAME"),
        ]
    }

    fn build_death_screen(&self, ui: &mut Ui, w: f32, h: f32) {
        ui.rect(0.0, 0.0, w, h, [0.22, 0.015, 0.02, 0.70]);
        ui.text_centered(w * 0.5, h * 0.20, 4.0, [1.0, 0.24, 0.20, 1.0], "YOU DIED!");
        ui.text_centered(
            w * 0.5,
            h * 0.20 + 48.0,
            1.8,
            [1.0, 0.86, 0.82, 1.0],
            self.survival.death_reason.death_message(),
        );
        ui.text_centered(
            w * 0.5,
            h * 0.20 + 76.0,
            1.4,
            [0.92, 0.70, 0.68, 0.95],
            "YOUR INVENTORY WAS LOST",
        );
        for (action, x, y, bw, bh, label) in self.death_buttons(w, h) {
            let hovered = self.pointer_over(x, y, bw, bh);
            ui.block_button(x, y, bw, bh, hovered);
            ui.text_centered(
                x + bw * 0.5,
                y + (bh - 7.0 * 1.8) * 0.5,
                1.8,
                [1.0, 1.0, 1.0, 1.0],
                label,
            );
            let _ = action;
        }
        ui.text_centered(
            w * 0.5,
            h * 0.5 + 126.0,
            1.2,
            [0.95, 0.82, 0.78, 0.92],
            "PRESS ENTER TO RESPAWN",
        );
    }

    fn death_action_at(&self) -> Option<DeathAction> {
        let (w, h) = self.screen_size();
        self.death_buttons(w as f32, h as f32)
            .into_iter()
            .find_map(|(action, x, y, bw, bh, _)| {
                if self.pointer_over(x, y, bw, bh) {
                    Some(action)
                } else {
                    None
                }
            })
    }

    /// Tab shortcut help panel.
    fn build_help_panel(&self, ui: &mut Ui, w: f32, h: f32) {
        let rows: [(&str, &str); 16] = [
            ("W A S D", "MOVE"),
            ("SPACE", "JUMP / FLY UP"),
            ("SHIFT", "SPRINT / FLY DOWN"),
            ("F", "TOGGLE FLY (CREATIVE ONLY)"),
            ("E", "OPEN INVENTORY"),
            ("1-9 / WHEEL", "SELECT HOTBAR BLOCK"),
            ("LEFT CLICK", "BREAK BLOCK (HOLD IN SURVIVAL)"),
            ("RIGHT CLICK", "PLACE BLOCK / EAT APPLE"),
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
        let name = item_name(stack.kind);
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
                "E / ESC: CLOSE   CLICK A STACK TO SELECT OR SWAP IT INTO THE HOTBAR",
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
                    // If the item is already in the hotbar, select it. Otherwise put it into
                    // the currently selected hotbar slot (the old stack moves to the backpack).
                    let existing = (0..HOTBAR_SLOTS).find(|&slot| {
                        self.inventory
                            .hotbar(slot)
                            .is_some_and(|s| s.kind == stack.kind)
                    });
                    if let Some(index) = existing {
                        if self.hotbar != index {
                            self.hotbar = index;
                            println!("Selected item: {}", item_name(stack.kind));
                        }
                    } else if self.inventory.swap_with_hotbar(i, self.hotbar) {
                        println!(
                            "Moved {} to hotbar slot {}",
                            item_name(stack.kind),
                            self.hotbar + 1
                        );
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

    /// F key / menu: toggle walking <-> flying (Creative only; Survival has no flight).
    fn toggle_fly(&mut self) {
        if self.mode != GameMode::Creative {
            println!("Fly is only available in Creative mode");
            return;
        }
        self.fly = !self.fly;
        self.velocity_y = 0.0;
        self.on_ground = false;
        self.fall_distance = 0.0;
        println!("Fly mode: {}", if self.fly { "on" } else { "off" });
    }

    /// Switch between Survival and Creative (the inventory tabs and pause menu use this).
    fn cycle_game_mode(&mut self) {
        self.set_game_mode(self.mode.next());
    }

    fn set_game_mode(&mut self, mode: GameMode) {
        if self.mode != mode {
            self.mode = mode;
            if mode == GameMode::Survival {
                self.fly = false;
            }
            self.velocity_y = 0.0;
            self.fall_distance = 0.0;
            self.mining = None;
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

    /// Remove a block after it has fully cracked, collect its drop in Survival and sometimes find an apple in leaves.
    fn finish_break(&mut self, hit: (i32, i32, i32), kind: u8) {
        let Some(state) = &mut self.state else {
            return;
        };
        if !state.world.edit_block(&state.gl, hit.0, hit.1, hit.2, AIR) {
            return;
        }
        println!("Broke block: {} {} {}", hit.0, hit.1, hit.2);
        if self.mode == GameMode::Survival {
            if !self.inventory.add_block(block_drop(kind)) {
                println!("Inventory full; block not collected");
            }
            if kind == LEAVES && self.next_rand() % 100 < 15 {
                if self.inventory.add_block(APPLE) {
                    println!("Found an apple in the leaves!");
                } else {
                    println!("Inventory full; the apple was lost");
                }
            }
        }
    }

    /// Tiny deterministic LCG used for leaf drop rolls.
    fn next_rand(&mut self) -> u32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(1664525)
            .wrapping_add(1013904223);
        self.rng_state >> 16
    }

    /// One step of Survival mining: hold the left mouse button on a block until its crack meter fills.
    fn update_mining(&mut self, dt: f32) {
        if self.mode != GameMode::Survival
            || self.dead
            || self.paused
            || self.inventory_open
            || !self.left_pressed
            || !self.grabbed
        {
            self.mining = None;
            return;
        }
        let Some(hit) = self.state.as_ref().and_then(|state| {
            raycast_block(
                &state.world,
                self.camera.eye(),
                self.camera.forward(),
                REACH,
            )
            .map(|(hit, _)| hit)
        }) else {
            self.mining = None;
            return;
        };
        let kind = self
            .state
            .as_ref()
            .map_or(AIR, |state| state.world.block(hit.0, hit.1, hit.2));
        if kind == AIR {
            self.mining = None;
            return;
        }
        let mut progress = match self.mining {
            Some(mining) if mining.pos == hit => mining.progress,
            _ => 0.0,
        };
        progress += dt / block_break_time(kind);
        if progress >= 1.0 {
            self.mining = None;
            self.finish_break(hit, kind);
        } else {
            self.mining = Some(MiningProgress { pos: hit, progress });
            if self.mode == GameMode::Survival {
                self.survival.add_exhaustion(dt * 0.02);
            }
        }
    }

    /// Left click / tap: break the block pointed at within 6 m of the crosshair.
    /// Creative breaks it instantly; Survival holds a crack meter in update_mining.
    fn break_target(&mut self) {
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
        self.finish_break(hit, kind);
    }

    /// Right click: place the selected block, or eat the selected apple in Survival.
    fn place_selected(&mut self) {
        if self.mode == GameMode::Survival
            && self
                .inventory
                .hotbar(self.hotbar)
                .is_some_and(|stack| stack.kind == APPLE)
        {
            self.eat_selected();
            return;
        }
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

    /// Right click while holding an apple: restore hunger and eat one apple.
    fn eat_selected(&mut self) {
        let Some(stack) = self.inventory.hotbar(self.hotbar) else {
            return;
        };
        if stack.kind != APPLE {
            return;
        }
        if self.survival.eat(APPLE_HUNGER) {
            self.inventory.take_from_hotbar(self.hotbar);
            println!("Ate APPLE. Hunger {}/{}", self.survival.hunger, MAX_HUNGER);
        } else {
            println!("Hunger is full");
        }
    }

    /// Apply damage from any Survival source and show the death screen if health reaches zero.
    fn damage_player(&mut self, amount: i32, reason: DamageReason) {
        if self.mode != GameMode::Survival || self.dead || amount <= 0 {
            return;
        }
        let died = self.survival.apply_damage(amount, reason);
        self.survival.add_exhaustion(amount as f32 * 0.1);
        println!(
            "Hurt: {} damage ({}) | Health {}/{}",
            amount,
            reason.name(),
            self.survival.health,
            MAX_HEALTH
        );
        if died {
            self.die(reason);
        }
    }

    /// Enter the You Died state: release the mouse, lose the inventory and stop player physics.
    fn die(&mut self, reason: DamageReason) {
        if self.dead {
            return;
        }
        self.dead = true;
        self.survival.death_reason = reason;
        self.keys.clear();
        self.left_pressed = false;
        self.mining = None;
        self.inventory_open = false;
        self.paused = false;
        self.settings_open = false;
        self.show_help = false;
        self.fly = false;
        self.velocity_y = 0.0;
        self.on_ground = false;
        self.inventory.clear();
        self.release_cursor();
        println!("You died: {}", reason.death_message());
    }

    /// Respawn with full health/hunger/air at the world spawn; the old inventory was lost.
    fn respawn(&mut self) {
        if !self.dead {
            return;
        }
        self.dead = false;
        self.survival.reset();
        self.fall_distance = 0.0;
        self.mining = None;
        self.velocity_y = 0.0;
        self.on_ground = false;
        self.fly = false;
        self.keys.clear();
        self.left_pressed = false;
        self.hotbar = 0;
        if self.spawn_point == Vec3::ZERO {
            self.camera = Camera::new();
            self.spawn_placed = false;
        } else {
            self.camera.position = self.spawn_point;
            self.camera.yaw = 0.0;
            self.camera.pitch = -0.10;
        }
        self.grab_cursor();
        println!("Respawned at world spawn");
    }

    /// Click handling for the two buttons on the death screen.
    fn run_death_action(&mut self, action: DeathAction, event_loop: &ActiveEventLoop) {
        match action {
            DeathAction::Respawn => self.respawn(),
            DeathAction::Quit => {
                self.release_cursor();
                event_loop.exit();
            }
        }
    }

    /// Survival upkeep: hunger, oxygen, drowning, starvation and natural regeneration.
    fn update_survival(&mut self, dt: f32) {
        if self.mode != GameMode::Survival || self.dead {
            return;
        }
        let underwater = self.state.as_ref().is_some_and(|state| {
            let eye = self.camera.eye();
            state.world.block(
                eye.x.floor() as i32,
                eye.y.floor() as i32,
                eye.z.floor() as i32,
            ) == WATER
        });
        let had_air = self.survival.air > 0.0;
        let event = self.survival.tick(dt, underwater);
        if had_air && self.survival.air <= 0.0 {
            println!("Air supply ran out!");
        }
        if let Some(reason) = event {
            println!(
                "Hurt: {} (health {}/{})",
                reason.name(),
                self.survival.health,
                MAX_HEALTH
            );
            if self.survival.health <= 0 {
                self.die(reason);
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

    /// First-person movement: WASD walks horizontally, Space jumps / swims up, Shift sprints.
    /// In water the player paddles slowly; on land gravity and falling are simulated and
    /// large falls hurt in Survival. F (Creative only) toggles flying.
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
            self.spawn_point = self.camera.position;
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

        let shift_down =
            self.keys.contains(&KeyCode::ShiftLeft) || self.keys.contains(&KeyCode::ShiftRight);
        let jumping = self.keys.contains(&KeyCode::Space);

        if self.fly {
            // Flight is only reachable in Creative (toggle_fly blocks it in Survival).
            if jumping {
                wish += Vec3::Y;
            }
            if shift_down {
                wish -= Vec3::Y;
            }
            if wish.length_squared() > 0.0 {
                self.camera.position += wish.normalize() * FLY_SPEED * dt;
            }
            return;
        }

        let can_sprint = self.mode != GameMode::Survival || self.survival.hunger > 6;
        let sprint = shift_down && can_sprint;

        // Water covers the feet or the eyes: swim with reduced gravity and slower horizontal speed.
        let eye = self.camera.eye();
        let feet_block = world.block(
            self.camera.position.x.floor() as i32,
            (self.camera.position.y + 0.1).floor() as i32,
            self.camera.position.z.floor() as i32,
        );
        let head_block = world.block(
            eye.x.floor() as i32,
            eye.y.floor() as i32,
            eye.z.floor() as i32,
        );
        let in_water = feet_block == WATER || head_block == WATER;

        // Horizontal movement: handle each axis separately so a wall only blocks that one axis.
        let before_horizontal = self.camera.position;
        let speed = if sprint { SPRINT_SPEED } else { WALK_SPEED };
        let speed = if in_water { speed * 0.6 } else { speed };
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
        if self.mode == GameMode::Survival {
            let after = self.camera.position;
            let moved = Vec3::new(
                after.x - before_horizontal.x,
                0.0,
                after.z - before_horizontal.z,
            )
            .length();
            if moved > 0.0 {
                self.survival
                    .add_exhaustion(moved * if sprint { 0.06 } else { 0.005 });
            }
        }

        let was_on_ground = self.on_ground;
        let mut landed = false;

        if in_water {
            // Swimming: Space paddles up, the water slows sinking and breaks any fall.
            if jumping {
                self.velocity_y = (self.velocity_y + GRAVITY * 0.85 * dt).min(3.4);
            }
            self.velocity_y = (self.velocity_y - GRAVITY * 0.18 * dt).max(-4.0);
            let dy = self.velocity_y * dt;
            let mut pos = self.camera.position;
            pos.y += dy;
            if player_collides(world, pos) {
                pos.y = self.camera.position.y;
                self.velocity_y = 0.0;
            }
            self.camera.position = pos;
            self.on_ground = false;
            self.fall_distance = 0.0;
            if self.velocity_y <= 0.0 && player_collides(world, pos + Vec3::new(0.0, -0.05, 0.0)) {
                self.on_ground = true;
            }
        } else {
            // Jumping + gravity on land.
            if self.on_ground && jumping {
                self.velocity_y = JUMP_SPEED;
                self.on_ground = false;
                self.fall_distance = 0.0;
                if self.mode == GameMode::Survival {
                    self.survival
                        .add_exhaustion(if sprint { 0.15 } else { 0.05 });
                }
            }
            self.velocity_y = (self.velocity_y - GRAVITY * dt).max(-MAX_FALL);
            let dy = self.velocity_y * dt;
            let mut pos = self.camera.position;
            pos.y += dy;
            if !was_on_ground && self.velocity_y < 0.0 {
                self.fall_distance += -dy;
            }
            if player_collides(world, pos) {
                // Hit ground/ceiling: revert to the old position and zero vertical velocity.
                pos.y = self.camera.position.y;
                if self.velocity_y < 0.0 {
                    if !was_on_ground {
                        landed = true;
                    }
                    self.on_ground = true;
                }
                self.velocity_y = 0.0;
            } else {
                self.on_ground = false;
            }
            self.camera.position = pos;

            // When not moving, probe just below the feet so standing on a block isn't mistaken for being airborne.
            if !self.on_ground && self.velocity_y <= 0.0 {
                if player_collides(world, pos + Vec3::new(0.0, -0.05, 0.0)) {
                    if !was_on_ground {
                        landed = true;
                    }
                    self.on_ground = true;
                }
            }
        }

        let mut fall_damage_amount = 0;
        if landed {
            fall_damage_amount = fall_damage(self.fall_distance);
            self.fall_distance = 0.0;
            let pos = self.camera.position;
            // Landing in water (even one block deep) is always safe.
            let feet = world.block(
                pos.x.floor() as i32,
                (pos.y + 0.1).floor() as i32,
                pos.z.floor() as i32,
            );
            if feet == WATER {
                fall_damage_amount = 0;
            }
        }

        if fall_damage_amount > 0 && self.mode == GameMode::Survival {
            self.damage_player(fall_damage_amount, DamageReason::Fall);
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
                self.left_pressed = false;
                self.mining = None;
                // When focus is lost the system releases the mouse grab by itself.
                self.grabbed = false;
            }
            WindowEvent::Focused(true) => {
                if !self.grabbed && !self.paused && !self.inventory_open && !self.dead {
                    self.grab_cursor();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    if event.state == ElementState::Pressed {
                        if event.repeat {
                            return;
                        }
                        if self.dead {
                            if code == KeyCode::Enter || code == KeyCode::Space {
                                self.respawn();
                            }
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
                } else if !self.paused && !self.inventory_open && !self.dead {
                    self.update_player(dt);
                    self.update_survival(dt);
                    self.update_mining(dt);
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
                if self.dead {
                    if button == MouseButton::Left {
                        if let Some(action) = self.death_action_at() {
                            self.run_death_action(action, event_loop);
                        }
                    }
                    return;
                }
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
                        } else if self.grabbed && self.mode == GameMode::Creative {
                            // Creative breaks blocks instantly; Survival mines while the button is held.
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
                self.mining = None;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.bench.is_some() || self.paused || self.inventory_open || self.dead {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survival_eating_uses_the_held_apple_only_when_hungry() {
        let mut app = App::new(true, None);
        assert!(app.inventory.swap_with_hotbar(9, 0));
        assert_eq!(app.inventory.hotbar(0).unwrap().kind, APPLE);
        let apples = app.inventory.hotbar(0).unwrap().count;

        // At full hunger the apple must not be consumed.
        app.eat_selected();
        assert_eq!(app.survival.hunger, MAX_HUNGER);
        assert_eq!(app.inventory.hotbar(0).unwrap().count, apples);

        app.survival.hunger = 16;
        app.eat_selected();
        assert_eq!(app.survival.hunger, 20);
        assert_eq!(app.inventory.hotbar(0).unwrap().count, apples - 1);

        // Eating while hungry keeps restoring hunger until the stack is empty.
        app.survival.hunger = 0;
        for expected_hunger in [4, 8, 12, 16] {
            app.eat_selected();
            assert_eq!(app.survival.hunger, expected_hunger);
        }
        if apples == 5 {
            assert!(app.inventory.hotbar(0).is_none());
        }
    }

    #[test]
    fn starvation_kills_clears_the_inventory_and_respawn_restores_the_player() {
        let mut app = App::new(true, None);
        app.survival.hunger = 0;
        app.survival.health = 1;
        app.update_survival(4.0);
        assert!(app.dead);
        assert_eq!(app.survival.death_reason, DamageReason::Starve);
        assert_eq!(app.survival.health, 0);
        assert!(app.inventory.hotbar(0).is_none());
        assert!(app.inventory.backpack(9).is_none());

        app.respawn();
        assert!(!app.dead);
        assert_eq!(app.survival.health, MAX_HEALTH);
        assert_eq!(app.survival.hunger, MAX_HUNGER);
        assert_eq!(app.survival.air, MAX_AIR);
    }

    #[test]
    fn only_creative_can_fly_and_survival_takes_fall_damage() {
        let mut app = App::new(true, None);
        app.toggle_fly();
        assert!(!app.fly);
        app.damage_player(5, DamageReason::Fall);
        assert_eq!(app.survival.health, 15);

        app.set_game_mode(GameMode::Creative);
        app.toggle_fly();
        assert!(app.fly);
        app.set_game_mode(GameMode::Survival);
        assert!(!app.fly);
    }

    #[test]
    fn block_break_times_follow_hardness_and_stone_drops_cobblestone() {
        assert!(block_break_time(STONE) > block_break_time(WOOD));
        assert!(block_break_time(WOOD) > block_break_time(DIRT));
        assert!(block_break_time(DIRT) > block_break_time(SNOW));
        assert_eq!(block_drop(GRASS), DIRT);
        assert_eq!(block_drop(STONE), COBBLESTONE);
        assert_eq!(block_drop(LEAVES), LEAVES);
    }
}
