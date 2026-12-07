//! Tileset headers, 16x16 metatile mappings & collision masks, room layouts, and pure-CPU RGBA
//! room/world rasterization directly from Oracle of Seasons (AZ7E) and Oracle of Ages (AZ8E).

use std::collections::HashMap;

use crate::compress::{decompress_large_room, decompress_small_room, decompress_tileset_dict};
use crate::graphics::{
    apply_gfx_header, apply_palette_header, apply_unique_gfx_header, load_tileset_animations,
    PaletteSet, TileAnimationChannel, VramTileBank,
};
use crate::rom::{BankAddr, GameId, OracleRom, RomError};
use crate::tables::tables_for;

/// Parsed 8-byte tileset header entry (`tilesetDataTable`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TilesetHeader {
    pub raw_id: u8,
    pub dungeon_index: u8,
    pub collision_type: u8,
    pub flags: u8,
    pub unique_gfx: u8,
    pub main_gfx: u8,
    pub palette_header: u8,
    pub layout_index: u8,
    pub layout_group: u8,
    pub animation_index: u8,
}

impl TilesetHeader {
    /// Returns true when the room's layout group uses large (`15 x 11`) rooms instead of small (`10 x 8`).
    pub fn is_large_room_group(&self, game: GameId) -> bool {
        match game {
            GameId::Seasons => self.layout_group >= 5,
            GameId::Ages => self.layout_group >= 4,
        }
    }
}

/// A single decoded 16x16 metatile (4 quadrant 8x8 BG tiles + 4 GBC attributes + 1 collision byte).
/// Quadrant order is `[TL, TR, BL, BR]`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Metatile {
    pub tiles: [u8; 4],
    pub attrs: [u8; 4],
    pub collision: u8,
}

/// Fully resolved per-room tileset state (isolated VRAM + isolated palettes = zero GBC VRAM clashes
/// when rendering neighboring rooms side-by-side in true widescreen).
#[derive(Debug, Clone)]
pub struct LoadedTileset {
    pub header: TilesetHeader,
    pub palettes: PaletteSet,
    pub vram: VramTileBank,
    pub metatiles: [Metatile; 256],
    pub animations: Vec<TileAnimationChannel>,
}

/// Decoded metatile grid for one room (`10 x 8` small or `15 x 11` large).
#[derive(Debug, Clone)]
pub struct RoomLayout {
    pub width: usize,
    pub height: usize,
    pub tiles: Vec<u8>,
}

impl RoomLayout {
    #[inline]
    pub fn get(&self, col: usize, row: usize) -> u8 {
        self.tiles[row * self.width + col]
    }
}

/// Looks up the raw tileset ID byte for `(group, room_id)` from `roomTilesetsGroupTable`.
/// Bit 7 of the returned byte is the room's extra unique-GFX flag (`wRoomTileset`).
pub fn load_room_tileset_id(rom: &OracleRom, group: u8, room_id: u8) -> Result<u8, RomError> {
    let spec = tables_for(rom.game_id());
    let group_idx = u16::from(group & 0x07);
    let ptr = rom.read_u16_le(spec.room_tilesets_group_table.offset(group_idx * 2))?;
    let entry_addr = BankAddr::new(spec.room_tilesets_group_table.bank(), ptr)
        .offset(u16::from(room_id));
    rom.read_u8(entry_addr)
}

/// Resolves an 8-byte `TilesetHeader` from `tilesetDataTable`.
///
/// For *Oracle of Seasons*, entries whose first byte is `0xFF` redirect to a 4-entry seasonal table
/// indexed by `season` (`0=Spring, 1=Summer, 2=Autumn, 3=Winter`).
pub fn load_tileset_header(
    rom: &OracleRom,
    raw_tileset_id: u8,
    season: u8,
) -> Result<TilesetHeader, RomError> {
    let spec = tables_for(rom.game_id());
    let id = raw_tileset_id & 0x7F;
    let extra_bit = raw_tileset_id & 0x80;

    let mut addr = spec.tileset_data_table.offset(u16::from(id) * 8);
    let first = rom.read_u8(addr)?;
    if rom.game_id() == GameId::Seasons && first == 0xFF {
        let seasonal_ptr = rom.read_u16_le(addr.offset(1))?;
        let s = u16::from(season & 0x03);
        addr = BankAddr::new(spec.tileset_data_table.bank(), seasonal_ptr).offset(s * 8);
    }

    let b = rom.slice(addr, 8)?;
    Ok(TilesetHeader {
        raw_id: raw_tileset_id,
        dungeon_index: b[0] & 0x0F,
        collision_type: (b[0] >> 4) & 0x0F,
        flags: b[1],
        unique_gfx: b[2] | extra_bit,
        main_gfx: b[3],
        palette_header: b[4],
        layout_index: b[5],
        layout_group: b[6],
        animation_index: b[7],
    })
}

/// Decodes the 256 `Metatile` entries (4 tiles + 4 attrs + 1 collision byte each) for a
/// `tileset_layout_index` via `tilesetLayoutHeaderTable` and the metatile mappings bank.
pub fn load_metatiles(rom: &OracleRom, layout_index: u8) -> Result<[Metatile; 256], RomError> {
    let spec = tables_for(rom.game_id());
    let hdr_bank = spec.tileset_layout_header_table.bank();
    let ptr =
        rom.read_u16_le(spec.tileset_layout_header_table.offset(u16::from(layout_index) * 2))?;
    let mut cur = BankAddr::new(hdr_bank, ptr);

    let mut metatile_indices_raw = vec![0u8; 512];
    let mut collisions_raw = vec![0u8; 256];

    for _ in 0..8 {
        let rec = rom.slice(cur, 8)?;
        let dict_idx = rec[0];
        let src_bank = rec[1];
        let src_addr = u16::from_be_bytes([rec[2], rec[3]]);
        let dst_raw = u16::from_be_bytes([rec[4], rec[5]]);
        let dst_addr = dst_raw & 0xFFF0;
        let cont = (rec[6] & 0x80) != 0;
        let size = (usize::from(rec[6] & 0x7F) << 8) | usize::from(rec[7]);

        let dict_ptr =
            rom.read_u16_le(spec.tileset_layout_dict_table.offset(u16::from(dict_idx) * 2))?;
        let dict_hdr_addr = BankAddr::new(spec.tileset_layout_dict_table.bank(), dict_ptr);
        let dict_hdr = rom.slice(dict_hdr_addr, 3)?;
        let dict_bank_flags = dict_hdr[0];
        let dict_base = u16::from_be_bytes([dict_hdr[1], dict_hdr[2]]);

        let decompressed = decompress_tileset_dict(
            rom,
            dict_bank_flags,
            dict_base,
            BankAddr::new(src_bank, src_addr),
            size,
        )?;

        match dst_addr {
            0xDC00 => {
                let n = decompressed.len().min(metatile_indices_raw.len());
                metatile_indices_raw[..n].copy_from_slice(&decompressed[..n]);
            }
            0xDB00 => {
                let n = decompressed.len().min(collisions_raw.len());
                collisions_raw[..n].copy_from_slice(&decompressed[..n]);
            }
            _ => {}
        }

        if !cont {
            break;
        }
        cur = cur.offset(8);
    }

    // Expand each 16-bit metatile mapping index through Bank 0x17 (Seasons) / Bank 0x18 (Ages).
    let map_bank = spec.metatile_mappings_bank;
    let tiles_base = rom.read_u16_le(BankAddr::new(map_bank, 0x4000))?;
    let attrs_base = rom.read_u16_le(BankAddr::new(map_bank, 0x4002))?;

    let mut metatiles = [Metatile::default(); 256];
    for i in 0..256 {
        let map_idx = u16::from_le_bytes([
            metatile_indices_raw[i * 2],
            metatile_indices_raw[i * 2 + 1],
        ]);
        let entry_addr = BankAddr::new(map_bank, 0x4004u16.wrapping_add(map_idx.wrapping_mul(3)));
        let packed = rom.slice(entry_addr, 3)?;

        let tile_group_idx = u16::from(packed[0]) | (u16::from((packed[1] >> 4) & 0x0F) << 8);
        let attr_group_idx = (u16::from(packed[1] & 0x0F) << 8) | u16::from(packed[2]);

        let tile_addr = BankAddr::new(
            map_bank,
            tiles_base.wrapping_add(tile_group_idx.wrapping_mul(4)),
        );
        let attr_addr = BankAddr::new(
            map_bank,
            attrs_base.wrapping_add(attr_group_idx.wrapping_mul(4)),
        );
        let t = rom.slice(tile_addr, 4)?;
        let a = rom.slice(attr_addr, 4)?;

        metatiles[i] = Metatile {
            tiles: [t[0], t[1], t[2], t[3]],
            attrs: [a[0], a[1], a[2], a[3]],
            collision: collisions_raw[i],
        };
    }

    Ok(metatiles)
}

/// Loads a complete, self-contained `LoadedTileset` (palettes, main/unique/animated 2bpp tiles,
/// metatiles, and collision flags) directly from the ROM.
pub fn load_tileset(
    rom: &OracleRom,
    raw_tileset_id: u8,
    season: u8,
) -> Result<LoadedTileset, RomError> {
    let spec = tables_for(rom.game_id());
    let header = load_tileset_header(rom, raw_tileset_id, season)?;

    let mut palettes = PaletteSet::default();
    apply_palette_header(rom, spec.base_palette_header, &mut palettes)?;
    apply_palette_header(rom, spec.base_bg1_palette_header, &mut palettes)?;
    apply_palette_header(rom, header.palette_header, &mut palettes)?;

    let mut vram = VramTileBank::default();
    apply_gfx_header(rom, header.main_gfx, true, &mut vram)?;
    apply_unique_gfx_header(rom, header.unique_gfx, &mut vram, &mut palettes)?;
    let animations = load_tileset_animations(rom, header.animation_index, &mut vram)?;
    let metatiles = load_metatiles(rom, header.layout_index)?;

    Ok(LoadedTileset {
        header,
        palettes,
        vram,
        metatiles,
        animations,
    })
}

/// Loads and decompresses a room layout (`10 x 8` small or `15 x 11` large) for `(layout_group, room_id)`.
pub fn load_room_layout(
    rom: &OracleRom,
    layout_group: u8,
    room_id: u8,
) -> Result<RoomLayout, RomError> {
    let spec = tables_for(rom.game_id());
    let grp = layout_group.min(spec.room_layout_group_count.saturating_sub(1));
    let entry_addr = spec.room_layout_group_table.offset(u16::from(grp) * 8);
    let e = rom.slice(entry_addr, 8)?;

    let mode = e[0]; // 0 = large (15x11), 1 = small (10x8)
    let dict_or_tbl_bank = e[1];
    let dict_or_tbl_ptr = u16::from_le_bytes([e[2], e[3]]);
    let data_bank = e[4];
    let data_ptr = u16::from_le_bytes([e[5], e[6]]);
    let data_base = BankAddr::new(data_bank, data_ptr);

    if mode == 0 {
        let dict_addr = BankAddr::new(dict_or_tbl_bank, dict_or_tbl_ptr);
        let ptr_table_addr = BankAddr::new(
            dict_or_tbl_bank,
            dict_or_tbl_ptr.wrapping_add(0x1000).wrapping_add(u16::from(room_id) * 2),
        );
        let raw_off = rom.read_u16_le(ptr_table_addr)?;
        let tiles = decompress_large_room(rom, dict_addr, data_base, raw_off)?;
        Ok(RoomLayout {
            width: 15,
            height: 11,
            tiles: tiles.to_vec(),
        })
    } else {
        let ptr_table_addr = BankAddr::new(
            dict_or_tbl_bank,
            dict_or_tbl_ptr.wrapping_add(u16::from(room_id) * 2),
        );
        let raw_off = rom.read_u16_le(ptr_table_addr)?;
        let tiles = decompress_small_room(rom, data_base, raw_off)?;
        Ok(RoomLayout {
            width: 10,
            height: 8,
            tiles: tiles.to_vec(),
        })
    }
}

/// Rasterizes a single room (`width * 16` by `height * 16` pixels) to an RGBA8 byte buffer.
pub fn render_room_rgba(tileset: &LoadedTileset, layout: &RoomLayout) -> (u32, u32, Vec<u8>) {
    let px_w = layout.width * 16;
    let px_h = layout.height * 16;
    let mut rgba = vec![0u8; px_w * px_h * 4];

    for row in 0..layout.height {
        for col in 0..layout.width {
            let meta = &tileset.metatiles[usize::from(layout.get(col, row))];
            for quad in 0..4 {
                let qx = quad & 1;
                let qy = quad >> 1;
                let tile_idx = meta.tiles[quad];
                let attr = meta.attrs[quad];
                let pal_idx = usize::from(attr & 0x07);
                let vram_bank = (attr >> 3) & 1;
                let flip_x = (attr & 0x20) != 0;
                let flip_y = (attr & 0x40) != 0;

                let tile = tileset.vram.get_bg_tile(tile_idx, vram_bank);
                let pal = &tileset.palettes.bg[pal_idx];

                let base_x = col * 16 + qx * 8;
                let base_y = row * 16 + qy * 8;
                for y in 0..8 {
                    let row_off = (base_y + y) * px_w;
                    for x in 0..8 {
                        let color = pal[tile.pixel(x, y, flip_x, flip_y)];
                        let dst = (row_off + base_x + x) * 4;
                        rgba[dst..dst + 4].copy_from_slice(&color);
                    }
                }
            }
        }
    }

    (px_w as u32, px_h as u32, rgba)
}

/// Rasterizes a single `16×16` metatile as an OBJ-style sprite with GBC color index `0` keyed
/// transparent (`[0, 0, 0, 0]`) for Power Bracelet carried & thrown rocks/pots/bushes.
pub fn render_metatile_obj_rgba(tileset: &LoadedTileset, tile_id: u8) -> [u8; 16 * 16 * 4] {
    let mut rgba = [0u8; 16 * 16 * 4];
    let meta = &tileset.metatiles[usize::from(tile_id)];
    for quad in 0..4 {
        let qx = quad & 1;
        let qy = quad >> 1;
        let tile_idx = meta.tiles[quad];
        let attr = meta.attrs[quad];
        let pal_idx = usize::from(attr & 0x07);
        let vram_bank = (attr >> 3) & 1;
        let flip_x = (attr & 0x20) != 0;
        let flip_y = (attr & 0x40) != 0;

        let tile = tileset.vram.get_bg_tile(tile_idx, vram_bank);
        let pal = &tileset.palettes.bg[pal_idx];
        let base_x = qx * 8;
        let base_y = qy * 8;
        for y in 0..8 {
            for x in 0..8 {
                let ci = tile.pixel(x, y, flip_x, flip_y);
                if ci == 0 {
                    continue;
                }
                let dst = ((base_y + y) * 16 + base_x + x) * 4;
                rgba[dst..dst + 4].copy_from_slice(&pal[ci]);
            }
        }
    }
    rgba
}

/// Renders an entire `16 x 16` room group (256 rooms) into one seamless RGBA image, isolating
/// each room's tileset & palettes so adjacent rooms render side-by-side without GBC VRAM clashes.
pub fn render_group_atlas_rgba(
    rom: &OracleRom,
    group: u8,
    season: u8,
) -> Result<(u32, u32, Vec<u8>), RomError> {
    let is_dungeon = group >= 4;
    let room_w = if is_dungeon { 240usize } else { 160usize };
    let room_h = if is_dungeon { 176usize } else { 128usize };
    let atlas_w = room_w * 16;
    let atlas_h = room_h * 16;
    let mut atlas = vec![0u8; atlas_w * atlas_h * 4];

    let mut cache: HashMap<u8, LoadedTileset> = HashMap::new();

    for room_id in 0..=255u8 {
        let raw_ts = load_room_tileset_id(rom, group, room_id)?;
        let tileset = if let Some(ts) = cache.get(&raw_ts) {
            ts
        } else {
            let loaded = load_tileset(rom, raw_ts, season)?;
            cache.entry(raw_ts).or_insert(loaded)
        };

        let layout = load_room_layout(rom, tileset.header.layout_group, room_id)?;
        let (rw, rh, room_rgba) = render_room_rgba(tileset, &layout);

        let col = usize::from(room_id & 0x0F);
        let row = usize::from(room_id >> 4);
        let copy_w = (rw as usize).min(room_w);
        let copy_h = (rh as usize).min(room_h);

        for y in 0..copy_h {
            let src_start = y * (rw as usize) * 4;
            let dst_start = ((row * room_h + y) * atlas_w + col * room_w) * 4;
            atlas[dst_start..dst_start + copy_w * 4]
                .copy_from_slice(&room_rgba[src_start..src_start + copy_w * 4]);
        }
    }

    Ok((atlas_w as u32, atlas_h as u32, atlas))
}
