//! Clean-room item-drop tables and `Part 0x01` pickup/visual metadata for
//! Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`).
//!
//! Verified directly from SM83 disassembly:
//! - Drop resolver (`3f:4757..47b0` S / `3f:4744..479d` A) + `treasureObjectDropData`
//!   (`3f:4a75` S / `3f:4a46` A): enemy IDs `0x00..=0x7F`, tile drop categories `+0x80..=0x8F`.
//! - 8 probability masks (`3f:481d` S / `3f:47fe` A): 64-bit bitmasks tested via `00:0205`.
//! - 16 × 32-byte item pools (`3f:47dd` S / `3f:47be` A).
//! - `Part 0x01` pickup rewards (`10:425b` S / `11:424e` A), visual offsets (`10:42b0` S /
//!   `11:42a3` A), and BCD rupee values (`00:176a` S / `00:1791` A).

use crate::rom::{BankAddr, OracleRom, RomError};
use crate::tables::tables_for;

/// Categorized `Part 0x01` pickup kind corresponding to authentic drop subids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DropKind {
    Fairy,
    Heart,
    GreenRupee,
    BlueRupee,
    Bombs,
    EmberSeed,
    ScentSeed,
    PegasusSeed,
    GaleSeed,
    MysterySeed,
    Other(u8),
}

impl DropKind {
    pub const fn from_part01_subid(subid: u8) -> Self {
        match subid {
            0x00 => Self::Fairy,
            0x01 => Self::Heart,
            0x02 => Self::GreenRupee,
            0x03 => Self::BlueRupee,
            0x04 => Self::Bombs,
            0x05 => Self::EmberSeed,
            0x06 => Self::ScentSeed,
            0x07 => Self::PegasusSeed,
            0x08 => Self::GaleSeed,
            0x09 => Self::MysterySeed,
            other => Self::Other(other),
        }
    }

    pub const fn to_part01_subid(self) -> u8 {
        match self {
            Self::Fairy => 0x00,
            Self::Heart => 0x01,
            Self::GreenRupee => 0x02,
            Self::BlueRupee => 0x03,
            Self::Bombs => 0x04,
            Self::EmberSeed => 0x05,
            Self::ScentSeed => 0x06,
            Self::PegasusSeed => 0x07,
            Self::GaleSeed => 0x08,
            Self::MysterySeed => 0x09,
            Self::Other(subid) => subid,
        }
    }
}

/// ROM-loaded drop probability bitmask and 32-entry `Part 0x01` subid pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropSpec {
    pub prob_idx: u8,
    pub prob_mask: [u8; 8],
    pub pool_idx: u8,
    pub pool: [u8; 32],
}

impl DropSpec {
    /// Deterministic drop resolution matching SM83 `3f:476d..4794` + `00:0205`:
    /// - Tests bit `prob_roll_64 & 7` of `prob_mask[(prob_roll_64 & 0x3F) >> 3]`.
    /// - If triggered, indexes `pool[pool_roll_32 & 0x1F]` (`0xFF` = no drop).
    pub fn resolve_roll(&self, prob_roll_64: u8, pool_roll_32: u8) -> Option<u8> {
        let roll = prob_roll_64 & 0x3F;
        let byte_idx = usize::from(roll >> 3);
        let bit = 1u8 << (roll & 7);
        if (self.prob_mask[byte_idx] & bit) == 0 {
            return None;
        }
        let subid = self.pool[usize::from(pool_roll_32 & 0x1F)];
        if subid == 0xFF {
            None
        } else {
            Some(subid)
        }
    }
}

/// Decoded reward and OAM visual parameters for a `Part 0x01` pickup `subid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickupInfo {
    pub subid: u8,
    pub kind: DropKind,
    pub treasure_id: u8,
    pub heal_quarter_hearts: u8,
    pub rupee_value: u16,
    pub ammo_amount: u8,
    pub oam_tile: u8,
    pub oam_flags: u8,
}

/// Looks up the drop specification for an enemy (`0x00..=0x7F`). Returns `Ok(None)` when
/// `treasureObjectDropData[enemy_id] == 0xFF`.
pub fn lookup_enemy_drop_spec(
    rom: &OracleRom,
    enemy_id: u8,
) -> Result<Option<DropSpec>, RomError> {
    if enemy_id >= 0x80 {
        return Err(RomError::InvalidFormat(format!(
            "enemy_id 0x{enemy_id:02X} out of range for drop table (expected 0x00..=0x7F)"
        )));
    }
    let spec = tables_for(rom.game_id());
    let drop_byte = rom.read_u8(spec.treasure_object_drop_table.offset(u16::from(enemy_id)))?;
    load_drop_spec_from_byte(rom, drop_byte)
}

/// Looks up the drop specification for a breakable tile `drop_category` (`0..=15`).
/// `drop_category == 0` or `treasureObjectDropData[0x80 | drop_category] == 0xFF` returns `Ok(None)`.
pub fn lookup_tile_drop_spec(
    rom: &OracleRom,
    drop_category: u8,
) -> Result<Option<DropSpec>, RomError> {
    if drop_category == 0 {
        return Ok(None);
    }
    if drop_category >= 0x10 {
        return Err(RomError::InvalidFormat(format!(
            "tile drop_category 0x{drop_category:02X} out of range (expected 0..16)"
        )));
    }
    let spec = tables_for(rom.game_id());
    let addr = spec
        .treasure_object_drop_table
        .offset(u16::from(0x80 | drop_category));
    let drop_byte = rom.read_u8(addr)?;
    load_drop_spec_from_byte(rom, drop_byte)
}

fn load_drop_spec_from_byte(
    rom: &OracleRom,
    drop_byte: u8,
) -> Result<Option<DropSpec>, RomError> {
    if drop_byte == 0xFF {
        return Ok(None);
    }

    let spec = tables_for(rom.game_id());
    let prob_idx = (drop_byte >> 5) & 0x07;
    let pool_idx = drop_byte & 0x1F;
    if pool_idx >= 16 {
        return Err(RomError::InvalidFormat(format!(
            "drop pool index {pool_idx} out of range (expected 0..16)"
        )));
    }

    let bank = spec.treasure_object_drop_table.bank();
    let mask_ptr = rom.read_u16_le(spec.drop_prob_masks_table.offset(u16::from(prob_idx) * 2))?;
    let mask_slice = rom.slice(BankAddr::new(bank, mask_ptr), 8)?;
    let mut prob_mask = [0u8; 8];
    prob_mask.copy_from_slice(mask_slice);

    let pool_ptr = rom.read_u16_le(spec.drop_pools_table.offset(u16::from(pool_idx) * 2))?;
    let pool_slice = rom.slice(BankAddr::new(bank, pool_ptr), 32)?;
    let mut pool = [0u8; 32];
    pool.copy_from_slice(pool_slice);

    Ok(Some(DropSpec {
        prob_idx,
        prob_mask,
        pool_idx,
        pool,
    }))
}

/// Parses `Part 0x01` pickup reward and visual attributes for `subid` (`0x00..=0x0F`) directly
/// from the ROM's reward table, visual table, and BCD rupee table.
pub fn part01_pickup_info(rom: &OracleRom, subid: u8) -> Result<PickupInfo, RomError> {
    if subid > 0x0F {
        return Err(RomError::InvalidFormat(format!(
            "Part 0x01 subid 0x{subid:02X} out of range (expected 0x00..=0x0F)"
        )));
    }
    let spec = tables_for(rom.game_id());
    let pickup_raw = rom.slice(spec.part01_pickup_table.offset(u16::from(subid) * 4), 4)?;
    let visual_raw = rom.slice(spec.part01_visual_table.offset(u16::from(subid) * 2), 2)?;

    let treasure_id = pickup_raw[0];
    let normal_param = pickup_raw[2];

    let mut heal_quarter_hearts = 0u8;
    let mut rupee_value = 0u16;
    let mut ammo_amount = 0u8;

    match treasure_id {
        0x29 => {
            // TREASURE_HEART_REFILL (Fairy = 0x18 quarter-hearts, Heart = 0x04 quarter-hearts)
            heal_quarter_hearts = normal_param;
        }
        0x28 => {
            // TREASURE_RUPEES: `normal_param` indexes 2-byte BCD LE `rupee_values_table`.
            let clamped = normal_param.min(0x14);
            let bcd = rom.slice(spec.rupee_values_table.offset(u16::from(clamped) * 2), 2)?;
            rupee_value = decode_bcd_u16(bcd[0], bcd[1])?;
        }
        0x03 | 0x20..=0x24 => {
            // TREASURE_BOMBS or TREASURE_*_SEEDS
            ammo_amount = normal_param;
        }
        _ => {}
    }

    Ok(PickupInfo {
        subid,
        kind: DropKind::from_part01_subid(subid),
        treasure_id,
        heal_quarter_hearts,
        rupee_value,
        ammo_amount,
        oam_tile: visual_raw[0],
        oam_flags: visual_raw[1],
    })
}

/// Decodes a 2-byte BCD rupee amount from Bank `00` `rupeeValuesTable` (`00:176A` S / `00:1791` A).
pub fn load_rupee_value(rom: &OracleRom, rupee_val_idx: u8) -> Result<u16, RomError> {
    let spec = tables_for(rom.game_id());
    let addr = spec.rupee_values_table.offset(u16::from(rupee_val_idx) * 2);
    let b = rom.slice(addr, 2)?;
    decode_bcd_u16(b[0], b[1])
}

fn decode_bcd_u16(lo: u8, hi: u8) -> Result<u16, RomError> {
    let d0 = lo & 0x0F;
    let d1 = (lo >> 4) & 0x0F;
    let d2 = hi & 0x0F;
    let d3 = (hi >> 4) & 0x0F;
    if d0 > 9 || d1 > 9 || d2 > 9 || d3 > 9 {
        return Err(RomError::InvalidFormat(format!(
            "invalid BCD rupee bytes: {lo:02X} {hi:02X}"
        )));
    }
    Ok(u16::from(d0)
        + u16::from(d1) * 10
        + u16::from(d2) * 100
        + u16::from(d3) * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_roll_checks_bitmask_and_0xff_sentinel() {
        let mut pool = [0x01u8; 32];
        pool[5] = 0xFF;
        let spec = DropSpec {
            prob_idx: 3,
            // Bit 0 set, bit 1 clear in byte 0
            prob_mask: [0x01, 0, 0, 0, 0, 0, 0, 0],
            pool_idx: 0,
            pool,
        };
        assert_eq!(spec.resolve_roll(0, 0), Some(0x01));
        assert_eq!(spec.resolve_roll(1, 0), None);
        assert_eq!(spec.resolve_roll(0, 5), None);
    }

    #[test]
    fn bcd_rupee_decoding() {
        assert_eq!(decode_bcd_u16(0x01, 0x00).unwrap(), 1);
        assert_eq!(decode_bcd_u16(0x05, 0x00).unwrap(), 5);
        assert_eq!(decode_bcd_u16(0x25, 0x00).unwrap(), 25);
        assert_eq!(decode_bcd_u16(0x00, 0x01).unwrap(), 100);
        assert_eq!(decode_bcd_u16(0x99, 0x09).unwrap(), 999);
    }
}
