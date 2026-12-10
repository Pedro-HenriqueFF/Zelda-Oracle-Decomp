//! Verified ROM table addresses for Oracle of Seasons (AZ7E) and Oracle of Ages (AZ8E),
//! extracted directly by inspecting Bank 00 and Bank 04 of the US/AU Rev 0 ROMs.

use crate::rom::{BankAddr, GameId};

/// All ROM-specific table locations needed to decode palettes, graphics, tilesets,
/// metatiles, collisions, animations, and room layouts for either Oracle game.
#[derive(Debug, Clone, Copy)]
pub struct RomTableSpec {
    pub palette_header_table: BankAddr,
    pub palette_data_bank: u8,
    pub gfx_header_table: BankAddr,
    pub gfx_header_comp_table: BankAddr,
    pub unique_gfx_header_table: BankAddr,
    pub tileset_layout_dict_table: BankAddr,
    pub tileset_layout_header_table: BankAddr,
    pub metatile_mappings_bank: u8,
    pub room_tilesets_group_table: BankAddr,
    pub tileset_data_table: BankAddr,
    pub room_layout_group_table: BankAddr,
    pub room_layout_group_count: u8,
    pub animation_group_table: BankAddr,
    pub animation_gfx_table: BankAddr,
    pub warp_sources_table: BankAddr,
    pub warp_destinations_table: BankAddr,
    /// Bank 01 per-collision-group table of doorway/cave/stairs metatile IDs (`01:60E8` S / `01:6238` A).
    pub warp_tile_table: BankAddr,
    /// Bank 05 per-collision-group table of jumpable cliff-ledge `(tile_id, angle)` pairs (`05:7C9A` S / `05:7D09` A).
    pub cliff_ledge_table: BankAddr,
    /// Bank 05 per-collision-group table of tile hazard `(tile_id, hazard_id)` pairs (`05:7BAD` S / `05:7C6E` A).
    pub hazard_collision_table: BankAddr,
    /// Per-group table of 8 pointers to 256-entry room object stream pointer tables.
    pub object_group_table: BankAddr,
    /// ROM bank containing the room object data streams (Seasons: `0x11`, Ages: `0x12`).
    pub object_data_bank: u8,
    /// Standard base palette header loaded before area-specific palettes (BG[0] + OBJ[0..5]).
    pub base_palette_header: u8,
    /// Standard BG palette 1 header loaded for gameplay areas.
    pub base_bg1_palette_header: u8,
    /// Bank 3F enemy descriptor table (`0x80` × 4-byte entries).
    pub enemy_data_table: BankAddr,
    /// Bank 3F enemy stat table (`[ry, rx, neg_damage, health]` × 4-byte entries).
    pub enemy_stat_table: BankAddr,
    /// Number of valid entries in `enemy_stat_table`.
    pub enemy_stat_count: u8,
    /// Bank 3F part descriptor table (`8`-byte entries).
    pub part_data_table: BankAddr,
    /// Number of valid entries in `part_data_table`, `part_anim_table`, and `part_oam_table`.
    pub part_count: u8,
    /// Bank 3F interaction descriptor table (`3`-byte entries).
    pub interaction_data_table: BankAddr,
    /// Number of valid entries in `interaction_data_table`, `interaction_anim_table`, and `interaction_oam_table`.
    pub interaction_count: u8,
    /// Bank 3F enemy/tile drop lookup table (`0x00..=0x7F` enemies, `0x80..=0x8F` tiles).
    pub treasure_object_drop_table: BankAddr,
    /// Bank 3F table of 8 pointers to 8-byte (64-bit) drop probability masks.
    pub drop_prob_masks_table: BankAddr,
    /// Bank 3F table of 16 pointers to 32-byte item drop pools.
    pub drop_pools_table: BankAddr,
    /// `Part 0x01` pickup reward table (`4` bytes per subid).
    pub part01_pickup_table: BankAddr,
    /// `Part 0x01` visual offset & OAM palette table (`2` bytes per subid).
    pub part01_visual_table: BankAddr,
    /// Bank 00 BCD rupee value table (`2` bytes LE per rupee index).
    pub rupee_values_table: BankAddr,
    /// Bank 06 per-collision-group breakable tile list pointer table (`6` entries).
    pub breakable_tile_group_table: BankAddr,
    /// Bank 06 5-byte breakable tile action rule table.
    pub breakable_action_table: BankAddr,
    /// Number of valid 5-byte entries in `breakable_action_table`.
    pub breakable_action_count: u8,
    /// Bank 07 sword swing hitbox table (`4` bytes `[ry, rx, dy, dx]` per pose).
    pub sword_hitbox_table: BankAddr,
    /// Full 36-entry `0x90`-byte hitbox block (`07:5e79..5f09` S / `07:60fa..618a` A):
    /// primary swing/jab poses `0..=27` plus extended poses `28..=35` before SM83 code.
    pub sword_hitbox_count: u8,
    /// Bank 07 sword tile-probe offset table (`8` × `(dy, dx)` entries).
    pub sword_tile_probe_table: BankAddr,
    /// Bank 3F OBJ GFX header table (`3` bytes `[bank_mode, src_hi, src_lo]` per `gfx_id`).
    pub object_gfx_header_table: BankAddr,
    /// Number of valid entries in `object_gfx_header_table`.
    pub object_gfx_header_count: u8,
    /// Enemy animation pointer table (`2` bytes LE per enemy ID).
    pub enemy_anim_table: BankAddr,
    /// Enemy OAM metasprite pointer table (`2` bytes LE per enemy ID).
    pub enemy_oam_table: BankAddr,
    /// Base ROM bank for enemy OAM metasprite piece lists.
    pub enemy_oam_bank_base: u8,
    /// Part animation pointer table (`2` bytes LE per part ID).
    pub part_anim_table: BankAddr,
    /// Part OAM metasprite pointer table (`2` bytes LE per part ID).
    pub part_oam_table: BankAddr,
    /// Base ROM bank for part OAM metasprite piece lists.
    pub part_oam_bank_base: u8,
    /// Interaction animation pointer table (`2` bytes LE per interaction ID).
    pub interaction_anim_table: BankAddr,
    /// Interaction OAM metasprite pointer table (`2` bytes LE per interaction ID).
    pub interaction_oam_table: BankAddr,
    /// Base ROM bank for interaction OAM metasprite piece lists.
    pub interaction_oam_bank_base: u8,
    /// Compressed ROM text group/index pointer table base (`1C:5C00` S / `1D:4000` A).
    pub text_table_base: BankAddr,
    /// Text data base `(bank, offset_in_bank)` for text groups `< 0x2C` (`3F:4FE2` S / `3F:4FB3` A).
    pub text_data_base_low: (u8, u16),
    /// Text data base `(bank, offset_in_bank)` for text groups `>= 0x2C` (`3F:4FFA` S / `3F:4FCB` A).
    pub text_data_base_high: (u8, u16),
    /// Bank 06 signpost text group pointer table (`06:7552` S / `06:7784` A).
    pub signpost_text_table: BankAddr,
    /// Bank 15/16 per-group chest contents table (`15:4F6C` S / `16:5108` A).
    pub chest_data_table: BankAddr,
    /// Bank 15/16 `treasureObjectData` table (`15:5129` S / `16:5332` A).
    pub treasure_object_data_table: BankAddr,
    /// ROM bank hosting the Oracle Script bytecode interpreter & scripts (`0x0B` S / `0x0C` A).
    pub script_bank: u8,
    /// 128-entry script opcode jump table (`0B:4009` S / `0C:4009` A).
    pub script_opcode_table: BankAddr,
    /// Bank 00 interaction code pointer table (`00:3B60` S / `00:3B8B` A).
    pub interaction_code_table: BankAddr,
    /// Shop item price table (indices into `rupee_values_table`: `08:4C93` S / `09:44BA` A).
    pub shop_item_prices_table: BankAddr,
    /// Number of valid entries in `shop_item_prices_table` / `shop_item_treasures_table`.
    pub shop_item_count: u8,
    /// Shop item `[treasure_id, subid]` reward table (`08:4CCE` S / `09:44F7` A).
    pub shop_item_treasures_table: BankAddr,
    /// Bank 3F `itemGfxTable` (`3F:63A3` S / `3F:63A5` A, 3 bytes `[gfx_id, tile_base, oam_flags]`).
    pub item_gfx_table: BankAddr,
    /// Bank 07 `itemAnimationTable` (`07:6401` S / `07:6663` A).
    pub item_anim_table: BankAddr,
    /// Bank 07 `itemOamDataTable` (`07:6461` S / `07:66C3` A).
    pub item_oam_table: BankAddr,
    /// Bank 06 `parentItemCodeTable` (`06:49A7` S / `06:4A02` A).
    pub parent_item_code_table: BankAddr,
    pub parent_item_count: u8,
    /// Bank 07 `itemCodeTable` (`07:48AA` S / `07:48C2` A).
    pub item_code_table: BankAddr,
    pub item_count: u8,
    /// Bank 00 `enemyCodeTable` (`00:2F16` S / `00:2F34` A).
    pub enemy_code_table: BankAddr,
    pub enemy_count: u8,
    /// `partCodeTable` (`10:6223` S / `11:5E9F` A).
    pub part_code_table: BankAddr,
    /// Number of high-bit entries (`0x80..=0xFC`) in `script_opcode_table` (`0x7D` = 125).
    pub script_opcode_count: u8,
    /// Bank `39` sound/music pointer table (`39:57CF` S / `39:5748` A, 3 bytes per sound ID).
    pub sound_table: BankAddr,
}

pub const SEASONS_TABLES: RomTableSpec = RomTableSpec {
    palette_header_table: BankAddr::new(0x01, 0x6290),
    palette_data_bank: 0x16,
    gfx_header_table: BankAddr::new(0x01, 0x66D0),
    gfx_header_comp_table: BankAddr::new(0x01, 0x6926),
    unique_gfx_header_table: BankAddr::new(0x04, 0x595E),
    tileset_layout_dict_table: BankAddr::new(0x01, 0x794E),
    tileset_layout_header_table: BankAddr::new(0x01, 0x7964),
    metatile_mappings_bank: 0x17,
    room_tilesets_group_table: BankAddr::new(0x04, 0x533C),
    tileset_data_table: BankAddr::new(0x04, 0x4C84),
    room_layout_group_table: BankAddr::new(0x04, 0x4C4C),
    room_layout_group_count: 7,
    animation_group_table: BankAddr::new(0x04, 0x59B0),
    animation_gfx_table: BankAddr::new(0x04, 0x5A48),
    warp_sources_table: BankAddr::new(0x04, 0x7457),
    warp_destinations_table: BankAddr::new(0x04, 0x6D4E),
    warp_tile_table: BankAddr::new(0x01, 0x60E8),
    cliff_ledge_table: BankAddr::new(0x05, 0x7C9A),
    hazard_collision_table: BankAddr::new(0x05, 0x7BAD),
    object_group_table: BankAddr::new(0x11, 0x5B3B),
    object_data_bank: 0x11,
    base_palette_header: 0x0F,
    base_bg1_palette_header: 0x0E,
    enemy_data_table: BankAddr::new(0x3F, 0x5D71),
    enemy_stat_table: BankAddr::new(0x3F, 0x5FF3),
    enemy_stat_count: 68,
    part_data_table: BankAddr::new(0x3F, 0x6103),
    part_count: 0x54,
    interaction_data_table: BankAddr::new(0x3F, 0x6424),
    interaction_count: 0xE8,
    treasure_object_drop_table: BankAddr::new(0x3F, 0x4A75),
    drop_prob_masks_table: BankAddr::new(0x3F, 0x481D),
    drop_pools_table: BankAddr::new(0x3F, 0x47DD),
    part01_pickup_table: BankAddr::new(0x10, 0x425B),
    part01_visual_table: BankAddr::new(0x10, 0x42B0),
    rupee_values_table: BankAddr::new(0x00, 0x176A),
    breakable_tile_group_table: BankAddr::new(0x06, 0x75C0),
    breakable_action_table: BankAddr::new(0x06, 0x76E4),
    breakable_action_count: 48,
    sword_hitbox_table: BankAddr::new(0x07, 0x5E79),
    sword_hitbox_count: 36,
    sword_tile_probe_table: BankAddr::new(0x07, 0x5F79),
    object_gfx_header_table: BankAddr::new(0x3F, 0x5AFB),
    object_gfx_header_count: 0xD2,
    enemy_anim_table: BankAddr::new(0x0C, 0x6DF7),
    enemy_oam_table: BankAddr::new(0x0C, 0x6EF7),
    enemy_oam_bank_base: 0x12,
    part_anim_table: BankAddr::new(0x15, 0x718F),
    part_oam_table: BankAddr::new(0x15, 0x7237),
    part_oam_bank_base: 0x13,
    interaction_anim_table: BankAddr::new(0x14, 0x5325),
    interaction_oam_table: BankAddr::new(0x14, 0x54F5),
    interaction_oam_bank_base: 0x13,
    text_table_base: BankAddr::new(0x1C, 0x5C00),
    text_data_base_low: (0x1C, 0x3382),
    text_data_base_high: (0x1F, 0x07BC),
    signpost_text_table: BankAddr::new(0x06, 0x7552),
    chest_data_table: BankAddr::new(0x15, 0x4F6C),
    treasure_object_data_table: BankAddr::new(0x15, 0x5129),
    script_bank: 0x0B,
    script_opcode_table: BankAddr::new(0x0B, 0x4009),
    interaction_code_table: BankAddr::new(0x00, 0x3B60),
    shop_item_prices_table: BankAddr::new(0x08, 0x4C93),
    shop_item_count: 20,
    shop_item_treasures_table: BankAddr::new(0x08, 0x4CCE),
    item_gfx_table: BankAddr::new(0x3F, 0x63A3),
    item_anim_table: BankAddr::new(0x07, 0x6401),
    item_oam_table: BankAddr::new(0x07, 0x6461),
    parent_item_code_table: BankAddr::new(0x06, 0x49A7),
    parent_item_count: 0x20,
    item_code_table: BankAddr::new(0x07, 0x48AA),
    item_count: 0x2C,
    enemy_code_table: BankAddr::new(0x00, 0x2F16),
    enemy_count: 0x80,
    part_code_table: BankAddr::new(0x10, 0x6223),
    script_opcode_count: 0x7D,
    sound_table: BankAddr::new(0x39, 0x57CF),
};

pub const AGES_TABLES: RomTableSpec = RomTableSpec {
    palette_header_table: BankAddr::new(0x01, 0x632C),
    palette_data_bank: 0x17,
    gfx_header_table: BankAddr::new(0x01, 0x6744),
    gfx_header_comp_table: BankAddr::new(0x01, 0x69DA),
    unique_gfx_header_table: BankAddr::new(0x04, 0x5B28),
    tileset_layout_dict_table: BankAddr::new(0x01, 0x7870),
    tileset_layout_header_table: BankAddr::new(0x01, 0x787E),
    metatile_mappings_bank: 0x18,
    room_tilesets_group_table: BankAddr::new(0x04, 0x52D4),
    tileset_data_table: BankAddr::new(0x04, 0x4F9C),
    room_layout_group_table: BankAddr::new(0x04, 0x4F6C),
    room_layout_group_count: 6,
    animation_group_table: BankAddr::new(0x04, 0x5B52),
    animation_gfx_table: BankAddr::new(0x04, 0x5BE9),
    warp_sources_table: BankAddr::new(0x04, 0x759E),
    warp_destinations_table: BankAddr::new(0x04, 0x6F5B),
    warp_tile_table: BankAddr::new(0x01, 0x6238),
    cliff_ledge_table: BankAddr::new(0x05, 0x7D09),
    hazard_collision_table: BankAddr::new(0x05, 0x7C6E),
    object_group_table: BankAddr::new(0x15, 0x432B),
    object_data_bank: 0x12,
    base_palette_header: 0x0F,
    base_bg1_palette_header: 0x0E,
    enemy_data_table: BankAddr::new(0x3F, 0x5D4B),
    enemy_stat_table: BankAddr::new(0x3F, 0x5FB9),
    enemy_stat_count: 69,
    part_data_table: BankAddr::new(0x3F, 0x60CD),
    part_count: 0x5B,
    interaction_data_table: BankAddr::new(0x3F, 0x6426),
    interaction_count: 0xE7,
    treasure_object_drop_table: BankAddr::new(0x3F, 0x4A46),
    drop_prob_masks_table: BankAddr::new(0x3F, 0x47FE),
    drop_pools_table: BankAddr::new(0x3F, 0x47BE),
    part01_pickup_table: BankAddr::new(0x11, 0x424E),
    part01_visual_table: BankAddr::new(0x11, 0x42A3),
    rupee_values_table: BankAddr::new(0x00, 0x1791),
    breakable_tile_group_table: BankAddr::new(0x06, 0x7818),
    breakable_action_table: BankAddr::new(0x06, 0x78DD),
    breakable_action_count: 51,
    sword_hitbox_table: BankAddr::new(0x07, 0x60FA),
    sword_hitbox_count: 36,
    sword_tile_probe_table: BankAddr::new(0x07, 0x61FA),
    object_gfx_header_table: BankAddr::new(0x3F, 0x5A8A),
    object_gfx_header_count: 0xEB,
    enemy_anim_table: BankAddr::new(0x0D, 0x6D5C),
    enemy_oam_table: BankAddr::new(0x0D, 0x6E5C),
    enemy_oam_bank_base: 0x13,
    part_anim_table: BankAddr::new(0x16, 0x7668),
    part_oam_table: BankAddr::new(0x16, 0x771E),
    part_oam_bank_base: 0x14,
    interaction_anim_table: BankAddr::new(0x16, 0x5855),
    interaction_oam_table: BankAddr::new(0x16, 0x5A23),
    interaction_oam_bank_base: 0x14,
    text_table_base: BankAddr::new(0x1D, 0x4000),
    text_data_base_low: (0x1D, 0x1ED8),
    text_data_base_high: (0x21, 0x058E),
    signpost_text_table: BankAddr::new(0x06, 0x7784),
    chest_data_table: BankAddr::new(0x16, 0x5108),
    treasure_object_data_table: BankAddr::new(0x16, 0x5332),
    script_bank: 0x0C,
    script_opcode_table: BankAddr::new(0x0C, 0x4009),
    interaction_code_table: BankAddr::new(0x00, 0x3B8B),
    shop_item_prices_table: BankAddr::new(0x09, 0x44BA),
    shop_item_count: 22,
    shop_item_treasures_table: BankAddr::new(0x09, 0x44F7),
    item_gfx_table: BankAddr::new(0x3F, 0x63A5),
    item_anim_table: BankAddr::new(0x07, 0x6663),
    item_oam_table: BankAddr::new(0x07, 0x66C3),
    parent_item_code_table: BankAddr::new(0x06, 0x4A02),
    parent_item_count: 0x20,
    item_code_table: BankAddr::new(0x07, 0x48C2),
    item_count: 0x2C,
    enemy_code_table: BankAddr::new(0x00, 0x2F34),
    enemy_count: 0x80,
    part_code_table: BankAddr::new(0x11, 0x5E9F),
    script_opcode_count: 0x7D,
    sound_table: BankAddr::new(0x39, 0x5748),
};

pub const fn tables_for(game: GameId) -> &'static RomTableSpec {
    match game {
        GameId::Seasons => &SEASONS_TABLES,
        GameId::Ages => &AGES_TABLES,
    }
}

/// Looks up the exact Bank `03` (`03:404B`) 32-direction 8.8 fixed-point `(dx, dy)`
/// velocity vector for `(speed, angle)` (`00:1FFF` in Seasons / `00:2041` in Ages).
///
/// Returns `(0, 0)` when `speed == 0` or `(angle & 0x80) != 0` (`bit 7, c` guard).
pub fn lookup_speed_vec_32dir(rom: &crate::OracleRom, speed: u8, angle: u8) -> (i32, i32) {
    if speed == 0 || (angle & 0x80) != 0 {
        return (0, 0);
    }
    let angle_idx = u16::from(angle & 0x1F);
    let dy_addr = 0x404Bu16
        .wrapping_add(u16::from(speed).wrapping_mul(16))
        .wrapping_add(angle_idx.wrapping_mul(2));
    let dx_addr = dy_addr.wrapping_add(16);
    let dy = rom
        .read_u16_le(BankAddr::new(0x03, dy_addr))
        .map(|v| v as i16 as i32)
        .unwrap_or(0);
    let dx = rom
        .read_u16_le(BankAddr::new(0x03, dx_addr))
        .map(|v| v as i16 as i32)
        .unwrap_or(0);
    (dx, dy)
}
