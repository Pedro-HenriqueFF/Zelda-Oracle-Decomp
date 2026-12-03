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
    /// Per-group table of 8 pointers to 256-entry room object stream pointer tables.
    pub object_group_table: BankAddr,
    /// ROM bank containing the room object data streams (Seasons: `0x11`, Ages: `0x12`).
    pub object_data_bank: u8,
    /// Standard base palette header loaded before area-specific palettes (BG[0] + OBJ[0..5]).
    pub base_palette_header: u8,
    /// Standard BG palette 1 header loaded for gameplay areas.
    pub base_bg1_palette_header: u8,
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
    object_group_table: BankAddr::new(0x11, 0x5B3B),
    object_data_bank: 0x11,
    base_palette_header: 0x0F,
    base_bg1_palette_header: 0x0E,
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
    object_group_table: BankAddr::new(0x15, 0x432B),
    object_data_bank: 0x12,
    base_palette_header: 0x0F,
    base_bg1_palette_header: 0x0E,
};

pub const fn tables_for(game: GameId) -> &'static RomTableSpec {
    match game {
        GameId::Seasons => &SEASONS_TABLES,
        GameId::Ages => &AGES_TABLES,
    }
}
