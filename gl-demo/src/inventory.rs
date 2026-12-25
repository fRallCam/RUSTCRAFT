//! Inventory data, game modes and the block icon resources used by the HUD.

use std::error::Error;

use crate::player::{HOTBAR_BLOCKS, HOTBAR_NAMES};
use crate::world::{COBBLESTONE, DIRT, GRASS, LEAVES, PLANKS, SAND, SNOW, STONE, WOOD};

/// Number of slots in the always-visible hotbar.
pub(crate) const HOTBAR_SLOTS: usize = 9;
/// Number of rows in the backpack grid.
pub(crate) const BACKPACK_ROWS: usize = 3;
/// Number of storage slots in the backpack.
pub(crate) const BACKPACK_SLOTS: usize = HOTBAR_SLOTS * BACKPACK_ROWS;
/// Total number of inventory slots: the hotbar first, then the backpack.
pub(crate) const TOTAL_SLOTS: usize = HOTBAR_SLOTS + BACKPACK_SLOTS;
/// Maximum number of items in one stack.
pub(crate) const STACK_LIMIT: u16 = 64;

/// Food item id. Block ids end at 10, so this cannot collide with a block.
pub(crate) const APPLE: u8 = 16;

/// The two game modes. Survival uses health, hunger, air, mining time and item counts;
/// Creative has unlimited blocks and flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GameMode {
    Survival,
    Creative,
}

impl GameMode {
    pub(crate) fn name(self) -> &'static str {
        match self {
            GameMode::Survival => "SURVIVAL",
            GameMode::Creative => "CREATIVE",
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            GameMode::Survival => GameMode::Creative,
            GameMode::Creative => GameMode::Survival,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ItemStack {
    pub kind: u8,
    pub count: u16,
}

/// The player's 36 slots. Indices 0..9 are the hotbar and 9..36 are the backpack.
pub(crate) struct Inventory {
    slots: [Option<ItemStack>; TOTAL_SLOTS],
}

impl Inventory {
    pub(crate) fn empty() -> Self {
        Self {
            slots: [None; TOTAL_SLOTS],
        }
    }

    /// The stack the player starts with: one full hotbar plus a spare stack of each block
    /// in the first backpack row.
    pub(crate) fn starter() -> Self {
        let mut inv = Self::empty();
        let hotbar_counts = [64, 64, 64, 64, 32, 32, 32, 64, 64];
        let backpack_counts = [64, 64, 64, 64, 64, 64, 64, 64, 64];
        let kinds = [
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
        for (i, kind) in kinds.iter().enumerate() {
            inv.slots[i] = Some(ItemStack {
                kind: *kind,
                count: hotbar_counts[i],
            });
            inv.slots[HOTBAR_SLOTS + i] = Some(ItemStack {
                kind: *kind,
                count: backpack_counts[i],
            });
        }
        // A small starter food stack so the survival loop can be tried right away.
        inv.slots[HOTBAR_SLOTS + 9] = Some(ItemStack {
            kind: APPLE,
            count: 5,
        });
        inv
    }

    pub(crate) fn clear(&mut self) {
        self.slots = [None; TOTAL_SLOTS];
    }

    /// Swap a backpack slot with a hotbar slot (clicking a backpack stack moves it there).
    pub(crate) fn swap_with_hotbar(&mut self, backpack_index: usize, hotbar_index: usize) -> bool {
        let backpack_slot = HOTBAR_SLOTS + backpack_index;
        if backpack_index >= BACKPACK_SLOTS || hotbar_index >= HOTBAR_SLOTS {
            return false;
        }
        self.slots.swap(backpack_slot, hotbar_index);
        true
    }

    pub(crate) fn hotbar(&self, index: usize) -> Option<ItemStack> {
        self.slots.get(index).copied().flatten()
    }

    pub(crate) fn backpack(&self, index: usize) -> Option<ItemStack> {
        self.slots.get(HOTBAR_SLOTS + index).copied().flatten()
    }

    /// Add one block to the first stack with room, otherwise to the first empty slot.
    pub(crate) fn add_block(&mut self, kind: u8) -> bool {
        for slot in self.slots.iter_mut() {
            if let Some(stack) = slot {
                if stack.kind == kind && stack.count < STACK_LIMIT {
                    stack.count += 1;
                    return true;
                }
            }
        }
        for slot in self.slots.iter_mut() {
            if slot.is_none() {
                *slot = Some(ItemStack { kind, count: 1 });
                return true;
            }
        }
        false
    }

    /// Take one block out of a hotbar stack. Returns false when the slot is empty.
    pub(crate) fn take_from_hotbar(&mut self, index: usize) -> bool {
        let Some(slot) = self.slots.get_mut(index) else {
            return false;
        };
        let Some(stack) = slot else {
            return false;
        };
        if stack.count == 0 {
            *slot = None;
            return false;
        }
        stack.count -= 1;
        if stack.count == 0 {
            *slot = None;
        }
        true
    }
}

/// A 16x16 block texture embedded at compile time for inventory icons.
pub(crate) struct BlockIcon {
    pub(crate) png: &'static [u8],
    /// Colour multiplier; the leaves texture is greyscale and needs a green tint.
    pub(crate) tint: [f32; 3],
}

/// Icon order matches `HOTBAR_BLOCKS`, followed by the apple food icon.
pub(crate) const BLOCK_ICONS: [BlockIcon; 10] = [
    BlockIcon {
        png: include_bytes!("../../block/grass_block_side.png"),
        tint: [1.0, 1.0, 1.0],
    },
    BlockIcon {
        png: include_bytes!("../../block/dirt.png"),
        tint: [1.0, 1.0, 1.0],
    },
    BlockIcon {
        png: include_bytes!("../../block/stone.png"),
        tint: [1.0, 1.0, 1.0],
    },
    BlockIcon {
        png: include_bytes!("../../block/sand.png"),
        tint: [1.0, 1.0, 1.0],
    },
    BlockIcon {
        png: include_bytes!("../../block/snow.png"),
        tint: [1.0, 1.0, 1.0],
    },
    BlockIcon {
        png: include_bytes!("../../block/oak_log.png"),
        tint: [1.0, 1.0, 1.0],
    },
    BlockIcon {
        png: include_bytes!("../../block/oak_leaves.png"),
        tint: [0.42, 0.68, 0.28],
    },
    BlockIcon {
        png: include_bytes!("../../block/cobblestone.png"),
        tint: [1.0, 1.0, 0.98],
    },
    BlockIcon {
        png: include_bytes!("../../block/oak_planks.png"),
        tint: [1.0, 0.97, 0.92],
    },
    BlockIcon {
        png: include_bytes!("../assets/apple.png"),
        tint: [1.0, 1.0, 1.0],
    },
];

/// Name shown for any item kind (block or food).
pub(crate) fn item_name(kind: u8) -> &'static str {
    if kind == APPLE {
        return "APPLE";
    }
    HOTBAR_BLOCKS
        .iter()
        .position(|&block| block == kind)
        .map_or("ITEM", |index| HOTBAR_NAMES[index])
}

/// Index into the HUD icon atlas for any item kind.
pub(crate) fn item_icon(kind: u8) -> Option<usize> {
    if kind == APPLE {
        return Some(9);
    }
    HOTBAR_BLOCKS.iter().position(|&block| block == kind)
}

/// Decode a block texture PNG into 16x16 RGBA pixels, applying its tint.
pub(crate) fn decode_block_icon(icon: &BlockIcon) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut decoder = png::Decoder::new(icon.png);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf)?;
    let data = &buf[..info.buffer_size()];
    let width = info.width as usize;
    let height = info.height as usize;
    if width != 16 || height != 16 {
        return Err(format!("block icon must be 16x16, got {width}x{height}").into());
    }
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => {
            return Err("indexed block icon was not expanded by the PNG decoder".into());
        }
    };
    let mut out = vec![0u8; 16 * 16 * 4];
    for i in 0..16 * 16 {
        let p = &data[i * channels..(i + 1) * channels];
        let (r, g, b, a) = match info.color_type {
            png::ColorType::Grayscale => (p[0], p[0], p[0], 255),
            png::ColorType::GrayscaleAlpha => (p[0], p[0], p[0], p[1]),
            png::ColorType::Rgb => (p[0], p[1], p[2], 255),
            png::ColorType::Rgba => (p[0], p[1], p[2], p[3]),
            png::ColorType::Indexed => unreachable!(),
        };
        out[i * 4] = (r as f32 * icon.tint[0]).round().clamp(0.0, 255.0) as u8;
        out[i * 4 + 1] = (g as f32 * icon.tint[1]).round().clamp(0.0, 255.0) as u8;
        out[i * 4 + 2] = (b as f32 * icon.tint[2]).round().clamp(0.0, 255.0) as u8;
        out[i * 4 + 3] = a;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starter_inventory_has_nine_hotbar_stacks_and_a_backpack_row() {
        let inv = Inventory::starter();
        for i in 0..HOTBAR_SLOTS {
            assert!(inv.hotbar(i).is_some(), "hotbar slot {i} is empty");
            assert!(inv.backpack(i).is_some(), "backpack slot {i} is empty");
        }
        assert_eq!(inv.backpack(9).map(|stack| stack.kind), Some(APPLE));
        assert!(inv.backpack(10).is_none());
    }

    #[test]
    fn adding_stacks_up_then_spills_and_taking_removes_full_stacks() {
        let mut inv = Inventory::empty();
        for _ in 0..65 {
            assert!(inv.add_block(STONE));
        }
        assert_eq!(
            inv.hotbar(0),
            Some(ItemStack {
                kind: STONE,
                count: 64
            })
        );
        assert_eq!(
            inv.hotbar(1),
            Some(ItemStack {
                kind: STONE,
                count: 1
            })
        );
        for _ in 0..63 {
            assert!(inv.take_from_hotbar(0));
        }
        assert_eq!(
            inv.hotbar(0),
            Some(ItemStack {
                kind: STONE,
                count: 1
            })
        );
        assert!(inv.take_from_hotbar(0));
        assert!(inv.hotbar(0).is_none());
        assert!(!inv.take_from_hotbar(0));
    }

    #[test]
    fn apple_is_an_item_with_its_own_icon_and_can_be_swapped_into_the_hotbar() {
        let mut inv = Inventory::starter();
        assert_eq!(item_name(APPLE), "APPLE");
        assert_eq!(item_icon(APPLE), Some(9));
        assert_eq!(item_icon(STONE), Some(2));
        assert!(inv.swap_with_hotbar(9, 0));
        assert_eq!(inv.hotbar(0).map(|stack| stack.kind), Some(APPLE));
        assert_eq!(inv.backpack(9).map(|stack| stack.kind), Some(GRASS));
    }

    #[test]
    fn clearing_removes_every_item() {
        let mut inv = Inventory::starter();
        inv.clear();
        assert!(inv.hotbar(0).is_none());
        assert!(inv.backpack(0).is_none());
        assert!(inv.backpack(9).is_none());
    }

    #[test]
    fn every_embedded_icon_decodes_to_16x16_rgba() {
        for icon in &BLOCK_ICONS {
            let pixels = decode_block_icon(icon).expect("icon should decode");
            assert_eq!(pixels.len(), 16 * 16 * 4);
            assert!(pixels.chunks_exact(4).any(|p| p[3] == 255));
        }
    }
}
