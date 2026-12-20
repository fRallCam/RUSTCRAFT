use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glam::camera::rh::proj::opengl::perspective;
use glam::camera::rh::view::look_at_mat4;
use glam::{Mat4, Vec3, Vec4};
use glutin::config::ConfigTemplateBuilder;
use glutin::context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version};
use glutin::display::{Display, DisplayApiPreference};
use glutin::prelude::*;
use glutin::surface::{Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use glow::HasContext;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

// Chunk size: 16 x 16 x 312, with each block 1 metre across.
const CHUNK_X: usize = 16;
const CHUNK_Z: usize = 16;
const CHUNK_Y: usize = 312;

// Endless world / view-distance loading: only generate and render chunks around the camera.
// RENDER_DISTANCE is the render radius in chunks; DATA_RADIUS is one ring larger,
// so boundary chunks always have complete data when querying neighbours.
const RENDER_DISTANCE: i32 = 8;
const DATA_RADIUS: i32 = RENDER_DISTANCE + 1;
// Max data chunks to generate / chunk meshes to build per frame, to avoid stutter.
const LOAD_BUDGET: usize = 8;
const MESH_BUDGET: usize = 8;

// First-person player dimensions and physics parameters (units: metres, seconds).
const PLAYER_EYE: f32 = 1.62;      // eye height above the feet
const PLAYER_HALF_WIDTH: f32 = 0.30; // half body width
const PLAYER_HEIGHT: f32 = 1.80;   // total body height
const WALK_SPEED: f32 = 5.5;       // walking speed
const SPRINT_SPEED: f32 = 9.5;     // Shift sprint / fly down
const FLY_SPEED: f32 = 28.0;       // flying speed
const GRAVITY: f32 = 28.0;         // gravitational acceleration
const JUMP_SPEED: f32 = 8.6;       // initial jump velocity
const MAX_FALL: f32 = 60.0;        // max fall speed
const MOUSE_SENSITIVITY: f32 = 0.0022; // mouse sensitivity (radians/pixel)

const AIR: u8 = 0;
const STONE: u8 = 1;
const DIRT: u8 = 2;
const GRASS: u8 = 3;
const WATER: u8 = 4;
const SAND: u8 = 5;
const SNOW: u8 = 6;
const WOOD: u8 = 7;
const LEAVES: u8 = 8;

// Sea level (metres); air below this height is filled with water.
const SEA_LEVEL: i32 = 55;

// Snow line: mountain terrain at or above this height is covered with snow.
const SNOW_LINE: i32 = 96;

// World seed: all noise, biomes and trees derive from it; a new seed is a new world.
static WORLD_SEED: AtomicU32 = AtomicU32::new(0);

fn world_seed() -> u32 {
    WORLD_SEED.load(Ordering::Relaxed)
}

fn set_world_seed(seed: u32) {
    WORLD_SEED.store(seed, Ordering::Relaxed);
}

/// Command-line arguments.
struct Args {
        /// World seed; falls back to a time-based random seed when unspecified.
    seed: Option<u32>,
        /// Terminal benchmark mode: how many seconds to measure from a fixed view (None = don't run benchmark).
    bench_seconds: Option<f32>,
        /// Whether frustum culling is enabled (--no-cull turns it off for a performance comparison).
    cull: bool,
}

fn print_usage() {
    println!("Usage: gl-demo [seed] [--seed <number>] [--bench [seconds]] [--no-cull]");
    println!("  Example: gl-demo --seed 12345   fixed world seed");
    println!("      gl-demo --bench        terminal benchmark, 10 s by default, exits when done");
    println!("      gl-demo --bench 20 --no-cull   run for 20 s with frustum culling off for comparison");
}

/// Parse the command line. Accepts: gl-demo 12345 / --seed 12345 / --seed=12345 / -s 12345 /
/// --bench [seconds] / --bench=<seconds> / --no-cull.
fn parse_args() -> Args {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut parsed = Args {
        seed: None,
        bench_seconds: None,
        cull: true,
    };
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--seed" | "-s" => {
                if let Some(value) = args.get(i + 1).and_then(|v| v.parse::<u32>().ok()) {
                    parsed.seed = Some(value);
                    i += 1;
                }
            }
            "--bench" | "-b" => {
                let seconds = args.get(i + 1).and_then(|v| v.parse::<f32>().ok());
                if seconds.is_some() {
                    i += 1;
                }
                parsed.bench_seconds = Some(seconds.unwrap_or(10.0));
            }
            "--no-cull" => parsed.cull = false,
            "--help" | "-h" => {
                print_usage();
                std::process::exit(0);
            }
            _ => {
                if let Some(value) = arg.strip_prefix("--seed=") {
                    parsed.seed = value.parse().ok();
                } else if let Some(value) = arg.strip_prefix("--bench=") {
                    parsed.bench_seconds = Some(value.parse().unwrap_or(10.0));
                } else if let Ok(value) = arg.parse::<u32>() {
                    parsed.seed = Some(value);
                }
            }
        }
        i += 1;
    }
    parsed
}

/// Without an explicit seed, derive a random seed from the current time.
fn random_seed() -> u32 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x1234_5678);
    ((nanos ^ (nanos >> 32)) & 0xFFFF_FFFF) as u32
}

const VERTEX_SHADER_SRC: &str = r#"#version 330 core
layout (location = 0) in vec3 a_pos;
layout (location = 1) in vec3 a_color;

uniform mat4 u_view_proj;
uniform vec3 u_camera_pos;

out vec3 v_color;
out float v_dist;

void main() {
    gl_Position = u_view_proj * vec4(a_pos, 1.0);
    v_color = a_color;
    v_dist = length(a_pos - u_camera_pos);
}
"#;

const FRAGMENT_SHADER_SRC: &str = r#"#version 330 core
in vec3 v_color;
in float v_dist;

uniform vec2 u_fog;

out vec4 frag_color;

const vec3 SKY = vec3(0.55, 0.72, 0.92);

void main() {
    float fog = smoothstep(u_fog.x, u_fog.y, v_dist);
    frag_color = vec4(mix(v_color, SKY, fog), 1.0);
}
"#;

/// (normal direction, shade factor, four corner offsets from the block centre, CCW when viewed from outside)
const FACES: [([i32; 3], f32, [[f32; 3]; 4]); 6] = [
    (
        [0, 0, 1],
        0.90,
        [
            [-0.5, -0.5, 0.5],
            [0.5, -0.5, 0.5],
            [0.5, 0.5, 0.5],
            [-0.5, 0.5, 0.5],
        ],
    ),
    (
        [0, 0, -1],
        0.80,
        [
            [0.5, -0.5, -0.5],
            [-0.5, -0.5, -0.5],
            [-0.5, 0.5, -0.5],
            [0.5, 0.5, -0.5],
        ],
    ),
    (
        [1, 0, 0],
        0.85,
        [
            [0.5, -0.5, 0.5],
            [0.5, -0.5, -0.5],
            [0.5, 0.5, -0.5],
            [0.5, 0.5, 0.5],
        ],
    ),
    (
        [-1, 0, 0],
        0.85,
        [
            [-0.5, -0.5, -0.5],
            [-0.5, -0.5, 0.5],
            [-0.5, 0.5, 0.5],
            [-0.5, 0.5, -0.5],
        ],
    ),
    (
        [0, 1, 0],
        1.00,
        [
            [-0.5, 0.5, 0.5],
            [0.5, 0.5, 0.5],
            [0.5, 0.5, -0.5],
            [-0.5, 0.5, -0.5],
        ],
    ),
    (
        [0, -1, 0],
        0.55,
        [
            [-0.5, -0.5, -0.5],
            [0.5, -0.5, -0.5],
            [0.5, -0.5, 0.5],
            [-0.5, -0.5, 0.5],
        ],
    ),
];

/// Pseudo-random hash -> 0..1, used by value noise.
fn hash_noise(x: i32, z: i32, seed: u32) -> f32 {
        // Mix the world seed into the hash so a new seed regenerates the entire map.
    let seed = seed ^ world_seed().wrapping_mul(0x9E37_79B9);
    let mut h = (x as u32).wrapping_mul(374761393)
        ^ (z as u32).wrapping_mul(668265263)
        ^ seed.wrapping_mul(1442695041);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16_777_215.0
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// 2D value noise with bilinear interpolation and smoothstep smoothing.
fn value_noise(x: f32, z: f32, seed: u32) -> f32 {
    let xi = x.floor() as i32;
    let zi = z.floor() as i32;
    let tx = smoothstep(x - xi as f32);
    let tz = smoothstep(z - zi as f32);

    let v00 = hash_noise(xi, zi, seed);
    let v10 = hash_noise(xi + 1, zi, seed);
    let v01 = hash_noise(xi, zi + 1, seed);
    let v11 = hash_noise(xi + 1, zi + 1, seed);

    let a = v00 + (v10 - v00) * tx;
    let b = v01 + (v11 - v01) * tx;
    a + (b - a) * tz
}

/// Fractal noise (FBM): sums several octaves of value noise; result roughly in -1..1.
fn fbm(x: f32, z: f32, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut freq = 1.0;
    let mut norm = 0.0;
    for octave in 0..4u32 {
        sum += (value_noise(x * freq, z * freq, seed + octave * 131) - 0.5) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.1;
    }
    sum / norm * 2.0
}

/// Biomes. Heights give ocean/beach/mountain; the rest use temperature and humidity for plains/forest/desert/snowy.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Biome {
    Ocean,
    Beach,
    Plains,
    Forest,
    Desert,
    Snowy,
    Mountain,
}

impl Biome {
    fn name(self) -> &'static str {
        match self {
            Biome::Ocean => "Ocean",
            Biome::Beach => "Beach",
            Biome::Plains => "Plains",
            Biome::Forest => "Forest",
            Biome::Desert => "Desert",
            Biome::Snowy => "Snowy",
            Biome::Mountain => "Mountain",
        }
    }

        /// The HUD bitmap font is ASCII only; F3 debug info uses uppercase biome names.
    fn ascii_name(self) -> &'static str {
        match self {
            Biome::Ocean => "OCEAN",
            Biome::Beach => "BEACH",
            Biome::Plains => "PLAINS",
            Biome::Forest => "FOREST",
            Biome::Desert => "DESERT",
            Biome::Snowy => "SNOWY",
            Biome::Mountain => "MOUNTAIN",
        }
    }
}

/// Generation result for one world column: surface height + biome.
struct Column {
    height: i32,
    biome: Biome,
}

/// Sample terrain for one column: continental relief + mountain uplift + detail, then biome by height/temperature/humidity.
fn column(x: i32, z: i32) -> Column {
    let fx = x as f32;
    let fz = z as f32;

        // Continental relief (-1..1): decides land and sea, wavelength about 180 m.
    let continent = fbm(fx * 0.0055, fz * 0.0055, 1201);
        // Mountain strength (0..1): cubing makes high mountains rise only in a few areas.
    let mountain = {
        let m = ((fbm(fx * 0.010, fz * 0.010, 2309) + 1.0) * 0.5).clamp(0.0, 1.0);
        m * m * m
    };
        // High-frequency detail adds rough 1-2 m bumps to the surface.
    let detail = fbm(fx * 0.045, fz * 0.045, 6701);

    let height = (56.0 + continent * 30.0 + mountain * 58.0 + detail * 3.0).round() as i32;
    let height = height.clamp(2, CHUNK_Y as i32 - 2);

        // Temperature/humidity: wavelength about 110 m, producing patches of different biomes.
    let temperature = fbm(fx * 0.0085, fz * 0.0085, 4409);
    let humidity = fbm(fx * 0.0090, fz * 0.0090, 5501);

    let biome = if height <= SEA_LEVEL - 3 {
        Biome::Ocean
    } else if height <= SEA_LEVEL + 2 {
        Biome::Beach
    } else if height >= 84 {
        Biome::Mountain
    } else if temperature < -0.30 {
        Biome::Snowy
    } else if humidity < -0.32 {
        Biome::Desert
    } else if humidity > 0.25 {
        Biome::Forest
    } else {
        Biome::Plains
    };

    Column { height, biome }
}

/// Block data for one chunk. Index layout: y * 256 + z * 16 + x.
struct Chunk {
    blocks: Vec<u8>,
}

impl Chunk {
        /// cx / cz are chunk coordinates. Noise is sampled in world coordinates so boundary heights match seamlessly between adjacent chunks.
    fn new(cx: i32, cz: i32) -> Self {
        let mut blocks = vec![AIR; CHUNK_X * CHUNK_Z * CHUNK_Y];
        let idx = |x: usize, z: usize, y: usize| y * CHUNK_X * CHUNK_Z + z * CHUNK_X + x;

        for z in 0..CHUNK_Z {
            for x in 0..CHUNK_X {
                let wx = cx * CHUNK_X as i32 + x as i32;
                let wz = cz * CHUNK_Z as i32 + z as i32;
                let col = column(wx, wz);
                let h = col.height;

                                // Pick surface and subsurface blocks by biome.
                let (top, filler, filler_depth) = match col.biome {
                    Biome::Ocean => {
                        if h < SEA_LEVEL - 10 {
                            (STONE, STONE, 4)
                        } else {
                            (SAND, SAND, 3)
                        }
                    }
                    Biome::Beach | Biome::Desert => (SAND, SAND, 4),
                    Biome::Snowy => (SNOW, DIRT, 3),
                    Biome::Mountain => {
                        if h >= SNOW_LINE {
                            (SNOW, STONE, 3)
                        } else {
                            (STONE, STONE, 4)
                        }
                    }
                    Biome::Plains | Biome::Forest => (GRASS, DIRT, 3),
                };

                                // Solid terrain: surface layer + subsurface layer + rock.
                for y in 0..=h {
                    let kind = if y == h {
                        top
                    } else if y + filler_depth >= h {
                        filler
                    } else {
                        STONE
                    };
                    blocks[idx(x, z, y as usize)] = kind;
                }
                                // Fill air below sea level with water.
                for y in (h + 1)..=SEA_LEVEL {
                    if y >= 0 && (y as usize) < CHUNK_Y {
                        blocks[idx(x, z, y as usize)] = WATER;
                    }
                }
            }
        }

                // Plant trees after the terrain is laid out (canopies may cross into neighbouring chunks).
        plant_trees(cx, cz, &mut blocks);

        Self { blocks }
    }

        /// Out of bounds: horizontal neighbours are air (side faces visible), y<0 is solid (no bottom faces).
    fn get(&self, x: i32, y: i32, z: i32) -> u8 {
        if y < 0 {
            return STONE;
        }
        if y >= CHUNK_Y as i32 || x < 0 || x >= CHUNK_X as i32 || z < 0 || z >= CHUNK_Z as i32 {
            return AIR;
        }
        self.blocks[(y as usize) * CHUNK_X * CHUNK_Z + (z as usize) * CHUNK_X + (x as usize)]
    }
}

/// Writes only when the block is air (never overwrites terrain or water), and only within the current chunk.
fn set_block(blocks: &mut [u8], base_x: i32, base_z: i32, x: i32, y: i32, z: i32, kind: u8) {
    let lx = x - base_x;
    let lz = z - base_z;
    if lx < 0 || lx >= CHUNK_X as i32 || lz < 0 || lz >= CHUNK_Z as i32 {
        return;
    }
    if y < 0 || y >= CHUNK_Y as i32 {
        return;
    }
    let i = y as usize * CHUNK_X * CHUNK_Z + lz as usize * CHUNK_X + lx as usize;
    if blocks[i] == AIR {
        blocks[i] = kind;
    }
}

/// Trees: candidate positions come from a world-coordinate hash; dense in forests, sparse on plains, occasional pines in snowy areas.
/// Because canopies may cross chunk borders, the scan covers one extra ring around this chunk and only writes blocks inside it;
/// neighbouring chunks derive the same trees, so there are no missing trees at seams.
fn plant_trees(cx: i32, cz: i32, blocks: &mut [u8]) {
    let base_x = cx * CHUNK_X as i32;
    let base_z = cz * CHUNK_Z as i32;
    let margin = 3;

    for tz in (base_z - margin)..=(base_z + CHUNK_Z as i32 - 1 + margin) {
        for tx in (base_x - margin)..=(base_x + CHUNK_X as i32 - 1 + margin) {
                        // Cheap probability filter first; sample biome and height only where a tree might grow.
            let roll = hash_noise(tx, tz, 7723);
            if roll >= 0.035 {
                continue;
            }
            let col = column(tx, tz);
            let density = match col.biome {
                Biome::Forest => 0.030,
                Biome::Plains => 0.004,
                Biome::Snowy => 0.008,
                _ => continue,
            };
            if roll >= density || col.height <= SEA_LEVEL + 1 {
                continue;
            }

            let trunk_h = 4 + (hash_noise(tx, tz, 8899) * 3.0) as i32;
            let base_y = col.height + 1;
            let top_y = base_y + trunk_h - 1;

            for y in base_y..=top_y {
                set_block(blocks, base_x, base_z, tx, y, tz, WOOD);
            }
                        // Canopy: the lower two layers have radius 2 (corners cut), the top layer has radius 1, plus one block on top.
            for dy in 0..=2 {
                let y = top_y - 2 + dy;
                let r: i32 = if dy == 2 { 1 } else { 2 };
                for dz in -r..=r {
                    for dx in -r..=r {
                        if dx == 0 && dz == 0 {
                            continue;
                        }
                        if dx.abs() == r && dz.abs() == r {
                            continue;
                        }
                        set_block(blocks, base_x, base_z, tx + dx, y, tz + dz, LEAVES);
                    }
                }
            }
            set_block(blocks, base_x, base_z, tx, top_y + 1, tz, LEAVES);
        }
    }
}

/// Add a little random shade variation per block so adjacent 1 m blocks show their borders.
fn block_shade(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(73856093)
        ^ (y as u32).wrapping_mul(19349663)
        ^ (z as u32).wrapping_mul(83492791);
    h ^= h >> 13;
    h = h.wrapping_mul(1274126177);
    h ^= h >> 16;
    0.94 + (h % 12) as f32 * 0.01
}

fn block_face_color(kind: u8, normal_y: i32) -> [f32; 3] {
    match kind {
        STONE => [0.52, 0.53, 0.55],
        DIRT => [0.46, 0.34, 0.25],
        GRASS => {
            if normal_y > 0 {
                [0.32, 0.62, 0.27]
            } else {
                [0.42, 0.33, 0.23]
            }
        }
        WATER => {
            if normal_y > 0 {
                [0.24, 0.47, 0.78]
            } else {
                [0.18, 0.38, 0.66]
            }
        }
        SAND => [0.85, 0.78, 0.55],
        SNOW => [0.92, 0.94, 0.97],
        WOOD => [0.42, 0.30, 0.20],
        LEAVES => {
            if normal_y > 0 {
                [0.25, 0.55, 0.22]
            } else {
                [0.18, 0.44, 0.16]
            }
        }
        _ => [1.0, 0.0, 1.0],
    }
}

/// VAO/VBO used to render one chunk.
struct ChunkMesh {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    vertex_count: i32,
}

/// Endless world: chunk data is generated on demand and unloaded when the camera moves away.
struct World {
    chunks: HashMap<(i32, i32), Chunk>,
    meshes: HashMap<(i32, i32), ChunkMesh>,
    center: (i32, i32),
}

impl World {
    fn new() -> Self {
        Self {
            chunks: HashMap::new(),
            meshes: HashMap::new(),
            center: (i32::MIN, i32::MIN),
        }
    }

        /// Clear the whole world when the seed changes: free all chunk mesh GPU memory, then regenerate with the new seed next frame.
    fn reset(&mut self, gl: &glow::Context) {
        for (_, mesh) in self.meshes.drain() {
            unsafe {
                gl.delete_vertex_array(mesh.vao);
                gl.delete_buffer(mesh.vbo);
            }
        }
        self.chunks.clear();
        self.center = (i32::MIN, i32::MIN);
    }

        /// Called each frame: load/unload data chunks and meshes based on camera position.
    fn update(&mut self, gl: &glow::Context, target: Vec3) {
        let center = (
            (target.x.floor() as i32).div_euclid(CHUNK_X as i32),
            (target.z.floor() as i32).div_euclid(CHUNK_Z as i32),
        );

                // 1. Drop meshes outside the range (freeing GPU memory) and out-of-range chunk data.
        self.meshes.retain(|&(cx, cz), mesh| {
            let keep = (cx - center.0).abs() <= RENDER_DISTANCE
                && (cz - center.1).abs() <= RENDER_DISTANCE;
            if !keep {
                unsafe {
                    gl.delete_vertex_array(mesh.vao);
                    gl.delete_buffer(mesh.vbo);
                }
            }
            keep
        });
        self.chunks.retain(|&(cx, cz), _| {
            (cx - center.0).abs() <= DATA_RADIUS && (cz - center.1).abs() <= DATA_RADIUS
        });

                // 2. Generate missing chunk data, nearest first, a small batch per frame.
        let mut missing_data = Vec::new();
        for cz in (center.1 - DATA_RADIUS)..=(center.1 + DATA_RADIUS) {
            for cx in (center.0 - DATA_RADIUS)..=(center.0 + DATA_RADIUS) {
                if !self.chunks.contains_key(&(cx, cz)) {
                    let d = (cx - center.0).pow(2) + (cz - center.1).pow(2);
                    missing_data.push((cx, cz, d));
                }
            }
        }
        missing_data.sort_unstable_by_key(|&(_, _, d)| d);
        for &(cx, cz, _) in missing_data.iter().take(LOAD_BUDGET) {
            self.chunks.insert((cx, cz), Chunk::new(cx, cz));
        }

                // 3. Build missing chunk meshes. All 3x3 neighbour data must exist
                //    so faces at chunk seams are culled correctly.
        let mut missing_mesh = Vec::new();
        for cz in (center.1 - RENDER_DISTANCE)..=(center.1 + RENDER_DISTANCE) {
            for cx in (center.0 - RENDER_DISTANCE)..=(center.0 + RENDER_DISTANCE) {
                if self.meshes.contains_key(&(cx, cz)) || !self.neighborhood_loaded(cx, cz) {
                    continue;
                }
                let d = (cx - center.0).pow(2) + (cz - center.1).pow(2);
                missing_mesh.push((cx, cz, d));
            }
        }
        missing_mesh.sort_unstable_by_key(|&(_, _, d)| d);
        for &(cx, cz, _) in missing_mesh.iter().take(MESH_BUDGET) {
            if let Ok(mesh) = create_chunk_mesh(gl, self, cx, cz) {
                self.meshes.insert((cx, cz), mesh);
            }
        }

        if center != self.center {
            self.center = center;
            println!(
                "World update: center chunk ({}, {}), {} data chunks, {} meshes",
                center.0,
                center.1,
                self.chunks.len(),
                self.meshes.len()
            );
        }
    }

        /// Whether a chunk's data has been generated (player physics uses it to decide if the ground below is trustworthy).
    fn chunk_loaded(&self, cx: i32, cz: i32) -> bool {
        self.chunks.contains_key(&(cx, cz))
    }

    fn neighborhood_loaded(&self, cx: i32, cz: i32) -> bool {
        for dz in -1..=1 {
            for dx in -1..=1 {
                if !self.chunks.contains_key(&(cx + dx, cz + dz)) {
                    return false;
                }
            }
        }
        true
    }

        /// Get a block at world coordinates. Unloaded chunks count as air.
    fn block(&self, x: i32, y: i32, z: i32) -> u8 {
        if y < 0 {
            return STONE;
        }
        if y >= CHUNK_Y as i32 {
            return AIR;
        }
        let cx = x.div_euclid(CHUNK_X as i32);
        let cz = z.div_euclid(CHUNK_Z as i32);
        let lx = x.rem_euclid(CHUNK_X as i32);
        let lz = z.rem_euclid(CHUNK_Z as i32);
        match self.chunks.get(&(cx, cz)) {
            Some(chunk) => chunk.get(lx, y, lz),
            None => AIR,
        }
    }

    fn mesh_count(&self) -> usize {
        self.meshes.len()
    }

        /// Change one block's type and mark the affected chunk meshes dirty (rebuilt next frame).
        /// Only loaded chunks can be changed; edits are lost once you walk away and the chunk unloads.
    fn edit_block(&mut self, gl: &glow::Context, x: i32, y: i32, z: i32, kind: u8) -> bool {
        if y < 0 || y >= CHUNK_Y as i32 {
            return false;
        }
        let cx = x.div_euclid(CHUNK_X as i32);
        let cz = z.div_euclid(CHUNK_Z as i32);
        let lx = x.rem_euclid(CHUNK_X as i32) as usize;
        let lz = z.rem_euclid(CHUNK_Z as i32) as usize;
        let Some(chunk) = self.chunks.get_mut(&(cx, cz)) else {
            return false;
        };
        let index = y as usize * CHUNK_X * CHUNK_Z + lz * CHUNK_X + lx;
        if chunk.blocks[index] == kind {
            return false;
        }
        chunk.blocks[index] = kind;

                // If the edited block is on a chunk border, neighbouring chunks change too, so rebuild them as well.
        let mut dirty = vec![(cx, cz)];
        if lx == 0 {
            dirty.push((cx - 1, cz));
        }
        if lx == CHUNK_X - 1 {
            dirty.push((cx + 1, cz));
        }
        if lz == 0 {
            dirty.push((cx, cz - 1));
        }
        if lz == CHUNK_Z - 1 {
            dirty.push((cx, cz + 1));
        }
        for key in dirty {
            if let Some(mesh) = self.meshes.remove(&key) {
                unsafe {
                    gl.delete_vertex_array(mesh.vao);
                    gl.delete_buffer(mesh.vbo);
                }
            }
        }
        true
    }
}

/// Per-frame draw statistics, used by the HUD and benchmark.
#[derive(Clone, Copy, Default)]
struct DrawStats {
        /// Number of chunks actually submitted after frustum culling.
    visible: usize,
        /// Total number of currently loaded chunk meshes.
    total: usize,
}

/// Extract the 6 frustum planes from view_proj (Gribb-Hartmann method); normals point inward and are normalized.
fn frustum_planes(view_proj: &Mat4) -> [Vec4; 6] {
        // glam's to_cols_array_2d is [column][row]
    let m = view_proj.to_cols_array_2d();
    let row = |i: usize| Vec4::new(m[0][i], m[1][i], m[2][i], m[3][i]);
    let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));
    let mut planes = [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r3 + r2, r3 - r2];
    for plane in planes.iter_mut() {
        let len = plane.truncate().length();
        if len > 0.0 {
            *plane /= len;
        }
    }
    planes
}

/// Whether the AABB intersects the frustum: culled as soon as it lies completely outside one plane.
fn aabb_visible(planes: &[Vec4; 6], min: Vec3, max: Vec3) -> bool {
    for plane in planes {
        let normal = plane.truncate();
                // Use the AABB corner farthest along the plane normal; if even that is outside, the whole box is outside.
        let farthest = Vec3::new(
            if normal.x >= 0.0 { max.x } else { min.x },
            if normal.y >= 0.0 { max.y } else { min.y },
            if normal.z >= 0.0 { max.z } else { min.z },
        );
        if normal.dot(farthest) + plane.w < 0.0 {
            return false;
        }
    }
    true
}

// ---- In-window HUD text rendering: a built-in 5x7 bitmap font; draw text last, on top of the scene ----

const HUD_VERTEX_SHADER_SRC: &str = r#"#version 330 core
layout (location = 0) in vec2 a_pos;
layout (location = 1) in vec2 a_uv;
layout (location = 2) in vec4 a_color;

uniform vec2 u_offset;

out vec2 v_uv;
out vec4 v_color;

void main() {
    gl_Position = vec4(a_pos + u_offset, 0.0, 1.0);
    v_uv = a_uv;
    v_color = a_color;
}
"#;

const HUD_FRAGMENT_SHADER_SRC: &str = r#"#version 330 core
in vec2 v_uv;
in vec4 v_color;

uniform sampler2D u_font;

out vec4 frag_color;

void main() {
    float a = texture(u_font, v_uv).a;
    if (a < 0.5) {
        discard;
    }
    frag_color = v_color;
}
"#;

/// Character set of the HUD font, in the same order as HUD_FONT.
const HUD_FONT_CHARS: &str = " ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.:/-%()";

/// 5x7 bitmap font: each glyph is 7 rows of 5 characters, '#' is a lit pixel, rows split by '/'.
const HUD_FONT: [&str; 44] = [
    "...../...../...../...../...../...../.....",
    ".###./#...#/#...#/#####/#...#/#...#/#...#",
    "####./#...#/#...#/####./#...#/#...#/####.",
    ".###./#...#/#..../#..../#..../#...#/.###.",
    "####./#...#/#...#/#...#/#...#/#...#/####.",
    "#####/#..../#..../####./#..../#..../#####",
    "#####/#..../#..../####./#..../#..../#....",
    ".###./#...#/#..../#.###/#...#/#...#/.###.",
    "#...#/#...#/#...#/#####/#...#/#...#/#...#",
    ".###./..#../..#../..#../..#../..#../.###.",
    "..###/...#./...#./...#./...#./#..#./.##..",
    "#...#/#..#./#.#../##.../#.#../#..#./#...#",
    "#..../#..../#..../#..../#..../#..../#####",
    "#...#/##.##/#.#.#/#.#.#/#...#/#...#/#...#",
    "#...#/##..#/#.#.#/#..##/#...#/#...#/#...#",
    ".###./#...#/#...#/#...#/#...#/#...#/.###.",
    "####./#...#/#...#/####./#..../#..../#....",
    ".###./#...#/#...#/#...#/#.#.#/#..#./.##.#",
    "####./#...#/#...#/####./#.#../#..#./#...#",
    ".####/#..../#..../.###./....#/....#/####.",
    "#####/..#../..#../..#../..#../..#../..#..",
    "#...#/#...#/#...#/#...#/#...#/#...#/.###.",
    "#...#/#...#/#...#/#...#/#...#/.#.#./..#..",
    "#...#/#...#/#...#/#.#.#/#.#.#/##.##/#...#",
    "#...#/#...#/.#.#./..#../.#.#./#...#/#...#",
    "#...#/#...#/.#.#./..#../..#../..#../..#..",
    "#####/....#/...#./..#../.#.../#..../#####",
    ".###./#...#/#..##/#.#.#/##..#/#...#/.###.",
    "..#../.##../..#../..#../..#../..#../.###.",
    ".###./#...#/....#/...#./..#../.#.../#####",
    "####./....#/....#/.###./....#/....#/####.",
    "...#./..##./.#.#./#..#./#####/...#./...#.",
    "#####/#..../####./....#/....#/#...#/.###.",
    ".###./#..../#..../####./#...#/#...#/.###.",
    "#####/....#/...#./..#../.#.../.#.../.#...",
    ".###./#...#/#...#/.###./#...#/#...#/.###.",
    ".###./#...#/#...#/.####/....#/....#/.###.",
    "...../...../...../...../...../.##../.##..",
    "...../.##../.##../...../.##../.##../.....",
    "....#/....#/...#./..#../.#.../#..../#....",
    "...../...../...../#####/...../...../.....",
    "##..#/##.#./...#./..#../.#.../#.##./#.##.",
    "...#./..#../.#.../.#.../.#.../..#../...#.",
    ".#.../..#../...#./...#./...#./..#../.#...",
];

const HUD_GLYPH_W: usize = 5;
const HUD_GLYPH_H: usize = 7;
const HUD_CELL_W: usize = 6;
const HUD_CELL_H: usize = 8;
const HUD_ATLAS_COLS: usize = 8;
const HUD_ATLAS_ROWS: usize = 6;
const HUD_ATLAS_W: usize = HUD_ATLAS_COLS * HUD_CELL_W;
const HUD_ATLAS_H: usize = HUD_ATLAS_ROWS * HUD_CELL_H;

/// An all-white cell in the atlas (index 44; the character table only uses the first 44) serves solid GUI rectangles as the "white pixel".
const HUD_WHITE_CELL: usize = 44;

/// In-window HUD: one bitmap font atlas + one dynamic vertex buffer; text quads are rebuilt every frame.
struct Hud {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    texture: glow::Texture,
    u_offset: Option<glow::UniformLocation>,
    u_font: Option<glow::UniformLocation>,
}

fn create_hud(gl: &glow::Context) -> Result<Hud, Box<dyn Error>> {
        // Bake the bitmap font into an RGBA texture atlas
    let mut pixels = vec![0u8; HUD_ATLAS_W * HUD_ATLAS_H * 4];
    for (index, glyph) in HUD_FONT.iter().enumerate() {
        let cell_x = (index % HUD_ATLAS_COLS) * HUD_CELL_W;
        let cell_y = (index / HUD_ATLAS_COLS) * HUD_CELL_H;
        for (row, line) in glyph.split('/').enumerate() {
            for (col, ch) in line.chars().enumerate() {
                if ch != '#' || col >= HUD_GLYPH_W {
                    continue;
                }
                let px = cell_x + col;
                let py = cell_y + row;
                let offset = (py * HUD_ATLAS_W + px) * 4;
                pixels[offset] = 255;
                pixels[offset + 1] = 255;
                pixels[offset + 2] = 255;
                pixels[offset + 3] = 255;
            }
        }
    }

        // Paint cell 44 completely white: solid GUI rectangles use the same shader/texture path.
    let white_x = (HUD_WHITE_CELL % HUD_ATLAS_COLS) * HUD_CELL_W;
    let white_y = (HUD_WHITE_CELL / HUD_ATLAS_COLS) * HUD_CELL_H;
    for y in 0..HUD_CELL_H {
        for x in 0..HUD_CELL_W {
            let offset = ((white_y + y) * HUD_ATLAS_W + white_x + x) * 4;
            pixels[offset..offset + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }

    unsafe {
        let texture = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::NEAREST as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::NEAREST as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            HUD_ATLAS_W as i32,
            HUD_ATLAS_H as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(pixels.as_slice())),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);

        let vs = compile_shader(gl, glow::VERTEX_SHADER, HUD_VERTEX_SHADER_SRC)?;
        let fs = compile_shader(gl, glow::FRAGMENT_SHADER, HUD_FRAGMENT_SHADER_SRC)?;
        let program = gl.create_program()?;
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(format!(
                "HUD program link error: {}",
                gl.get_program_info_log(program)
            )
            .into());
        }
        gl.detach_shader(program, vs);
        gl.detach_shader(program, fs);
        gl.delete_shader(vs);
        gl.delete_shader(fs);

        let vao = gl.create_vertex_array()?;
        gl.bind_vertex_array(Some(vao));
        let vbo = gl.create_buffer()?;
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        let f32_size = std::mem::size_of::<f32>() as i32;
        let stride = 8 * f32_size;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, 2 * f32_size);
        gl.enable_vertex_attrib_array(2);
        gl.vertex_attrib_pointer_f32(2, 4, glow::FLOAT, false, stride, 4 * f32_size);
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);

        Ok(Hud {
            program,
            vao,
            vbo,
            texture,
            u_offset: gl.get_uniform_location(program, "u_offset"),
            u_font: gl.get_uniform_location(program, "u_font"),
        })
    }
}

/// UV coordinates of the all-white atlas cell (its centre; NEAREST sampling is guaranteed to land on a white pixel).
fn ui_white_uv() -> (f32, f32) {
    let cx = (HUD_WHITE_CELL % HUD_ATLAS_COLS) as f32 * HUD_CELL_W as f32;
    let cy = (HUD_WHITE_CELL / HUD_ATLAS_COLS) as f32 * HUD_CELL_H as f32;
    (
        (cx + HUD_CELL_W as f32 * 0.5) / HUD_ATLAS_W as f32,
        (cy + HUD_CELL_H as f32 * 0.5) / HUD_ATLAS_H as f32,
    )
}

/// Vertex builder for in-window GUI: solid rectangles and bitmap text go into the same vertex array.
/// Vertex layout: position xy (NDC) + uv + rgba, 8 f32s in total.
/// Coordinates are screen pixels with the origin at the top-left; 1 unit = 1 physical pixel.
struct Ui {
    verts: Vec<f32>,
    width: f32,
    height: f32,
}

impl Ui {
    fn new(width: u32, height: u32) -> Self {
        Self {
            verts: Vec::new(),
            width: width.max(1) as f32,
            height: height.max(1) as f32,
        }
    }

    fn quad(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        uv: (f32, f32, f32, f32),
        color: [f32; 4],
    ) {
        let nx = |x: f32| x / self.width * 2.0 - 1.0;
        let ny = |y: f32| 1.0 - y / self.height * 2.0;
        let (u0, v0, u1, v1) = uv;
        let ax = nx(x0);
        let ay = ny(y0);
        let bx = nx(x1);
        let by = ny(y1);
        let c = color;
        let v = [
            ax, ay, u0, v0, c[0], c[1], c[2], c[3], bx, ay, u1, v0, c[0], c[1], c[2], c[3], bx, by,
            u1, v1, c[0], c[1], c[2], c[3], ax, ay, u0, v0, c[0], c[1], c[2], c[3], bx, by, u1, v1,
            c[0], c[1], c[2], c[3], ax, by, u0, v1, c[0], c[1], c[2], c[3],
        ];
        self.verts.extend_from_slice(&v);
    }

        /// Solid rectangle (uses the white atlas cell as its texture).
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        let (u, v) = ui_white_uv();
        self.quad(x, y, x + w, y + h, (u, v, u, v), color);
    }

        /// Rectangle outline (four borders, line width = thickness).
    fn frame(&mut self, x: f32, y: f32, w: f32, h: f32, thickness: f32, color: [f32; 4]) {
        self.rect(x, y, w, thickness, color);
        self.rect(x, y + h - thickness, w, thickness, color);
        self.rect(x, y + thickness, thickness, h - thickness * 2.0, color);
        self.rect(
            x + w - thickness,
            y + thickness,
            thickness,
            h - thickness * 2.0,
            color,
        );
    }

    fn text_width(text: &str, scale: f32) -> f32 {
        text.chars().count() as f32 * HUD_CELL_W as f32 * scale
    }

        /// Bitmap text. Only uppercase ASCII letters, digits and a few symbols (see HUD_FONT_CHARS) are supported.
    fn text(&mut self, x: f32, y: f32, scale: f32, color: [f32; 4], text: &str) {
        let advance = HUD_CELL_W as f32 * scale;
        let mut pen_x = x;
        for ch in text.chars() {
            let Some(index) = HUD_FONT_CHARS.find(ch.to_ascii_uppercase()) else {
                pen_x += advance;
                continue;
            };
            if index != 0 {
                let cell_x = (index % HUD_ATLAS_COLS) as f32;
                let cell_y = (index / HUD_ATLAS_COLS) as f32;
                                // Sample at the centre of each font pixel to avoid bleeding into neighbouring glyphs
                let u0 = (cell_x * HUD_CELL_W as f32 + 0.5) / HUD_ATLAS_W as f32;
                let u1 = (cell_x * HUD_CELL_W as f32 + HUD_GLYPH_W as f32 - 0.5) / HUD_ATLAS_W as f32;
                let v0 = (cell_y * HUD_CELL_H as f32 + 0.5) / HUD_ATLAS_H as f32;
                let v1 = (cell_y * HUD_CELL_H as f32 + HUD_GLYPH_H as f32 - 0.5) / HUD_ATLAS_H as f32;
                self.quad(
                    pen_x,
                    y,
                    pen_x + HUD_GLYPH_W as f32 * scale,
                    y + HUD_GLYPH_H as f32 * scale,
                    (u0, v0, u1, v1),
                    color,
                );
            }
            pen_x += advance;
        }
    }

        /// Text with a dark drop shadow, legible even on bright backgrounds.
    fn text_shadow(&mut self, x: f32, y: f32, scale: f32, color: [f32; 4], text: &str) {
        let d = scale.max(1.0);
        self.text(x + d, y + d, scale, [0.02, 0.03, 0.05, 0.9], text);
        self.text(x, y, scale, color, text);
    }

        /// Draw a shadowed line horizontally centred on center_x.
    fn text_centered(&mut self, center_x: f32, y: f32, scale: f32, color: [f32; 4], text: &str) {
        let tx = center_x - Self::text_width(text, scale) * 0.5;
        self.text_shadow(tx, y, scale, color, text);
    }
}

struct GlState {
    gl: glow::Context,
    program: glow::Program,
    u_view_proj: Option<glow::UniformLocation>,
    u_camera_pos: Option<glow::UniformLocation>,
    u_fog: Option<glow::UniformLocation>,
        /// Graphics card model string shown in F3 debug info.
    renderer: String,
    hud: Hud,
    world: World,
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
    width: u32,
    height: u32,
    _display: Display,
}

impl GlState {
    fn new(window: &Window) -> Result<Self, Box<dyn Error>> {
        let raw_display = window.display_handle()?.as_raw();
        let raw_window = window.window_handle()?.as_raw();

        let display =
            unsafe { Display::new(raw_display, DisplayApiPreference::Wgl(Some(raw_window)))? };

        let template = ConfigTemplateBuilder::new()
            .with_alpha_size(8)
            .with_depth_size(24)
            .with_transparency(false)
            .build();

        let config = unsafe { display.find_configs(template)? }
            .reduce(|acc, cfg| {
                if cfg.num_samples() > acc.num_samples() {
                    cfg
                } else {
                    acc
                }
            })
            .ok_or_else(|| std::io::Error::other("no suitable OpenGL config found"))?;

        let ctx_attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(Some(raw_window));

        let not_current = unsafe { display.create_context(&config, &ctx_attrs)? };

        let size = window.inner_size();
        let width = NonZeroU32::new(size.width)
            .ok_or_else(|| std::io::Error::other("window has zero width"))?;
        let height = NonZeroU32::new(size.height)
            .ok_or_else(|| std::io::Error::other("window has zero height"))?;

        let surf_attrs =
            SurfaceAttributesBuilder::<WindowSurface>::new().build(raw_window, width, height);
        let surface = unsafe { display.create_window_surface(&config, &surf_attrs)? };

        let context = not_current.make_current(&surface)?;
                // Turn off vsync to remove the frame rate cap (change back to SwapInterval::Wait(1) to lock to the monitor refresh rate)
        let _ = surface.set_swap_interval(&context, SwapInterval::DontWait);

        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name))
        };

        unsafe {
            let version = gl.get_parameter_string(glow::VERSION);
            let renderer = gl.get_parameter_string(glow::RENDERER);
            println!("OpenGL: {version}");
            println!("Renderer: {renderer}");

            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.enable(glow::CULL_FACE);
            gl.cull_face(glow::BACK);
            gl.front_face(glow::CCW);
            gl.viewport(0, 0, size.width as i32, size.height as i32);
        }

        let program = create_program(&gl)?;
        let u_view_proj = unsafe { gl.get_uniform_location(program, "u_view_proj") };
        let u_camera_pos = unsafe { gl.get_uniform_location(program, "u_camera_pos") };
        let u_fog = unsafe { gl.get_uniform_location(program, "u_fog") };
        let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
        let hud = create_hud(&gl)?;

        Ok(Self {
            gl,
            program,
            u_view_proj,
            u_camera_pos,
            u_fog,
            renderer,
            hud,
            world: World::new(),
            surface,
            context,
            width: size.width,
            height: size.height,
            _display: display,
        })
    }

        /// Clear the screen and draw the whole world. When cull is true, frustum-cull to submit only visible chunks.
    fn render_world(&self, camera: &Camera, cull: bool) -> DrawStats {
        let eye = camera.eye();
        let aspect = self.width as f32 / self.height.max(1) as f32;
                // First person uses a 70 degree vertical FOV; a small near plane avoids clipping when close to blocks.
        let proj = perspective(70f32.to_radians(), aspect, 0.05, 8000.0);
        let view = look_at_mat4(eye, eye + camera.forward(), Vec3::Y);
        let view_proj = proj * view;
        let planes = frustum_planes(&view_proj);

                // First-person view distance is fixed, so the fog range is fixed too.
        let scale = 1.0;

        let mut stats = DrawStats {
            visible: 0,
            total: self.world.meshes.len(),
        };

        unsafe {
            let gl = &self.gl;
            gl.clear_color(0.55, 0.72, 0.92, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.use_program(Some(self.program));
            gl.uniform_matrix_4_f32_slice(
                self.u_view_proj.as_ref(),
                false,
                &view_proj.to_cols_array(),
            );
            gl.uniform_3_f32(self.u_camera_pos.as_ref(), eye.x, eye.y, eye.z);
            gl.uniform_2_f32(self.u_fog.as_ref(), 92.0 * scale, 126.0 * scale);
            for (&(cx, cz), mesh) in self.world.meshes.iter() {
                if cull {
                                        // A chunk is a tall column from y=0 to y=CHUNK_Y
                    let min = Vec3::new(
                        cx as f32 * CHUNK_X as f32,
                        0.0,
                        cz as f32 * CHUNK_Z as f32,
                    );
                    let max = min + Vec3::new(CHUNK_X as f32, CHUNK_Y as f32, CHUNK_Z as f32);
                    if !aabb_visible(&planes, min, max) {
                        continue;
                    }
                }
                stats.visible += 1;
                gl.bind_vertex_array(Some(mesh.vao));
                gl.draw_arrays(glow::TRIANGLES, 0, mesh.vertex_count);
            }
            gl.bind_vertex_array(None);
        }
        stats
    }

        /// Draw GUI after the world (text + solid rectangles): depth test and backface culling off, blending on, directly on top.
    fn draw_ui(&self, ui: &Ui) {
        if ui.verts.is_empty() {
            return;
        }
        let hud = &self.hud;
        unsafe {
            let gl = &self.gl;
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            gl.use_program(Some(hud.program));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(hud.vbo));
            let bytes = std::slice::from_raw_parts(
                ui.verts.as_ptr().cast::<u8>(),
                std::mem::size_of_val(&ui.verts[..]),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::DYNAMIC_DRAW);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_vertex_array(Some(hud.vao));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(hud.texture));
            gl.uniform_1_i32(hud.u_font.as_ref(), 0);
            gl.uniform_2_f32(hud.u_offset.as_ref(), 0.0, 0.0);
            gl.draw_arrays(glow::TRIANGLES, 0, (ui.verts.len() / 8) as i32);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.disable(glow::BLEND);
            gl.enable(glow::DEPTH_TEST);
            gl.enable(glow::CULL_FACE);
        }
    }

    fn present(&self) {
        if let Err(e) = self.surface.swap_buffers(&self.context) {
            eprintln!("swap_buffers failed: {e}");
        }
    }

    fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) {
        self.width = width.get();
        self.height = height.get();
        self.surface.resize(&self.context, width, height);
        unsafe {
            self.gl
                .viewport(0, 0, self.width as i32, self.height as i32);
        }
    }
}

fn compile_shader(
    gl: &glow::Context,
    kind: u32,
    source: &str,
) -> Result<glow::Shader, Box<dyn Error>> {
    unsafe {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            return Err(format!(
                "shader compile error: {}",
                gl.get_shader_info_log(shader)
            )
            .into());
        }
        Ok(shader)
    }
}

fn create_program(gl: &glow::Context) -> Result<glow::Program, Box<dyn Error>> {
    unsafe {
        let vs = compile_shader(gl, glow::VERTEX_SHADER, VERTEX_SHADER_SRC)?;
        let fs = compile_shader(gl, glow::FRAGMENT_SHADER, FRAGMENT_SHADER_SRC)?;

        let program = gl.create_program()?;
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(
                format!("program link error: {}", gl.get_program_info_log(program)).into(),
            );
        }
        gl.detach_shader(program, vs);
        gl.detach_shader(program, fs);
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        Ok(program)
    }
}

/// Build the mesh for one chunk (hidden-face culling). Vertices are baked directly into world coordinates,
/// so all chunks share the same view_proj and no per-chunk model matrix is needed.
fn create_chunk_mesh(
    gl: &glow::Context,
    world: &World,
    cx: i32,
    cz: i32,
) -> Result<ChunkMesh, Box<dyn Error>> {
    let mut data: Vec<f32> = Vec::new();
    let mut faces = 0usize;
    let base_x = cx * CHUNK_X as i32;
    let base_z = cz * CHUNK_Z as i32;

    for y in 0..CHUNK_Y as i32 {
        for z in 0..CHUNK_Z as i32 {
            for x in 0..CHUNK_X as i32 {
                let wx = base_x + x;
                let wz = base_z + z;
                let kind = world.block(wx, y, wz);
                if kind == AIR {
                    continue;
                }
                for (normal, brightness, corners) in &FACES {
                    if world.block(wx + normal[0], y + normal[1], wz + normal[2]) != AIR {
                        continue;
                    }
                    let base = block_face_color(kind, normal[1]);
                    let shade = brightness * block_shade(wx, y, wz);
                    let color = [base[0] * shade, base[1] * shade, base[2] * shade];
                    for idx in [0usize, 1, 2, 0, 2, 3] {
                        let corner = &corners[idx];
                        data.push(wx as f32 + corner[0] + 0.5);
                        data.push(y as f32 + corner[1] + 0.5);
                        data.push(wz as f32 + corner[2] + 0.5);
                        data.extend_from_slice(&color);
                    }
                    faces += 1;
                }
            }
        }
    }

    unsafe {
        let vao = gl.create_vertex_array()?;
        gl.bind_vertex_array(Some(vao));

        let vbo = gl.create_buffer()?;
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        let bytes = std::slice::from_raw_parts(
            data.as_ptr().cast::<u8>(),
            std::mem::size_of_val(&data[..]),
        );
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);

        let f32_size = std::mem::size_of::<f32>() as i32;
        let stride = 6 * f32_size;

        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, stride, 3 * f32_size);

        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);

        Ok(ChunkMesh {
            vao,
            vbo,
            vertex_count: (faces * 6) as i32,
        })
    }
}

/// First-person camera: position is the player's feet centre; yaw/pitch set the look direction.
struct Camera {
    position: Vec3,
    yaw: f32,
    pitch: f32,
}

impl Camera {
    fn new() -> Self {
        let spawn_x = 8.5;
        let spawn_z = 8.5;
        let ground = column(spawn_x as i32, spawn_z as i32).height as f32;
        Self {
                        // Spawn a little above the ground so we land and come to rest.
            position: Vec3::new(spawn_x, ground + 2.0, spawn_z),
            yaw: 0.0,
            pitch: -0.10,
        }
    }

        /// Look direction (positive pitch means looking down).
    fn forward(&self) -> Vec3 {
        let cp = self.pitch.cos();
        Vec3::new(
            -cp * self.yaw.sin(),
            -self.pitch.sin(),
            -cp * self.yaw.cos(),
        )
    }

        /// Eye position (PLAYER_EYE above the feet).
    fn eye(&self) -> Vec3 {
        self.position + Vec3::Y * PLAYER_EYE
    }
}

/// Water is not a solid block; you can walk into it.
fn is_solid_block(block: u8) -> bool {
    block != AIR && block != WATER
}

/// Max reach in metres for block interaction (left click break / right click place / middle click pick).
const REACH: f32 = 6.0;

/// Block types in the hotbar, selected with keys 1-7 and the mouse wheel.
const HOTBAR_BLOCKS: [u8; 7] = [GRASS, DIRT, STONE, SAND, SNOW, WOOD, LEAVES];
const HOTBAR_NAMES: [&str; 7] = ["GRASS", "DIRT", "STONE", "SAND", "SNOW", "WOOD", "LEAVES"];

/// Voxel ray cast from the eye along the look direction (step-by-step DDA; never misses a block).
/// Returns (the hit block, the adjacent empty cell where a placed block goes). Water does not block sight, like air.
fn raycast_block(
    world: &World,
    origin: Vec3,
    dir: Vec3,
    max_dist: f32,
) -> Option<((i32, i32, i32), (i32, i32, i32))> {
    let mut cell = (
        origin.x.floor() as i32,
        origin.y.floor() as i32,
        origin.z.floor() as i32,
    );
    let step = (
        if dir.x > 0.0 { 1 } else if dir.x < 0.0 { -1 } else { 0 },
        if dir.y > 0.0 { 1 } else if dir.y < 0.0 { -1 } else { 0 },
        if dir.z > 0.0 { 1 } else if dir.z < 0.0 { -1 } else { 0 },
    );
    let delta = (
        if dir.x != 0.0 { (1.0 / dir.x).abs() } else { f32::INFINITY },
        if dir.y != 0.0 { (1.0 / dir.y).abs() } else { f32::INFINITY },
        if dir.z != 0.0 { (1.0 / dir.z).abs() } else { f32::INFINITY },
    );
    let mut t_max = (
        if dir.x > 0.0 {
            (cell.0 as f32 + 1.0 - origin.x) * delta.0
        } else if dir.x < 0.0 {
            (origin.x - cell.0 as f32) * delta.0
        } else {
            f32::INFINITY
        },
        if dir.y > 0.0 {
            (cell.1 as f32 + 1.0 - origin.y) * delta.1
        } else if dir.y < 0.0 {
            (origin.y - cell.1 as f32) * delta.1
        } else {
            f32::INFINITY
        },
        if dir.z > 0.0 {
            (cell.2 as f32 + 1.0 - origin.z) * delta.2
        } else if dir.z < 0.0 {
            (origin.z - cell.2 as f32) * delta.2
        } else {
            f32::INFINITY
        },
    );
    let mut previous = cell;
    let mut t: f32;
    loop {
        if is_solid_block(world.block(cell.0, cell.1, cell.2)) {
            return Some((cell, previous));
        }
        previous = cell;
        if t_max.0 <= t_max.1 && t_max.0 <= t_max.2 {
            t = t_max.0;
            t_max.0 += delta.0;
            cell.0 += step.0;
        } else if t_max.1 <= t_max.2 {
            t = t_max.1;
            t_max.1 += delta.1;
            cell.1 += step.1;
        } else {
            t = t_max.2;
            t_max.2 += delta.2;
            cell.2 += step.2;
        }
        if t > max_dist {
            return None;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuAction {
    Resume,
    ToggleFly,
    ToggleCull,
    Quit,
}

/// Geometry of the Esc pause menu (screen physical pixels).
const MENU_W: f32 = 360.0;
const MENU_PAD: f32 = 22.0;
const MENU_TITLE_H: f32 = 68.0;
const MENU_BTN_W: f32 = 300.0;
const MENU_BTN_H: f32 = 44.0;
const MENU_BTN_GAP: f32 = 10.0;

/// Find a suitable spawn: 3 air blocks above the ground (won't get stuck in a tree), and not water.
fn find_spawn_column(world: &World, near: Vec3, radius: i32) -> Option<(i32, i32)> {
    let base_x = near.x.floor() as i32;
    let base_z = near.z.floor() as i32;
    let mut best: Option<(i32, i32, i32)> = None;
    for dz in -radius..=radius {
        for dx in -radius..=radius {
            let x = base_x + dx;
            let z = base_z + dz;
            let h = column(x, z).height;
            if h <= SEA_LEVEL {
                continue;
            }
            let ground = world.block(x, h, z);
            if ground == AIR || ground == WATER {
                continue;
            }
                        // 8 blocks above the head and the surrounding 2 rings must be air, so we never spawn under a canopy.
            let mut clear = true;
            'scan: for dz2 in -2..=2 {
                for dx2 in -2..=2 {
                    for dy in 1..=8 {
                        if world.block(x + dx2, h + dy, z + dz2) != AIR {
                            clear = false;
                            break 'scan;
                        }
                    }
                }
            }
            if !clear {
                continue;
            }
            let d = dx * dx + dz * dz;
            if best.map_or(true, |(_, _, bd)| d < bd) {
                best = Some((x, z, d));
            }
        }
    }
    best.map(|(x, z, _)| (x, z))
}

/// Whether the player AABB (centred on the feet, half-width on each side, full height) intersects a solid block.
fn player_collides(world: &World, feet: Vec3) -> bool {
    let min_x = (feet.x - PLAYER_HALF_WIDTH).floor() as i32;
    let max_x = (feet.x + PLAYER_HALF_WIDTH).floor() as i32;
    let min_z = (feet.z - PLAYER_HALF_WIDTH).floor() as i32;
    let max_z = (feet.z + PLAYER_HALF_WIDTH).floor() as i32;
    let min_y = feet.y.floor() as i32;
    let max_y = (feet.y + PLAYER_HEIGHT - 1.0e-3).floor() as i32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            for z in min_z..=max_z {
                if is_solid_block(world.block(x, y, z)) {
                    return true;
                }
            }
        }
    }
    false
}

/// Terminal benchmark: fixed view for a while, collecting frame-time distribution and frustum-culling effect.
struct Bench {
    start: Instant,
    seconds: f32,
    cull: bool,
    measured_start: Option<Instant>,
    frame_times: Vec<f32>,
    visible_sum: u64,
    total_meshes: usize,
    last_progress: Instant,
    last_total: usize,
    last_change: Instant,
    screen: (u32, u32),
}

impl Bench {
    fn new(seconds: f32, cull: bool) -> Self {
        let now = Instant::now();
        Self {
            start: now,
            seconds,
            cull,
            measured_start: None,
            frame_times: Vec::new(),
            visible_sum: 0,
            total_meshes: 0,
            last_progress: now,
            last_total: 0,
            last_change: now,
            screen: (0, 0),
        }
    }

    fn measured_elapsed(&self) -> Option<f32> {
        self.measured_start
            .map(|start| Instant::now().duration_since(start).as_secs_f32())
    }

        /// Called once per frame. Returns true when the benchmark has ended (results printed).
    fn tick(
        &mut self,
        now: Instant,
        dt: f32,
        stats: DrawStats,
        event_loop: &ActiveEventLoop,
        screen: (u32, u32),
    ) -> bool {
        if stats.total != self.last_total {
            self.last_total = stats.total;
            self.last_change = now;
        }
        match self.measured_start {
            None => {
                                // Wait for chunk loading to settle (mesh count unchanged for 1.5 s) before measuring, so world generation time is excluded.
                let elapsed = now.duration_since(self.start).as_secs_f32();
                let settled = now.duration_since(self.last_change).as_secs_f32() > 1.5;
                if elapsed > 3.0 && settled && stats.total >= 200 {
                    self.measured_start = Some(now);
                    self.total_meshes = stats.total;
                    self.screen = screen;
                    self.last_progress = now;
                    println!(
                        "bench: warmup done at {:.1}s, measuring for {:.1}s (chunks drawn: {}, frustum culling {})",
                        elapsed,
                        self.seconds,
                        stats.total,
                        if self.cull { "on" } else { "off" }
                    );
                }
                false
            }
            Some(measured_start) => {
                self.frame_times.push(dt.max(1e-4));
                self.visible_sum += stats.visible as u64;
                let measured = now.duration_since(measured_start).as_secs_f32();
                if now.duration_since(self.last_progress).as_secs_f32() >= 1.0 {
                    self.last_progress = now;
                    let frames = self.frame_times.len() as f32;
                    println!(
                        "bench {:.1}/{:.1}s  {:.0} FPS  visible chunks {:.0}/{}",
                        measured,
                        self.seconds,
                        frames / measured,
                        self.visible_sum as f32 / frames,
                        self.total_meshes
                    );
                }
                if measured >= self.seconds {
                    self.report(measured);
                    event_loop.exit();
                    true
                } else {
                    false
                }
            }
        }
    }

    fn report(&self, measured: f32) {
        let mut times = self.frame_times.clone();
        times.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        if times.is_empty() {
            println!("bench: no frames captured");
            return;
        }
        let frames = times.len();
        let avg_ms = 1000.0 * measured / frames as f32;
        let percentile = |p: f32| times[(((frames - 1) as f32) * p).round() as usize] * 1000.0;
        let min_ms = times[0] * 1000.0;
        let max_ms = times[frames - 1] * 1000.0;
        let avg_visible = self.visible_sum as f32 / frames as f32;
        let saved = if self.total_meshes > 0 {
            (1.0 - avg_visible / self.total_meshes as f32) * 100.0
        } else {
            0.0
        };
        println!();
        println!("=== Terminal benchmark results ===");
        println!(
            "Resolution {}x{}, frustum culling: {}",
            self.screen.0,
            self.screen.1,
            if self.cull { "on" } else { "off" }
        );
        println!("Measured {:.2}s, frames {}", measured, frames);
        println!(
            "FPS: avg {:.1}, min {:.1}, max {:.1}",
            frames as f32 / measured,
            1000.0 / max_ms,
            1000.0 / min_ms
        );
        println!(
            "Frame time: avg {:.2}ms, p50 {:.2}ms, p95 {:.2}ms, p99 {:.2}ms, max {:.2}ms",
            avg_ms,
            percentile(0.50),
            percentile(0.95),
            percentile(0.99),
            max_ms
        );
        println!(
            "Chunks drawn: avg {:.1}/{} -> culling saved {:.1}% of draw calls",
            avg_visible, self.total_meshes, saved
        );
        println!();
    }
}

struct App {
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
}

impl App {
    fn new(cull: bool, bench_seconds: Option<f32>) -> Self {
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
                Some(elapsed) => lines.push(format!("BENCH {:.1} / {:.0} S", elapsed, bench.seconds)),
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
                if self.fps > 0.0 { 1000.0 / self.fps } else { 0.0 }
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
            format!("WINDOW {} X {}   {} HOTBAR", w, h, HOTBAR_NAMES[self.hotbar]),
            format!("GL {}", renderer),
        ]
    }

        /// Build the whole GUI for this frame from the current state: debug info, crosshair, hotbar, help panel, pause menu.
    fn build_ui(&self, stats: DrawStats) -> Ui {
        let (w, h) = self.screen_size();
        let mut ui = Ui::new(w, h);
        let wf = w as f32;
        let hf = h as f32;

                // In benchmark mode the view stays fixed; show only the same progress text at the top-left as before.
        if self.bench.is_some() {
            for (i, line) in self.hud_lines(stats).iter().enumerate() {
                ui.text_shadow(12.0, 10.0 + i as f32 * 20.0, 2.0, [1.0, 1.0, 1.0, 1.0], line);
            }
            return ui;
        }

        if self.paused {
            self.build_pause_menu(&mut ui, wf, hf);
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

        /// 7-slot hotbar at the bottom of the screen; the selected slot has a white highlight frame.
    fn build_hotbar(&self, ui: &mut Ui, w: f32, h: f32) {
        let count = HOTBAR_BLOCKS.len();
        let slot = 46.0f32;
        let gap = 4.0f32;
        let total = count as f32 * slot + (count - 1) as f32 * gap;
        let x0 = ((w - total) * 0.5).floor();
        let y0 = h - 58.0f32;
        for (i, kind) in HOTBAR_BLOCKS.iter().enumerate() {
            let sx = x0 + i as f32 * (slot + gap);
            let selected = i == self.hotbar;
            if selected {
                ui.rect(sx - 2.0, y0 - 2.0, slot + 4.0, slot + 4.0, [1.0, 1.0, 1.0, 0.9]);
                ui.rect(sx, y0, slot, slot, [0.15, 0.19, 0.18, 0.85]);
            } else {
                ui.rect(sx, y0, slot, slot, [0.04, 0.05, 0.07, 0.55]);
                ui.frame(sx, y0, slot, slot, 1.5, [0.55, 0.58, 0.62, 0.7]);
            }
            let c = block_face_color(*kind, 1);
            let icon = 28.0f32;
            let ix = sx + (slot - icon) * 0.5;
            let iy = y0 + (slot - icon) * 0.5;
            ui.rect(ix, iy, icon, icon, [c[0], c[1], c[2], 1.0]);
            ui.frame(ix, iy, icon, icon, 1.0, [0.0, 0.0, 0.0, 0.35]);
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
        let rows: [(&str, &str); 15] = [
            ("W A S D", "MOVE"),
            ("SPACE", "JUMP / FLY UP"),
            ("SHIFT", "SPRINT / FLY DOWN"),
            ("F", "TOGGLE FLY"),
            ("1-7 / WHEEL", "SELECT HOTBAR BLOCK"),
            ("LEFT CLICK", "BREAK BLOCK"),
            ("RIGHT CLICK", "PLACE BLOCK"),
            ("MIDDLE CLICK", "PICK BLOCK"),
            ("C", "TOGGLE CULL"),
            ("R", "NEW RANDOM SEED"),
            ("F1", "HIDE HUD"),
            ("F3", "DEBUG OVERLAY"),
            ("F11", "FULLSCREEN"),
            ("TAB", "CLOSE THIS HELP"),
            ("ESC", "PAUSE MENU"),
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
                MenuAction::ToggleFly,
                format!("FLY MODE: {}", if self.fly { "ON" } else { "OFF" }),
            ),
            (
                MenuAction::ToggleCull,
                format!("CULL: {}", if self.cull { "ON" } else { "OFF" }),
            ),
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

        /// Pause menu: translucent backdrop + panel + clickable buttons (highlighted on hover).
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
            let hover = self.mouse.0 >= bx
                && self.mouse.0 <= bx + bw
                && self.mouse.1 >= by
                && self.mouse.1 <= by + bh;
            let bg = if hover {
                [0.22, 0.42, 0.27, 0.98]
            } else {
                [0.16, 0.19, 0.24, 0.96]
            };
            let border = if hover {
                [0.85, 1.0, 0.85, 0.95]
            } else {
                [0.42, 0.47, 0.54, 0.9]
            };
            ui.rect(bx, by, bw, bh, bg);
            ui.frame(bx, by, bw, bh, 2.0, border);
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

        /// Which menu button the mouse is currently hovering / clicking.
    fn menu_action_at(&self) -> Option<MenuAction> {
        let (w, h) = self.screen_size();
        let (wf, hf) = (w as f32, h as f32);
        self.menu_buttons(wf, hf)
            .into_iter()
            .find_map(|(action, x, y, bw, bh, _)| {
                if self.mouse.0 >= x
                    && self.mouse.0 <= x + bw
                    && self.mouse.1 >= y
                    && self.mouse.1 <= y + bh
                {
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
            MenuAction::ToggleFly => self.toggle_fly(),
            MenuAction::ToggleCull => {
                self.cull = !self.cull;
                println!("Frustum culling: {}", if self.cull { "on" } else { "off" });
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
        self.grab_cursor();
    }

        /// F key / menu: toggle walking <-> flying.
    fn toggle_fly(&mut self) {
        self.fly = !self.fly;
        self.velocity_y = 0.0;
        self.on_ground = false;
        println!("Fly mode: {}", if self.fly { "on" } else { "off" });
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
        let Some((hit, _)) = raycast_block(&state.world, self.camera.eye(), self.camera.forward(), REACH) else {
            return;
        };
        if state.world.edit_block(&state.gl, hit.0, hit.1, hit.2, AIR) {
            println!("Broke block: {} {} {}", hit.0, hit.1, hit.2);
        }
    }

        /// Right click: place the selected hotbar block on the outside of the face pointed at.
    fn place_selected(&mut self) {
        let kind = HOTBAR_BLOCKS[self.hotbar];
        let Some(state) = &mut self.state else {
            return;
        };
        let Some((_, (x, y, z))) = raycast_block(&state.world, self.camera.eye(), self.camera.forward(), REACH) else {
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
        }
    }

        /// Middle click: copy the type of the block pointed at into the hotbar.
    fn pick_target(&mut self) {
        let Some(state) = &self.state else {
            return;
        };
        let Some((hit, _)) = raycast_block(&state.world, self.camera.eye(), self.camera.forward(), REACH) else {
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
        self.camera.yaw -= dx * MOUSE_SENSITIVITY;
        self.camera.pitch =
            (self.camera.pitch + dy * MOUSE_SENSITIVITY).clamp(-1.55, 1.55);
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
                if !self.grabbed && !self.paused {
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
                            if self.paused {
                                self.close_menu();
                            } else {
                                self.open_menu();
                            }
                            return;
                        }
                        if self.paused {
                            return;
                        }
                        match code {
                            KeyCode::F1 => {
                                self.hide_hud = !self.hide_hud;
                                println!("HUD: {}", if self.hide_hud { "hidden" } else { "shown" });
                            }
                            KeyCode::F3 => {
                                self.debug = !self.debug;
                                println!("F3 debug info: {}", if self.debug { "on" } else { "off" });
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
                            | KeyCode::Digit7 => {
                                let n = match code {
                                    KeyCode::Digit1 => 0,
                                    KeyCode::Digit2 => 1,
                                    KeyCode::Digit3 => 2,
                                    KeyCode::Digit4 => 3,
                                    KeyCode::Digit5 => 4,
                                    KeyCode::Digit6 => 5,
                                    _ => 6,
                                };
                                self.hotbar = n;
                                println!("Hotbar: {} {}", n + 1, HOTBAR_NAMES[n]);
                            }
                            _ => {
                                self.keys.insert(code);
                            }
                        }
                                                // Function keys are not added to the movement key set.
                        self.keys.remove(&code);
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
                } else if !self.paused {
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
                if let Some(state) = &mut self.state {
                    state.world.update(&state.gl, pos);
                    stats = state.render_world(&self.camera, self.cull);
                }
                self.last_stats = stats;

                                // GUI goes on top of the 3D scene.
                let ui = self.build_ui(stats);
                if let Some(state) = &self.state {
                    state.draw_ui(&ui);
                    state.present();
                }

                if let Some(bench) = &mut self.bench {
                    let screen = self
                        .state
                        .as_ref()
                        .map_or((0, 0), |s| (s.width, s.height));
                    if bench.tick(now, dt, stats, event_loop, screen) {
                        self.bench = None;
                    }
                }

                if let Some(window) = &self.window {
                    if now.duration_since(self.last_title) > Duration::from_millis(250) {
                        let meshes = self.state.as_ref().map_or(0, |s| s.world.mesh_count());
                        let biome =
                            column(pos.x.floor() as i32, pos.z.floor() as i32).biome;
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
                            && self.window.as_ref().is_some_and(|window| window.has_focus())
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
                if self.bench.is_some() || self.paused {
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

/// On startup, count the biome distribution over a region to confirm biome generation looks right.
fn print_biome_stats() {
    let all = [
        Biome::Ocean,
        Biome::Beach,
        Biome::Plains,
        Biome::Forest,
        Biome::Desert,
        Biome::Snowy,
        Biome::Mountain,
    ];
    let mut counts = [0usize; 7];
    let mut total = 0usize;
    for z in (-256..=256).step_by(8) {
        for x in (-256..=256).step_by(8) {
            counts[column(x, z).biome as usize] += 1;
            total += 1;
        }
    }
    let parts: Vec<String> = all
        .iter()
        .map(|b| {
            format!(
                "{} {:.1}%",
                b.name(),
                counts[*b as usize] as f32 / total as f32 * 100.0
            )
        })
        .collect();
    println!("Biome distribution (512x512 m sample): {}", parts.join(" / "));
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = parse_args();
    if let Some(seconds) = args.bench_seconds {
        println!(
            "=== Terminal benchmark mode: {:.0}s, frustum culling {} ===",
            seconds,
            if args.cull { "on" } else { "off" }
        );
    }
    let seed = args.seed.unwrap_or_else(random_seed);
    set_world_seed(seed);
    println!("World seed: {seed}  (set one with --seed <number>; press R in game for a new random seed)");
    println!(
        "Controls: mouse look / WASD move / Space jump / Shift sprint / F fly / 1-7 blocks / LMB break, RMB place, MMB pick / F3 debug / F1 HUD / Tab help / F11 fullscreen / Esc pause"
    );
    print_biome_stats();
    let event_loop = EventLoop::new()?;
    let mut app = App::new(args.cull, args.bench_seconds);
    event_loop.run_app(&mut app)?;
    Ok(())
}