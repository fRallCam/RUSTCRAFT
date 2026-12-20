use glam::Vec3;

use crate::terrain::column;
use crate::world::{
    AIR, COBBLESTONE, DIRT, GRASS, LEAVES, PLANKS, SAND, SEA_LEVEL, SNOW, STONE, WATER, WOOD, World,
};

// First-person player dimensions and physics parameters (units: metres, seconds).
pub(crate) const PLAYER_EYE: f32 = 1.62; // eye height above the feet
pub(crate) const PLAYER_HALF_WIDTH: f32 = 0.30; // half body width
pub(crate) const PLAYER_HEIGHT: f32 = 1.80; // total body height
pub(crate) const WALK_SPEED: f32 = 5.5; // walking speed
pub(crate) const SPRINT_SPEED: f32 = 9.5; // Shift sprint / fly down
pub(crate) const FLY_SPEED: f32 = 28.0; // flying speed
pub(crate) const GRAVITY: f32 = 28.0; // gravitational acceleration
pub(crate) const JUMP_SPEED: f32 = 8.6; // initial jump velocity
pub(crate) const MAX_FALL: f32 = 60.0; // max fall speed
pub(crate) const MOUSE_SENSITIVITY: f32 = 0.0022; // mouse sensitivity (radians/pixel)

/// First-person camera: position is the player's feet centre; yaw/pitch set the look direction.
pub(crate) struct Camera {
    pub(crate) position: Vec3,
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
}

impl Camera {
    pub(crate) fn new() -> Self {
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
    pub(crate) fn forward(&self) -> Vec3 {
        let cp = self.pitch.cos();
        Vec3::new(
            -cp * self.yaw.sin(),
            -self.pitch.sin(),
            -cp * self.yaw.cos(),
        )
    }

    /// Eye position (PLAYER_EYE above the feet).
    pub(crate) fn eye(&self) -> Vec3 {
        self.position + Vec3::Y * PLAYER_EYE
    }
}

/// Water is not a solid block; you can walk into it.
fn is_solid_block(block: u8) -> bool {
    block != AIR && block != WATER
}

/// Max reach in metres for block interaction (left click break / right click place / middle click pick).
pub(crate) const REACH: f32 = 6.0;

/// Block types in the hotbar, selected with keys 1-9 and the mouse wheel.
pub(crate) const HOTBAR_BLOCKS: [u8; 9] = [
    GRASS,
    DIRT,
    STONE,
    SAND,
    SNOW,
    WOOD,
    LEAVES,
    COBBLESTONE,
    PLANKS,
];
pub(crate) const HOTBAR_NAMES: [&str; 9] = [
    "GRASS",
    "DIRT",
    "STONE",
    "SAND",
    "SNOW",
    "WOOD",
    "LEAVES",
    "COBBLESTONE",
    "PLANKS",
];

/// Voxel ray cast from the eye along the look direction (step-by-step DDA; never misses a block).
/// Returns (the hit block, the adjacent empty cell where a placed block goes). Water does not block sight, like air.
pub(crate) fn raycast_block(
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
        if dir.x > 0.0 {
            1
        } else if dir.x < 0.0 {
            -1
        } else {
            0
        },
        if dir.y > 0.0 {
            1
        } else if dir.y < 0.0 {
            -1
        } else {
            0
        },
        if dir.z > 0.0 {
            1
        } else if dir.z < 0.0 {
            -1
        } else {
            0
        },
    );
    let delta = (
        if dir.x != 0.0 {
            (1.0 / dir.x).abs()
        } else {
            f32::INFINITY
        },
        if dir.y != 0.0 {
            (1.0 / dir.y).abs()
        } else {
            f32::INFINITY
        },
        if dir.z != 0.0 {
            (1.0 / dir.z).abs()
        } else {
            f32::INFINITY
        },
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

pub(crate) fn find_spawn_column(world: &World, near: Vec3, radius: i32) -> Option<(i32, i32)> {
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
pub(crate) fn player_collides(world: &World, feet: Vec3) -> bool {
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
