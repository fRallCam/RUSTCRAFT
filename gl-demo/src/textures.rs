//! Terrain block textures: PNGs from the bundled `block/` folder, embedded at compile time
//! and packed into a small 4x4 atlas sampled by the chunk shader.

use std::error::Error;

use glow::HasContext;

use crate::world::{COBBLESTONE, DIRT, GRASS, LEAVES, PLANKS, SAND, SNOW, STONE, WATER, WOOD};

pub(crate) const TILE_SIZE: usize = 16;
pub(crate) const ATLAS_COLS: usize = 4;
pub(crate) const ATLAS_ROWS: usize = 4;
pub(crate) const ATLAS_WIDTH: usize = TILE_SIZE * ATLAS_COLS;
pub(crate) const ATLAS_HEIGHT: usize = TILE_SIZE * ATLAS_ROWS;

// Tile indices inside the terrain atlas. Keep these in sync with TILES below.
pub(crate) const TILE_GRASS_TOP: usize = 0;
pub(crate) const TILE_GRASS_SIDE: usize = 1;
pub(crate) const TILE_DIRT: usize = 2;
pub(crate) const TILE_STONE: usize = 3;
pub(crate) const TILE_SAND: usize = 4;
pub(crate) const TILE_SNOW: usize = 5;
pub(crate) const TILE_OAK_LOG: usize = 6;
pub(crate) const TILE_OAK_LOG_TOP: usize = 7;
pub(crate) const TILE_OAK_LEAVES: usize = 8;
pub(crate) const TILE_COBBLESTONE: usize = 9;
pub(crate) const TILE_OAK_PLANKS: usize = 10;
pub(crate) const TILE_WATER: usize = 11;
pub(crate) const TILE_COUNT: usize = 12;

struct TerrainTile {
    png: &'static [u8],
    tint: [f32; 3],
}

// Some textures are grayscale in the resource pack and need the usual Minecraft-style tint.
// The grass top tint matches the green band on grass_block_side; water is blue like before.
const TILES: [TerrainTile; TILE_COUNT] = [
    TerrainTile {
        png: include_bytes!("../../block/grass_block_top.png"),
        tint: [0.75, 1.09, 0.46],
    },
    TerrainTile {
        png: include_bytes!("../../block/grass_block_side.png"),
        tint: [1.0, 1.0, 1.0],
    },
    TerrainTile {
        png: include_bytes!("../../block/dirt.png"),
        tint: [1.0, 1.0, 1.0],
    },
    TerrainTile {
        png: include_bytes!("../../block/stone.png"),
        tint: [1.0, 1.0, 1.0],
    },
    TerrainTile {
        png: include_bytes!("../../block/sand.png"),
        tint: [1.0, 1.0, 1.0],
    },
    TerrainTile {
        png: include_bytes!("../../block/snow.png"),
        tint: [1.0, 1.0, 1.0],
    },
    TerrainTile {
        png: include_bytes!("../../block/oak_log.png"),
        tint: [1.0, 1.0, 1.0],
    },
    TerrainTile {
        png: include_bytes!("../../block/oak_log_top.png"),
        tint: [1.0, 1.0, 1.0],
    },
    TerrainTile {
        png: include_bytes!("../../block/oak_leaves.png"),
        tint: [0.42, 0.68, 0.28],
    },
    TerrainTile {
        png: include_bytes!("../../block/cobblestone.png"),
        tint: [1.0, 1.0, 0.98],
    },
    TerrainTile {
        png: include_bytes!("../../block/oak_planks.png"),
        tint: [1.0, 0.97, 0.92],
    },
    TerrainTile {
        png: include_bytes!("../../block/water_still.png"),
        tint: [0.34, 0.68, 1.12],
    },
];

/// The atlas tile used by one face of a block. Side faces use the log bark and grass side
/// textures; top and bottom faces use their own variants where the pack provides them.
pub(crate) fn block_face_tile(kind: u8, normal_y: i32) -> usize {
    match kind {
        GRASS => match normal_y {
            n if n > 0 => TILE_GRASS_TOP,
            n if n < 0 => TILE_DIRT,
            _ => TILE_GRASS_SIDE,
        },
        DIRT => TILE_DIRT,
        STONE => TILE_STONE,
        SAND => TILE_SAND,
        SNOW => TILE_SNOW,
        WOOD => {
            if normal_y != 0 {
                TILE_OAK_LOG_TOP
            } else {
                TILE_OAK_LOG
            }
        }
        LEAVES => TILE_OAK_LEAVES,
        COBBLESTONE => TILE_COBBLESTONE,
        PLANKS => TILE_OAK_PLANKS,
        WATER => TILE_WATER,
        _ => TILE_STONE,
    }
}

/// Normalized atlas rectangle (u0, v0, u1, v1) for one tile. The inset must stay far
/// smaller than one texel: a half-texel inset shrinks the usable range from 16 texels to 15
/// and makes the last texel column only half as wide. A tiny guard band still prevents
/// NEAREST sampling at a face edge from picking the neighbouring tile.
pub(crate) fn tile_uv_rect(tile: usize) -> [f32; 4] {
    assert!(tile < TILE_COUNT, "tile index out of bounds");
    let col = tile % ATLAS_COLS;
    let row = tile / ATLAS_COLS;
    let inset = 0.01;
    let x0 = (col * TILE_SIZE) as f32 + inset;
    let y0 = (row * TILE_SIZE) as f32 + inset;
    let x1 = ((col + 1) * TILE_SIZE) as f32 - inset;
    let y1 = ((row + 1) * TILE_SIZE) as f32 - inset;
    [
        x0 / ATLAS_WIDTH as f32,
        y0 / ATLAS_HEIGHT as f32,
        x1 / ATLAS_WIDTH as f32,
        y1 / ATLAS_HEIGHT as f32,
    ]
}

/// Decode the first 16x16 frame of an embedded terrain PNG into tinted RGBA pixels.
/// Animated texture strips such as water_still.png (16x512) are accepted; only frame one is used.
pub(crate) fn decode_tile(png: &[u8], tint: [f32; 3]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut decoder = png::Decoder::new(png);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf)?;
    let data = &buf[..info.buffer_size()];
    let width = info.width as usize;
    let height = info.height as usize;
    if width != TILE_SIZE || height < TILE_SIZE || height % TILE_SIZE != 0 {
        return Err(format!(
            "terrain texture must be 16 pixels wide and a multiple of 16 tall, got {width}x{height}"
        )
        .into());
    }
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => {
            return Err("indexed terrain texture was not expanded by the PNG decoder".into());
        }
    };
    let mut out = vec![0u8; TILE_SIZE * TILE_SIZE * 4];
    for i in 0..TILE_SIZE * TILE_SIZE {
        let p = &data[i * channels..(i + 1) * channels];
        let (r, g, b, a) = match info.color_type {
            png::ColorType::Grayscale => (p[0], p[0], p[0], 255),
            png::ColorType::GrayscaleAlpha => (p[0], p[0], p[0], p[1]),
            png::ColorType::Rgb => (p[0], p[1], p[2], 255),
            png::ColorType::Rgba => (p[0], p[1], p[2], p[3]),
            png::ColorType::Indexed => unreachable!(),
        };
        out[i * 4] = (r as f32 * tint[0]).round().clamp(0.0, 255.0) as u8;
        out[i * 4 + 1] = (g as f32 * tint[1]).round().clamp(0.0, 255.0) as u8;
        out[i * 4 + 2] = (b as f32 * tint[2]).round().clamp(0.0, 255.0) as u8;
        out[i * 4 + 3] = a;
    }
    Ok(out)
}

/// Bake all terrain tiles into one RGBA atlas texture on the GPU.
pub(crate) fn create_terrain_texture(gl: &glow::Context) -> Result<glow::Texture, Box<dyn Error>> {
    let mut pixels = vec![0u8; ATLAS_WIDTH * ATLAS_HEIGHT * 4];
    assert!(TILE_COUNT <= ATLAS_COLS * ATLAS_ROWS);
    for (index, tile) in TILES.iter().enumerate() {
        let rgba = decode_tile(tile.png, tile.tint)?;
        let tile_x = (index % ATLAS_COLS) * TILE_SIZE;
        let tile_y = (index / ATLAS_COLS) * TILE_SIZE;
        for y in 0..TILE_SIZE {
            let dst = ((tile_y + y) * ATLAS_WIDTH + tile_x) * 4;
            let src = y * TILE_SIZE * 4;
            pixels[dst..dst + TILE_SIZE * 4].copy_from_slice(&rgba[src..src + TILE_SIZE * 4]);
        }
    }

    unsafe {
        gl.active_texture(glow::TEXTURE0);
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
            ATLAS_WIDTH as i32,
            ATLAS_HEIGHT as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(pixels.as_slice())),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);
        Ok(texture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_terrain_tile_decodes_to_a_full_rgba_tile() {
        for (index, tile) in TILES.iter().enumerate() {
            let rgba = decode_tile(tile.png, tile.tint)
                .unwrap_or_else(|error| panic!("tile {index} failed to decode: {error}"));
            assert_eq!(rgba.len(), TILE_SIZE * TILE_SIZE * 4);
            assert!(rgba.chunks_exact(4).any(|pixel| pixel[3] != 0));
        }
    }

    #[test]
    fn block_faces_pick_their_expected_terrain_tiles() {
        assert_eq!(block_face_tile(GRASS, 1), TILE_GRASS_TOP);
        assert_eq!(block_face_tile(GRASS, 0), TILE_GRASS_SIDE);
        assert_eq!(block_face_tile(GRASS, -1), TILE_DIRT);
        assert_eq!(block_face_tile(WOOD, 0), TILE_OAK_LOG);
        assert_eq!(block_face_tile(WOOD, 1), TILE_OAK_LOG_TOP);
        assert_eq!(block_face_tile(WOOD, -1), TILE_OAK_LOG_TOP);
        for kind in [
            STONE,
            DIRT,
            GRASS,
            WATER,
            SAND,
            SNOW,
            WOOD,
            LEAVES,
            COBBLESTONE,
            PLANKS,
        ] {
            for normal_y in [-1, 0, 1] {
                assert!(block_face_tile(kind, normal_y) < TILE_COUNT);
            }
        }
    }

    #[test]
    fn tile_rects_stay_inside_the_atlas_and_do_not_overlap() {
        let mut seen = std::collections::HashSet::new();
        for tile in 0..TILE_COUNT {
            let rect = tile_uv_rect(tile);
            assert!(rect[0] > 0.0 && rect[1] > 0.0 && rect[2] < 1.0 && rect[3] < 1.0);
            assert!(rect[0] < rect[2] && rect[1] < rect[3]);
            assert!(seen.insert(rect.map(f32::to_bits)), "tile rect repeated");
        }
    }

    #[test]
    fn tile_rects_span_all_sixteen_texels() {
        for tile in 0..TILE_COUNT {
            let rect = tile_uv_rect(tile);
            let width_texels = (rect[2] - rect[0]) * ATLAS_WIDTH as f32;
            let height_texels = (rect[3] - rect[1]) * ATLAS_HEIGHT as f32;
            assert!(width_texels >= 15.98 && height_texels >= 15.98);
        }
    }
}
