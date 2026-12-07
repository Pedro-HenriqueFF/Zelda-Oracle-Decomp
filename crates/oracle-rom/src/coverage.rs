//! ROM-generated machine-readable coverage ledger (`docs/coverage.toml`) and weighted
//! parity dashboard for `oracle-inspect coverage --init / --status`.
//!
//! Reads the actual code/jump tables from both Oracle of Seasons (`AZ7E`) and Oracle of Ages
//! (`AZ8E`) with zero external TOML dependencies.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::rom::{BankAddr, GameId, OracleRom, RomError};
use crate::tables::tables_for;

/// Verification status of a single ROM item, enemy, part, interaction, script opcode, dungeon,
/// or core mechanic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageStatus {
    Todo,
    Implemented,
    TraceVerified,
}

impl CoverageStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Implemented => "implemented",
            Self::TraceVerified => "trace-verified",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim() {
            "todo" => Ok(Self::Todo),
            "implemented" => Ok(Self::Implemented),
            "trace-verified" => Ok(Self::TraceVerified),
            other => Err(format!("invalid coverage status: {other:?}")),
        }
    }

    pub const fn weight_score(self) -> f64 {
        match self {
            Self::Todo => 0.0,
            Self::Implemented => 0.5,
            Self::TraceVerified => 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageEntry {
    pub category: String,
    pub id: String,
    pub name: String,
    pub status: CoverageStatus,
    pub seasons_addr: String,
    pub ages_addr: String,
    pub notes: String,
}

#[derive(Debug, Clone, Default)]
pub struct CoverageLedger {
    pub entries: Vec<CoverageEntry>,
}

impl CoverageLedger {
    /// Serializes the ledger back to `docs/coverage.toml` format.
    pub fn to_toml(&self) -> String {
        let mut out = String::with_capacity(64 * 1024);
        let _ = writeln!(out, "# Unified Zelda Oracle Engine — ROM-Generated Coverage Ledger");
        let _ = writeln!(
            out,
            "# Generated from AZ7E (Seasons) and AZ8E (Ages) via `oracle-inspect coverage --init`."
        );
        let _ = writeln!(
            out,
            "# Statuses: \"todo\" | \"implemented\" | \"trace-verified\" (PyBoy WRAM/OAM diffed)."
        );
        let _ = writeln!(
            out,
            "# Note: script_opcode_table (0B:4009 S / 0C:4009 A) has 125 entries (0x80..=0xFC) plus 0x00 and 0x01..=0x7F."
        );
        let _ = writeln!(out);
        for e in &self.entries {
            write_entry(
                &mut out,
                &e.category,
                &e.id,
                &e.name,
                e.status,
                &e.seasons_addr,
                &e.ages_addr,
                &e.notes,
            );
        }
        out
    }

    /// Preserves previously updated `status` and non-empty `notes` from `existing` by `(category, id)`.
    pub fn merge_existing(&mut self, existing: &CoverageLedger) {
        let mut prev: BTreeMap<(&str, &str), &CoverageEntry> = BTreeMap::new();
        for e in &existing.entries {
            prev.insert((e.category.as_str(), e.id.as_str()), e);
        }
        for e in &mut self.entries {
            if let Some(old) = prev.get(&(e.category.as_str(), e.id.as_str())) {
                e.status = old.status;
                if !old.notes.is_empty() {
                    e.notes = old.notes.clone();
                }
            }
        }
    }

    /// Updates a single entry's status (and optionally notes) by `(category, id)`.
    pub fn set_entry(
        &mut self,
        category: &str,
        id: &str,
        status: CoverageStatus,
        notes: Option<&str>,
    ) -> Result<(), String> {
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.category == category && e.id.eq_ignore_ascii_case(id))
        else {
            return Err(format!("coverage entry {category}.{id} not found"));
        };
        entry.status = status;
        if let Some(n) = notes {
            entry.notes = n.to_string();
        }
        Ok(())
    }
}

/// Resolves `itemCodeTable[id]` (`07:48AA` S / `07:48C2` A).
pub fn resolve_item_code_addr(rom: &OracleRom, id: u8) -> Result<BankAddr, RomError> {
    let spec = tables_for(rom.game_id());
    if id >= spec.item_count {
        return Err(RomError::InvalidFormat(format!(
            "item id 0x{id:02X} out of range (count={})",
            spec.item_count
        )));
    }
    let ptr = rom.read_u16_le(spec.item_code_table.offset(u16::from(id) * 2))?;
    let bank = if ptr < 0x4000 { 0x00 } else { spec.item_code_table.bank() };
    Ok(BankAddr::new(bank, ptr))
}

/// Resolves `enemyCodeTable[id]` (`00:2F16` S / `00:2F34` A).
pub fn resolve_enemy_code_addr(rom: &OracleRom, id: u8) -> Result<BankAddr, RomError> {
    let spec = tables_for(rom.game_id());
    if id >= spec.enemy_count {
        return Err(RomError::InvalidFormat(format!(
            "enemy id 0x{id:02X} out of range (count={})",
            spec.enemy_count
        )));
    }
    let ptr = rom.read_u16_le(spec.enemy_code_table.offset(u16::from(id) * 2))?;
    let bank = if ptr < 0x4000 {
        0x00
    } else {
        match rom.game_id() {
            GameId::Seasons => {
                if id < 0x08 { 0x0F } else if id < 0x30 { 0x0C } else if id < 0x70 { 0x0D } else { 0x0E }
            }
            GameId::Ages => {
                if id < 0x08 { 0x10 } else if id < 0x30 { 0x0D } else if id < 0x70 { 0x0E } else { 0x0F }
            }
        }
    };
    Ok(BankAddr::new(bank, ptr))
}

/// Resolves `partCodeTable[id]` (`10:6223` S / `11:5E9F` A).
pub fn resolve_part_code_addr(rom: &OracleRom, id: u8) -> Result<BankAddr, RomError> {
    let spec = tables_for(rom.game_id());
    if id >= spec.part_count {
        return Err(RomError::InvalidFormat(format!(
            "part id 0x{id:02X} out of range (count={})",
            spec.part_count
        )));
    }
    let ptr = rom.read_u16_le(spec.part_code_table.offset(u16::from(id) * 2))?;
    let bank = if ptr < 0x4000 { 0x00 } else { spec.part_code_table.bank() };
    Ok(BankAddr::new(bank, ptr))
}

/// Resolves `interactionCodeTable[id]` (`00:3B60` S / `00:3B8B` A).
pub fn resolve_interaction_code_addr(rom: &OracleRom, id: u8) -> Result<BankAddr, RomError> {
    let spec = tables_for(rom.game_id());
    if id >= spec.interaction_count {
        return Err(RomError::InvalidFormat(format!(
            "interaction id 0x{id:02X} out of range (count={})",
            spec.interaction_count
        )));
    }
    let ptr = rom.read_u16_le(spec.interaction_code_table.offset(u16::from(id) * 2))?;
    let bank = if ptr < 0x4000 {
        0x00
    } else {
        match rom.game_id() {
            GameId::Seasons => {
                if id < 0x5E { 0x08 } else if id < 0x89 { 0x09 } else if id < 0xC8 { 0x0A } else if id < 0xD8 { 0x0F } else { 0x15 }
            }
            GameId::Ages => {
                if id < 0x3E { 0x08 } else if id < 0x67 { 0x09 } else if id < 0x98 { 0x0A } else if id < 0xDC { 0x0B } else { 0x10 }
            }
        }
    };
    Ok(BankAddr::new(bank, ptr))
}

/// Resolves `script_opcode_table` (`0B:4009` S / `0C:4009` A, 125 entries `0x80..=0xFC` plus `0x00` and `0x01..=0x7F`).
pub fn resolve_script_opcode_addr(rom: &OracleRom, op: u8) -> Result<BankAddr, RomError> {
    let spec = tables_for(rom.game_id());
    if op == 0x00 {
        return Ok(match rom.game_id() {
            GameId::Seasons => BankAddr::new(0x00, 0x24D2),
            GameId::Ages => BankAddr::new(0x00, 0x2518),
        });
    }
    if op < 0x80 {
        return Ok(BankAddr::new(spec.script_bank, 0x419D));
    }
    let idx = op - 0x80;
    if idx >= spec.script_opcode_count {
        return Err(RomError::InvalidFormat(format!(
            "script opcode 0x{op:02X} out of table range (0x80..=0xFC)"
        )));
    }
    let ptr = rom.read_u16_le(spec.script_opcode_table.offset(u16::from(idx) * 2))?;
    Ok(BankAddr::new(spec.script_bank, ptr))
}

fn known_item_name(id: u8) -> String {
    match id {
        0x00 => "ITEM_NONE".into(),
        0x01 => "ITEM_SHIELD".into(),
        0x02 => "ITEM_PUNCH".into(),
        0x03 => "ITEM_BOMB".into(),
        0x04 => "ITEM_CANE_OF_SOMARIA".into(),
        0x05 => "ITEM_SWORD".into(),
        0x06 => "ITEM_BOOMERANG".into(),
        0x07 => "ITEM_ROD_OF_SEASONS".into(),
        0x08 => "ITEM_MAGNET_GLOVES".into(),
        0x0C => "ITEM_BIGGORON_SWORD".into(),
        0x0D => "ITEM_BOMBCHU".into(),
        0x11 => "ITEM_HARP_OF_AGES".into(),
        0x13 => "ITEM_SLINGSHOT_OR_SHOOTER".into(),
        0x15 => "ITEM_SHOVEL".into(),
        0x16 => "ITEM_BRACELET".into(),
        0x17 => "ITEM_FEATHER".into(),
        0x19 => "ITEM_SEED_SATCHEL".into(),
        0x20 => "ITEM_EMBER_SEED".into(),
        0x21 => "ITEM_SCENT_SEED".into(),
        0x22 => "ITEM_PEGASUS_SEED".into(),
        0x23 => "ITEM_GALE_SEED".into(),
        0x24 => "ITEM_MYSTERY_SEED".into(),
        _ => format!("ITEM_0x{id:02X}"),
    }
}

fn known_enemy_name(id: u8) -> String {
    match id {
        0x09 => "ENEMY_OCTOROK".into(),
        0x0A => "ENEMY_BOOMERANG_MOBLIN".into(),
        0x0B => "ENEMY_LEEVER".into(),
        0x0C => "ENEMY_ARROW_MOBLIN".into(),
        0x12 => "ENEMY_GIBDO".into(),
        0x1A => "ENEMY_SAND_CRAB".into(),
        0x1B => "ENEMY_SPINY_BEETLE".into(),
        0x1E => "ENEMY_HARDHAT_BEETLE".into(),
        0x20 => "ENEMY_ARROW_MASKED_MOBLIN".into(),
        0x21 => "ENEMY_ARROW_DARKNUT".into(),
        0x22 => "ENEMY_ARROW_SHROUDED_STALFOS".into(),
        0x31 => "ENEMY_STALFOS".into(),
        0x32 => "ENEMY_KEESE".into(),
        0x34 => "ENEMY_ZOL".into(),
        0x3D => "ENEMY_SWORD_MOBLIN".into(),
        0x43 => "ENEMY_GEL".into(),
        0x48 => "ENEMY_SWORD_DARKNUT".into(),
        0x49 => "ENEMY_SWORD_SHROUDED_STALFOS".into(),
        0x4A => "ENEMY_SWORD_MASKED_MOBLIN".into(),
        0x59 => "ENEMY_DROP_WATCHER".into(),
        _ => format!("ENEMY_0x{id:02X}"),
    }
}

fn known_part_name(id: u8) -> String {
    match id {
        0x01 => "PART_ITEM_DROP".into(),
        0x18 => "PART_OCTOROK_PROJECTILE".into(),
        0x1A => "PART_ENEMY_ARROW".into(),
        0x1C => "PART_STALFOS_BONE".into(),
        0x1D => "PART_ENEMY_SWORD".into(),
        _ => format!("PART_0x{id:02X}"),
    }
}

fn known_interaction_name(id: u8) -> String {
    match id {
        0x00 => "INTERAC_BUSH_LEAVES".into(),
        0x02 => "INTERAC_KILLENEMYPUFF".into(),
        0x3D => "INTERAC_VILLAGER_0x3D".into(),
        0x44 => "INTERAC_VILLAGER_0x44".into(),
        0x46 => "INTERAC_SHOPKEEPER".into(),
        0x47 => "INTERAC_SHOP_ITEM".into(),
        0x60 => "INTERAC_TREASURE".into(),
        0x89 => "INTERAC_VASU".into(),
        0xB6 => "INTERAC_GASHA_SPOT".into(),
        _ => format!("INTERAC_0x{id:02X}"),
    }
}

fn is_implemented_script_opcode(op: u8) -> bool {
    matches!(
        op,
        0x00 | 0x01
            | 0x80..=0x85
            | 0x88..=0x8D
            | 0x8E
            | 0x90
            | 0x93..=0xB1
            | 0xB5..=0xB6
            | 0xB8..=0xB9
            | 0xBB..=0xBE
            | 0xC0..=0xC1
            | 0xC3..=0xC4
            | 0xC9
            | 0xCB..=0xD0
            | 0xD6..=0xD8
            | 0xDB
            | 0xDD..=0xDF
            | 0xE2..=0xE3
            | 0xE6..=0xE8
            | 0xEB..=0xFC
    )
}

fn escape_toml(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[allow(clippy::too_many_arguments)]
fn write_entry(
    out: &mut String,
    section: &str,
    id: &str,
    name: &str,
    status: CoverageStatus,
    seasons_addr: &str,
    ages_addr: &str,
    notes: &str,
) {
    let _ = writeln!(out, "[[{section}]]");
    let _ = writeln!(out, "id = \"{}\"", escape_toml(id));
    let _ = writeln!(out, "name = \"{}\"", escape_toml(name));
    let _ = writeln!(out, "status = \"{}\"", status.as_str());
    let _ = writeln!(out, "seasons_addr = \"{}\"", escape_toml(seasons_addr));
    let _ = writeln!(out, "ages_addr = \"{}\"", escape_toml(ages_addr));
    let _ = writeln!(out, "notes = \"{}\"", escape_toml(notes));
    let _ = writeln!(out);
}

/// Generates the full machine-readable `docs/coverage.toml` ledger directly from both ROMs.
pub fn generate_coverage_toml(seasons: &OracleRom, ages: &OracleRom) -> Result<String, RomError> {
    let s_spec = tables_for(seasons.game_id());
    let a_spec = tables_for(ages.game_id());

    let mut out = String::with_capacity(64 * 1024);
    let _ = writeln!(out, "# Unified Zelda Oracle Engine — ROM-Generated Coverage Ledger");
    let _ = writeln!(out, "# Generated from AZ7E (Seasons) and AZ8E (Ages) via `oracle-inspect coverage --init`.");
    let _ = writeln!(out, "# Statuses: \"todo\" | \"implemented\" | \"trace-verified\" (PyBoy WRAM/OAM diffed).");
    let _ = writeln!(out, "# Note: script_opcode_table (0B:4009 S / 0C:4009 A) has 125 entries (0x80..=0xFC) plus 0x00 and 0x01..=0x7F.");
    let _ = writeln!(out);

    // 1. Items
    let max_items = s_spec.item_count.max(a_spec.item_count);
    for id in 0..max_items {
        let sa = if id < s_spec.item_count {
            resolve_item_code_addr(seasons, id)?.to_string()
        } else {
            "none".into()
        };
        let aa = if id < a_spec.item_count {
            resolve_item_code_addr(ages, id)?.to_string()
        } else {
            "none".into()
        };
        let (status, notes) = match id {
            0x03 => (
                CoverageStatus::TraceVerified,
                "PyBoy tick-by-tick diffed: auto-lift, 116t fuse, bounce/wall probe & 0x0C/0x0A explosion",
            ),
            0x17 => (CoverageStatus::TraceVerified, "PyBoy diff-verified 30-frame 15px jump arc"),
            0x01 | 0x05 | 0x16 | 0x19 | 0x20..=0x24 => (CoverageStatus::Implemented, "Implemented in Track A/C1"),
            _ => (CoverageStatus::Todo, ""),
        };
        write_entry(&mut out, "items", &format!("0x{id:02X}"), &known_item_name(id), status, &sa, &aa, notes);
    }

    // 2. Enemies
    let max_enemies = s_spec.enemy_count.max(a_spec.enemy_count);
    for id in 0..max_enemies {
        let sa = resolve_enemy_code_addr(seasons, id)?.to_string();
        let aa = resolve_enemy_code_addr(ages, id)?.to_string();
        let (status, notes) = match id {
            0x09 | 0x0C | 0x20 | 0x31 | 0x32 | 0x34 | 0x3D | 0x43 => {
                (CoverageStatus::Implemented, "Registered behavior + Bank 3F stats & sprites")
            }
            0x59 => (CoverageStatus::Implemented, "Invisible drop watcher skipped in render/combat"),
            _ => (CoverageStatus::Todo, ""),
        };
        write_entry(&mut out, "enemies", &format!("0x{id:02X}"), &known_enemy_name(id), status, &sa, &aa, notes);
    }

    // 3. Parts
    let max_parts = s_spec.part_count.max(a_spec.part_count);
    for id in 0..max_parts {
        let sa = if id < s_spec.part_count {
            resolve_part_code_addr(seasons, id)?.to_string()
        } else {
            "none".into()
        };
        let aa = if id < a_spec.part_count {
            resolve_part_code_addr(ages, id)?.to_string()
        } else {
            "none".into()
        };
        let (status, notes) = match id {
            0x01 | 0x18 | 0x1A => (CoverageStatus::Implemented, "Implemented pickup/projectile"),
            _ => (CoverageStatus::Todo, ""),
        };
        write_entry(&mut out, "parts", &format!("0x{id:02X}"), &known_part_name(id), status, &sa, &aa, notes);
    }

    // 4. Interactions
    let max_inter = s_spec.interaction_count.max(a_spec.interaction_count);
    for id in 0..max_inter {
        let sa = if id < s_spec.interaction_count {
            resolve_interaction_code_addr(seasons, id)?.to_string()
        } else {
            "none".into()
        };
        let aa = if id < a_spec.interaction_count {
            resolve_interaction_code_addr(ages, id)?.to_string()
        } else {
            "none".into()
        };
        let (status, notes) = match id {
            0x00 | 0x02 | 0x3D | 0x44 | 0x46 | 0x47 | 0x60 | 0x89 => {
                (CoverageStatus::Implemented, "Implemented in Track A/B")
            }
            _ => (CoverageStatus::Todo, ""),
        };
        write_entry(&mut out, "interactions", &format!("0x{id:02X}"), &known_interaction_name(id), status, &sa, &aa, notes);
    }

    // 5. Script Opcodes (0x00, 0x01..=0x7F jump, and 0x80..=0xFC = 127 entries)
    let mut opcodes: Vec<u8> = vec![0x00, 0x01];
    opcodes.extend(0x80u8..=0xFCu8);
    for op in opcodes {
        let id = if op == 0x01 { "0x01..0x7F".into() } else { format!("0x{op:02X}") };
        let name = match op {
            0x00 => "OP_SCRIPT_END".into(),
            0x01 => "OP_JUMP_SHORT".into(),
            _ => format!("OP_0x{op:02X}"),
        };
        let sa = resolve_script_opcode_addr(seasons, op)?.to_string();
        let aa = resolve_script_opcode_addr(ages, op)?.to_string();
        let status = if is_implemented_script_opcode(op) {
            CoverageStatus::Implemented
        } else {
            CoverageStatus::Todo
        };
        write_entry(&mut out, "script_opcodes", &id, &name, status, &sa, &aa, "");
    }

    // 6. Dungeons (20 total across Seasons & Ages)
    let dungeons = [
        ("S_D0", "Seasons D0 Hero's Cave", "g4 r00", "none"),
        ("S_D1", "Seasons D1 Gnarled Root Dungeon", "g4 r06", "none"),
        ("S_D2", "Seasons D2 Snake's Remains", "g4 r24", "none"),
        ("S_D3", "Seasons D3 Poison Moth's Lair", "g4 r40", "none"),
        ("S_D4", "Seasons D4 Dancing Dragon Dungeon", "g4 r60", "none"),
        ("S_D5", "Seasons D5 Unicorn's Cave", "g4 r87", "none"),
        ("S_D6", "Seasons D6 Ancient Ruins", "g4 rA0", "none"),
        ("S_D7", "Seasons D7 Explorer's Crypt", "g4 rD0", "none"),
        ("S_D8", "Seasons D8 Sword & Shield Maze", "g5 r80", "none"),
        ("S_ONOX", "Seasons Onox's Castle", "g5 r90", "none"),
        ("A_D0", "Ages D0 Maku Path", "none", "g4 r05"),
        ("A_D1", "Ages D1 Spirit's Grave", "none", "g4 r10"),
        ("A_D2", "Ages D2 Wing Dungeon", "none", "g4 r26"),
        ("A_D3", "Ages D3 Moonlit Grotto", "none", "g4 r47"),
        ("A_D4", "Ages D4 Skull Dungeon", "none", "g4 r67"),
        ("A_D5", "Ages D5 Crown Dungeon", "none", "g4 r87"),
        ("A_D6", "Ages D6 Mermaid's Cave", "none", "g4 rB0"),
        ("A_D7", "Ages D7 Jabu-Jabu's Belly", "none", "g5 r24"),
        ("A_D8", "Ages D8 Ancient Tomb", "none", "g5 r60"),
        ("A_TOWER", "Ages Black Tower / Finale", "none", "g5 rC0"),
    ];
    for (id, name, sa, aa) in dungeons {
        write_entry(&mut out, "dungeons", id, name, CoverageStatus::Todo, sa, aa, "");
    }

    // 7. Core Mechanics
    let mechanics = [
        ("bank00_rng", "Bank 00 HRAM RNG ($FF94/$FF95)", CoverageStatus::TraceVerified, "00:041A", "00:043E", "PyBoy live Shovel-dig & 3*HL diff-verified both ROMs"),
        ("link_walk_collision_corner_nudge", "Link Walk, 8-Point Wall Probe & Corner-Nudge", CoverageStatus::TraceVerified, "05:5C88", "05:5D97", "PyBoy diff-verified 4-dir, diag, X+Y nudge & $D033 both ROMs"),
        ("rocs_feather_jump", "Roc's Feather 30-Frame Jump Arc", CoverageStatus::TraceVerified, "06:5134", "06:52F3", "PyBoy diff-verified both ROMs"),
        ("bomb_throw_bounce_explosion", "Bomb Throw, Bounce & 0x0C/0x0A Explosion", CoverageStatus::TraceVerified, "07:533D", "07:54A0", "PyBoy tick-by-tick (x,y,z,vel_z), 116t fuse & 0x0C/0x0A diff-verified"),
        ("db00_quadrant_collisions", "$DB00 Link & Enemy Quadrant/Strip Collisions", CoverageStatus::Implemented, "00:14FE", "00:1510", "Link vs Enemy tables"),
        ("cliff_ledge_hop", "One-Way Cliff Ledge Jump", CoverageStatus::Implemented, "05:4717", "05:4759", "Bank 05 ledge tables"),
        ("pit_suction_fall", "Pit-Center Suction & 36-Tick Fall", CoverageStatus::Implemented, "05:5DD9", "05:5EE8", "Bank 05/1A fall"),
        ("deep_water_drowning", "Deep-Water Drowning & Shallow Wading", CoverageStatus::Implemented, "05:436A", "05:43AC", "Bank 05 hazard table"),
        ("pushable_blocks_switches", "Pushable Blocks & Floor Switches", CoverageStatus::Implemented, "world_sim", "world_sim", "16-tick slide + switch"),
        ("torches_braziers", "Torches & Braziers Ignition", CoverageStatus::Implemented, "world_sim", "world_sim", "Ember Seed ignition"),
        ("treasure_chests", "Treasure Chests & Hold-Up Poses", CoverageStatus::Implemented, "06:402D", "06:402D", "chestData + treasureObjectData"),
        ("signposts", "Signposts Reading", CoverageStatus::Implemented, "06:40B4", "06:40B4", "Bank 06 signpost tables"),
        ("locked_doors_keyblocks", "Locked Doors & Keyblocks", CoverageStatus::Implemented, "world_sim", "world_sim", "wRoomFlags persistence"),
        ("warps_choreography", "Warp Sources, Destinations & Arrival Choreography", CoverageStatus::Implemented, "05:49DF", "05:4A26", "WalkIn/Stairs/DropIn/WalkOut"),
        ("hit_flash_palette_cycling", "GBC OBJ[5]/OBJ[2] Hit-Flash Palette Cycling", CoverageStatus::Implemented, "05:4237", "05:4279", "4-tick cadence"),
        ("compressed_text_rom_font", "Compressed Text Decoder & Bank 1C ROM Font", CoverageStatus::Implemented, "3F:4F88", "3F:4F59", "Full control codes"),
        ("oracle_script_vm", "Oracle Script Bytecode VM", CoverageStatus::Implemented, "0B:4000", "0C:4000", "Headless NPC/shop scripts"),
        ("inventory_subscreen", "Interactive ROM Inventory Subscreen", CoverageStatus::Implemented, "02:554B", "02:5581", "A/B quick-equip"),
        ("save_slots", "Per-Game Save Slots & wRoomFlags", CoverageStatus::Implemented, "00:09A8", "00:09CC", "Binary SaveSlot"),
        ("linked_game_secrets", "Linked Game & Secret Password Codec", CoverageStatus::Todo, "todo", "todo", "Track F"),
        ("audio_apu_sequencer", "4-Channel GBC APU & Capcom Sound Sequencer", CoverageStatus::Todo, "todo", "todo", "Track D"),
        ("swimming_diving", "Flippers Swimming & Mermaid Diving", CoverageStatus::Todo, "todo", "todo", "Track E"),
        ("ice_physics", "Ice Tile Momentum & Sliding", CoverageStatus::Todo, "05:5BE1", "05:5CE8", "Track E"),
        ("conveyor_belts", "Conveyor Belt Directional Push", CoverageStatus::Todo, "todo", "todo", "Track E"),
        ("sidescrolling_ladders", "2D Side-Scrolling & Ladders", CoverageStatus::Todo, "todo", "todo", "Track C2/E"),
        ("season_switching", "Rod of Seasons Switching", CoverageStatus::Todo, "todo", "todo", "Track E"),
        ("time_travel_ages", "Harp of Ages Time Travel", CoverageStatus::Todo, "todo", "todo", "Track E"),
    ];
    for (id, name, status, sa, aa, notes) in mechanics {
        write_entry(&mut out, "mechanics", id, name, status, sa, aa, notes);
    }

    Ok(out)
}

/// Parses a `coverage.toml` file into a [`CoverageLedger`].
pub fn parse_coverage_toml(src: &str) -> Result<CoverageLedger, String> {
    let mut entries = Vec::new();
    let mut cur_cat: Option<String> = None;
    let mut fields: BTreeMap<String, String> = BTreeMap::new();

    let flush = |cat: &Option<String>, fields: &mut BTreeMap<String, String>, out: &mut Vec<CoverageEntry>| -> Result<(), String> {
        let Some(c) = cat else {
            return Ok(());
        };
        if fields.is_empty() {
            return Ok(());
        }
        let get = |k: &str| fields.get(k).cloned().unwrap_or_default();
        let status = CoverageStatus::parse(&get("status"))?;
        out.push(CoverageEntry {
            category: c.clone(),
            id: get("id"),
            name: get("name"),
            status,
            seasons_addr: get("seasons_addr"),
            ages_addr: get("ages_addr"),
            notes: get("notes"),
        });
        fields.clear();
        Ok(())
    };

    for (line_no, raw_line) in src.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with("[[") && line.ends_with("]]") {
            flush(&cur_cat, &mut fields, &mut entries)
                .map_err(|e| format!("line {}: {e}", line_no + 1))?;
            cur_cat = Some(line[2..line.len() - 2].trim().to_string());
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim().to_string();
            let mut val = v.trim().to_string();
            if val.starts_with('"') && val.ends_with('"') && val.len() >= 2 {
                val = val[1..val.len() - 1]
                    .replace("\\\"", "\"")
                    .replace("\\\\", "\\");
            }
            fields.insert(key, val);
        }
    }
    flush(&cur_cat, &mut fields, &mut entries)?;
    Ok(CoverageLedger { entries })
}

/// Formats a weighted completion & parity dashboard from a [`CoverageLedger`].
pub fn format_coverage_dashboard(ledger: &CoverageLedger) -> String {
    const WEIGHTS: [(&str, &str, f64); 7] = [
        ("mechanics", "Core Mechanics", 0.25),
        ("enemies", "Enemies", 0.20),
        ("items", "Items", 0.15),
        ("dungeons", "Dungeons", 0.15),
        ("interactions", "Interactions", 0.10),
        ("script_opcodes", "Script Opcodes", 0.10),
        ("parts", "Parts", 0.05),
    ];

    let mut out = String::new();
    let _ = writeln!(out, "=== Unified Zelda Oracle Engine — Coverage & Parity Dashboard ===");
    let _ = writeln!(
        out,
        "{:<16} {:>6} {:>7} {:>7} {:>6} {:>7} {:>9}",
        "Category", "Total", "TraceV", "Impl", "Todo", "Weight", "Parity%"
    );
    let _ = writeln!(out, "{}", "-".repeat(66));

    let mut total_entries = 0usize;
    let mut total_tv = 0usize;
    let mut total_impl = 0usize;
    let mut weighted_parity = 0.0f64;
    let mut weighted_impl = 0.0f64;
    let mut weighted_strict = 0.0f64;

    for (key, label, weight) in WEIGHTS {
        let cat: Vec<&CoverageEntry> = ledger.entries.iter().filter(|e| e.category == key).collect();
        let n = cat.len();
        let tv = cat.iter().filter(|e| e.status == CoverageStatus::TraceVerified).count();
        let im = cat.iter().filter(|e| e.status == CoverageStatus::Implemented).count();
        let td = cat.iter().filter(|e| e.status == CoverageStatus::Todo).count();
        let parity = if n == 0 {
            0.0
        } else {
            cat.iter().map(|e| e.status.weight_score()).sum::<f64>() / (n as f64)
        };
        let impl_frac = if n == 0 { 0.0 } else { ((tv + im) as f64) / (n as f64) };
        let strict_frac = if n == 0 { 0.0 } else { (tv as f64) / (n as f64) };

        total_entries += n;
        total_tv += tv;
        total_impl += im;
        weighted_parity += weight * parity;
        weighted_impl += weight * impl_frac;
        weighted_strict += weight * strict_frac;

        let _ = writeln!(
            out,
            "{:<16} {:>6} {:>7} {:>7} {:>6} {:>6.0}% {:>8.2}%",
            label,
            n,
            tv,
            im,
            td,
            weight * 100.0,
            parity * 100.0
        );
    }

    let _ = writeln!(out, "{}", "-".repeat(66));
    let _ = writeln!(
        out,
        "Totals: {} entries ({} trace-verified, {} implemented, {} todo)",
        total_entries,
        total_tv,
        total_impl,
        total_entries.saturating_sub(total_tv + total_impl)
    );
    let _ = writeln!(
        out,
        "Weighted Implementation Coverage : {:6.2}%",
        weighted_impl * 100.0
    );
    let _ = writeln!(
        out,
        "Weighted Parity Score (0.5/1.0)  : {:6.2}%",
        weighted_parity * 100.0
    );
    let _ = writeln!(
        out,
        "Strict Trace-Verified Score      : {:6.2}%",
        weighted_strict * 100.0
    );
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::rom::RomSet;

    #[test]
    fn generates_and_parses_coverage_ledger_from_both_roms() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let Ok(roms) = RomSet::discover(&root) else {
            return;
        };
        let seasons = roms.seasons.as_ref().unwrap();
        let ages = roms.ages.as_ref().unwrap();

        let toml = generate_coverage_toml(seasons, ages).expect("generate coverage TOML");
        let ledger = parse_coverage_toml(&toml).expect("parse coverage TOML");
        assert!(ledger.entries.len() > 500);

        let items = ledger.entries.iter().filter(|e| e.category == "items").count();
        let enemies = ledger.entries.iter().filter(|e| e.category == "enemies").count();
        let opcodes = ledger.entries.iter().filter(|e| e.category == "script_opcodes").count();
        let dungeons = ledger.entries.iter().filter(|e| e.category == "dungeons").count();
        assert_eq!(items, 44);
        assert_eq!(enemies, 128);
        assert_eq!(opcodes, 127);
        assert_eq!(dungeons, 20);

        let dash = format_coverage_dashboard(&ledger);
        assert!(dash.contains("Weighted Parity Score"));
    }

    #[test]
    fn to_toml_set_entry_and_merge_existing_preserve_updates() {
        let mut ledger = CoverageLedger {
            entries: vec![CoverageEntry {
                category: "items".into(),
                id: "0x01".into(),
                name: "ITEM_SHIELD".into(),
                status: CoverageStatus::Implemented,
                seasons_addr: "07:48AA".into(),
                ages_addr: "07:48C2".into(),
                notes: "Initial".into(),
            }],
        };
        ledger
            .set_entry("items", "0x01", CoverageStatus::TraceVerified, Some("PyBoy verified"))
            .expect("set_entry");
        let reparsed = parse_coverage_toml(&ledger.to_toml()).expect("roundtrip");
        assert_eq!(reparsed.entries[0].status, CoverageStatus::TraceVerified);
        assert_eq!(reparsed.entries[0].notes, "PyBoy verified");

        let mut fresh = CoverageLedger {
            entries: vec![CoverageEntry {
                category: "items".into(),
                id: "0x01".into(),
                name: "ITEM_SHIELD".into(),
                status: CoverageStatus::Todo,
                seasons_addr: "07:48AA".into(),
                ages_addr: "07:48C2".into(),
                notes: "".into(),
            }],
        };
        fresh.merge_existing(&reparsed);
        assert_eq!(fresh.entries[0].status, CoverageStatus::TraceVerified);
        assert_eq!(fresh.entries[0].notes, "PyBoy verified");
    }
}
