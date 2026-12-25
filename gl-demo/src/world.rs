use std::collections::HashMap;
use std::error::Error;
use std::time::{Duration, Instant};

use glam::Vec3;
use glow::HasContext;

use crate::terrain::{Biome, column, hash_noise};
use crate::textures;

// Chunk size: 16 x 16 x 312, with each block 1 metre across.
pub(crate) const CHUNK_X: usize = 16;
pub(crate) const CHUNK_Z: usize = 16;
pub(crate) const CHUNK_Y: usize = 312;

// Endless world / view-distance loading: only generate and render chunks around the camera.
// The render radius (in chunks) is a setting; a one-chunk data ring beyond it is kept
// so boundary chunks always have complete data when querying neighbours.
// Max data chunks to generate / chunk meshes to build per frame. Each phase also stops after
// WORK_TIME_BUDGET (but always does at least one item when work is available), so a slow chunk
// does not turn the whole frame into a long hitch while the world streams in.
const LOAD_BUDGET: usize = 8;
const MESH_BUDGET: usize = 8;
const WORK_TIME_BUDGET: Duration = Duration::from_millis(4);

pub(crate) const AIR: u8 = 0;
pub(crate) const STONE: u8 = 1;
pub(crate) const DIRT: u8 = 2;
pub(crate) const GRASS: u8 = 3;
pub(crate) const WATER: u8 = 4;
pub(crate) const SAND: u8 = 5;
pub(crate) const SNOW: u8 = 6;
pub(crate) const WOOD: u8 = 7;
pub(crate) const LEAVES: u8 = 8;
pub(crate) const COBBLESTONE: u8 = 9;
pub(crate) const PLANKS: u8 = 10;

// Sea level (metres); air below this height is filled with water.
pub(crate) const SEA_LEVEL: i32 = 55;

// Snow line: mountain terrain at or above this height is covered with snow.
const SNOW_LINE: i32 = 96;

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

/// Texture coordinates for the four corners of each face, in the same order as FACES.
/// V grows downward in the atlas. Side faces are upright: the top of the texture is at the top
/// of the block, which keeps the grass strip and log bark the right way up.
const SIDE_FACE_UVS: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
/// Top faces use the same upright mapping: row 0 of the PNG points north (-Z), so a
/// plank or log-top texture is not rotated 180 degrees relative to the side faces.
const TOP_FACE_UVS: [[f32; 2]; 4] = SIDE_FACE_UVS;
const FACE_UVS: [[[f32; 2]; 4]; 6] = [
    SIDE_FACE_UVS,
    SIDE_FACE_UVS,
    SIDE_FACE_UVS,
    SIDE_FACE_UVS,
    TOP_FACE_UVS,
    SIDE_FACE_UVS,
];

/// Block data for one chunk. Index layout: y * 256 + z * 16 + x.
pub(crate) struct Chunk {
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

/// VAO/VBO used to render one chunk.
pub(crate) struct ChunkMesh {
    pub(crate) vao: glow::VertexArray,
    vbo: glow::Buffer,
    pub(crate) vertex_count: i32,
}

/// Endless world: chunk data is generated on demand and unloaded when the camera moves away.
pub(crate) struct World {
    pub(crate) chunks: HashMap<(i32, i32), Chunk>,
    pub(crate) meshes: HashMap<(i32, i32), ChunkMesh>,
    center: (i32, i32),
}

impl World {
    pub(crate) fn new() -> Self {
        Self {
            chunks: HashMap::new(),
            meshes: HashMap::new(),
            center: (i32::MIN, i32::MIN),
        }
    }

    /// Clear the whole world when the seed changes: free all chunk mesh GPU memory, then regenerate with the new seed next frame.
    pub(crate) fn reset(&mut self, gl: &glow::Context) {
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
    pub(crate) fn update(&mut self, gl: &glow::Context, target: Vec3, render_distance: i32) {
        let render_distance = render_distance.clamp(2, 16);
        let data_radius = render_distance + 1;
        let center = (
            (target.x.floor() as i32).div_euclid(CHUNK_X as i32),
            (target.z.floor() as i32).div_euclid(CHUNK_Z as i32),
        );

        // 1. Drop meshes outside the range (freeing GPU memory) and out-of-range chunk data.
        self.meshes.retain(|&(cx, cz), mesh| {
            let keep = (cx - center.0).abs() <= render_distance
                && (cz - center.1).abs() <= render_distance;
            if !keep {
                unsafe {
                    gl.delete_vertex_array(mesh.vao);
                    gl.delete_buffer(mesh.vbo);
                }
            }
            keep
        });
        self.chunks.retain(|&(cx, cz), _| {
            (cx - center.0).abs() <= data_radius && (cz - center.1).abs() <= data_radius
        });

        // 2. Generate missing chunk data, nearest first, a small batch per frame.
        let mut missing_data = Vec::new();
        for cz in (center.1 - data_radius)..=(center.1 + data_radius) {
            for cx in (center.0 - data_radius)..=(center.0 + data_radius) {
                if !self.chunks.contains_key(&(cx, cz)) {
                    let d = (cx - center.0).pow(2) + (cz - center.1).pow(2);
                    missing_data.push((cx, cz, d));
                }
            }
        }
        missing_data.sort_unstable_by_key(|&(_, _, d)| d);
        let data_start = Instant::now();
        let mut data_built = 0usize;
        for &(cx, cz, _) in &missing_data {
            if data_built >= LOAD_BUDGET
                || (data_built > 0 && data_start.elapsed() >= WORK_TIME_BUDGET)
            {
                break;
            }
            self.chunks.insert((cx, cz), Chunk::new(cx, cz));
            data_built += 1;
        }

        // 3. Build missing chunk meshes. All 3x3 neighbour data must exist
        //    so faces at chunk seams are culled correctly.
        let mut missing_mesh = Vec::new();
        for cz in (center.1 - render_distance)..=(center.1 + render_distance) {
            for cx in (center.0 - render_distance)..=(center.0 + render_distance) {
                if self.meshes.contains_key(&(cx, cz)) || !self.neighborhood_loaded(cx, cz) {
                    continue;
                }
                let d = (cx - center.0).pow(2) + (cz - center.1).pow(2);
                missing_mesh.push((cx, cz, d));
            }
        }
        missing_mesh.sort_unstable_by_key(|&(_, _, d)| d);
        let mesh_start = Instant::now();
        let mut meshes_built = 0usize;
        for &(cx, cz, _) in &missing_mesh {
            if meshes_built >= MESH_BUDGET
                || (meshes_built > 0 && mesh_start.elapsed() >= WORK_TIME_BUDGET)
            {
                break;
            }
            if let Ok(mesh) = create_chunk_mesh(gl, self, cx, cz) {
                self.meshes.insert((cx, cz), mesh);
            }
            meshes_built += 1;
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
    pub(crate) fn chunk_loaded(&self, cx: i32, cz: i32) -> bool {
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
    pub(crate) fn block(&self, x: i32, y: i32, z: i32) -> u8 {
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

    pub(crate) fn mesh_count(&self) -> usize {
        self.meshes.len()
    }

    /// Change one block's type and mark the affected chunk meshes dirty (rebuilt next frame).
    /// Only loaded chunks can be changed; edits are lost once you walk away and the chunk unloads.
    pub(crate) fn edit_block(
        &mut self,
        gl: &glow::Context,
        x: i32,
        y: i32,
        z: i32,
        kind: u8,
    ) -> bool {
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

/// A packed chunk vertex: position, normalized RGBA shade and normalized UV into the terrain atlas.
/// The alpha byte is unused, and the UV pair is stored as two normalized u16 values so the
/// complete vertex stays 20 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct ChunkVertex {
    position: [f32; 3],
    color: [u8; 4],
    uv: [u16; 2],
}

/// The 3x3 chunk neighbourhood around the chunk being meshed, looked up once per mesh build.
/// The old mesher called World::block for every neighbour query: that did a hash-map lookup
/// and two Euclidean divisions per block face. This table turns interior lookups into direct
/// array reads and only touches a neighbouring chunk on its shared border.
struct NeighborChunks<'a> {
    grid: [[Option<&'a Chunk>; 3]; 3],
}

impl<'a> NeighborChunks<'a> {
    fn load(world: &'a World, cx: i32, cz: i32) -> Self {
        Self {
            grid: [
                [
                    world.chunks.get(&(cx - 1, cz - 1)),
                    world.chunks.get(&(cx, cz - 1)),
                    world.chunks.get(&(cx + 1, cz - 1)),
                ],
                [
                    world.chunks.get(&(cx - 1, cz)),
                    world.chunks.get(&(cx, cz)),
                    world.chunks.get(&(cx + 1, cz)),
                ],
                [
                    world.chunks.get(&(cx - 1, cz + 1)),
                    world.chunks.get(&(cx, cz + 1)),
                    world.chunks.get(&(cx + 1, cz + 1)),
                ],
            ],
        }
    }

    /// Read a block given chunk-local x/z (which may be -1 or 16 at the border) and a world y.
    /// Missing chunks are air, below the world is stone: the same rules as World::block.
    #[inline]
    fn get(&self, x: i32, y: i32, z: i32) -> u8 {
        if y < 0 {
            return STONE;
        }
        if y >= CHUNK_Y as i32 {
            return AIR;
        }
        let (xi, lx) = if x < 0 {
            (0, (x + CHUNK_X as i32) as usize)
        } else if x >= CHUNK_X as i32 {
            (2, (x - CHUNK_X as i32) as usize)
        } else {
            (1, x as usize)
        };
        let (zi, lz) = if z < 0 {
            (0, (z + CHUNK_Z as i32) as usize)
        } else if z >= CHUNK_Z as i32 {
            (2, (z - CHUNK_Z as i32) as usize)
        } else {
            (1, z as usize)
        };
        let Some(chunk) = self.grid[zi][xi] else {
            return AIR;
        };
        chunk.blocks[y as usize * CHUNK_X * CHUNK_Z + lz * CHUNK_X + lx]
    }
}

/// Build the vertex list for one chunk (hidden-face culling). Vertices are baked directly into
/// world coordinates, so all chunks share the same view_proj and no per-chunk model matrix is needed.
fn build_chunk_vertices(world: &World, cx: i32, cz: i32) -> Vec<ChunkVertex> {
    let neighbors = NeighborChunks::load(world, cx, cz);
    let Some(center) = neighbors.grid[1][1] else {
        return Vec::new();
    };
    // Only walk up to this chunk's highest non-air block. Most chunks are air above the surface,
    // and walking all 312 layers spent most of the mesher's time testing empty blocks.
    let Some(top) = center.blocks.iter().rposition(|&block| block != AIR) else {
        return Vec::new();
    };
    let max_y = top / (CHUNK_X * CHUNK_Z);

    let mut data: Vec<ChunkVertex> = Vec::with_capacity(8 * 1024);
    let base_x = cx * CHUNK_X as i32;
    let base_z = cz * CHUNK_Z as i32;

    for y in 0..=max_y as i32 {
        let y_base = y as usize * CHUNK_X * CHUNK_Z;
        for z in 0..CHUNK_Z as i32 {
            for x in 0..CHUNK_X as i32 {
                let kind = center.blocks[y_base + z as usize * CHUNK_X + x as usize];
                if kind == AIR {
                    continue;
                }
                let wx = base_x + x;
                let wz = base_z + z;
                let mut block_shade_cache: Option<f32> = None;
                for (face_index, (normal, brightness, corners)) in FACES.iter().enumerate() {
                    let neighbour = neighbors.get(x + normal[0], y + normal[1], z + normal[2]);
                    // Solid neighbours hide a face. Leaves are alpha-cutout, so keep the faces
                    // between adjacent leaf blocks as well: without them, a hole in an outer
                    // leaf face would reveal empty sky and the canopy would look hollow.
                    if neighbour != AIR && !(kind == LEAVES && neighbour == LEAVES) {
                        continue;
                    }
                    // Every visible face of the same block shares one shade value.
                    let shade = brightness
                        * *block_shade_cache.get_or_insert_with(|| block_shade(wx, y, wz));
                    let shade_byte = (shade * 255.0).round().clamp(0.0, 255.0) as u8;
                    let color = [shade_byte, shade_byte, shade_byte, 255];
                    let tile = textures::block_face_tile(kind, normal[1]);
                    let [u0, v0, u1, v1] = textures::tile_uv_rect(tile);
                    for idx in [0usize, 1, 2, 0, 2, 3] {
                        let corner = &corners[idx];
                        let local_uv = FACE_UVS[face_index][idx];
                        let u = u0 + (u1 - u0) * local_uv[0];
                        let v = v0 + (v1 - v0) * local_uv[1];
                        data.push(ChunkVertex {
                            position: [
                                wx as f32 + corner[0] + 0.5,
                                y as f32 + corner[1] + 0.5,
                                wz as f32 + corner[2] + 0.5,
                            ],
                            color,
                            uv: [
                                (u * 65535.0).round().clamp(0.0, 65535.0) as u16,
                                (v * 65535.0).round().clamp(0.0, 65535.0) as u16,
                            ],
                        });
                    }
                }
            }
        }
    }
    data
}

/// Build one chunk's GPU mesh. Vertices are 20 bytes each: float position, normalized byte
/// shade, and a normalized u16 UV pair into the terrain atlas.
fn create_chunk_mesh(
    gl: &glow::Context,
    world: &World,
    cx: i32,
    cz: i32,
) -> Result<ChunkMesh, Box<dyn Error>> {
    let data = build_chunk_vertices(world, cx, cz);
    let vertex_count = data.len() as i32;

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

        let stride = std::mem::size_of::<ChunkVertex>() as i32;
        let color_offset = std::mem::offset_of!(ChunkVertex, color) as i32;
        let uv_offset = std::mem::offset_of!(ChunkVertex, uv) as i32;

        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 3, glow::UNSIGNED_BYTE, true, stride, color_offset);
        gl.enable_vertex_attrib_array(2);
        gl.vertex_attrib_pointer_f32(2, 2, glow::UNSIGNED_SHORT, true, stride, uv_offset);

        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);

        Ok(ChunkMesh {
            vao,
            vbo,
            vertex_count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_world() -> World {
        World {
            chunks: HashMap::new(),
            meshes: HashMap::new(),
            center: (0, 0),
        }
    }

    fn chunk_with_blocks(blocks: &[(usize, usize, usize, u8)]) -> Chunk {
        let mut data = vec![AIR; CHUNK_X * CHUNK_Z * CHUNK_Y];
        for &(x, y, z, kind) in blocks {
            data[y * CHUNK_X * CHUNK_Z + z * CHUNK_X + x] = kind;
        }
        Chunk { blocks: data }
    }

    #[test]
    fn mesher_emits_all_faces_for_an_isolated_block() {
        let mut world = test_world();
        world
            .chunks
            .insert((0, 0), chunk_with_blocks(&[(4, 100, 4, STONE)]));
        let vertices = build_chunk_vertices(&world, 0, 0);
        assert_eq!(vertices.len(), 36);
        assert!(vertices.iter().all(|vertex| vertex.color[3] == 255));
    }

    #[test]
    fn mesher_skips_the_bottom_face_at_world_height_zero() {
        let mut world = test_world();
        world
            .chunks
            .insert((0, 0), chunk_with_blocks(&[(4, 0, 4, STONE)]));
        assert_eq!(build_chunk_vertices(&world, 0, 0).len(), 30);
    }

    #[test]
    fn mesher_culls_faces_across_a_chunk_border() {
        let mut world = test_world();
        world
            .chunks
            .insert((0, 0), chunk_with_blocks(&[(15, 100, 8, STONE)]));
        world
            .chunks
            .insert((1, 0), chunk_with_blocks(&[(0, 100, 8, STONE)]));
        assert_eq!(build_chunk_vertices(&world, 0, 0).len(), 30);
        assert_eq!(build_chunk_vertices(&world, 1, 0).len(), 30);
    }

    #[test]
    fn mesher_includes_the_top_layer_of_the_chunk() {
        let mut world = test_world();
        world
            .chunks
            .insert((0, 0), chunk_with_blocks(&[(4, CHUNK_Y - 1, 4, STONE)]));
        assert_eq!(build_chunk_vertices(&world, 0, 0).len(), 36);
    }
}
