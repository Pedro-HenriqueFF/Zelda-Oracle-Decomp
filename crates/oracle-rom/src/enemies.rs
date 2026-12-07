//! Clean-room enemy descriptor & stat table parser for Oracle of Seasons (`AZ7E`) and
//! Oracle of Ages (`AZ8E`).
//!
//! Verified directly from SM83 disassembly (`3f:4337..43c8` in both ROMs):
//! - `enemyData` (`3f:5d71` S / `3f:5d4b` A): `0x80` × 4-byte `[gfx_id, coll_byte, b2, b3]`.
//! - If `b2 & 0x80 != 0`, `((b2 & 0x7F) << 8) | b3` points to a Bank `3F` subid pair list
//!   `[(pair0, pair1), ...]` scanned until `pair0 & 0x80 == 0` or `index == subid`.
//! - `enemyStatTable` (`3f:5ff3` S / `3f:5fb9` A): 4-byte `[ry, rx, neg_damage, health]`.
//! - `oam_tile_base = (oam_attr & 0x0F) * 2`, `oam_flags = (oam_attr >> 4) & 0x0F`.

use crate::rom::{BankAddr, OracleRom, RomError};
use crate::tables::tables_for;

/// Decoded enemy collision, damage, health, and OAM defaults from `enemyData` + `enemyStatTable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnemyStatEntry {
    pub gfx_id: u8,
    pub collision_mode: u8,
    pub collision_type_bit7: bool,
    pub stat_idx: u8,
    pub collision_radius_y: u8,
    pub collision_radius_x: u8,
    pub contact_damage_quarter_hearts: u8,
    pub health: u8,
    pub oam_tile_base: u8,
    pub oam_flags: u8,
}

/// Looks up enemy stats and OAM defaults for `(enemy_id, subid)` directly from Bank `3F`.
pub fn lookup_enemy_stats(
    rom: &OracleRom,
    enemy_id: u8,
    subid: u8,
) -> Result<EnemyStatEntry, RomError> {
    if enemy_id >= 0x80 {
        return Err(RomError::InvalidFormat(format!(
            "enemy_id 0x{enemy_id:02X} out of range (expected 0x00..=0x7F)"
        )));
    }

    let spec = tables_for(rom.game_id());
    let data_addr = spec.enemy_data_table.offset(u16::from(enemy_id) * 4);
    let entry = rom.slice(data_addr, 4)?;

    let gfx_id = entry[0];
    let collision_type_bit7 = (entry[1] & 0x80) != 0;
    let collision_mode = entry[1] & 0x7F;

    let (stat_idx, oam_attr) = if (entry[2] & 0x80) == 0 {
        (entry[2] & 0x7F, entry[3])
    } else {
        let subtable_ptr = (u16::from(entry[2] & 0x7F) << 8) | u16::from(entry[3]);
        if !(0x4000..0x8000).contains(&subtable_ptr) {
            return Err(RomError::InvalidFormat(format!(
                "invalid enemyData subid table pointer 0x{subtable_ptr:04X} for enemy 0x{enemy_id:02X}"
            )));
        }
        let mut cur = BankAddr::new(spec.enemy_data_table.bank(), subtable_ptr);
        let mut idx = 0u8;
        loop {
            let pair = rom.slice(cur, 2)?;
            if (pair[0] & 0x80) == 0 || idx == subid {
                break (pair[0] & 0x7F, pair[1]);
            }
            idx = idx.checked_add(1).ok_or_else(|| {
                RomError::InvalidFormat(format!(
                    "enemyData subid table runaway for enemy 0x{enemy_id:02X}"
                ))
            })?;
            cur = cur.offset(2);
        }
    };

    if stat_idx >= spec.enemy_stat_count {
        return Err(RomError::InvalidFormat(format!(
            "enemy stat_idx 0x{stat_idx:02X} out of range for {} (count={})",
            rom.game_id(),
            spec.enemy_stat_count
        )));
    }

    let stat_addr = spec.enemy_stat_table.offset(u16::from(stat_idx) * 4);
    let stat = rom.slice(stat_addr, 4)?;
    let neg_damage = stat[2] as i8;
    let contact_damage_quarter_hearts = if neg_damage < 0 {
        neg_damage.unsigned_abs()
    } else {
        0
    };

    Ok(EnemyStatEntry {
        gfx_id,
        collision_mode,
        collision_type_bit7,
        stat_idx,
        collision_radius_y: stat[0],
        collision_radius_x: stat[1],
        contact_damage_quarter_hearts,
        health: stat[3],
        oam_tile_base: (oam_attr & 0x0F) * 2,
        oam_flags: (oam_attr >> 4) & 0x0F,
    })
}

/// Decoded Bank `3F` `partDataTable` entry (`3F:6103` S / `3F:60CD` A, loader `3F:43C9..4400`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartStatEntry {
    pub gfx_id: u8,
    pub collision_enabled: bool,
    pub collision_mode: u8,
    pub collision_radius_y: u8,
    pub collision_radius_x: u8,
    pub contact_damage_quarter_hearts: u8,
    pub health: u8,
    pub oam_tile_base: u8,
    pub oam_flags: u8,
}

/// Looks up part stats, collision radii, and OAM defaults for `part_id` directly from Bank `3F`.
pub fn lookup_part_stats(rom: &OracleRom, part_id: u8) -> Result<PartStatEntry, RomError> {
    let spec = tables_for(rom.game_id());
    if part_id >= spec.part_count {
        return Err(RomError::InvalidFormat(format!(
            "part_id 0x{part_id:02X} out of range for {} (count={})",
            rom.game_id(),
            spec.part_count
        )));
    }
    let addr = spec.part_data_table.offset(u16::from(part_id) * 8);
    let entry = rom.slice(addr, 8)?;
    let neg_damage = entry[3] as i8;
    let contact_damage_quarter_hearts = if neg_damage < 0 {
        neg_damage.unsigned_abs()
    } else {
        0
    };
    Ok(PartStatEntry {
        gfx_id: entry[0],
        collision_enabled: (entry[1] & 0x80) != 0,
        collision_mode: entry[1] & 0x7F,
        collision_radius_y: (entry[2] >> 4) & 0x0F,
        collision_radius_x: entry[2] & 0x0F,
        contact_damage_quarter_hearts,
        health: entry[4],
        oam_tile_base: entry[5],
        oam_flags: entry[6],
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::rom::{compute_header_checksum, EXPECTED_ROM_SIZE};

    fn synthetic_seasons_rom() -> OracleRom {
        let mut bytes = vec![0u8; EXPECTED_ROM_SIZE];
        bytes[0x13F..0x143].copy_from_slice(b"AZ7E");
        bytes[0x14D] = compute_header_checksum(&bytes);
        OracleRom::from_bytes(PathBuf::from("synthetic.gbc"), bytes).unwrap()
    }

    #[test]
    fn rejects_invalid_enemy_id() {
        let rom = synthetic_seasons_rom();
        let err = lookup_enemy_stats(&rom, 0x80, 0).unwrap_err();
        assert!(matches!(err, RomError::InvalidFormat(_)));
    }

    #[test]
    fn lookup_part_stats_octorok_rock_both_roms() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let Ok(roms) = crate::rom::RomSet::discover(&root) else {
            return;
        };
        for rom in roms.iter() {
            let p = lookup_part_stats(rom, 0x18).expect("Part 0x18 stats");
            assert!(p.collision_enabled, "{}: Part 0x18 collision must be enabled", rom.game_id());
            assert_eq!(p.collision_radius_x, 2, "{}: Part 0x18 rx == 2", rom.game_id());
            assert_eq!(p.collision_radius_y, 2, "{}: Part 0x18 ry == 2", rom.game_id());
        }
    }
}
