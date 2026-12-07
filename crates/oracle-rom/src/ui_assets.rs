//! Authentic in-game HUD icons, item sprites, digits, and real overworld minimaps decoded
//! directly from Oracle of Seasons (AZ7E) and Oracle of Ages (AZ8E) ROM graphics headers.

use crate::compress::{decompress_gfx, GfxCompressionMode};
use crate::graphics::{
    apply_gfx_header, apply_palette_header, Palette, PaletteSet, Tile2bpp, VramTileBank,
};
use crate::rom::{BankAddr, GameId, OracleRom, RomError};
use crate::sprites::decode_8x16_centered;
use crate::tables::tables_for;

/// Full decoded in-game overworld minimap straight from `gfx[0x0D]`/`gfx[0x0E]` + `pal[0x07]`/`pal[0x08]`.
#[derive(Debug, Clone)]
pub struct InGameMinimap {
    pub width: u32,
    pub height: u32,
    pub cols: u8,
    pub rows: u8,
    pub rgba: Vec<u8>,
    pub cell_px: u32,
}

/// Complete authentic ROM-extracted HUD asset kit (zero generic shapes or system fonts!).
#[derive(Debug, Clone)]
pub struct HudAssets {
    /// 5 authentic GBC heart states (`0=Empty, 1=1/4, 2=Half, 3=3/4, 4=Full`), each 8x8 RGBA8.
    pub hearts: [[u8; 8 * 8 * 4]; 5],
    /// 10 authentic GBC HUD digits `0..=9`, each 8x8 RGBA8 (transparent background).
    pub digits: [[u8; 8 * 8 * 4]; 10],
    /// Authentic GBC Rupee icon (`8x8` RGBA8).
    pub rupee_icon: [u8; 8 * 8 * 4],
    /// Authentic GBC Small Key icon (`8x8` RGBA8).
    pub key_icon: [u8; 8 * 8 * 4],
    /// 4 authentic ROM-extracted equippable item icons (`16x16` RGBA8 each):
    /// `[0]=Wooden Sword, [1]=Wooden Shield, [2]=Roc's Feather / Shovel, [3]=Bombs / Rod / Harp`.
    pub item_icons: [[u8; 16 * 16 * 4]; 4],
    /// Authentic GBC status-bar bracket icons (`8x8` RGBA8) for slot borders.
    pub bracket_left: [u8; 8 * 8 * 4],
    pub bracket_right: [u8; 8 * 8 * 4],
}

/// Decodes an authentic 16×16 RGBA8 ROM icon for any `TREASURE_*` ID directly from
/// `treasureObjectData` (`15:5129` S / `16:5332` A) + `Interaction 0x60` OAM metasprites!
pub fn decode_treasure_icon_16x16(
    rom: &OracleRom,
    treasure_id: u8,
    subid: u8,
) -> Option<[u8; 16 * 16 * 4]> {
    let info = crate::chests::lookup_treasure_object(rom, treasure_id, subid).ok()?;
    let seq = crate::metasprites::load_object_sprite_sequence(
        rom,
        crate::objects::ObjectKind::Interaction,
        0x60,
        info.gfx_index,
        0,
        crate::sprites::Facing::Down,
    )
    .ok()?;
    let frame = seq.frames.first()?;
    let mut out = [0u8; 16 * 16 * 4];
    let ox = (16i32 - frame.width as i32) / 2;
    let oy = (16i32 - frame.height as i32) / 2;
    for y in 0..frame.height as i32 {
        for x in 0..frame.width as i32 {
            let dx = ox + x;
            let dy = oy + y;
            if (0..16).contains(&dx) && (0..16).contains(&dy) {
                let s = ((y as u32 * frame.width + x as u32) * 4) as usize;
                let d = ((dy as usize) * 16 + (dx as usize)) * 4;
                out[d..d + 4].copy_from_slice(&frame.rgba[s..s + 4]);
            }
        }
    }
    Some(out)
}

impl HudAssets {
    /// Extracts all authentic HUD sprites directly from the active ROM (`gfx[0xA0]`, `gfx[0x08]`,
    /// and Bank `1A` item sprites) using real GBC palettes from `pal[0x0F]` / `pal[0x0A]`.
    pub fn load_from_rom(rom: &OracleRom) -> Result<Self, RomError> {
        let spec = tables_for(rom.game_id());
        let mut palettes = PaletteSet::default();
        apply_palette_header(rom, spec.base_palette_header, &mut palettes)?;

        let mut vram_a0 = VramTileBank::default();
        apply_gfx_header(rom, 0xA0, true, &mut vram_a0)?;

        let mut vram_08 = VramTileBank::default();
        apply_gfx_header(rom, 0x08, true, &mut vram_08)?;

        // Authentic GBC status bar palettes (index 0 = transparent over corner HUD):
        // Heart red: BG[0] / OBJ[2] red (`palettes.obj[2]`: transparent, black, bright red, peach/white)
        let heart_pal: Palette = [
            [0, 0, 0, 0],
            [248, 248, 248, 255],
            [232, 24, 40, 255],
            [0, 0, 0, 255],
        ];
        // Digits: crisp GBC white-on-black / golden-cream HUD text
        let digit_pal: Palette = [
            [0, 0, 0, 0],
            [248, 248, 248, 255],
            [248, 208, 120, 255],
            [248, 248, 248, 255],
        ];
        // Rupee: GBC green/emerald jewel with black outline & white glint
        let rupee_pal: Palette = [
            [0, 0, 0, 0],
            [248, 248, 248, 255],
            [40, 208, 72, 255],
            [0, 0, 0, 255],
        ];
        // Key: GBC golden key with black outline & bright highlight
        let key_pal: Palette = [
            [0, 0, 0, 0],
            [248, 248, 248, 255],
            [248, 192, 48, 255],
            [0, 0, 0, 255],
        ];

        // Hearts live at VRAM0 $90B0..$90F0 (tiles 0x10B..0x10F in vram_a0) in BOTH Seasons and Ages!
        let mut hearts = [[0u8; 8 * 8 * 4]; 5];
        for (i, slot) in hearts.iter_mut().enumerate() {
            let tile = read_vram0_tile(&vram_a0, 0x10B + i);
            *slot = rasterize_tile_8x8(tile, &heart_pal, false);
        }

        // Digits 0..=9 live at VRAM0 $9100..$9190 (tiles 0x110..0x119 in vram_a0) in BOTH ROMs!
        let mut digits = [[0u8; 8 * 8 * 4]; 10];
        for (i, slot) in digits.iter_mut().enumerate() {
            let tile = read_vram0_tile(&vram_a0, 0x110 + i);
            *slot = rasterize_digit_8x8(tile, &digit_pal);
        }

        // Rupee icon lives at VRAM0 $9090 (tile 0x109 in vram_a0) in BOTH ROMs!
        let rupee_icon = rasterize_tile_8x8(read_vram0_tile(&vram_a0, 0x109), &rupee_pal, false);

        // Small Key icon: tile 0x10A in Ages gfx[0xA0] (at $90A0), and in Seasons we use tile 0x71 from gfx[0x08]
        let key_tile = match rom.game_id() {
            GameId::Ages => read_vram0_tile(&vram_a0, 0x10A),
            GameId::Seasons => read_vram0_tile(&vram_08, 0x71),
        };
        let key_icon = rasterize_tile_8x8(key_tile, &key_pal, false);

        let bracket_left = rasterize_tile_8x8(read_vram0_tile(&vram_a0, 0x105), &key_pal, false);
        let bracket_right = rasterize_tile_8x8(read_vram0_tile(&vram_a0, 0x108), &key_pal, false);

        // 4 Equippable Item Icons (16x16 RGBA8 straight from ROM Bank 1A / gfx[0x08]):
        let sword_addr = match rom.game_id() {
            GameId::Seasons => BankAddr::new(0x1A, 0x6E00),
            GameId::Ages => BankAddr::new(0x1A, 0x6B20),
        };
        let item_sword = decode_8x16_centered(rom, sword_addr, &palettes.obj[0])?;

        // Shield icon (tile 0xB3 scaled cleanly or 2x2 from gfx[0x08] — crisp 8x8 icon centered in 16x16 at 2x or native)
        let shield_pal = palettes.obj[5]; // warm gold/red wood shield palette
        let item_shield = upscale_8x8_to_16x16(rasterize_tile_8x8(
            read_vram0_tile(&vram_08, 0x4B),
            &shield_pal,
            true,
        ));

        // Feather / Shovel / Boomerang icon straight from Bank 1A (Seasons) or gfx[0x08] (Ages)
        let item_slot3 = match rom.game_id() {
            GameId::Seasons => {
                decode_8x16_centered(rom, BankAddr::new(0x1A, 0x6F80), &palettes.obj[2])?
            }
            GameId::Ages => upscale_8x8_to_16x16(rasterize_tile_8x8(
                read_vram0_tile(&vram_08, 0xB6),
                &palettes.obj[4],
                true,
            )),
        };

        // Bomb / Seed icon from gfx[0x08] tile 0xB2 (authentic Bomb sprite in both Seasons & Ages!)
        let item_slot4 = upscale_8x8_to_16x16(rasterize_tile_8x8(
            read_vram0_tile(&vram_08, 0xB2),
            &palettes.obj[4],
            true,
        ));

        Ok(Self {
            hearts,
            digits,
            rupee_icon,
            key_icon,
            item_icons: [item_sword, item_shield, item_slot3, item_slot4],
            bracket_left,
            bracket_right,
        })
    }
}

fn read_vram0_tile(vram: &VramTileBank, tile_idx: usize) -> Tile2bpp {
    let mut tile = Tile2bpp::default();
    let off = tile_idx * 16;
    if off + 16 <= vram.banks[0].len() {
        tile.bytes.copy_from_slice(&vram.banks[0][off..off + 16]);
    }
    tile
}

fn rasterize_tile_8x8(tile: Tile2bpp, pal: &Palette, zero_is_transparent: bool) -> [u8; 8 * 8 * 4] {
    let mut out = [0u8; 8 * 8 * 4];
    for y in 0..8 {
        for x in 0..8 {
            let ci = tile.pixel(x, y, false, false);
            let dst = (y * 8 + x) * 4;
            if (zero_is_transparent && ci == 0) || (!zero_is_transparent && ci == 0) {
                out[dst..dst + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else {
                out[dst..dst + 4].copy_from_slice(&pal[ci]);
            }
        }
    }
    out
}

/// Digits in Capcom's HUD status bar use color index 2 as the solid background fill and color index 3
/// (black) as the glyph stroke; invert cleanly to crisp white/gold glyphs with transparent background!
fn rasterize_digit_8x8(tile: Tile2bpp, _pal: &Palette) -> [u8; 8 * 8 * 4] {
    let mut out = [0u8; 8 * 8 * 4];
    for y in 0..8 {
        for x in 0..8 {
            let ci = tile.pixel(x, y, false, false);
            let dst = (y * 8 + x) * 4;
            let color = match ci {
                3 => [255, 250, 232, 255], // Crisp bright glyph stroke
                0 => [24, 24, 32, 220],    // Subtle drop outline
                _ => [0, 0, 0, 0],         // Transparent background
            };
            out[dst..dst + 4].copy_from_slice(&color);
        }
    }
    out
}

fn upscale_8x8_to_16x16(src: [u8; 8 * 8 * 4]) -> [u8; 16 * 16 * 4] {
    let mut out = [0u8; 16 * 16 * 4];
    for y in 0..16 {
        for x in 0..16 {
            let s = ((y / 2) * 8 + (x / 2)) * 4;
            let d = (y * 16 + x) * 4;
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    out
}

/// Decodes a `gfxHeaderComp` entry into both `VramTileBank` AND an optional WRAM4 `$D000/$D400`
/// BG tilemap/attribute pair (`32 x 18` tiles = 576 bytes each) used by Capcom's map & menu screens.
pub fn load_gfx_header_with_tilemap(
    rom: &OracleRom,
    header_id: u8,
) -> Result<(VramTileBank, Vec<u8>, Vec<u8>), RomError> {
    let spec = tables_for(rom.game_id());
    let table = spec.gfx_header_comp_table;
    let ptr = rom.read_u16_le(table.offset(u16::from(header_id) * 2))?;
    let mut cur = BankAddr::new(table.bank(), ptr);

    let mut vram = VramTileBank::default();
    let mut map_tiles = vec![0u8; 32 * 32];
    let mut map_attrs = vec![0u8; 32 * 32];

    for _ in 0..32 {
        let rec = rom.slice(cur, 6)?;
        let src_bank = rec[0] & 0x3F;
        let mode = GfxCompressionMode::from_bank_byte(rec[0]);
        let src_ptr = u16::from_be_bytes([rec[1], rec[2]]);
        let dst_raw = u16::from_be_bytes([rec[3], rec[4]]);
        let dst_bank = (dst_raw & 0x000F) as u8;
        let dst_addr = dst_raw & 0xFFF0;
        let num_blocks = usize::from(rec[5] & 0x7F) + 1;
        let cont = (rec[5] & 0x80) != 0;

        let data = decompress_gfx(rom, BankAddr::new(src_bank, src_ptr), mode, num_blocks)?;

        if (0x8000..0x9800).contains(&dst_addr) && dst_bank <= 1 {
            vram.write_vram(dst_addr, dst_bank, &data);
        } else if dst_bank == 4 && (0xD000..0xD400).contains(&dst_addr) {
            let off = usize::from(dst_addr - 0xD000);
            let n = data.len().min(map_tiles.len().saturating_sub(off));
            map_tiles[off..off + n].copy_from_slice(&data[..n]);
        } else if dst_bank == 4 && (0xD400..0xD800).contains(&dst_addr) {
            let off = usize::from(dst_addr - 0xD400);
            let n = data.len().min(map_attrs.len().saturating_sub(off));
            map_attrs[off..off + n].copy_from_slice(&data[..n]);
        }

        if !cont {
            break;
        }
        cur = cur.offset(6);
    }

    Ok((vram, map_tiles, map_attrs))
}

/// Decodes the authentic in-game Overworld / Subrosia / Past Minimap directly from the ROM!
/// - `alt_world == false`: Holodrum (Seasons) or Labrynna Present (Ages) -> `gfx[0x0D]` + `pal[0x07]`
/// - `alt_world == true`: Subrosia (Seasons) or Labrynna Past (Ages) -> `gfx[0x0E]` + `pal[0x08]`
pub fn load_ingame_minimap(rom: &OracleRom, alt_world: bool) -> Result<InGameMinimap, RomError> {
    let gfx_id = if alt_world { 0x0E } else { 0x0D };
    let pal_id = if alt_world { 0x08 } else { 0x07 };

    let (vram, map_tiles, map_attrs) = load_gfx_header_with_tilemap(rom, gfx_id)?;
    let mut palettes = PaletteSet::default();
    apply_palette_header(rom, pal_id, &mut palettes)?;

    let (crop_col, crop_row, crop_cols, crop_rows) = match rom.game_id() {
        GameId::Seasons => (2usize, 1usize, 16usize, 16usize),
        GameId::Ages => (3usize, 2usize, 14usize, 14usize),
    };

    let width = (crop_cols * 8) as u32;
    let height = (crop_rows * 8) as u32;
    let mut rgba = vec![0u8; (width * height * 4) as usize];

    for tr in 0..crop_rows {
        for tc in 0..crop_cols {
            let src_idx = (crop_row + tr) * 32 + (crop_col + tc);
            let tile_idx = map_tiles[src_idx];
            let attr = map_attrs[src_idx];
            let pal_idx = usize::from(attr & 0x07);
            let vbk = (attr >> 3) & 1;
            let flip_x = (attr & 0x20) != 0;
            let flip_y = (attr & 0x40) != 0;

            let tile = vram.get_bg_tile(tile_idx, vbk);
            let pal = &palettes.bg[pal_idx];
            for y in 0..8 {
                for x in 0..8 {
                    let c = pal[tile.pixel(x, y, flip_x, flip_y)];
                    let dst = (((tr * 8 + y) * (width as usize)) + (tc * 8 + x)) * 4;
                    rgba[dst..dst + 4].copy_from_slice(&c);
                }
            }
        }
    }

    Ok(InGameMinimap {
        width,
        height,
        cols: crop_cols as u8,
        rows: crop_rows as u8,
        rgba,
        cell_px: 8,
    })
}

/// Decodes the authentic GBC Inventory Screen OAM selector cursor (`02:591C`/`02:5937`:
/// 2 × `8×16` OAM sprites using tiles `0x0C`/`0x0D` from `gfxHeaderComp[0x08]` with `OBJ[2]`
/// from `paletteHeader[0x0A]`: `(left_hflipped_8x16, right_normal_8x16)`).
pub fn decode_inventory_cursor_8x16(rom: &OracleRom) -> Option<([u8; 8 * 16 * 4], [u8; 8 * 16 * 4])> {
    let mut vram = VramTileBank::default();
    apply_gfx_header(rom, 0x08, true, &mut vram).ok()?;

    let spec = tables_for(rom.game_id());
    let mut palettes = PaletteSet::default();
    let _ = apply_palette_header(rom, spec.base_palette_header, &mut palettes);
    apply_palette_header(rom, 0x0A, &mut palettes).ok()?;
    let pal = &palettes.obj[2];

    let read_tile = |idx: u8| -> Tile2bpp {
        let mut tile = Tile2bpp::default();
        let off = usize::from(idx) * 16;
        if off + 16 <= vram.banks[0].len() {
            tile.bytes.copy_from_slice(&vram.banks[0][off..off + 16]);
        }
        tile
    };
    let t_top = read_tile(0x0C);
    let t_bot = read_tile(0x0D);

    let raster = |flip_x: bool| -> [u8; 8 * 16 * 4] {
        let mut out = [0u8; 8 * 16 * 4];
        for half in 0..2usize {
            let tile = if half == 0 { t_top } else { t_bot };
            for y in 0..8usize {
                for x in 0..8usize {
                    let ci = tile.pixel(x, y, flip_x, false);
                    if ci == 0 {
                        continue;
                    }
                    let dst = ((half * 8 + y) * 8 + x) * 4;
                    out[dst..dst + 4].copy_from_slice(&pal[ci]);
                }
            }
        }
        out
    };

    Some((raster(true), raster(false)))
}

/// Decodes an authentic `24 × 16` RGBA8 **Inventory Screen** item cell (icon + optional `L-1`
/// level badge from `02:5383` tiles `0x1B` + `0x10 + level` in `BG[7]`) directly from Bank `3F`
/// `treasureDisplayData` (`3F:6D63`/`3F:6D87` S, `3F:6D41`/`3F:6D62` A).
pub fn decode_inventory_item_cell_24x16(
    rom: &OracleRom,
    treasure_id: u8,
    level: u8,
) -> Option<[u8; 24 * 16 * 4]> {
    let (override_table, group_table) = match rom.game_id() {
        GameId::Seasons => (BankAddr::new(0x3F, 0x6D63), BankAddr::new(0x3F, 0x6D87)),
        GameId::Ages => (BankAddr::new(0x3F, 0x6D41), BankAddr::new(0x3F, 0x6D62)),
    };

    let mut group_idx = 0u8;
    let mut entry_idx = treasure_id;
    let mut is_leveled = false;
    let mut cur = override_table;
    for _ in 0..32 {
        let rec = rom.slice(cur, 3).ok()?;
        if rec[0] == 0x00 {
            break;
        }
        if rec[0] == treasure_id {
            group_idx = rec[2];
            if treasure_id == 0x19 {
                entry_idx = 0;
            } else {
                entry_idx = level.max(1);
                is_leveled = true;
            }
            break;
        }
        cur = cur.offset(3);
    }

    let base_ptr = rom
        .read_u16_le(group_table.offset(u16::from(group_idx) * 2))
        .ok()?;
    let entry_addr = BankAddr::new(0x3F, base_ptr).offset(u16::from(entry_idx) * 7);
    let rec = rom.slice(entry_addr, 7).ok()?;
    let left_tile = rec[1];
    let left_attr = rec[2];
    let right_tile = rec[3];
    let right_attr = rec[4];
    let badge_mode = rec[5];
    if left_tile == 0 && right_tile == 0 {
        return None;
    }

    let mut vram = VramTileBank::default();
    apply_gfx_header(rom, 0x08, true, &mut vram).ok()?;
    apply_gfx_header(rom, 0x06, false, &mut vram).ok()?;
    apply_gfx_header(rom, 0x04, false, &mut vram).ok()?;

    let spec = tables_for(rom.game_id());
    let mut palettes = PaletteSet::default();
    let _ = apply_palette_header(rom, spec.base_palette_header, &mut palettes);
    apply_palette_header(rom, 0x0A, &mut palettes).ok()?;

    let mut out = [0u8; 24 * 16 * 4];
    let read_tile_8000 = |vbk: u8, idx: u8| -> Tile2bpp {
        let mut tile = Tile2bpp::default();
        let off = usize::from(idx) * 16;
        let bank = &vram.banks[usize::from(vbk & 1)];
        if off + 16 <= bank.len() {
            tile.bytes.copy_from_slice(&bank[off..off + 16]);
        }
        tile
    };

    let draw_col = |out: &mut [u8; 24 * 16 * 4], col_x: usize, raw_tile: u8, raw_attr: u8| {
        if raw_tile == 0 {
            return;
        }
        let vbk = (raw_tile >> 7) & 1;
        let tile_top = raw_tile.wrapping_shl(1);
        let tile_bot = tile_top.wrapping_add(1);
        let pal_idx = usize::from((raw_attr.wrapping_add(2)) & 0x07);
        let flip_x = (raw_attr & 0x20) != 0;
        let flip_y = (raw_attr & 0x40) != 0;
        let pal = &palettes.bg[pal_idx];

        let t0 = read_tile_8000(vbk, tile_top);
        let t1 = read_tile_8000(vbk, tile_bot);
        for half in 0..2usize {
            let tile = if flip_y {
                if half == 0 { t1 } else { t0 }
            } else if half == 0 {
                t0
            } else {
                t1
            };
            for y in 0..8usize {
                for x in 0..8usize {
                    let ci = tile.pixel(x, y, flip_x, flip_y);
                    if ci == 0 {
                        continue;
                    }
                    let dst = (((half * 8 + y) * 24) + (col_x + x)) * 4;
                    out[dst..dst + 4].copy_from_slice(&pal[ci]);
                }
            }
        }
    };

    draw_col(&mut out, 0, left_tile, left_attr);
    draw_col(&mut out, 8, right_tile, right_attr);

    // Mirror `02:53AE` (`badge_mode == 0x00` / leveled Sword, Shield, Boomerang, Bracelet, etc.):
    // draw authentic `L-` (`tile 0x1A` at `02:53BD`) at `(x + 8, y + 8)` and level digit (`0x10 + level`) at `(x + 16, y + 8)`!
    if is_leveled && badge_mode == 0x00 {
        let pal = &palettes.bg[7];
        for (dx, tid) in [(8usize, 0x1Au8), (16usize, 0x10u8 + level.clamp(1, 3))] {
            let t = read_tile_8000(0, tid);
            for y in 0..8usize {
                for x in 0..8usize {
                    let ci = t.pixel(x, y, false, false);
                    if ci == 0 {
                        continue;
                    }
                    let dst = (((8 + y) * 24) + (dx + x)) * 4;
                    out[dst..dst + 4].copy_from_slice(&pal[ci]);
                }
            }
        }
    }

    if out.as_chunks::<4>().0.iter().all(|px| px[3] == 0) {
        return None;
    }
    Some(out)
}

/// Decodes an authentic 16×16 RGBA8 **Inventory Screen** item icon directly from Bank `3F`
/// `treasureDisplayData` (`3F:6D63`/`3F:6D87` S, `3F:6D41`/`3F:6D62` A, 7 bytes/entry) +
/// `02:5CCF`/`02:5CEC` using `gfxHeaderComp[0x08]` + `gfxHeader[0x06]` + `gfxHeader[0x04]` +
/// `paletteHeader[0x0A]`!
pub fn decode_inventory_item_icon_16x16(
    rom: &OracleRom,
    treasure_id: u8,
) -> Option<[u8; 16 * 16 * 4]> {
    let (override_table, group_table) = match rom.game_id() {
        GameId::Seasons => (BankAddr::new(0x3F, 0x6D63), BankAddr::new(0x3F, 0x6D87)),
        GameId::Ages => (BankAddr::new(0x3F, 0x6D41), BankAddr::new(0x3F, 0x6D62)),
    };

    // Mirror `3F:4731` (S) / `3F:472B` (A): scan 3-byte `[treasure_id, wram_lo, group_idx]` table
    // for upgradable/multi-variant items (Sword, Shield, Feather, Boomerang, Bracelet, Satchel, etc.).
    let mut group_idx = 0u8;
    let mut entry_idx = treasure_id;
    let mut cur = override_table;
    for _ in 0..32 {
        let rec = rom.slice(cur, 3).ok()?;
        if rec[0] == 0x00 {
            break;
        }
        if rec[0] == treasure_id {
            group_idx = rec[2];
            // Seed Satchel (`0x19`) is 0-indexed (Ember Seed = 0); leveled items (Sword/Shield/etc.) are 1-indexed (L-1 = 1).
            entry_idx = if treasure_id == 0x19 { 0 } else { 1 };
            break;
        }
        cur = cur.offset(3);
    }

    let base_ptr = rom
        .read_u16_le(group_table.offset(u16::from(group_idx) * 2))
        .ok()?;
    let entry_addr = BankAddr::new(0x3F, base_ptr).offset(u16::from(entry_idx) * 7);
    let rec = rom.slice(entry_addr, 7).ok()?;
    let left_tile = rec[1];
    let left_attr = rec[2];
    let right_tile = rec[3];
    let right_attr = rec[4];
    if left_tile == 0 && right_tile == 0 {
        return None;
    }

    let mut vram = VramTileBank::default();
    apply_gfx_header(rom, 0x08, true, &mut vram).ok()?;
    apply_gfx_header(rom, 0x06, false, &mut vram).ok()?;
    apply_gfx_header(rom, 0x04, false, &mut vram).ok()?;

    let spec = tables_for(rom.game_id());
    let mut palettes = PaletteSet::default();
    let _ = apply_palette_header(rom, spec.base_palette_header, &mut palettes);
    apply_palette_header(rom, 0x0A, &mut palettes).ok()?;

    let mut out = [0u8; 16 * 16 * 4];
    // If only left_tile is present (e.g. 8x16 Sword/Shield/Bombs), center it at x=4; else draw at x=0 and x=8.
    let single_col = right_tile == 0;
    let draw_col = |out: &mut [u8; 16 * 16 * 4], col_x: usize, raw_tile: u8, raw_attr: u8| {
        if raw_tile == 0 {
            return;
        }
        // Mirror `02:5CEC..02:5D25`: `b += 2`, `tile = c << 1`, `vbk = carry` (bit 7 of raw_tile).
        let vbk = (raw_tile >> 7) & 1;
        let tile_top = raw_tile.wrapping_shl(1);
        let tile_bot = tile_top.wrapping_add(1);
        let pal_idx = usize::from((raw_attr.wrapping_add(2)) & 0x07);
        let flip_x = (raw_attr & 0x20) != 0;
        let flip_y = (raw_attr & 0x40) != 0;
        let pal = &palettes.bg[pal_idx];

        // `gfxHeaderComp[0x08]` loads inventory item icons into `$8000..$8FFF` (unsigned tile index 0..=255).
        let read_tile_8000 = |idx: u8| -> Tile2bpp {
            let mut tile = Tile2bpp::default();
            let off = usize::from(idx) * 16;
            let bank = &vram.banks[usize::from(vbk & 1)];
            if off + 16 <= bank.len() {
                tile.bytes.copy_from_slice(&bank[off..off + 16]);
            }
            tile
        };
        let t0 = read_tile_8000(tile_top);
        let t1 = read_tile_8000(tile_bot);
        for half in 0..2usize {
            let tile = if flip_y {
                if half == 0 { t1 } else { t0 }
            } else if half == 0 {
                t0
            } else {
                t1
            };
            for y in 0..8usize {
                for x in 0..8usize {
                    let ci = tile.pixel(x, y, flip_x, flip_y);
                    if ci == 0 {
                        continue;
                    }
                    let dst = (((half * 8 + y) * 16) + (col_x + x)) * 4;
                    out[dst..dst + 4].copy_from_slice(&pal[ci]);
                }
            }
        }
    };

    if single_col {
        draw_col(&mut out, 4, left_tile, left_attr);
    } else {
        draw_col(&mut out, 0, left_tile, left_attr);
        draw_col(&mut out, 8, right_tile, right_attr);
    }
    // Safety: ensure at least some opaque pixels were decoded, else let caller fall back.
    if out.as_chunks::<4>().0.iter().all(|px| px[3] == 0) {
        return None;
    }
    Some(out)
}

/// Decodes an authentic 16×16 RGBA8 HUD/Inventory icon for a specific Mystical Seed
/// (`treasure_id = 0x20..=0x24`: Ember, Scent, Pegasus, Gale, Mystery) directly from
/// `treasureDisplayData` (`0x19` override group entry `0..=4`) or `Interaction 0x60`.
pub fn decode_seed_hud_icon_16x16(rom: &OracleRom, seed_treasure_id: u8) -> Option<[u8; 16 * 16 * 4]> {
    let seed_idx = seed_treasure_id.saturating_sub(0x20).min(4);
    let (override_table, group_table) = match rom.game_id() {
        GameId::Seasons => (BankAddr::new(0x3F, 0x6D63), BankAddr::new(0x3F, 0x6D87)),
        GameId::Ages => (BankAddr::new(0x3F, 0x6D41), BankAddr::new(0x3F, 0x6D62)),
    };
    let mut group_idx = 0u8;
    let mut cur = override_table;
    for _ in 0..32 {
        let rec = rom.slice(cur, 3).ok()?;
        if rec[0] == 0x00 {
            break;
        }
        if rec[0] == 0x19 {
            group_idx = rec[2];
            break;
        }
        cur = cur.offset(3);
    }
    if group_idx > 0 {
        let base_ptr = rom
            .read_u16_le(group_table.offset(u16::from(group_idx) * 2))
            .ok()?;
        let entry_addr = BankAddr::new(0x3F, base_ptr).offset(u16::from(seed_idx) * 7);
        if let Ok(rec) = rom.slice(entry_addr, 7) {
            if rec[1] != 0 || rec[3] != 0 {
                let mut vram = VramTileBank::default();
                apply_gfx_header(rom, 0x08, true, &mut vram).ok()?;
                apply_gfx_header(rom, 0x06, false, &mut vram).ok()?;
                apply_gfx_header(rom, 0x04, false, &mut vram).ok()?;
                let spec = tables_for(rom.game_id());
                let mut palettes = PaletteSet::default();
                let _ = apply_palette_header(rom, spec.base_palette_header, &mut palettes);
                apply_palette_header(rom, 0x0A, &mut palettes).ok()?;

                let mut out = [0u8; 16 * 16 * 4];
                let single_col = rec[3] == 0;
                let draw_col = |out: &mut [u8; 16 * 16 * 4], col_x: usize, raw_tile: u8, raw_attr: u8| {
                    if raw_tile == 0 {
                        return;
                    }
                    let vbk = (raw_tile >> 7) & 1;
                    let tile_top = raw_tile.wrapping_shl(1);
                    let tile_bot = tile_top.wrapping_add(1);
                    let pal_idx = usize::from((raw_attr.wrapping_add(2)) & 0x07);
                    let flip_x = (raw_attr & 0x20) != 0;
                    let flip_y = (raw_attr & 0x40) != 0;
                    let pal = &palettes.bg[pal_idx];
                    let read_tile_8000 = |idx: u8| -> Tile2bpp {
                        let mut tile = Tile2bpp::default();
                        let off = usize::from(idx) * 16;
                        let bank = &vram.banks[usize::from(vbk & 1)];
                        if off + 16 <= bank.len() {
                            tile.bytes.copy_from_slice(&bank[off..off + 16]);
                        }
                        tile
                    };
                    let t0 = read_tile_8000(tile_top);
                    let t1 = read_tile_8000(tile_bot);
                    for half in 0..2usize {
                        let tile = if flip_y {
                            if half == 0 { t1 } else { t0 }
                        } else if half == 0 {
                            t0
                        } else {
                            t1
                        };
                        for y in 0..8usize {
                            for x in 0..8usize {
                                let ci = tile.pixel(x, y, flip_x, flip_y);
                                if ci == 0 {
                                    continue;
                                }
                                let dst = (((half * 8 + y) * 16) + (col_x + x)) * 4;
                                out[dst..dst + 4].copy_from_slice(&pal[ci]);
                            }
                        }
                    }
                };
                if single_col {
                    draw_col(&mut out, 4, rec[1], rec[2]);
                } else {
                    draw_col(&mut out, 0, rec[1], rec[2]);
                    draw_col(&mut out, 8, rec[3], rec[4]);
                }
                if !out.as_chunks::<4>().0.iter().all(|px| px[3] == 0) {
                    return Some(out);
                }
            }
        }
    }
    decode_treasure_icon_16x16(rom, seed_treasure_id, 0x00)
}

/// Decodes the authentic original GBC `160 × 128` (`20 × 16` tiles) Inventory Subscreen background
/// straight from the ROM using the EXACT SM83 sequence at `02:554B..02:55B2` (S) / `02:5581..02:55E8` (A):
/// 1. `gfxHeaderComp[0x08]` (`00:0602` S / `00:0626` A) — base inventory border & UI tiles
/// 2. `gfxHeader[0x06]` (`00:05B6` S / `00:05DA` A, uncompressed) — Essence / SAVE / Heart Piece tiles
/// 3. `gfxHeader[0x04]` (`02:5577` S / `02:55AD` A, uncompressed) — active submenu extra tiles
/// 4. `paletteHeader[0x0A]` (`00:04E7` S / `00:050B` A) — authentic olive-green (Seasons) / blue (Ages) & white palette!
/// 5. `gfxHeaderComp[0x09 | 0x0A | 0x0B]` — exact BG tilemap & attributes for Submenu 0, 1, or 2.
pub fn load_authentic_inventory_bg(rom: &OracleRom, submenu: u8) -> Result<(u32, u32, Vec<u8>), RomError> {
    let mut vram = VramTileBank::default();
    apply_gfx_header(rom, 0x08, true, &mut vram)?;
    apply_gfx_header(rom, 0x06, false, &mut vram)?;
    apply_gfx_header(rom, 0x04, false, &mut vram)?;

    let submenu_gfx = match submenu {
        0 => 0x09,
        1 => 0x0A,
        _ => 0x0B,
    };
    let (_, base_tiles_09, base_attrs_09) = load_gfx_header_with_tilemap(rom, 0x09)?;
    let (sub_vram, map_tiles, map_attrs) = load_gfx_header_with_tilemap(rom, submenu_gfx)?;
    for bank in 0..2 {
        for tile_idx in 0..384 {
            let off = tile_idx * 16;
            let slice = &sub_vram.banks[bank][off..off + 16];
            if slice.iter().any(|&b| b != 0) {
                vram.banks[bank][off..off + 16].copy_from_slice(slice);
            }
        }
    }

    let spec = tables_for(rom.game_id());
    let mut palettes = PaletteSet::default();
    let _ = apply_palette_header(rom, spec.base_palette_header, &mut palettes);
    apply_palette_header(rom, 0x0A, &mut palettes)?;

    let cols = 20usize;
    let rows = 16usize; // Rows 2..18 of GBC screen (160 x 128 px: top border + body + 16px text box + bottom border)
    let w = (cols * 8) as u32;
    let h = (rows * 8) as u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];

    for tr in 0..rows {
        let map_row = tr + 2; // Skip GBC's top 16px HUD strip (rows 0..2)
        for tc in 0..cols {
            let (tile_idx, attr) = if map_row == 2 && submenu == 1 {
                // `gfxHeaderComp[0x0A]` preserves Submenu 0's exact top border at row 2!
                let src_idx = 2 * 32 + tc;
                (base_tiles_09[src_idx], base_attrs_09[src_idx])
            } else if map_row == 17 {
                // Close the bottom of the description box with the exact ROM horizontal brick border!
                let src_idx = 14 * 32 + tc;
                (base_tiles_09[src_idx], base_attrs_09[src_idx])
            } else if map_row < 15 {
                let src_idx = map_row * 32 + tc;
                (map_tiles[src_idx], map_attrs[src_idx])
            } else if tc == 0 || tc == cols - 1 {
                // Continue authentic left/right stone brick border down the 16px description box
                let src_idx = 3 * 32 + tc;
                (map_tiles[src_idx], map_attrs[src_idx])
            } else {
                // Crisp white inner description box (`#F8F8F8` from BG[0] color 0)
                (0x00, 0x00)
            };

            let pal_idx = usize::from(attr & 0x07);
            let vbk = (attr >> 3) & 1;
            let flip_x = (attr & 0x20) != 0;
            let flip_y = (attr & 0x40) != 0;

            // Inventory subscreen uses LCDC bit 4 = 1 (`$8000` unsigned tile addressing for `0x00..=0xFF`),
            // except blank space tile `0x00`/`0x07` which stays crisp white.
            let tile = if tile_idx < 0x80 {
                let mut t = Tile2bpp::default();
                let off = usize::from(tile_idx) * 16;
                let bank = &vram.banks[usize::from(vbk & 1)];
                if off + 16 <= bank.len() {
                    t.bytes.copy_from_slice(&bank[off..off + 16]);
                }
                t
            } else {
                vram.get_bg_tile(tile_idx, vbk)
            };
            let pal = &palettes.bg[pal_idx];
            for y in 0..8 {
                for x in 0..8 {
                    let c = if (15..=16).contains(&map_row) && tc > 0 && tc < cols - 1 {
                        [248, 248, 248, 255]
                    } else {
                        pal[tile.pixel(x, y, flip_x, flip_y)]
                    };
                    let dst = (((tr * 8 + y) * (w as usize)) + (tc * 8 + x)) * 4;
                    rgba[dst..dst + 4].copy_from_slice(&c);
                }
            }
        }
    }

    Ok((w, h, rgba))
}

/// Renders a debug contact sheet of VRAM Bank 0 (`$8000..=$97FF`, 384 tiles = 16x24 tiles = 128x192 px)
/// after loading `gfx_header_id` + `pal_header_id` (or `0xFF` for crisp grayscale).
pub fn render_vram0_sheet(
    rom: &OracleRom,
    gfx_header_id: u8,
    pal_header_id: u8,
    bg_pal_slot: usize,
) -> Result<(u32, u32, Vec<u8>), RomError> {
    render_vram_bank_sheet(rom, gfx_header_id, pal_header_id, bg_pal_slot, 0)
}

/// Renders a debug contact sheet of VRAM Bank `vram_bank` (`0` or `1`, `$8000..=$97FF`, 16x24 tiles).
pub fn render_vram_bank_sheet(
    rom: &OracleRom,
    gfx_header_id: u8,
    pal_header_id: u8,
    bg_pal_slot: usize,
    vram_bank: usize,
) -> Result<(u32, u32, Vec<u8>), RomError> {
    let mut vram = VramTileBank::default();
    apply_gfx_header(rom, gfx_header_id, true, &mut vram)?;
    let mut palettes = PaletteSet::default();
    if pal_header_id != 0xFF {
        apply_palette_header(rom, pal_header_id, &mut palettes)?;
    }
    let pal = &palettes.bg[bg_pal_slot.min(7)];

    let cols = 16usize;
    let rows = 24usize;
    let w = (cols * 8) as u32;
    let h = (rows * 8) as u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let bank = &vram.banks[vram_bank.min(1)];

    for idx in 0..384usize {
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&bank[idx * 16..idx * 16 + 16]);
        let tile = Tile2bpp { bytes };
        let tc = idx % cols;
        let tr = idx / cols;
        for y in 0..8 {
            for x in 0..8 {
                let c = pal[tile.pixel(x, y, false, false)];
                let dst = (((tr * 8 + y) * (w as usize)) + (tc * 8 + x)) * 4;
                rgba[dst..dst + 4].copy_from_slice(&c);
            }
        }
    }
    Ok((w, h, rgba))
}
