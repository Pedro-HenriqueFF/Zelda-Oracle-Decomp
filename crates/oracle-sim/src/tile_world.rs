//! Read-only world tile queries (`TileWorld`) and ROM-backed simulation data providers
//! (`SimDataProvider`, `RomSimProvider`) bridging M1's `oracle-rom` tables cleanly into
//! headless-testable `oracle-sim` gameplay.

use std::collections::HashMap;

use oracle_rom::chests::{
    lookup_room_chest, lookup_rupee_value, lookup_signpost_text, lookup_treasure_object,
    SIGNPOST_FALLBACK_TEXT,
};
use oracle_rom::drops::{
    lookup_enemy_drop_spec, lookup_tile_drop_spec, part01_pickup_info, DropKind, DropSpec,
    PickupInfo,
};
use oracle_rom::enemies::{lookup_enemy_stats, lookup_part_stats, EnemyStatEntry, PartStatEntry};
use oracle_rom::scripts::{
    decode_script_instruction, load_shop_item, resolve_npc_script, NpcScriptBinding,
    ScriptInstruction, ShopItemEntry,
};
use oracle_rom::sprites::Facing;
use oracle_rom::tiles_breakable::{
    load_breakable_tile_rules, wooden_sword_tile_probes, BreakableTileRule, SwordTileProbe,
    WOODEN_SWORD_WEAPON_MASK,
};
use oracle_rom::warps::TileHazard;
use oracle_rom::OracleRom;
use oracle_world::RoomCoord;

use crate::CollisionWorld;

/// Extended world query interface supplying metatile IDs and collision group for interactive
/// tile mechanics (cutting bushes, grass, flowers, etc.) alongside `$DB00` solidity.
pub trait TileWorld: CollisionWorld {
    /// Returns `(room, tile_col, tile_row, metatile_id)` at world pixel `(wx, wy)`, or `None`
    /// if outside playable rooms.
    fn tile_at_world_px(&self, wx: i32, wy: i32) -> Option<(RoomCoord, u8, u8, u8)>;

    /// Collision group index (`0..=5`, where `0` is outdoor overworld) for breakable tile lookup.
    fn collision_group(&self) -> u8 {
        0
    }

    /// Exact ROM tileset `collision_type` (`wActiveCollisions`, `0..=5`) at world pixel `(wx, wy)`.
    /// Defaults to [`Self::collision_group`], while live GPU chunks return their exact
    /// `tileset.header.collision_type` so caves, dungeons, and overworlds match Bank `01`/`05`/`06`.
    fn collision_type_at_world_px(&self, _wx: i32, _wy: i32) -> u8 {
        self.collision_group()
    }
}

/// Resolved treasure chest reward decoded from `chestData` (`00:109A`/`00:10CC`) +
/// `treasureObjectData` (`15:5129`/`16:5332`) + `rupeeValues` (`00:176A`/`00:1791`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChestRewardInfo {
    pub treasure_id: u8,
    pub treasure_subid: u8,
    pub param: u8,
    pub rupees: u16,
    pub keys: u8,
    pub text_index: Option<u8>,
    /// Exact SM83 `09:4211` hold-up pose: `None` = chest-float only (`collect_mode == 0`),
    /// `Some(false)` = 1-hand (`1A:4DA0`), `Some(true)` = 2-hand (`1A:4DE0`).
    pub hold_up_pose: Option<bool>,
    pub gfx_index: u8,
}

/// Abstract read-only provider for ROM gameplay data (enemy stats, drop tables, pickup rewards,
/// breakable tile rules, and sword tile probes) so `oracle-sim` works both directly against live
/// `.gbc` ROMs and in standalone synthetic unit tests.
pub trait SimDataProvider {
    fn game_id(&self) -> oracle_rom::GameId {
        oracle_rom::GameId::Seasons
    }
    fn enemy_stats(&self, enemy_id: u8, subid: u8) -> Option<EnemyStatEntry>;
    fn part_stats(&self, _part_id: u8) -> Option<PartStatEntry> {
        None
    }
    fn enemy_drop_spec(&self, enemy_id: u8) -> Option<DropSpec>;
    fn tile_drop_spec(&self, drop_category: u8) -> Option<DropSpec>;
    fn pickup_info(&self, subid: u8) -> Option<PickupInfo>;
    fn breakable_tile(&self, collision_group: u8, tile_id: u8) -> Option<BreakableTileRule>;
    fn sword_tile_probes(&self, facing: Facing, swing_phase: u8) -> (u16, Vec<SwordTileProbe>);
    fn is_warp_door_tile(&self, _collision_group: u8, _tile_id: u8) -> bool {
        false
    }
    fn cliff_ledge_direction(&self, _collision_group: u8, _tile_id: u8) -> Option<Facing> {
        None
    }
    fn tile_hazard(&self, collision_group: u8, tile_id: u8) -> TileHazard {
        if crate::is_pit_tile(tile_id, collision_group) {
            TileHazard::Pit
        } else if tile_id == 0xD0 {
            TileHazard::ShallowWater
        } else if tile_id == 0xF8 || (collision_group == 0 && tile_id == 0xF9) {
            TileHazard::TallGrass
        } else if tile_id >= 0xFA {
            TileHazard::DeepWater
        } else {
            TileHazard::None
        }
    }
    /// Looks up `(text_group, text_index)` for a signpost (`0xF2`) at `(group, room_id, tile_pos)`
    /// (`06:40BC..06:40EE`).
    fn signpost_text(&self, _group: u8, _room_id: u8, _tile_pos: u8) -> (u8, u8) {
        SIGNPOST_FALLBACK_TEXT
    }
    /// Looks up the real ROM chest contents for `(group, room_id)` (`00:109A` S / `00:10CC` A).
    fn chest_reward(&self, _group: u8, _room_id: u8) -> Option<ChestRewardInfo> {
        None
    }
    /// Decodes a single Oracle Script instruction at `(bank, pc)`.
    fn decode_script(
        &self,
        _bank: u8,
        _pc: u16,
        _has_high_text_index: bool,
    ) -> Option<(ScriptInstruction, u16)> {
        None
    }
    /// Resolves the ROM script binding for an NPC Interaction `(interaction_id, subid)`.
    fn resolve_npc_script(&self, _interaction_id: u8, _subid: u8) -> Option<NpcScriptBinding> {
        None
    }
    /// Loads a shop item's price & treasure reward from Bank `08`/`09`.
    fn shop_item(&self, _subid: u8) -> Option<ShopItemEntry> {
        None
    }
    /// Resolves a `treasureObjectData` reward for `(treasure_id, subid)`.
    fn treasure_reward(&self, _treasure_id: u8, _subid: u8) -> Option<ChestRewardInfo> {
        None
    }
    /// Bank `03` (`03:404B`) 32-direction 8.8 fixed-point velocity lookup (`00:1FFF` S / `00:2041` A).
    fn speed_vec_32dir(&self, speed: u8, angle: u8) -> (i32, i32) {
        crate::behaviors::bank03_speed_vec(speed, angle)
    }
}

/// Live ROM-backed `SimDataProvider` reading all stats, drops, breakable tile rules, and probes
/// directly from an `OracleRom` (`AZ7E` Seasons or `AZ8E` Ages).
pub struct RomSimProvider<'a> {
    rom: &'a OracleRom,
    breakable_cache: HashMap<u8, Vec<BreakableTileRule>>,
}

impl<'a> RomSimProvider<'a> {
    pub fn new(rom: &'a OracleRom) -> Self {
        let mut breakable_cache = HashMap::new();
        for group in 0..6u8 {
            if let Ok(rules) = load_breakable_tile_rules(rom, group) {
                breakable_cache.insert(group, rules);
            }
        }
        Self {
            rom,
            breakable_cache,
        }
    }

    pub fn rom(&self) -> &'a OracleRom {
        self.rom
    }
}

impl SimDataProvider for RomSimProvider<'_> {
    fn game_id(&self) -> oracle_rom::GameId {
        self.rom.game_id()
    }

    fn enemy_stats(&self, enemy_id: u8, subid: u8) -> Option<EnemyStatEntry> {
        lookup_enemy_stats(self.rom, enemy_id, subid).ok()
    }

    fn part_stats(&self, part_id: u8) -> Option<PartStatEntry> {
        lookup_part_stats(self.rom, part_id).ok()
    }

    fn enemy_drop_spec(&self, enemy_id: u8) -> Option<DropSpec> {
        lookup_enemy_drop_spec(self.rom, enemy_id).ok().flatten()
    }

    fn tile_drop_spec(&self, drop_category: u8) -> Option<DropSpec> {
        lookup_tile_drop_spec(self.rom, drop_category).ok().flatten()
    }

    fn pickup_info(&self, subid: u8) -> Option<PickupInfo> {
        part01_pickup_info(self.rom, subid).ok()
    }

    fn breakable_tile(&self, collision_group: u8, tile_id: u8) -> Option<BreakableTileRule> {
        self.breakable_cache
            .get(&collision_group)?
            .iter()
            .copied()
            .find(|r| r.tile_id == tile_id)
    }

    fn sword_tile_probes(&self, facing: Facing, swing_phase: u8) -> (u16, Vec<SwordTileProbe>) {
        wooden_sword_tile_probes(self.rom, facing, swing_phase)
            .unwrap_or_else(|_| (WOODEN_SWORD_WEAPON_MASK, default_sword_probes(facing, swing_phase)))
    }

    fn is_warp_door_tile(&self, collision_group: u8, tile_id: u8) -> bool {
        oracle_rom::warps::is_warp_door_tile(self.rom, collision_group, tile_id).unwrap_or(false)
    }

    fn cliff_ledge_direction(&self, collision_group: u8, tile_id: u8) -> Option<Facing> {
        oracle_rom::warps::cliff_ledge_direction(self.rom, collision_group, tile_id)
            .ok()
            .flatten()
    }

    fn tile_hazard(&self, collision_group: u8, tile_id: u8) -> TileHazard {
        oracle_rom::warps::tile_hazard(self.rom, collision_group, tile_id)
            .unwrap_or(TileHazard::None)
    }

    fn signpost_text(&self, group: u8, room_id: u8, tile_pos: u8) -> (u8, u8) {
        lookup_signpost_text(self.rom, group, room_id, tile_pos).unwrap_or(SIGNPOST_FALLBACK_TEXT)
    }

    fn chest_reward(&self, group: u8, room_id: u8) -> Option<ChestRewardInfo> {
        // Mirror `00:109A` / `00:10CC`: if room isn't in `chestData` (e.g. sandbox room 0xCC),
        // fall back to `0x28:0x03` (20 Rupees) so chests always show real ROM item-get text!
        let (treasure_id, treasure_subid) = match lookup_room_chest(self.rom, group, room_id) {
            Ok(Some(c)) => (c.treasure_id, c.treasure_subid),
            _ => (0x28, 0x03),
        };
        self.treasure_reward(treasure_id, treasure_subid)
    }

    fn decode_script(
        &self,
        bank: u8,
        pc: u16,
        has_high_text_index: bool,
    ) -> Option<(ScriptInstruction, u16)> {
        decode_script_instruction(self.rom, bank, pc, has_high_text_index).ok()
    }

    fn resolve_npc_script(&self, interaction_id: u8, subid: u8) -> Option<NpcScriptBinding> {
        resolve_npc_script(self.rom, interaction_id, subid)
    }

    fn shop_item(&self, subid: u8) -> Option<ShopItemEntry> {
        load_shop_item(self.rom, subid)
    }

    fn treasure_reward(&self, treasure_id: u8, treasure_subid: u8) -> Option<ChestRewardInfo> {
        let info = lookup_treasure_object(self.rom, treasure_id, treasure_subid).ok()?;
        let rupees = if treasure_id == 0x28 {
            lookup_rupee_value(self.rom, info.param).unwrap_or(20)
        } else {
            0
        };
        let keys = if treasure_id == 0x30 {
            info.param.max(1)
        } else {
            0
        };
        Some(ChestRewardInfo {
            treasure_id,
            treasure_subid,
            param: info.param,
            rupees,
            keys,
            text_index: info.text_index,
            hold_up_pose: info.link_hold_up_pose(),
            gfx_index: info.gfx_index,
        })
    }

    fn speed_vec_32dir(&self, speed: u8, angle: u8) -> (i32, i32) {
        oracle_rom::tables::lookup_speed_vec_32dir(self.rom, speed, angle)
    }
}

/// Lightweight ROM-less `SimDataProvider` fallback used by pure unit tests or calls without an
/// attached `RomSimProvider`.
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultSimProvider;

impl SimDataProvider for DefaultSimProvider {
    fn enemy_stats(&self, enemy_id: u8, _subid: u8) -> Option<EnemyStatEntry> {
        let (hp, dmg, rx, ry) = match enemy_id {
            0x09 => (1, 2, 6, 6), // Octorok
            0x0B => (3, 4, 6, 6), // Leever
            0x0C => (3, 4, 6, 6), // Arrow Moblin
            0x12 => (8, 8, 6, 6), // Gibdo
            0x1B => (2, 4, 6, 6), // Spiny Beetle
            0x20 => (2, 4, 6, 6), // Masked Moblin
            0x31 => (2, 4, 6, 6), // Stalfos
            0x32 => (1, 4, 6, 4), // Keese
            0x34 => (2, 4, 6, 6), // Zol
            0x3D => (3, 6, 6, 6), // Sword/Pig Moblin
            0x43 => (1, 4, 2, 2), // Gel
            _ => (2, 2, 6, 6),
        };
        Some(EnemyStatEntry {
            gfx_id: 1,
            collision_mode: 0,
            collision_type_bit7: false,
            stat_idx: 0,
            collision_radius_y: ry,
            collision_radius_x: rx,
            contact_damage_quarter_hearts: dmg,
            health: hp,
            oam_tile_base: 0,
            oam_flags: 0,
        })
    }

    fn enemy_drop_spec(&self, _enemy_id: u8) -> Option<DropSpec> {
        Some(DropSpec {
            prob_idx: 0,
            prob_mask: [0x55; 8], // 50% drop rate
            pool_idx: 0,
            pool: [
                0x01, 0x02, 0x01, 0x02, 0x02, 0x03, 0x01, 0x02,
                0x01, 0x02, 0x02, 0x01, 0x02, 0x03, 0x01, 0x02,
                0x01, 0x02, 0x01, 0x02, 0x02, 0x03, 0x01, 0x02,
                0x01, 0x02, 0x02, 0x01, 0x02, 0x03, 0x01, 0x02,
            ],
        })
    }

    fn tile_drop_spec(&self, drop_category: u8) -> Option<DropSpec> {
        if drop_category == 0 {
            return None;
        }
        self.enemy_drop_spec(0)
    }

    fn pickup_info(&self, subid: u8) -> Option<PickupInfo> {
        let kind = DropKind::from_part01_subid(subid);
        let (treasure_id, heal, rupees, ammo) = match kind {
            DropKind::Fairy => (0x29, 24, 0, 0),
            DropKind::Heart => (0x29, 4, 0, 0),
            DropKind::GreenRupee => (0x28, 0, 1, 0),
            DropKind::BlueRupee => (0x28, 0, 5, 0),
            DropKind::Bombs => (0x03, 0, 0, 4),
            DropKind::EmberSeed
            | DropKind::ScentSeed
            | DropKind::PegasusSeed
            | DropKind::GaleSeed
            | DropKind::MysterySeed => (0x20, 0, 0, 4),
            DropKind::Other(_) => return None,
        };
        Some(PickupInfo {
            subid,
            kind,
            treasure_id,
            heal_quarter_hearts: heal,
            rupee_value: rupees,
            ammo_amount: ammo,
            oam_tile: 0,
            oam_flags: 0,
        })
    }

    fn breakable_tile(&self, _collision_group: u8, _tile_id: u8) -> Option<BreakableTileRule> {
        None
    }

    fn sword_tile_probes(&self, facing: Facing, swing_phase: u8) -> (u16, Vec<SwordTileProbe>) {
        (WOODEN_SWORD_WEAPON_MASK, default_sword_probes(facing, swing_phase))
    }
}

/// Fallback 8-direction probe offsets matching Bank `07:5F79` (`AZ7E`) / `07:61FA` (`AZ8E`).
pub fn default_sword_probes(facing: Facing, swing_phase: u8) -> Vec<SwordTileProbe> {
    const TABLE: [(i8, i8); 8] = [
        (0, -16),  // Up
        (14, -14), // Up-Right
        (16, 0),   // Right
        (14, 14),  // Down-Right
        (0, 16),   // Down
        (-14, 14), // Down-Left
        (-16, 0),  // Left
        (-14, -14),// Up-Left
    ];
    let base = facing.index() * 2 + 6;
    if swing_phase <= 2 {
        let (ox, oy) = TABLE[(base + usize::from(swing_phase)) % 8];
        vec![SwordTileProbe {
            offset_x: ox,
            offset_y: oy,
        }]
    } else {
        (0..3)
            .map(|p| {
                let (ox, oy) = TABLE[(base + p) % 8];
                SwordTileProbe {
                    offset_x: ox,
                    offset_y: oy,
                }
            })
            .collect()
    }
}
