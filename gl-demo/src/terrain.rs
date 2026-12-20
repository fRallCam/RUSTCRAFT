use std::sync::atomic::{AtomicU32, Ordering};

use crate::world::{CHUNK_Y, SEA_LEVEL};

// World seed: all noise, biomes and trees derive from it; a new seed is a new world.
static WORLD_SEED: AtomicU32 = AtomicU32::new(0);

pub(crate) fn world_seed() -> u32 {
    WORLD_SEED.load(Ordering::Relaxed)
}

pub(crate) fn set_world_seed(seed: u32) {
    WORLD_SEED.store(seed, Ordering::Relaxed);
}

/// Pseudo-random hash -> 0..1, used by value noise.
pub(crate) fn hash_noise(x: i32, z: i32, seed: u32) -> f32 {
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
pub(crate) enum Biome {
    Ocean,
    Beach,
    Plains,
    Forest,
    Desert,
    Snowy,
    Mountain,
}

impl Biome {
    pub(crate) fn name(self) -> &'static str {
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
    pub(crate) fn ascii_name(self) -> &'static str {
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
pub(crate) struct Column {
    pub(crate) height: i32,
    pub(crate) biome: Biome,
}

/// Sample terrain for one column: continental relief + mountain uplift + detail, then biome by height/temperature/humidity.
pub(crate) fn column(x: i32, z: i32) -> Column {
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

/// On startup, count the biome distribution over a region to confirm biome generation looks right.
pub(crate) fn print_biome_stats() {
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
    println!(
        "Biome distribution (512x512 m sample): {}",
        parts.join(" / ")
    );
}
