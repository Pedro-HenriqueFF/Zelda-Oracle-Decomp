//! Clean-room implementations of Capcom's Game Boy Color compression codecs used across
//! Oracle of Seasons and Oracle of Ages:
//! - Graphics modes 0 (raw), 1 (LZ5), 2 (16-byte common-byte bitmask), 3 (LZ11)
//! - Dictionary-compressed tileset layout & collision streams
//! - Small room (10x8) bitmask compression and large room (15x11) dictionary compression

use crate::rom::{BankAddr, OracleRom, RomError};

/// Capcom's 2-bit graphics compression mode (stored in bits 6..=7 of a GFX header's bank byte).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GfxCompressionMode {
    /// Mode 0 (`0x00`): Uncompressed raw bytes.
    Raw,
    /// Mode 1 (`0x40`): LZ77 with 5-bit backreference distance (`1..=32`) and 3-bit/8-bit length.
    Lz5,
    /// Mode 2 (`0x80`): 16-byte blocks with 2-byte MSB-first bitmask and 1 common byte.
    BlockMask16,
    /// Mode 3 (`0xC0`): LZ77 with 11-bit backreference distance (`1..=2048`) and 5-bit/8-bit length.
    Lz11,
}

impl GfxCompressionMode {
    pub const fn from_bank_byte(b: u8) -> Self {
        match b & 0xC0 {
            0x00 => Self::Raw,
            0x40 => Self::Lz5,
            0x80 => Self::BlockMask16,
            _ => Self::Lz11,
        }
    }
}

/// Linear ROM byte cursor that automatically advances across 16 KiB ROM bank boundaries,
/// matching Capcom's `00:0752` / `00:0764` stream reader.
struct FlatCursor<'a> {
    rom: &'a [u8],
    pos: usize,
    start: BankAddr,
}

impl<'a> FlatCursor<'a> {
    fn new(rom: &'a OracleRom, start: BankAddr) -> Result<Self, RomError> {
        let pos = start
            .to_file_offset()
            .ok_or(RomError::OutOfBounds { addr: start, len: 1 })?;
        Ok(Self {
            rom: rom.bytes(),
            pos,
            start,
        })
    }

    fn from_flat(rom: &'a OracleRom, pos: usize) -> Result<Self, RomError> {
        let start = BankAddr::from_file_offset(pos).ok_or(RomError::OutOfBounds {
            addr: BankAddr::new(0, 0),
            len: 1,
        })?;
        Ok(Self {
            rom: rom.bytes(),
            pos,
            start,
        })
    }

    fn next_u8(&mut self) -> Result<u8, RomError> {
        let b = *self.rom.get(self.pos).ok_or(RomError::OutOfBounds {
            addr: self.start,
            len: 1,
        })?;
        self.pos += 1;
        Ok(b)
    }
}

/// Decompresses `num_blocks * 16` bytes of Capcom graphics data starting at `start`.
pub fn decompress_gfx(
    rom: &OracleRom,
    start: BankAddr,
    mode: GfxCompressionMode,
    num_blocks: usize,
) -> Result<Vec<u8>, RomError> {
    let total_bytes = num_blocks * 16;
    let mut cur = FlatCursor::new(rom, start)?;
    let mut out = Vec::with_capacity(total_bytes);

    match mode {
        GfxCompressionMode::Raw => {
            for _ in 0..total_bytes {
                out.push(cur.next_u8()?);
            }
        }
        GfxCompressionMode::BlockMask16 => {
            for _ in 0..num_blocks {
                let mask0 = cur.next_u8()?;
                let mask1 = cur.next_u8()?;
                if (mask0 | mask1) == 0 {
                    for _ in 0..16 {
                        out.push(cur.next_u8()?);
                    }
                } else {
                    let common = cur.next_u8()?;
                    for mask in [mask0, mask1] {
                        for bit in (0..8).rev() {
                            if ((mask >> bit) & 1) != 0 {
                                out.push(common);
                            } else {
                                out.push(cur.next_u8()?);
                            }
                        }
                    }
                }
            }
        }
        GfxCompressionMode::Lz5 | GfxCompressionMode::Lz11 => {
            let is_lz11 = matches!(mode, GfxCompressionMode::Lz11);
            let mut flag_bits_left = 0u8;
            let mut flags = 0u8;

            while out.len() < total_bytes {
                if flag_bits_left == 0 {
                    flags = cur.next_u8()?;
                    flag_bits_left = 8;
                }
                let is_backref = (flags & 0x80) != 0;
                flags <<= 1;
                flag_bits_left -= 1;

                if !is_backref {
                    out.push(cur.next_u8()?);
                } else {
                    let (dist, raw_len): (usize, u8) = if !is_lz11 {
                        let b0 = cur.next_u8()?;
                        let dist = usize::from(b0 & 0x1F);
                        let top = b0 & 0xE0;
                        let len = if top != 0 {
                            (top >> 5) + 1
                        } else {
                            cur.next_u8()?
                        };
                        (dist, len)
                    } else {
                        let b0 = cur.next_u8()?;
                        let b1 = cur.next_u8()?;
                        let dist = usize::from(b0) | (usize::from(b1 & 0x07) << 8);
                        let top = b1 & 0xF8;
                        let len = if top != 0 {
                            (top >> 3) + 2
                        } else {
                            cur.next_u8()?
                        };
                        (dist, len)
                    };

                    // A raw length of 0 means 256 iterations (8-bit `dec a; jr nz`).
                    let copy_len = if raw_len == 0 { 256 } else { usize::from(raw_len) };
                    let back = dist + 1;
                    for _ in 0..copy_len {
                        if out.len() >= total_bytes {
                            break;
                        }
                        let byte = if back <= out.len() {
                            out[out.len() - back]
                        } else {
                            0
                        };
                        out.push(byte);
                    }
                }
            }
        }
    }

    Ok(out)
}

/// Decompresses dictionary-compressed tileset layout/collision data (`00:07da` in Bank 00).
pub fn decompress_tileset_dict(
    rom: &OracleRom,
    dict_bank_flags: u8,
    dict_base: u16,
    src: BankAddr,
    out_len: usize,
) -> Result<Vec<u8>, RomError> {
    let dict_bank = dict_bank_flags & 0x3F;
    let extended = (dict_bank_flags & 0x80) != 0;
    let dict_start_off = BankAddr::new(dict_bank, dict_base)
        .to_file_offset()
        .ok_or(RomError::OutOfBounds {
            addr: BankAddr::new(dict_bank, dict_base),
            len: 1,
        })?;

    let mut cur = FlatCursor::new(rom, src)?;
    let mut out = Vec::with_capacity(out_len);

    while out.len() < out_len {
        let mut flags = cur.next_u8()?;
        for _ in 0..8 {
            if out.len() >= out_len {
                break;
            }
            let is_dict = (flags & 1) != 0;
            flags >>= 1;

            if !is_dict {
                out.push(cur.next_u8()?);
            } else {
                let (copy_len, dict_off): (usize, usize) = if !extended {
                    let lo = cur.next_u8()?;
                    let hi = cur.next_u8()?;
                    let off = usize::from(lo) | (usize::from(hi & 0x0F) << 8);
                    let len = usize::from((hi >> 4) & 0x0F) + 3;
                    (len, off)
                } else {
                    let raw_len = cur.next_u8()?;
                    let lo = cur.next_u8()?;
                    let hi = cur.next_u8()?;
                    let len = if raw_len == 0 { 256 } else { usize::from(raw_len) };
                    let off = usize::from(lo) | (usize::from(hi) << 8);
                    (len, off)
                };

                for i in 0..copy_len {
                    if out.len() >= out_len {
                        break;
                    }
                    let b = *rom.bytes().get(dict_start_off + dict_off + i).ok_or(
                        RomError::OutOfBounds {
                            addr: BankAddr::new(dict_bank, dict_base),
                            len: dict_off + i + 1,
                        },
                    )?;
                    out.push(b);
                }
            }
        }
    }

    Ok(out)
}

/// Decompresses a small (`10 x 8` = 80 metatiles) room layout (`00:393e` in Bank 00).
pub fn decompress_small_room(
    rom: &OracleRom,
    data_base: BankAddr,
    raw_offset_entry: u16,
) -> Result<[u8; 80], RomError> {
    let base_off = data_base.to_file_offset().ok_or(RomError::OutOfBounds {
        addr: data_base,
        len: 1,
    })?;
    let rel_off = usize::from(raw_offset_entry & 0x3FFF);
    let mode = (raw_offset_entry >> 14) & 0x03;

    let mut cur = FlatCursor::from_flat(rom, base_off + rel_off)?;
    let mut out = [0u8; 80];
    let mut idx = 0usize;

    if (mode & 0x02) != 0 {
        // Bit 7 of high byte (`mode == 2` or `3`): 5 blocks of 16 bytes (2-byte LSB-first bitmask).
        for _ in 0..5 {
            let mask0 = cur.next_u8()?;
            let mask1 = cur.next_u8()?;
            if (mask0 | mask1) == 0 {
                for _ in 0..16 {
                    out[idx] = cur.next_u8()?;
                    idx += 1;
                }
            } else {
                let common = cur.next_u8()?;
                for mask in [mask0, mask1] {
                    for bit in 0..8 {
                        out[idx] = if ((mask >> bit) & 1) != 0 {
                            common
                        } else {
                            cur.next_u8()?
                        };
                        idx += 1;
                    }
                }
            }
        }
    } else if (mode & 0x01) != 0 {
        // Bit 6 of high byte (`mode == 1`): 10 blocks of 8 bytes (1-byte LSB-first bitmask).
        for _ in 0..10 {
            let mask = cur.next_u8()?;
            if mask == 0 {
                for _ in 0..8 {
                    out[idx] = cur.next_u8()?;
                    idx += 1;
                }
            } else {
                let common = cur.next_u8()?;
                for bit in 0..8 {
                    out[idx] = if ((mask >> bit) & 1) != 0 {
                        common
                    } else {
                        cur.next_u8()?
                    };
                    idx += 1;
                }
            }
        }
    } else {
        // Uncompressed: 80 raw metatile bytes.
        for slot in &mut out {
            *slot = cur.next_u8()?;
        }
    }

    Ok(out)
}

/// Decompresses a large (`15 x 11` in 16-byte stride = `0xB0` bytes, returned compactly as `15 * 11 = 165`
/// metatiles) room layout (`00:38e0` in Bank 00).
pub fn decompress_large_room(
    rom: &OracleRom,
    dict_addr: BankAddr,
    data_base: BankAddr,
    raw_offset_entry: u16,
) -> Result<[u8; 165], RomError> {
    let dict_off_base = dict_addr.to_file_offset().ok_or(RomError::OutOfBounds {
        addr: dict_addr,
        len: 1,
    })?;
    let base_off = data_base.to_file_offset().ok_or(RomError::OutOfBounds {
        addr: data_base,
        len: 1,
    })?;

    // Large-room offset table entries include the 0x200-byte offset table itself (`add hl, $fe00`).
    let rel_off = usize::from(raw_offset_entry.wrapping_sub(0x0200));
    let mut cur = FlatCursor::from_flat(rom, base_off + rel_off)?;

    let mut buf = [0u8; 0xB0];
    let mut pos = 0usize;

    while pos < 0xB0 {
        let mut flags = cur.next_u8()?;
        for _ in 0..8 {
            if pos >= 0xB0 {
                break;
            }
            let is_dict = (flags & 1) != 0;
            flags >>= 1;

            if !is_dict {
                buf[pos] = cur.next_u8()?;
                pos += 1;
            } else {
                let lo = cur.next_u8()?;
                let hi = cur.next_u8()?;
                let off = usize::from(lo) | (usize::from(hi & 0x0F) << 8);
                let len = usize::from((hi >> 4) & 0x0F) + 3;
                for i in 0..len {
                    if pos >= 0xB0 {
                        break;
                    }
                    buf[pos] = *rom
                        .bytes()
                        .get(dict_off_base + off + i)
                        .ok_or(RomError::OutOfBounds {
                            addr: dict_addr,
                            len: off + i + 1,
                        })?;
                    pos += 1;
                }
            }
        }
    }

    // Strip the 16th unused stride byte from each of the 11 rows (15 columns x 11 rows = 165).
    let mut out = [0u8; 165];
    for row in 0..11 {
        let src = &buf[row * 16..row * 16 + 15];
        out[row * 15..row * 15 + 15].copy_from_slice(src);
    }
    Ok(out)
}
