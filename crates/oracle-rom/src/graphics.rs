//! Game Boy Color 2bpp tiles, RGB555 palettes, VRAM tile banks, GFX headers, and tile animations.

use crate::compress::{decompress_gfx, GfxCompressionMode};
use crate::rom::{BankAddr, OracleRom, RomError};
use crate::tables::tables_for;

/// 32-bit RGBA pixel (`[r, g, b, a]`).
pub type Rgba = [u8; 4];

/// Converts a 15-bit Game Boy Color RGB555 color (`0bbbbbgggggrrrrr`) to 8-bit sRGB RGBA.
#[inline]
pub const fn rgb555_to_rgba(raw: u16) -> Rgba {
    let r5 = (raw & 0x1F) as u8;
    let g5 = ((raw >> 5) & 0x1F) as u8;
    let b5 = ((raw >> 10) & 0x1F) as u8;
    [
        (r5 << 3) | (r5 >> 2),
        (g5 << 3) | (g5 >> 2),
        (b5 << 3) | (b5 >> 2),
        255,
    ]
}

/// A single 4-color GBC palette.
pub type Palette = [Rgba; 4];

/// Complete GBC hardware palette state (8 BG palettes + 8 OBJ palettes).
#[derive(Debug, Clone)]
pub struct PaletteSet {
    pub bg: [Palette; 8],
    pub obj: [Palette; 8],
}

impl Default for PaletteSet {
    fn default() -> Self {
        let gray: Palette = [
            [248, 248, 248, 255],
            [168, 168, 168, 255],
            [88, 88, 88, 255],
            [0, 0, 0, 255],
        ];
        Self {
            bg: [gray; 8],
            obj: [gray; 8],
        }
    }
}

/// Applies a Capcom palette header (`paletteHeaderTable[header_id]`) into `palettes`.
pub fn apply_palette_header(
    rom: &OracleRom,
    header_id: u8,
    palettes: &mut PaletteSet,
) -> Result<(), RomError> {
    let spec = tables_for(rom.game_id());
    let tbl_entry_addr = spec.palette_header_table.offset(u16::from(header_id) * 2);
    let ptr = rom.read_u16_le(tbl_entry_addr)?;
    let mut cur = BankAddr::new(spec.palette_header_table.bank(), ptr);

    for _ in 0..32 {
        let flags = rom.read_u8(cur)?;
        let data_ptr = rom.read_u16_le(cur.offset(1))?;
        let count = usize::from(flags & 0x07) + 1;
        let start_slot = usize::from((flags >> 3) & 0x07);
        let is_obj = (flags & 0x40) != 0;
        let cont = (flags & 0x80) != 0;

        let data_addr = BankAddr::new(spec.palette_data_bank, data_ptr);
        let raw = rom.slice(data_addr, count * 8)?;

        for i in 0..count {
            let slot = (start_slot + i) & 7;
            let mut pal = [[0u8; 4]; 4];
            for (c, slot_color) in pal.iter_mut().enumerate() {
                let off = i * 8 + c * 2;
                let color15 = u16::from_le_bytes([raw[off], raw[off + 1]]);
                *slot_color = rgb555_to_rgba(color15);
            }
            if is_obj {
                palettes.obj[slot] = pal;
            } else {
                palettes.bg[slot] = pal;
            }
        }

        if !cont {
            break;
        }
        cur = cur.offset(3);
    }

    Ok(())
}

/// A single 8x8 Game Boy 2bpp tile (16 raw bytes = 2 bytes per row).
#[derive(Debug, Clone, Copy, Default)]
pub struct Tile2bpp {
    pub bytes: [u8; 16],
}

impl Tile2bpp {
    /// Returns the 2-bit palette color index (`0..=3`) at `(x, y)` in `0..8`, applying optional flips.
    #[inline]
    pub const fn pixel(self, x: usize, y: usize, flip_x: bool, flip_y: bool) -> usize {
        let px = if flip_x { 7 - x } else { x };
        let py = if flip_y { 7 - y } else { y };
        let lo = self.bytes[py * 2];
        let hi = self.bytes[py * 2 + 1];
        let shift = 7 - px;
        (((lo >> shift) & 1) | (((hi >> shift) & 1) << 1)) as usize
    }
}

/// Per-room isolated GBC VRAM tile storage (`$8000..=$97FF` in both VRAM bank 0 and VRAM bank 1).
/// Each bank holds 384 tiles (`0x1800` bytes).
#[derive(Debug, Clone)]
pub struct VramTileBank {
    pub banks: [[u8; 0x1800]; 2],
}

impl Default for VramTileBank {
    fn default() -> Self {
        Self {
            banks: [[0u8; 0x1800]; 2],
        }
    }
}

impl VramTileBank {
    /// Writes raw tile bytes into GBC VRAM (`dst_addr` in `$8000..=$97FF`, `vram_bank` in `0..=1`).
    /// Writes targeting non-tile VRAM/WRAM addresses (such as `$9800+` tilemaps or `$D000+` WRAM)
    /// are safely ignored.
    pub fn write_vram(&mut self, dst_addr: u16, vram_bank: u8, data: &[u8]) {
        if !(0x8000..0x9800).contains(&dst_addr) || vram_bank > 1 {
            return;
        }
        let start = usize::from(dst_addr - 0x8000);
        let bank = &mut self.banks[usize::from(vram_bank)];
        let copy_len = data.len().min(bank.len().saturating_sub(start));
        bank[start..start + copy_len].copy_from_slice(&data[..copy_len]);
    }

    /// Reads an 8x8 BG tile using Game Boy signed BG addressing (`LCDC.4 = 0`, `$8800..=$97FF`):
    /// - `tile_idx` `0x00..=0x7F` -> `$9000 + tile_idx * 16`
    /// - `tile_idx` `0x80..=0xFF` -> `$8800 + (tile_idx - 0x80) * 16`
    pub fn get_bg_tile(&self, tile_idx: u8, vram_bank: u8) -> Tile2bpp {
        let offset = if tile_idx < 0x80 {
            0x1000 + usize::from(tile_idx) * 16
        } else {
            0x0800 + usize::from(tile_idx - 0x80) * 16
        };
        let mut bytes = [0u8; 16];
        let bank = &self.banks[usize::from(vram_bank & 1)];
        bytes.copy_from_slice(&bank[offset..offset + 16]);
        Tile2bpp { bytes }
    }
}

/// Applies a 6-byte Capcom GFX record (`src_bank_mode, src_be, dst_be, size_and_cont`) into `vram`.
/// Returns `true` if bit 7 of byte 5 indicates another record follows.
fn apply_gfx_record(
    rom: &OracleRom,
    rec_addr: BankAddr,
    allow_compression: bool,
    vram: &mut VramTileBank,
) -> Result<bool, RomError> {
    let rec = rom.slice(rec_addr, 6)?;
    let src_bank = rec[0] & 0x3F;
    let mode = if allow_compression {
        GfxCompressionMode::from_bank_byte(rec[0])
    } else {
        GfxCompressionMode::Raw
    };
    let src_ptr = u16::from_be_bytes([rec[1], rec[2]]);
    let dst_raw = u16::from_be_bytes([rec[3], rec[4]]);
    let dst_bank = (dst_raw & 0x000F) as u8;
    let dst_addr = dst_raw & 0xFFF0;
    let num_blocks = usize::from(rec[5] & 0x7F) + 1;
    let cont = (rec[5] & 0x80) != 0;

    // Only decompress/load records targeting VRAM tiles ($8000..$9800).
    if (0x8000..0x9800).contains(&dst_addr) && dst_bank <= 1 {
        let src_addr = BankAddr::new(src_bank, src_ptr);
        let bytes = decompress_gfx(rom, src_addr, mode, num_blocks)?;
        vram.write_vram(dst_addr, dst_bank, &bytes);
    }

    Ok(cont)
}

/// Loads a `gfxHeaderTable` (uncompressed) or `gfxHeaderCompTable` (compressed) entry into `vram`.
pub fn apply_gfx_header(
    rom: &OracleRom,
    header_id: u8,
    compressed: bool,
    vram: &mut VramTileBank,
) -> Result<(), RomError> {
    let spec = tables_for(rom.game_id());
    let table = if compressed {
        spec.gfx_header_comp_table
    } else {
        spec.gfx_header_table
    };
    let ptr = rom.read_u16_le(table.offset(u16::from(header_id) * 2))?;
    let mut cur = BankAddr::new(table.bank(), ptr);

    for _ in 0..32 {
        let cont = apply_gfx_record(rom, cur, compressed, vram)?;
        if !cont {
            break;
        }
        cur = cur.offset(6);
    }

    Ok(())
}

/// Loads a `uniqueGfxHeaderTable` entry (Bank 04), which can load both compressed tile chunks
/// and override palette headers (when byte 0 == `0x00`).
pub fn apply_unique_gfx_header(
    rom: &OracleRom,
    unique_id: u8,
    vram: &mut VramTileBank,
    palettes: &mut PaletteSet,
) -> Result<(), RomError> {
    let id = unique_id & 0x7F;
    if id == 0 {
        return Ok(());
    }
    let spec = tables_for(rom.game_id());
    let ptr = rom.read_u16_le(spec.unique_gfx_header_table.offset(u16::from(id) * 2))?;
    let mut cur = BankAddr::new(spec.unique_gfx_header_table.bank(), ptr);

    for _ in 0..32 {
        let first = rom.read_u8(cur)?;
        if first == 0 {
            let pal_byte = rom.read_u8(cur.offset(1))?;
            apply_palette_header(rom, pal_byte & 0x7F, palettes)?;
            if (pal_byte & 0x80) == 0 {
                break;
            }
            cur = cur.offset(2);
        } else {
            let cont = apply_gfx_record(rom, cur, true, vram)?;
            if !cont {
                break;
            }
            cur = cur.offset(6);
        }
    }

    Ok(())
}

/// A single tile animation frame `(duration_ticks, animation_gfx_index)`.
#[derive(Debug, Clone, Copy)]
pub struct TileAnimFrame {
    pub duration: u8,
    pub gfx_index: u8,
}

/// One of up to 4 independent tile animation channels in a tileset.
#[derive(Debug, Clone)]
pub struct TileAnimationChannel {
    pub frames: Vec<TileAnimFrame>,
}

/// Loads the tile animation channels for a tileset (`animation_index != 0xFF`) and applies
/// frame 0 of each active channel into `vram` so animated water/flowers/torches render immediately.
pub fn load_tileset_animations(
    rom: &OracleRom,
    animation_index: u8,
    vram: &mut VramTileBank,
) -> Result<Vec<TileAnimationChannel>, RomError> {
    if animation_index == 0xFF {
        return Ok(Vec::new());
    }
    let spec = tables_for(rom.game_id());
    let bank = spec.animation_group_table.bank();
    let group_ptr =
        rom.read_u16_le(spec.animation_group_table.offset(u16::from(animation_index) * 2))?;
    let group_addr = BankAddr::new(bank, group_ptr);
    let active_mask = rom.read_u8(group_addr)?;

    let mut channels = Vec::new();
    for ch in 0..4 {
        if (active_mask & (1 << ch)) == 0 {
            continue;
        }
        let seq_ptr = rom.read_u16_le(group_addr.offset(1 + ch * 2))?;
        let mut cur = BankAddr::new(bank, seq_ptr);
        let mut frames = Vec::new();

        for _ in 0..32 {
            let duration = rom.read_u8(cur)?;
            if duration == 0xFF {
                break;
            }
            let gfx_index = rom.read_u8(cur.offset(1))?;
            frames.push(TileAnimFrame {
                duration,
                gfx_index,
            });
            cur = cur.offset(2);
        }

        if let Some(first) = frames.first() {
            apply_animation_gfx(rom, first.gfx_index, vram)?;
        }
        channels.push(TileAnimationChannel { frames });
    }

    Ok(channels)
}

/// Applies a single animation frame's 6-byte uncompressed GFX record from `animation_gfx_table`.
pub fn apply_animation_gfx(
    rom: &OracleRom,
    gfx_index: u8,
    vram: &mut VramTileBank,
) -> Result<(), RomError> {
    let spec = tables_for(rom.game_id());
    let rec_addr = spec.animation_gfx_table.offset(u16::from(gfx_index) * 6);
    let _ = apply_gfx_record(rom, rec_addr, false, vram)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb555_conversion_bounds() {
        assert_eq!(rgb555_to_rgba(0x0000), [0, 0, 0, 255]);
        assert_eq!(rgb555_to_rgba(0x7FFF), [255, 255, 255, 255]);
        assert_eq!(rgb555_to_rgba(0x001F), [255, 0, 0, 255]);
        assert_eq!(rgb555_to_rgba(0x03E0), [0, 255, 0, 255]);
        assert_eq!(rgb555_to_rgba(0x7C00), [0, 0, 255, 255]);
    }
}
