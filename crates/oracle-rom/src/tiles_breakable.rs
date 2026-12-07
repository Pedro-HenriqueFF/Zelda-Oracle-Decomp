//! Clean-room breakable tile rules and Wooden Sword hitbox / tile-probe tables
//! for Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`).
//!
//! Verified directly from SM83 disassembly:
//! - `06:4713..47ee` S / `06:4734..47fe` A: `breakable_tile_group_table` (`06:75c0` S / `06:7818` A)
//!   maps collision group `0..=5` to `0x00`-terminated `(tile_id, action_idx)` lists;
//!   `breakable_action_table` (`06:76e4` S / `06:78dd` A) stores 5-byte action rules.
//! - `07:5f12..5f44` S / `07:6193..61b7` A: Wooden Sword uses `weapon_id = 0x01`
//!   (`weapon_mask = 0x0002`) and probes `sword_tile_probe_table` (`07:5f79` S / `07:61fa` A).

use crate::rom::{BankAddr, OracleRom, RomError};
use crate::sprites::Facing;
use crate::tables::tables_for;

/// Bitmask bit for the Power Bracelet (`weapon_id = 0x00`, `1 << 0`, `06:4FB1` S).
pub const POWER_BRACELET_WEAPON_MASK: u16 = 0x0001;

/// Bitmask bit for the Wooden Sword (`weapon_id = 0x01`, `1 << 1`).
pub const WOODEN_SWORD_WEAPON_MASK: u16 = 0x0002;

/// Bitmask bit for Bombs (`weapon_id = 0x04`, `1 << 4`, `07:551A` S).
pub const BOMB_WEAPON_MASK: u16 = 0x0010;

/// Bitmask bit for Ember Seeds (`weapon_id = 0x0C`, `1 << 12`, `07:4EB6` S).
pub const EMBER_SEED_WEAPON_MASK: u16 = 0x1000;

/// Exact 9-point bomb blast tile-probe offsets `(dx, dy)` from `07:551F..07:5539` S.
pub const BOMB_BLAST_TILE_PROBES: [(i8, i8); 9] = [
    (-13, -13),
    (12, -13),
    (12, 12),
    (-13, 12),
    (0, -13),
    (12, 0),
    (0, 12),
    (-13, 0),
    (0, 0),
];

/// Sound effect ID played by `06:4789` when breaking a tile with SFX flag (`b3 & 0x40`) set.
pub const BREAK_TILE_SFX_ID: u8 = 0x4D;

/// A single breakable metatile rule for a collision group (`0..=5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BreakableTileRule {
    pub tile_id: u8,
    pub action_idx: u8,
    pub weapon_mask: u16,
    pub drop_category: u8,
    pub particle_interaction_id: Option<u8>,
    pub particle_subid: u8,
    pub sfx_id: Option<u8>,
    pub replacement_tile_id: u8,
}

/// Relative pixel probe offset `(offset_x, offset_y)` from Link's center for Wooden Sword tile cutting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwordTileProbe {
    pub offset_x: i8,
    pub offset_y: i8,
}

/// Sword swing collision box `[radius_y, radius_x, offset_y, offset_x]` from Bank `07`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwordHitbox {
    pub radius_y: u8,
    pub radius_x: u8,
    pub offset_y: i8,
    pub offset_x: i8,
}

/// Loads all breakable tile rules for collision `group` (`0..=5`, where `0` is overworld).
pub fn load_breakable_tile_rules(
    rom: &OracleRom,
    group: u8,
) -> Result<Vec<BreakableTileRule>, RomError> {
    if group >= 6 {
        return Err(RomError::InvalidFormat(format!(
            "breakable tile collision group {group} out of range (expected 0..6)"
        )));
    }
    let spec = tables_for(rom.game_id());
    let bank = spec.breakable_tile_group_table.bank();
    let list_ptr = rom.read_u16_le(spec.breakable_tile_group_table.offset(u16::from(group) * 2))?;
    let mut cur = BankAddr::new(bank, list_ptr);

    let mut rules = Vec::new();
    let mut terminated = false;
    for _ in 0..256 {
        let tile_id = rom.read_u8(cur)?;
        if tile_id == 0x00 {
            terminated = true;
            break;
        }
        let action_idx = rom.read_u8(cur.offset(1))?;
        cur = cur.offset(2);

        if action_idx >= spec.breakable_action_count {
            return Err(RomError::InvalidFormat(format!(
                "breakable tile action_idx 0x{action_idx:02X} out of range for {} (count={})",
                rom.game_id(),
                spec.breakable_action_count
            )));
        }
        let action_addr = spec.breakable_action_table.offset(u16::from(action_idx) * 5);
        let act = rom.slice(action_addr, 5)?;
        let weapon_mask = u16::from_le_bytes([act[0], act[1]]);
        let drop_category = (act[2] >> 4) & 0x0F;
        let particle_raw = act[3] & 0x1F;
        let (particle_interaction_id, particle_subid) = if particle_raw == 0x1F {
            (None, 0)
        } else {
            (Some(particle_raw & 0x0F), (particle_raw >> 4) & 0x01)
        };
        let sfx_id = if (act[3] & 0x40) != 0 {
            Some(BREAK_TILE_SFX_ID)
        } else {
            None
        };
        let replacement_tile_id = act[4];

        rules.push(BreakableTileRule {
            tile_id,
            action_idx,
            weapon_mask,
            drop_category,
            particle_interaction_id,
            particle_subid,
            sfx_id,
            replacement_tile_id,
        });
    }

    if !terminated {
        return Err(RomError::InvalidFormat(format!(
            "breakable tile list for group {group} lacked 0x00 terminator within 256 entries"
        )));
    }

    Ok(rules)
}

/// Looks up the breakable tile rule for `tile_id` in collision `group` (`0..=5`).
pub fn lookup_breakable_tile(
    rom: &OracleRom,
    group: u8,
    tile_id: u8,
) -> Result<Option<BreakableTileRule>, RomError> {
    if group >= 6 {
        return Err(RomError::InvalidFormat(format!(
            "breakable tile collision group {group} out of range (expected 0..6)"
        )));
    }
    if tile_id == 0x00 {
        return Ok(None);
    }
    let rules = load_breakable_tile_rules(rom, group)?;
    Ok(rules.into_iter().find(|r| r.tile_id == tile_id))
}

/// Returns `(weapon_mask, probes)` for the Wooden Sword at `(facing, swing_phase)`:
/// - `swing_phase` `0..=2` maps to `(windup, diagonal, full thrust)` matching the real ROM
///   `07:5D92` / `07:600E` sweep angles (`Up: [2,1,0]`, `Right: [0,1,2]`, `Down: [6,5,4]`,
///   `Left: [0,7,6]`) and `07:5f79` / `07:61fa` probe offsets.
/// - `swing_phase >= 3` returns all 3 sweep probes for the facing direction.
pub fn wooden_sword_tile_probes(
    rom: &OracleRom,
    facing: Facing,
    swing_phase: u8,
) -> Result<(u16, Vec<SwordTileProbe>), RomError> {
    let spec = tables_for(rom.game_id());
    let read_dir = |dir_idx: usize| -> Result<SwordTileProbe, RomError> {
        let addr = spec.sword_tile_probe_table.offset((dir_idx as u16) * 2);
        let pair = rom.slice(addr, 2)?;
        Ok(SwordTileProbe {
            offset_y: pair[0] as i8,
            offset_x: pair[1] as i8,
        })
    };

    // Authentic `07:5D92` S / `07:600E` A 3-step sweep angles per facing direction.
    let sweep: [usize; 3] = match facing {
        Facing::Up => [2, 1, 0],
        Facing::Right => [0, 1, 2],
        Facing::Down => [6, 5, 4],
        Facing::Left => [0, 7, 6],
    };
    let probes = if swing_phase <= 2 {
        vec![read_dir(sweep[usize::from(swing_phase)])?]
    } else {
        sweep
            .into_iter()
            .map(read_dir)
            .collect::<Result<Vec<_>, _>>()?
    };

    Ok((WOODEN_SWORD_WEAPON_MASK, probes))
}

/// Reads a sword swing hitbox `[radius_y, radius_x, offset_y, offset_x]` from `07:5e79`/`07:60fa`.
pub fn wooden_sword_hitbox(rom: &OracleRom, pose_idx: u8) -> Result<SwordHitbox, RomError> {
    let spec = tables_for(rom.game_id());
    if pose_idx >= spec.sword_hitbox_count {
        return Err(RomError::InvalidFormat(format!(
            "sword hitbox pose_idx {pose_idx} out of range for {} (count={})",
            rom.game_id(),
            spec.sword_hitbox_count
        )));
    }
    let addr = spec.sword_hitbox_table.offset(u16::from(pose_idx) * 4);
    let b = rom.slice(addr, 4)?;
    Ok(SwordHitbox {
        radius_y: b[0],
        radius_x: b[1],
        offset_y: b[2] as i8,
        offset_x: b[3] as i8,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::rom::{compute_header_checksum, GameId, BANK_SIZE, EXPECTED_ROM_SIZE};

    fn synthetic_seasons_rom_with(fill: impl FnOnce(&mut [u8])) -> OracleRom {
        let mut bytes = vec![0u8; EXPECTED_ROM_SIZE];
        bytes[0x13F..0x143].copy_from_slice(b"AZ7E");
        fill(&mut bytes);
        bytes[0x14D] = compute_header_checksum(&bytes);
        OracleRom::from_bytes(PathBuf::from("synthetic.gbc"), bytes).unwrap()
    }

    #[test]
    fn rejects_invalid_group_action_idx_and_pose_idx() {
        let rom = synthetic_seasons_rom_with(|bytes| {
            let spec = tables_for(GameId::Seasons);
            let group_table_off =
                usize::from(spec.breakable_tile_group_table.bank()) * BANK_SIZE
                    + usize::from(spec.breakable_tile_group_table.cpu_addr() - 0x4000);
            // Group 0 list at 06:4000 with an invalid action_idx (= breakable_action_count)
            bytes[group_table_off..group_table_off + 2].copy_from_slice(&0x4000u16.to_le_bytes());
            let list0 = usize::from(spec.breakable_tile_group_table.bank()) * BANK_SIZE;
            bytes[list0] = 0xC4;
            bytes[list0 + 1] = spec.breakable_action_count;
            bytes[list0 + 2] = 0x00;

            // Group 1 list at 06:4100 with 256 non-zero entries and no 0x00 terminator
            bytes[group_table_off + 2..group_table_off + 4]
                .copy_from_slice(&0x4100u16.to_le_bytes());
            let list1 = list0 + 0x0100;
            for i in 0..256 {
                bytes[list1 + i * 2] = 0xC4;
                bytes[list1 + i * 2 + 1] = 0x00;
            }
        });

        assert!(matches!(
            wooden_sword_hitbox(&rom, 36),
            Err(RomError::InvalidFormat(_))
        ));
        assert!(matches!(
            lookup_breakable_tile(&rom, 6, 0x00),
            Err(RomError::InvalidFormat(_))
        ));
        assert!(matches!(
            load_breakable_tile_rules(&rom, 0),
            Err(RomError::InvalidFormat(_))
        ));
        assert!(matches!(
            load_breakable_tile_rules(&rom, 1),
            Err(RomError::InvalidFormat(_))
        ));
    }
}
