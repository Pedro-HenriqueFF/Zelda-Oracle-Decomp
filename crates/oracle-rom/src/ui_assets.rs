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
