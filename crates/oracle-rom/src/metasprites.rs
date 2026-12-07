//! Clean-room OBJ GFX 2bpp decoder, OAM metasprite parser, and pure-CPU RGBA8 sprite
//! rasterizer for Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`).
//!
//! Verified directly from SM83 disassembly:
//! - `objectGfxHeaderTable` (`3f:5afb` S / `3f:5a8a` A): 3-byte `[bank_mode, src_hi, src_lo]`
//!   decoded via `compress::decompress_gfx` (32 × 16-byte 2bpp tiles).
//! - Animation streams (`00:2772` Enemy, `00:28cf` Part, `00:25cb` Interaction): 3-byte frames
//!   `[duration, oam_idx, param]` terminated by `0xFF, delta_i8`.
//! - OAM metasprites (`00:0e3b` S / `00:0e71` A): `count` followed by 4-byte pieces
//!   `[dy: i8, dx: i8, tile_off, attr_xor]` in GBC 8x16 OBJ mode, positioned at
//!   `(dx - 8, dy - 16)` relative to the entity's center `(world_x, world_y)`.

use crate::compress::{decompress_gfx, GfxCompressionMode};
use crate::drops::part01_pickup_info;
use crate::enemies::lookup_enemy_stats;
use crate::graphics::{apply_gfx_header, apply_palette_header, Palette, PaletteSet, Tile2bpp, VramTileBank};
use crate::objects::ObjectKind;
use crate::rom::{BankAddr, GameId, OracleRom, RomError};
use crate::sprites::Facing;
use crate::tables::tables_for;

/// A single hardware GBC 8x16 OAM metasprite piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OamPiece {
    pub y_offset: i8,
    pub x_offset: i8,
    pub tile_index: u8,
    pub flags: u8,
}

/// Parsed OAM metasprite frame containing one or more 8x16 OAM pieces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaspriteFrame {
    pub pieces: Vec<OamPiece>,
}

/// Pure-CPU RGBA8 sprite frame ready for direct upload to `wgpu::Texture`.
/// Render top-left at `(world_x - origin_x as f32, world_y - origin_y as f32)` with `(width, height)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedSpriteFrame {
    pub width: u32,
    pub height: u32,
    pub origin_x: i32,
    pub origin_y: i32,
    pub rgba: Vec<u8>,
}

/// Canonical sprite lookup key usable by downstream `EntitySpriteCache`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SpriteLookupKey {
    pub game: GameId,
    pub kind: ObjectKind,
    pub rom_id: u8,
    pub subid: u8,
    pub state: u8,
    pub anim_frame: u8,
    pub facing: Facing,
}

/// Full decoded animation sequence for an object state/facing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteSequence {
    pub frames: Vec<DecodedSpriteFrame>,
}

/// Loads and decompresses the 32 8x8 2bpp tiles for `gfx_header_id` from `objectGfxHeaderTable`.
pub fn load_object_gfx_tiles(
    rom: &OracleRom,
    gfx_header_id: u8,
) -> Result<Vec<Tile2bpp>, RomError> {
    let spec = tables_for(rom.game_id());
    if gfx_header_id >= spec.object_gfx_header_count {
        return Err(RomError::InvalidFormat(format!(
            "object gfx_header_id 0x{gfx_header_id:02X} out of range for {} (count=0x{:02X})",
            rom.game_id(),
            spec.object_gfx_header_count
        )));
    }
    let rec_addr = spec
        .object_gfx_header_table
        .offset(u16::from(gfx_header_id) * 3);
    let rec = rom.slice(rec_addr, 3)?;
    let src_bank = rec[0] & 0x3F;
    let mode = GfxCompressionMode::from_bank_byte(rec[0]);
    let src_ptr = (u16::from(rec[1] & 0x7F) << 8) | u16::from(rec[2]);
    let raw = decompress_gfx(rom, BankAddr::new(src_bank, src_ptr), mode, 32)?;
    Ok(bytes_to_tiles(&raw))
}

/// Loads an `objectGfxHeaderTable` entry and follows Capcom's bit-7 continuation flag on `rec[1]`
/// (up to 4 consecutive 32-tile blocks) for multi-sheet NPCs, enemies, and interactions.
fn load_object_gfx_chain(rom: &OracleRom, start_gfx_id: u8) -> Result<Vec<Tile2bpp>, RomError> {
    let spec = tables_for(rom.game_id());
    let mut tiles = Vec::new();
    let mut cur_id = start_gfx_id;
    for _ in 0..4 {
        if cur_id >= spec.object_gfx_header_count {
            return Err(RomError::InvalidFormat(format!(
                "object gfx_header_id 0x{cur_id:02X} out of range for {} (count=0x{:02X})",
                rom.game_id(),
                spec.object_gfx_header_count
            )));
        }
        let rec_addr = spec.object_gfx_header_table.offset(u16::from(cur_id) * 3);
        let rec = rom.slice(rec_addr, 3)?;
        let src_bank = rec[0] & 0x3F;
        let mode = GfxCompressionMode::from_bank_byte(rec[0]);
        let has_next = (rec[1] & 0x80) != 0;
        let src_ptr = (u16::from(rec[1] & 0x7F) << 8) | u16::from(rec[2]);
        let raw = decompress_gfx(rom, BankAddr::new(src_bank, src_ptr), mode, 32)?;
        tiles.extend(bytes_to_tiles(&raw));
        if !has_next {
            break;
        }
        cur_id = cur_id.wrapping_add(1);
    }
    Ok(tiles)
}

fn bytes_to_tiles(raw: &[u8]) -> Vec<Tile2bpp> {
    raw.as_chunks::<16>()
        .0
        .iter()
        .map(|chunk| Tile2bpp { bytes: *chunk })
        .collect()
}

/// Parses a Capcom OAM metasprite piece list at `addr`.
pub fn parse_oam_metasprite(rom: &OracleRom, addr: BankAddr) -> Result<MetaspriteFrame, RomError> {
    let count = usize::from(rom.read_u8(addr)?);
    if count > 40 {
        return Err(RomError::InvalidFormat(format!(
            "OAM metasprite piece count {count} exceeds GBC 40-sprite limit at {addr}"
        )));
    }
    let raw = rom.slice(addr.offset(1), count * 4)?;
    let mut pieces = Vec::with_capacity(count);
    for chunk in raw.as_chunks::<4>().0 {
        pieces.push(OamPiece {
            y_offset: chunk[0] as i8,
            x_offset: chunk[1] as i8,
            tile_index: chunk[2],
            flags: chunk[3],
        });
    }
    Ok(MetaspriteFrame { pieces })
}

/// Rasterizes a `MetaspriteFrame` in GBC 8x16 OBJ mode into a tightly bounded RGBA8 buffer.
///
/// Piece coordinates `(dx, dy)` map to `(dx - 8, dy - 16)` relative to the entity's center `(0, 0)`.
/// Palette color index `0` is always transparent `[0, 0, 0, 0]`.
pub fn rasterize_metasprite(
    frame: &MetaspriteFrame,
    tiles: &[Tile2bpp],
    obj_palettes: &[Palette; 8],
    base_tile_offset: u8,
    base_oam_flags: u8,
) -> Result<DecodedSpriteFrame, RomError> {
    if frame.pieces.is_empty() {
        return Ok(DecodedSpriteFrame {
            width: 1,
            height: 1,
            origin_x: 0,
            origin_y: 0,
            rgba: vec![0, 0, 0, 0],
        });
    }

    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for piece in &frame.pieces {
        let px = i32::from(piece.x_offset) - 8;
        let py = i32::from(piece.y_offset) - 16;
        min_x = min_x.min(px);
        min_y = min_y.min(py);
        max_x = max_x.max(px + 8);
        max_y = max_y.max(py + 16);
    }

    let width = (max_x - min_x) as u32;
    let height = (max_y - min_y) as u32;
    let origin_x = -min_x;
    let origin_y = -min_y;
    let mut rgba = vec![0u8; (width * height * 4) as usize];

    // Draw in reverse OAM order so lower-index pieces win on overlapping opaque pixels.
    for piece in frame.pieces.iter().rev() {
        let tile_base = usize::from(base_tile_offset.wrapping_add(piece.tile_index) & 0xFE);
        if tile_base + 1 >= tiles.len() {
            return Err(RomError::InvalidFormat(format!(
                "OAM piece tile_base {tile_base} (+1) exceeds {} available tiles",
                tiles.len()
            )));
        }
        let attr = base_oam_flags ^ piece.flags;
        let pal = &obj_palettes[usize::from(attr & 0x07)];
        let flip_x = (attr & 0x20) != 0;
        let flip_y = (attr & 0x40) != 0;

        let dst_px = i32::from(piece.x_offset) - 8 - min_x;
        let dst_py = i32::from(piece.y_offset) - 16 - min_y;

        for sy in 0..16usize {
            let src_y = if flip_y { 15 - sy } else { sy };
            let tile = tiles[tile_base + (src_y / 8)];
            let ty = src_y % 8;
            let out_y = (dst_py + sy as i32) as usize;
            for sx in 0..8usize {
                let color_idx = tile.pixel(sx, ty, flip_x, false);
                if color_idx != 0 {
                    let out_x = (dst_px + sx as i32) as usize;
                    let dst = (out_y * (width as usize) + out_x) * 4;
                    rgba[dst..dst + 4].copy_from_slice(&pal[color_idx]);
                }
            }
        }
    }

    Ok(DecodedSpriteFrame {
        width,
        height,
        origin_x,
        origin_y,
        rgba,
    })
}

/// Decodes an object's animation sequence using the ROM's base OBJ palette header (`0x0F`).
pub fn load_object_sprite_sequence(
    rom: &OracleRom,
    kind: ObjectKind,
    rom_id: u8,
    subid: u8,
    state: u8,
    facing: Facing,
) -> Result<SpriteSequence, RomError> {
    let spec = tables_for(rom.game_id());
    let mut palettes = PaletteSet::default();
    apply_palette_header(rom, spec.base_palette_header, &mut palettes)?;
    load_object_sprite_sequence_with_palettes(
        rom,
        kind,
        rom_id,
        subid,
        state,
        facing,
        &palettes.obj,
    )
}

/// Decodes an object's animation sequence using caller-supplied OBJ palettes.
pub fn load_object_sprite_sequence_with_palettes(
    rom: &OracleRom,
    kind: ObjectKind,
    rom_id: u8,
    subid: u8,
    state: u8,
    facing: Facing,
    obj_palettes: &[Palette; 8],
) -> Result<SpriteSequence, RomError> {
    let spec = tables_for(rom.game_id());

    let (tiles, base_tile_offset, base_oam_flags, anim_table, oam_table, oam_bank_base, anim_idx) =
        match kind {
            ObjectKind::Enemy => {
                let stats = lookup_enemy_stats(rom, rom_id, subid)?;
                if stats.gfx_id == 0x00 {
                    return Err(RomError::InvalidFormat(format!(
                        "Enemy 0x{rom_id:02X} has gfx_id 0x00 (non-visual controller/spawner)"
                    )));
                }
                let tiles = load_object_gfx_chain(rom, stats.gfx_id)?;
                let anim_idx = enemy_anim_index(rom_id, state, facing);
                (
                    tiles,
                    stats.oam_tile_base,
                    stats.oam_flags,
                    spec.enemy_anim_table,
                    spec.enemy_oam_table,
                    spec.enemy_oam_bank_base,
                    anim_idx,
                )
            }
            ObjectKind::Part => {
                if rom_id >= spec.part_count {
                    return Err(RomError::InvalidFormat(format!(
                        "Part id 0x{rom_id:02X} out of range for {} (count=0x{:02X})",
                        rom.game_id(),
                        spec.part_count
                    )));
                }
                let data = rom.slice(spec.part_data_table.offset(u16::from(rom_id) * 8), 8)?;
                let gfx_id = data[0];
                let mut oam_tile_base = data[5];
                let mut oam_flags = data[6];
                if rom_id == 0x01 {
                    let info = part01_pickup_info(rom, subid)?;
                    oam_tile_base = oam_tile_base.wrapping_add(info.oam_tile);
                    oam_flags = info.oam_flags;
                } else if gfx_id == 0x00 {
                    return Err(RomError::InvalidFormat(format!(
                        "Part 0x{rom_id:02X} has gfx_id 0x00 (non-visual part)"
                    )));
                }
                let tiles = load_object_gfx_chain(rom, gfx_id)?;
                let anim_idx = part_anim_index(rom_id, facing);
                (
                    tiles,
                    oam_tile_base,
                    oam_flags,
                    spec.part_anim_table,
                    spec.part_oam_table,
                    spec.part_oam_bank_base,
                    anim_idx,
                )
            }
            ObjectKind::Interaction => {
                if rom_id >= spec.interaction_count {
                    return Err(RomError::InvalidFormat(format!(
                        "Interaction id 0x{rom_id:02X} out of range for {} (count=0x{:02X})",
                        rom.game_id(),
                        spec.interaction_count
                    )));
                }
                let resolved = resolve_interaction_descriptor(rom, spec.interaction_data_table, rom_id, subid)?;
                let gfx_id = resolved[0];
                let oam_tile_base = resolved[1] & 0x7F;
                let mut oam_flags = (resolved[2] >> 4) & 0x0F;
                let tiles = if gfx_id == 0x00 && rom_id <= 0x0F && (oam_flags & 0x08) != 0 {
                    // Gameplay common particles (`Interaction 0x00..=0x0F`, including cut-bush
                    // leaves `0x00`, grass/flower `0x01`, rock/pot shards, smoke, splash) read
                    // directly from VRAM Bank 1 populated by `gfxHeaderComp[0x83]` (`02:512f` S /
                    // `02:5164` A: 78 tiles at `$8000..=$84DF` Bank 1).
                    let mut vram = VramTileBank::default();
                    apply_gfx_header(rom, 0x83, true, &mut vram)?;
                    if rom_id == 0x00 {
                        // `08:4093` S / `08:409e` A: `oamFlags = (season & 3) | 8`.
                        oam_flags = if subid <= 1 { 0x08 } else { 0x08 | (subid & 0x03) };
                    }
                    bytes_to_tiles(&vram.banks[1][0..0x4E0])
                } else {
                    // Per SM83 `3f:42bb (or a; ret z)`: `gfx_id == 0x00` loads no static sprite
                    // sheet (invisible cutscene/script trigger or dynamic-VRAM interaction).
                    if gfx_id == 0x00 {
                        return Err(RomError::InvalidFormat(format!(
                            "Interaction 0x{rom_id:02X} sub 0x{subid:02X} has gfx_id 0x00 (non-visual)"
                        )));
                    }
                    load_object_gfx_chain(rom, gfx_id)?
                };
                let anim_idx = if rom_id <= 0x01 {
                    0
                } else if rom_id == 0x60 && state == 0 {
                    // `INTERAC_TREASURE` (`0x60`): low nibble of `resolved[2]` selects the
                    // exact OAM shape animation (e.g. `0` = 8x16 small rupee, `3` = 16x16 big rupee).
                    resolved[2] & 0x0F
                } else if state == 0
                    && matches!(rom_id, 0x22..=0x46 | 0x4C | 0x54 | 0x80 | 0x89)
                {
                    // Directional NPCs (`0B:4280` `turntofacelink` -> `00:25CB` `interactionSetAnimation`):
                    // animations `0..=3` correspond to Up, Right, Down, Left!
                    facing.index() as u8
                } else {
                    state
                };
                (
                    tiles,
                    oam_tile_base,
                    oam_flags,
                    spec.interaction_anim_table,
                    spec.interaction_oam_table,
                    spec.interaction_oam_bank_base,
                    anim_idx,
                )
            }
        };

    let anim_bank = anim_table.bank();
    let anim_list_ptr = rom.read_u16_le(anim_table.offset(u16::from(rom_id) * 2))?;
    let try_anim = |idx: u8| -> Result<Vec<u8>, RomError> {
        let ptr = rom.read_u16_le(
            BankAddr::new(anim_bank, anim_list_ptr).offset(u16::from(idx) * 2),
        )?;
        if !(0x4000..0x8000).contains(&ptr) {
            return Err(RomError::InvalidFormat(format!(
                "anim stream ptr 0x{ptr:04X} out of ROM bank range"
            )));
        }
        read_animation_oam_indices(rom, BankAddr::new(anim_bank, ptr))
    };
    let oam_indices = match try_anim(anim_idx) {
        Ok(indices) => indices,
        Err(_) if anim_idx != 0 => try_anim(0)?,
        Err(e) => return Err(e),
    };

    let oam_subtable_ptr = rom.read_u16_le(oam_table.offset(u16::from(rom_id) * 2))?;
    let oam_subtable_addr = BankAddr::new(oam_table.bank(), oam_subtable_ptr);

    let mut frames = Vec::with_capacity(oam_indices.len());
    for oam_idx in oam_indices {
        let oam_ptr = rom.read_u16_le(oam_subtable_addr.offset(u16::from(oam_idx)))?;
        // Per SM83 `00:27b8` (Enemy: `and $3f` -> bank base) & `00:2611` (Interaction/Part:
        // `and $3f; or $40` -> bank base + 1): each category maps into its fixed OAM bank.
        let piece_addr = BankAddr::new(oam_bank_base, (oam_ptr & 0x3FFF) | 0x4000);
        let metasprite = parse_oam_metasprite(rom, piece_addr)?;
        frames.push(rasterize_metasprite(
            &metasprite,
            &tiles,
            obj_palettes,
            base_tile_offset,
            base_oam_flags,
        )?);
    }

    Ok(SpriteSequence { frames })
}

/// Decodes an `ITEM_*` (`0x00..=0x2B`) animation sequence directly from Bank `3F` `itemGfxTable`
/// (`3F:63A3` S / `3F:63A5` A), Bank `07` `itemAnimationTable` (`07:6401` S / `07:6663` A), and
/// Bank `07` `itemOamDataTable` (`07:6461` S / `07:66C3` A).
pub fn decode_item_sprite_sequence(
    rom: &OracleRom,
    item_id: u8,
    anim_idx: u8,
    oam_flags_override: Option<u8>,
) -> Result<SpriteSequence, RomError> {
    let spec = tables_for(rom.game_id());
    let gfx_rec = rom.slice(spec.item_gfx_table.offset(u16::from(item_id) * 3), 3)?;
    decode_item_sprite_sequence_raw(
        rom,
        item_id,
        anim_idx,
        gfx_rec[0],
        gfx_rec[1],
        oam_flags_override.unwrap_or(gfx_rec[2]),
    )
}

/// Decodes an `ITEM_*` animation sequence with explicit `(gfx_id, base_tile_offset, oam_flags)`.
pub fn decode_item_sprite_sequence_raw(
    rom: &OracleRom,
    item_id: u8,
    anim_idx: u8,
    gfx_id: u8,
    base_tile_offset: u8,
    base_oam_flags: u8,
) -> Result<SpriteSequence, RomError> {
    let spec = tables_for(rom.game_id());
    let mut palettes = PaletteSet::default();
    apply_palette_header(rom, spec.base_palette_header, &mut palettes)?;

    let tiles = if gfx_id == 0x00 {
        let mut vram = VramTileBank::default();
        apply_gfx_header(rom, 0x83, true, &mut vram)?;
        bytes_to_tiles(&vram.banks[1])
    } else {
        load_object_gfx_chain(rom, gfx_id)?
    };

    let anim_bank = spec.item_anim_table.bank();
    let anim_list_ptr = rom.read_u16_le(spec.item_anim_table.offset(u16::from(item_id) * 2))?;
    let ptr = rom.read_u16_le(
        BankAddr::new(anim_bank, anim_list_ptr).offset(u16::from(anim_idx) * 2),
    )?;
    let oam_indices = read_animation_oam_indices(rom, BankAddr::new(anim_bank, ptr))?;

    let oam_subtable_ptr = rom.read_u16_le(spec.item_oam_table.offset(u16::from(item_id) * 2))?;
    let oam_subtable_addr = BankAddr::new(spec.item_oam_table.bank(), oam_subtable_ptr);

    let mut frames = Vec::with_capacity(oam_indices.len());
    for oam_idx in oam_indices {
        let oam_ptr = rom.read_u16_le(oam_subtable_addr.offset(u16::from(oam_idx)))?;
        let piece_addr = BankAddr::new(spec.enemy_oam_bank_base, (oam_ptr & 0x3FFF) | 0x4000);
        let metasprite = parse_oam_metasprite(rom, piece_addr)?;
        frames.push(rasterize_metasprite(
            &metasprite,
            &tiles,
            &palettes.obj,
            base_tile_offset,
            base_oam_flags,
        )?);
    }

    Ok(SpriteSequence { frames })
}

/// Decodes a single `DecodedSpriteFrame` for `key`, wrapping `key.anim_frame` modulo frame count.
pub fn decode_object_sprite_frame(
    rom: &OracleRom,
    key: SpriteLookupKey,
) -> Result<DecodedSpriteFrame, RomError> {
    decode_object_sprite_frame_impl(rom, key, false)
}

/// Decodes a single `DecodedSpriteFrame` using Capcom's exact GBC hit-flash OBJ palette swap
/// (`00:2EC9..00:2ED9` S / `00:2EE8..00:2EF8` A): remaps every palette slot to `OBJ[5]`, or to
/// `OBJ[2]` if the sprite's base palette is already `OBJ[5]`.
pub fn decode_object_sprite_frame_hit_flash(
    rom: &OracleRom,
    key: SpriteLookupKey,
) -> Result<DecodedSpriteFrame, RomError> {
    decode_object_sprite_frame_impl(rom, key, true)
}

fn decode_object_sprite_frame_impl(
    rom: &OracleRom,
    key: SpriteLookupKey,
    hit_flash: bool,
) -> Result<DecodedSpriteFrame, RomError> {
    if key.game != rom.game_id() {
        return Err(RomError::InvalidFormat(format!(
            "SpriteLookupKey game {:?} does not match ROM {:?}",
            key.game,
            rom.game_id()
        )));
    }
    let seq = if hit_flash {
        let spec = tables_for(rom.game_id());
        let mut palettes = PaletteSet::default();
        apply_palette_header(rom, spec.base_palette_header, &mut palettes)?;
        // Exact `00:2EC9..00:2ED9` S / `00:2EE8..00:2EF8` A hit-flash palette rule:
        // base palette != 5 -> OBJ[5]; base palette == 5 -> OBJ[2].
        let flash_obj: [Palette; 8] = std::array::from_fn(|i| {
            if i == 5 {
                palettes.obj[2]
            } else {
                palettes.obj[5]
            }
        });
        load_object_sprite_sequence_with_palettes(
            rom,
            key.kind,
            key.rom_id,
            key.subid,
            key.state,
            key.facing,
            &flash_obj,
        )?
    } else {
        load_object_sprite_sequence(
            rom,
            key.kind,
            key.rom_id,
            key.subid,
            key.state,
            key.facing,
        )?
    };
    if seq.frames.is_empty() {
        return Err(RomError::InvalidFormat(format!(
            "empty sprite sequence for {:?} id=0x{:02X}",
            key.kind, key.rom_id
        )));
    }
    let idx = usize::from(key.anim_frame) % seq.frames.len();
    Ok(seq.frames.into_iter().nth(idx).unwrap())
}

/// Resolves a 3-byte `interactionData` entry per SM83 `3f:4437..445a`:
/// if `entry[1] & 0x80 != 0`, `(entry[2] << 8) | entry[0]` points to a Bank 3F subid table
/// of 3-byte records where `bit 7` of `rec[1]` marks the final (stop) entry (`ret nz` at `3f:4455`).
fn resolve_interaction_descriptor(
    rom: &OracleRom,
    table_addr: BankAddr,
    rom_id: u8,
    subid: u8,
) -> Result<[u8; 3], RomError> {
    let data = rom.slice(table_addr.offset(u16::from(rom_id) * 3), 3)?;
    if (data[1] & 0x80) == 0 {
        return Ok([data[0], data[1], data[2]]);
    }
    let subtable_ptr = (u16::from(data[2]) << 8) | u16::from(data[0]);
    if !(0x4000..0x8000).contains(&subtable_ptr) {
        return Err(RomError::InvalidFormat(format!(
            "invalid interactionData subid table pointer 0x{subtable_ptr:04X} for interaction 0x{rom_id:02X}"
        )));
    }
    let mut cur = BankAddr::new(table_addr.bank(), subtable_ptr);
    let mut rem = subid;
    loop {
        let rec = rom.slice(cur, 3)?;
        if rem == 0 || (rec[1] & 0x80) != 0 {
            return Ok([rec[0], rec[1], rec[2]]);
        }
        rem -= 1;
        cur = cur.offset(3);
    }
}

fn read_animation_oam_indices(rom: &OracleRom, start: BankAddr) -> Result<Vec<u8>, RomError> {
    let mut cur = start;
    let mut out = Vec::new();
    for _ in 0..32 {
        let duration = rom.read_u8(cur)?;
        if duration == 0xFF {
            break;
        }
        let oam_idx = rom.read_u8(cur.offset(1))?;
        let param = rom.read_u8(cur.offset(2))?;
        if param == 0xFF || (duration == 0x7F && param != 0) {
            if out.last().copied() != Some(oam_idx) {
                out.push(oam_idx);
            }
            break;
        }
        out.push(oam_idx);
        cur = cur.offset(3);
    }
    if out.is_empty() {
        return Err(RomError::InvalidFormat(format!(
            "animation stream at {start} produced zero frames"
        )));
    }
    Ok(out)
}

fn enemy_anim_index(enemy_id: u8, state: u8, facing: Facing) -> u8 {
    match enemy_id {
        // Directional 4-facing enemies (Octorok, Boomerang/Arrow/Masked/Sword Moblins, Darknuts, Shrouded Stalfos)
        0x09 | 0x0A | 0x0C | 0x20 | 0x21 | 0x22 | 0x3D | 0x48 | 0x49 | 0x4A => facing.index() as u8,
        // Leever (`0x0B`): `anim 1` is continuous spinning/moving (`anim 0` = emerge, `anim 2` = burrow).
        0x0B => 1,
        // Gibdo (`0x12`): 0=walk, 1=burn shake (`state == 0x0A`)
        0x12 => u8::from(state == 0x0A),
        // Stalfos (`0x31`): 2-frame move (`anim 0`/`1`).
        0x31 => state.min(1),
        // Keese (`0x32`): 0=rest, 1=fly
        0x32 => u8::from(state > 0),
        // Zol (`0x34`): 0=idle/hop, 1=split shake (`state == 0x0A` / `0x0C`)
        0x34 => u8::from(state == 0x0A || state == 0x0C),
        // Gel (`0x43`) & non-directional single/primary anim (Spiny Beetle `0x1B`, etc.)
        _ => 0,
    }
}

fn part_anim_index(part_id: u8, facing: Facing) -> u8 {
    match part_id {
        // Arrow (`0x1A`) has 4 directional animations (Up, Right, Down, Left)
        0x1A => facing.index() as u8,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::rom::{compute_header_checksum, BANK_SIZE, EXPECTED_ROM_SIZE};

    fn synthetic_seasons_rom_with(fill: impl FnOnce(&mut [u8])) -> OracleRom {
        let mut bytes = vec![0u8; EXPECTED_ROM_SIZE];
        bytes[0x13F..0x143].copy_from_slice(b"AZ7E");
        fill(&mut bytes);
        bytes[0x14D] = compute_header_checksum(&bytes);
        OracleRom::from_bytes(PathBuf::from("synthetic.gbc"), bytes).unwrap()
    }

    #[test]
    fn rasterize_handles_8x16_xy_flip_and_center_origin() {
        let mut top = Tile2bpp::default();
        // Top-left pixel (0,0) has color index 1
        top.bytes[0] = 0x80;
        let mut bot = Tile2bpp::default();
        // Bottom-right pixel (7,7) has color index 2
        bot.bytes[15] = 0x01;

        let tiles = vec![top, bot];
        let mut obj_pals = [[[0u8; 4]; 4]; 8];
        obj_pals[0] = [
            [0, 0, 0, 0],
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
        ];

        let frame = MetaspriteFrame {
            pieces: vec![OamPiece {
                y_offset: 8,
                x_offset: 4,
                tile_index: 0,
                flags: 0x60, // X-flip + Y-flip
            }],
        };

        let decoded = rasterize_metasprite(&frame, &tiles, &obj_pals, 0, 0).unwrap();
        assert_eq!(decoded.width, 8);
        assert_eq!(decoded.height, 16);
        assert_eq!(decoded.origin_x, 4);
        assert_eq!(decoded.origin_y, 8);

        // With X+Y flip: original bottom-right (7,15) [color 2] moves to top-left (0,0)
        assert_eq!(&decoded.rgba[0..4], &[0, 255, 0, 255]);
        // Original top-left (0,0) [color 1] moves to bottom-right (7,15)
        let br = ((15 * 8) + 7) * 4;
        assert_eq!(&decoded.rgba[br..br + 4], &[255, 0, 0, 255]);
    }

    #[test]
    fn read_animation_oam_indices_terminates_on_hold_and_preserves_0x7f_loops() {
        let stream_hold = BankAddr::new(0x0C, 0x4000);
        let stream_single_hold = BankAddr::new(0x0C, 0x4020);
        let stream_loop = BankAddr::new(0x0C, 0x4040);

        let rom = synthetic_seasons_rom_with(|bytes| {
            let bank_base = 0x0C * BANK_SIZE;
            // Multi-frame hold-terminal stream like 0c:7607: 0a 00 00 | 0a 02 00 | 7f 02 01 | trailing 10 04 00
            bytes[bank_base..bank_base + 12]
                .copy_from_slice(&[0x0A, 0x00, 0x00, 0x0A, 0x02, 0x00, 0x7F, 0x02, 0x01, 0x10, 0x04, 0x00]);
            // Single-frame hold-terminal stream like 0c:7435: 7f 00 01 | trailing 10 02 00
            bytes[bank_base + 0x20..bank_base + 0x26]
                .copy_from_slice(&[0x7F, 0x00, 0x01, 0x10, 0x02, 0x00]);
            // Multi-step loop with 7f xx 00 (param == 0 must NOT terminate early):
            // 7f 00 00 | 7f 02 00 | ff fc
            bytes[bank_base + 0x40..bank_base + 0x48]
                .copy_from_slice(&[0x7F, 0x00, 0x00, 0x7F, 0x02, 0x00, 0xFF, 0xFC]);
        });

        assert_eq!(read_animation_oam_indices(&rom, stream_hold).unwrap(), vec![0x00, 0x02]);
        assert_eq!(read_animation_oam_indices(&rom, stream_single_hold).unwrap(), vec![0x00]);
        assert_eq!(read_animation_oam_indices(&rom, stream_loop).unwrap(), vec![0x00, 0x02]);
    }

    #[test]
    fn rejects_out_of_range_gfx_part_and_interaction_ids() {
        let rom = synthetic_seasons_rom_with(|_| {});
        let spec = tables_for(rom.game_id());
        let pals = [[[0u8; 4]; 4]; 8];

        assert!(matches!(
            load_object_gfx_tiles(&rom, spec.object_gfx_header_count),
            Err(RomError::InvalidFormat(_))
        ));
        assert!(matches!(
            load_object_sprite_sequence_with_palettes(
                &rom,
                ObjectKind::Part,
                spec.part_count,
                0,
                0,
                Facing::Down,
                &pals
            ),
            Err(RomError::InvalidFormat(_))
        ));
        assert!(matches!(
            load_object_sprite_sequence_with_palettes(
                &rom,
                ObjectKind::Interaction,
                spec.interaction_count,
                0,
                0,
                Facing::Down,
                &pals
            ),
            Err(RomError::InvalidFormat(_))
        ));
    }
}
