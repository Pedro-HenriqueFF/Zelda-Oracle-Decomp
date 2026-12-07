//! ROM-generated machine-readable coverage ledger (`docs/coverage.toml`) and weighted
//! parity dashboard for `oracle-inspect coverage --init / --status`.
//!
//! Reads the actual code/jump tables from both Oracle of Seasons (`AZ7E`) and Oracle of Ages
//! (`AZ8E`) with zero external TOML dependencies.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use crate::rom::{BankAddr, GameId, OracleRom, RomError};
use crate::tables::tables_for;

/// Verification status of a single ROM item, enemy, part, interaction, script opcode, dungeon,
/// audio track/SFX, game-flow state, or core mechanic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverageStatus {
    Todo,
    Implemented,
    TraceVerified,
    Blocked,
}

impl CoverageStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Implemented => "implemented",
            Self::TraceVerified => "trace-verified",
            Self::Blocked => "blocked",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim() {
            "todo" => Ok(Self::Todo),
            "implemented" => Ok(Self::Implemented),
            "trace-verified" => Ok(Self::TraceVerified),
            "blocked" => Ok(Self::Blocked),
            other => Err(format!("invalid coverage status: {other:?}")),
        }
    }

    pub const fn weight_score(self) -> f64 {
        match self {
            Self::Todo | Self::Blocked => 0.0,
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

/// Resolves a Bank `39` sound/music entry (`39:57CF` S / `39:5748` A, 3 bytes `[bank_off, lo, hi]`).
pub fn resolve_sound_addr(rom: &OracleRom, id: u8) -> Result<Option<BankAddr>, RomError> {
    if id == 0 {
        return Ok(None);
    }
    let spec = tables_for(rom.game_id());
    let entry_addr = spec.sound_table.offset(u16::from(id) * 3);
    let data = rom.slice(entry_addr, 3)?;
    let bank_off = data[0];
    let ptr = u16::from_le_bytes([data[1], data[2]]);
    if (bank_off & 0x80) != 0 || !(0x4000..0x8000).contains(&ptr) {
        return Ok(None);
    }
    let bank = 0x39u8.saturating_add(bank_off);
    if usize::from(bank) >= rom.bank_count() {
        return Ok(None);
    }
    let target = BankAddr::new(bank, ptr);
    let first = rom.read_u8(target)?;
    if first == 0xFF {
        return Ok(None);
    }
    Ok(Some(target))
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

fn known_sound_name(id: u8) -> String {
    match id {
        0x4C => "SFX_TEXT".into(),
        0x51 => "SFX_THROW_OR_SHOOT".into(),
        0x52 => "SFX_PICKUP_OR_LIFT".into(),
        0x53 => "SFX_JUMP".into(),
        0x57 => "SFX_SWITCH_OR_SOLVE".into(),
        0x58 => "SFX_SHIELD_DEFLECT".into(),
        0x65 => "SFX_FALL_PIT".into(),
        0x6C => "SFX_CHEST_OPEN".into(),
        0x6E => "SFX_STAIRS".into(),
        0x6F => "SFX_EXPLOSION".into(),
        0x72 => "SFX_EMBER_OR_PEGASUS".into(),
        0x7B => "SFX_MYSTERY_SEED".into(),
        0x85 => "SFX_SCENT_SEED".into(),
        0x90 => "SFX_GALE_SEED".into(),
        _ if id < 0x4C => format!("MUS_0x{id:02X}"),
        _ => format!("SFX_0x{id:02X}"),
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
    let _ = writeln!(out, "# Statuses: \"todo\" | \"implemented\" | \"trace-verified\" (computed from dual-ROM diff scenarios) | \"blocked\".");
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
            0x01 | 0x03 | 0x05 | 0x16 | 0x17 | 0x19 | 0x20..=0x24 => {
                (CoverageStatus::Implemented, "Implemented in Track A/C1")
            }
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
            0x09 | 0x0C | 0x20 | 0x31 | 0x32 | 0x34 | 0x3D | 0x43 => (
                CoverageStatus::Todo,
                "Legacy heuristic AI — pending SM83 port & trace verification",
            ),
            0x59 => (
                CoverageStatus::Implemented,
                "Invisible room drop watcher — skipped in render/combat",
            ),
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
            0x01 => (CoverageStatus::Implemented, "Implemented pickup"),
            0x18 | 0x1A => (CoverageStatus::Todo, "Pending SM83 trace verification"),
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
        ("bank00_rng", "Bank 00 HRAM RNG ($FF94/$FF95)", CoverageStatus::Implemented, "00:041A", "00:043E", "Bank 00 3*HL RNG"),
        ("link_walk_collision_corner_nudge", "Link Walk, 8-Point Wall Probe & Corner-Nudge", CoverageStatus::Implemented, "05:5C88", "05:5D97", "Bank 05 4-dir, diag, X+Y nudge & $D033"),
        ("rocs_feather_jump", "Roc's Feather 30-Frame Jump Arc", CoverageStatus::Implemented, "06:5134", "06:52F3", "30-frame 15px arc"),
        ("bomb_throw_bounce_explosion", "Bomb Throw, Bounce & 0x0C/0x0A Explosion", CoverageStatus::Implemented, "07:533D", "07:54A0", "116t fuse & 0x0C/0x0A explosion"),
        ("db00_quadrant_collisions", "$DB00 Link & Enemy Quadrant/Strip Collisions", CoverageStatus::Implemented, "00:14FE", "00:1510", "Link vs Enemy tables"),
        ("cliff_ledge_hop", "One-Way Cliff Ledge Jump", CoverageStatus::Implemented, "05:4717", "05:4759", "Bank 05 ledge tables"),
        ("pit_suction_fall", "Pit-Center Suction & 36-Tick Fall", CoverageStatus::Implemented, "05:5DD9", "05:5EE8", "Bank 05/1A fall"),
        ("deep_water_drowning", "Deep-Water Drowning & Shallow Wading", CoverageStatus::Implemented, "05:436A", "05:43AC", "Bank 05 hazard table"),
        ("pushable_blocks_switches", "Pushable Blocks & Floor Switches", CoverageStatus::Implemented, "10:477c", "11:4724", "Floor switch 10:477c/11:4724; block slide pending SM83 verify"),
        ("torches_braziers", "Torches & Braziers Ignition", CoverageStatus::Implemented, "10:4524", "11:44cc", "PART_LIGHTABLE_TORCH Ember Seed ignition"),
        ("treasure_chests", "Treasure Chests & Hold-Up Poses", CoverageStatus::Implemented, "06:402D", "06:402D", "chestData + treasureObjectData"),
        ("signposts", "Signposts Reading", CoverageStatus::Implemented, "06:40B4", "06:40B4", "Bank 06 signpost tables"),
        ("locked_doors_keyblocks", "Locked Doors & Keyblocks", CoverageStatus::Implemented, "todo", "todo", "wRoomFlags persistence (pending SM83 door-unlock verify)"),
        ("warps_choreography", "Warp Sources, Destinations & Arrival Choreography", CoverageStatus::Implemented, "05:49DF", "05:4A26", "WalkIn/Stairs/DropIn/WalkOut"),
        ("hit_flash_palette_cycling", "GBC OBJ[5]/OBJ[2] Hit-Flash Palette Cycling", CoverageStatus::Implemented, "05:4237", "05:4279", "4-tick cadence"),
        ("compressed_text_rom_font", "Compressed Text Decoder & Bank 1C ROM Font", CoverageStatus::Implemented, "3F:4F88", "3F:4F59", "Full control codes"),
        ("oracle_script_vm", "Oracle Script Bytecode VM", CoverageStatus::Implemented, "0B:4000", "0C:4000", "Headless NPC/shop scripts"),
        ("inventory_subscreen", "Interactive ROM Inventory Subscreen", CoverageStatus::Implemented, "02:554B", "02:5581", "A/B quick-equip"),
        ("save_slots", "Per-Game Save Slots & wRoomFlags", CoverageStatus::Implemented, "00:09A8", "00:09CC", "Binary SaveSlot"),
        ("linked_game_secrets", "Linked Game & Secret Password Codec", CoverageStatus::Todo, "todo", "todo", "Track F"),
        ("audio_apu_sequencer", "4-Channel GBC APU & Capcom Sound Sequencer", CoverageStatus::Todo, "39:4000", "39:4000", "Track D"),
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

    // 8. Audio (Bank 39 Music & SFX IDs)
    for id in 0x01u8..=0xE2u8 {
        let sa = resolve_sound_addr(seasons, id)?;
        let aa = resolve_sound_addr(ages, id)?;
        if sa.is_none() && aa.is_none() {
            continue;
        }
        let s_str = sa.map_or_else(|| "none".into(), |a| a.to_string());
        let a_str = aa.map_or_else(|| "none".into(), |a| a.to_string());
        write_entry(
            &mut out,
            "audio",
            &format!("0x{id:02X}"),
            &known_sound_name(id),
            CoverageStatus::Todo,
            &s_str,
            &a_str,
            "",
        );
    }

    // 9. Game Flow (Title, File Select, Game Over, Cutscenes, Linked)
    let game_flow = [
        ("title_intro_cutscene", "Title Screen & Intro Cutscene"),
        ("file_select_menu", "File Select & Copy/Erase Menu"),
        ("new_game_opening_sequence", "New Game Maku/Hero Opening Sequence"),
        ("game_over_continue_screen", "Game Over & Save/Continue Screen"),
        ("room_scroll_transitions", "Room Scroll & Fade Transitions"),
        ("cutscene_engine_modes", "Bank 01/02 Cutscene Engine Modes"),
        ("linked_game_secrets_flow", "Linked Game & Secret Password Flow"),
        ("ending_credits_sequence", "Ending Credits & Epilogue Sequence"),
    ];
    for (id, name) in game_flow {
        write_entry(&mut out, "game_flow", id, name, CoverageStatus::Todo, "todo", "todo", "");
    }

    Ok(out)
}

/// Scenario `covers` declaration extracted from `tests/scenarios/*.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenarioCoverSpec {
    pub name: String,
    pub covers: Vec<String>,
    pub has_seasons: bool,
    pub has_ages: bool,
}

/// Result of reconciling `docs/coverage.toml` against `tests/scenarios/*.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoverageVerificationReport {
    pub promoted: Vec<String>,
    pub stale_trace_verified: Vec<String>,
    pub unpromoted_covered: Vec<String>,
    pub invalid_covers: Vec<String>,
    pub placeholder_addrs: Vec<String>,
}

impl CoverageVerificationReport {
    pub fn is_consistent(&self) -> bool {
        self.stale_trace_verified.is_empty()
            && self.unpromoted_covered.is_empty()
            && self.invalid_covers.is_empty()
            && self.placeholder_addrs.is_empty()
    }
}

/// Loads `covers` and game presence from all `*.json` files in `scenarios_dir`.
pub fn load_scenario_covers(scenarios_dir: &Path) -> Result<Vec<ScenarioCoverSpec>, String> {
    let entries = std::fs::read_dir(scenarios_dir)
        .map_err(|e| format!("read {}: {e}", scenarios_dir.display()))?;
    let mut paths: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();

    let mut out = Vec::new();
    for path in paths {
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        let default_name = path.file_stem().unwrap().to_str().unwrap();
        out.push(parse_scenario_cover_json(&raw, default_name)?);
    }
    Ok(out)
}

/// Parses top-level `name`, `covers`, and `seasons`/`ages` object fields structurally from a
/// scenario JSON file (never matching prose inside strings).
pub fn parse_scenario_cover_json(raw: &str, default_name: &str) -> Result<ScenarioCoverSpec, String> {
    enum JVal {
        Str(String),
        Arr(Vec<JVal>),
        Obj(BTreeMap<String, JVal>),
        Other,
    }
    struct P<'a> {
        b: &'a [u8],
        i: usize,
    }
    impl<'a> P<'a> {
        fn ws(&mut self) {
            while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
        }
        fn peek(&mut self) -> Option<u8> {
            self.ws();
            self.b.get(self.i).copied()
        }
        fn str(&mut self) -> Result<String, String> {
            self.ws();
            if self.b.get(self.i) != Some(&b'"') {
                return Err("expected string".into());
            }
            self.i += 1;
            let mut s = String::new();
            while self.i < self.b.len() {
                let c = self.b[self.i];
                self.i += 1;
                if c == b'"' {
                    return Ok(s);
                }
                if c == b'\\' {
                    let e = self.b.get(self.i).copied().ok_or("EOF in escape")?;
                    self.i += 1;
                    match e {
                        b'"' => s.push('"'),
                        b'\\' => s.push('\\'),
                        b'n' => s.push('\n'),
                        b'r' => s.push('\r'),
                        b't' => s.push('\t'),
                        _ => s.push(e as char),
                    }
                } else {
                    s.push(c as char);
                }
            }
            Err("unterminated string".into())
        }
        fn val(&mut self) -> Result<JVal, String> {
            match self.peek().ok_or("unexpected EOF")? {
                b'{' => self.obj(),
                b'[' => self.arr(),
                b'"' => Ok(JVal::Str(self.str()?)),
                _ => {
                    while self.i < self.b.len()
                        && !matches!(self.b[self.i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
                    {
                        self.i += 1;
                    }
                    Ok(JVal::Other)
                }
            }
        }
        fn arr(&mut self) -> Result<JVal, String> {
            self.i += 1;
            let mut v = Vec::new();
            if self.peek() == Some(b']') {
                self.i += 1;
                return Ok(JVal::Arr(v));
            }
            loop {
                v.push(self.val()?);
                match self.peek() {
                    Some(b',') => self.i += 1,
                    Some(b']') => {
                        self.i += 1;
                        return Ok(JVal::Arr(v));
                    }
                    _ => return Err("expected ',' or ']'".into()),
                }
            }
        }
        fn obj(&mut self) -> Result<JVal, String> {
            self.i += 1;
            let mut m = BTreeMap::new();
            if self.peek() == Some(b'}') {
                self.i += 1;
                return Ok(JVal::Obj(m));
            }
            loop {
                let k = self.str()?;
                self.ws();
                if self.b.get(self.i) != Some(&b':') {
                    return Err("expected ':'".into());
                }
                self.i += 1;
                let v = self.val()?;
                m.insert(k, v);
                match self.peek() {
                    Some(b',') => self.i += 1,
                    Some(b'}') => {
                        self.i += 1;
                        return Ok(JVal::Obj(m));
                    }
                    _ => return Err("expected ',' or '}'".into()),
                }
            }
        }
    }

    let mut p = P {
        b: raw.as_bytes(),
        i: 0,
    };
    let JVal::Obj(root) = p.val()? else {
        return Err("scenario root must be a JSON object".into());
    };
    let name = match root.get("name") {
        Some(JVal::Str(s)) => s.clone(),
        _ => default_name.to_string(),
    };
    let Some(JVal::Arr(covers_arr)) = root.get("covers") else {
        return Err("missing \"covers\" array in scenario JSON".into());
    };
    let mut covers = Vec::with_capacity(covers_arr.len());
    for item in covers_arr {
        if let JVal::Str(s) = item {
            covers.push(s.clone());
        }
    }
    let has_seasons = matches!(root.get("seasons"), Some(JVal::Obj(_)));
    let has_ages = matches!(root.get("ages"), Some(JVal::Obj(_)));
    Ok(ScenarioCoverSpec {
        name,
        covers,
        has_seasons,
        has_ages,
    })
}

type CoveredEntryMap = BTreeMap<(String, String), Vec<String>>;

impl CoverageLedger {
    fn compute_covered_map(
        &self,
        scenarios: &[ScenarioCoverSpec],
    ) -> (CoveredEntryMap, Vec<String>) {
        let mut covered: CoveredEntryMap = BTreeMap::new();
        let mut invalid_covers = Vec::new();

        for s in scenarios {
            if !s.has_seasons || !s.has_ages {
                continue;
            }
            for c in &s.covers {
                let Some((cat, id)) = c.split_once('.') else {
                    invalid_covers.push(format!("{}: invalid cover {c:?}", s.name));
                    continue;
                };
                if let Some(entry) = self
                    .entries
                    .iter()
                    .find(|e| e.category == cat && e.id.eq_ignore_ascii_case(id))
                {
                    covered
                        .entry((entry.category.clone(), entry.id.clone()))
                        .or_default()
                        .push(s.name.clone());
                } else {
                    invalid_covers.push(format!("{}: unknown entry {c:?}", s.name));
                }
            }
        }
        (covered, invalid_covers)
    }

    /// Checks whether `trace-verified` entries and ROM addresses match `scenarios` without mutating.
    pub fn check_against_scenarios(
        &self,
        scenarios: &[ScenarioCoverSpec],
    ) -> CoverageVerificationReport {
        let (covered, invalid_covers) = self.compute_covered_map(scenarios);
        let mut report = CoverageVerificationReport {
            invalid_covers,
            ..Default::default()
        };

        for e in &self.entries {
            if e.seasons_addr == "world_sim" || e.ages_addr == "world_sim" {
                report
                    .placeholder_addrs
                    .push(format!("{}.{}", e.category, e.id));
            }
            let key = (e.category.clone(), e.id.clone());
            let is_covered = covered.contains_key(&key);
            if e.status == CoverageStatus::TraceVerified && !is_covered {
                report
                    .stale_trace_verified
                    .push(format!("{}.{}", e.category, e.id));
            } else if e.status != CoverageStatus::TraceVerified && is_covered {
                report
                    .unpromoted_covered
                    .push(format!("{}.{}", e.category, e.id));
            }
        }
        report
    }

    /// Recomputes `trace-verified` entries directly from passing dual-ROM `scenarios`.
    pub fn sync_from_scenarios(
        &mut self,
        scenarios: &[ScenarioCoverSpec],
    ) -> CoverageVerificationReport {
        let (covered, invalid_covers) = self.compute_covered_map(scenarios);
        let mut report = CoverageVerificationReport {
            invalid_covers,
            ..Default::default()
        };

        for e in &mut self.entries {
            if e.seasons_addr == "world_sim" || e.ages_addr == "world_sim" {
                report
                    .placeholder_addrs
                    .push(format!("{}.{}", e.category, e.id));
            }
            let key = (e.category.clone(), e.id.clone());
            if let Some(names) = covered.get(&key) {
                let mut uniq: BTreeSet<&str> = BTreeSet::new();
                for n in names {
                    uniq.insert(n.as_str());
                }
                let joined: Vec<&str> = uniq.into_iter().collect();
                if e.status != CoverageStatus::TraceVerified {
                    report.promoted.push(format!("{}.{}", e.category, e.id));
                    e.status = CoverageStatus::TraceVerified;
                }
                let tag = format!("Verified by scenario(s): {}", joined.join(", "));
                if e.notes.is_empty() || e.notes.starts_with("Verified by scenario") {
                    e.notes = tag;
                }
            } else if e.status == CoverageStatus::TraceVerified {
                report
                    .stale_trace_verified
                    .push(format!("{}.{}", e.category, e.id));
                e.status = CoverageStatus::Implemented;
            }
        }
        report
    }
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
    const WEIGHTS: [(&str, &str, f64); 9] = [
        ("mechanics", "Core Mechanics", 0.20),
        ("enemies", "Enemies", 0.18),
        ("items", "Items", 0.13),
        ("dungeons", "Dungeons", 0.13),
        ("interactions", "Interactions", 0.09),
        ("script_opcodes", "Script Opcodes", 0.08),
        ("parts", "Parts", 0.05),
        ("audio", "Audio", 0.07),
        ("game_flow", "Game Flow", 0.07),
    ];

    let mut out = String::new();
    let _ = writeln!(out, "=== Unified Zelda Oracle Engine — Coverage & Parity Dashboard ===");
    let _ = writeln!(
        out,
        "{:<16} {:>6} {:>7} {:>7} {:>6} {:>5} {:>7} {:>9}",
        "Category", "Total", "TraceV", "Impl", "Todo", "Blkd", "Weight", "Parity%"
    );
    let _ = writeln!(out, "{}", "-".repeat(72));

    let mut total_entries = 0usize;
    let mut total_tv = 0usize;
    let mut total_impl = 0usize;
    let mut total_blkd = 0usize;
    let mut weighted_parity = 0.0f64;
    let mut weighted_impl = 0.0f64;
    let mut weighted_strict = 0.0f64;

    for (key, label, weight) in WEIGHTS {
        let cat: Vec<&CoverageEntry> = ledger.entries.iter().filter(|e| e.category == key).collect();
        let n = cat.len();
        let tv = cat.iter().filter(|e| e.status == CoverageStatus::TraceVerified).count();
        let im = cat.iter().filter(|e| e.status == CoverageStatus::Implemented).count();
        let bl = cat.iter().filter(|e| e.status == CoverageStatus::Blocked).count();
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
        total_blkd += bl;
        weighted_parity += weight * parity;
        weighted_impl += weight * impl_frac;
        weighted_strict += weight * strict_frac;

        let _ = writeln!(
            out,
            "{:<16} {:>6} {:>7} {:>7} {:>6} {:>5} {:>6.0}% {:>8.2}%",
            label,
            n,
            tv,
            im,
            td,
            bl,
            weight * 100.0,
            parity * 100.0
        );
    }

    let _ = writeln!(out, "{}", "-".repeat(72));
    let _ = writeln!(
        out,
        "Totals: {} entries ({} trace-verified, {} implemented, {} todo, {} blocked)",
        total_entries,
        total_tv,
        total_impl,
        total_entries.saturating_sub(total_tv + total_impl + total_blkd),
        total_blkd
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
        let audio = ledger.entries.iter().filter(|e| e.category == "audio").count();
        let game_flow = ledger.entries.iter().filter(|e| e.category == "game_flow").count();
        assert_eq!(items, 44);
        assert_eq!(enemies, 128);
        assert_eq!(opcodes, 127);
        assert_eq!(dungeons, 20);
        assert!(audio >= 200);
        assert_eq!(game_flow, 8);
        assert!(
            !ledger
                .entries
                .iter()
                .any(|e| e.seasons_addr == "world_sim" || e.ages_addr == "world_sim"),
            "no world_sim placeholder addresses allowed"
        );

        let dash = format_coverage_dashboard(&ledger);
        assert!(dash.contains("Weighted Parity Score"));
        assert!(dash.contains("Audio"));
        assert!(dash.contains("Game Flow"));
    }

    #[test]
    fn computed_trace_verified_and_blocked_status_reconcile() {
        let mut ledger = CoverageLedger {
            entries: vec![
                CoverageEntry {
                    category: "enemies".into(),
                    id: "0x09".into(),
                    name: "ENEMY_OCTOROK".into(),
                    status: CoverageStatus::Todo,
                    seasons_addr: "0c:45ab".into(),
                    ages_addr: "0d:458c".into(),
                    notes: "".into(),
                },
                CoverageEntry {
                    category: "enemies".into(),
                    id: "0x0C".into(),
                    name: "ENEMY_ARROW_MOBLIN".into(),
                    status: CoverageStatus::TraceVerified,
                    seasons_addr: "0c:4700".into(),
                    ages_addr: "0d:4700".into(),
                    notes: "".into(),
                },
                CoverageEntry {
                    category: "mechanics".into(),
                    id: "locked_doors".into(),
                    name: "Locked Doors".into(),
                    status: CoverageStatus::Blocked,
                    seasons_addr: "world_sim".into(),
                    ages_addr: "todo".into(),
                    notes: "Blocked test".into(),
                },
            ],
        };

        let scenarios = vec![ScenarioCoverSpec {
            name: "octorok_ai".into(),
            covers: vec!["enemies.0x09".into()],
            has_seasons: true,
            has_ages: true,
        }];

        let pre = ledger.check_against_scenarios(&scenarios);
        assert!(!pre.is_consistent());
        assert_eq!(pre.unpromoted_covered, vec!["enemies.0x09"]);
        assert_eq!(pre.stale_trace_verified, vec!["enemies.0x0C"]);
        assert_eq!(pre.placeholder_addrs, vec!["mechanics.locked_doors"]);

        let sync = ledger.sync_from_scenarios(&scenarios);
        assert_eq!(sync.promoted, vec!["enemies.0x09"]);
        assert_eq!(ledger.entries[0].status, CoverageStatus::TraceVerified);
        assert_eq!(ledger.entries[1].status, CoverageStatus::Implemented);

        let reparsed = parse_coverage_toml(&ledger.to_toml()).expect("roundtrip");
        assert_eq!(reparsed.entries[2].status, CoverageStatus::Blocked);

        let single_rom_prose = r#"{
            "name": "only_seasons_with_\"ages\"_in_prose",
            "covers": ["enemies.0x09"],
            "seasons": { "inject": {} }
        }"#;
        let parsed_cov = parse_scenario_cover_json(single_rom_prose, "fallback").expect("parse");
        assert!(parsed_cov.has_seasons);
        assert!(!parsed_cov.has_ages, "prose mention of ages must not count as dual-ROM");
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
