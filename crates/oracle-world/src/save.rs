//! Persistent per-game room flags (`wRoomFlags`), global story flags (`wGlobalFlags`),
//! and native binary save-slot serialization for independent Oracle of Seasons (`AZ7E`)
//! and Oracle of Ages (`AZ8E`) campaigns.
//!
//! Verified directly from SM83 disassembly:
//! - Seasons (`00:1956`, page table `00:09A8`): groups `0..=7` map to 4 canonical 256-byte
//!   WRAM pages `$C7..$CA` (`[C7, C8, C8, C8, C9, CA, C9, CA]`).
//! - Ages (`00:197D`, page table `00:09CC`): groups `0..=7` map to 4 canonical 256-byte
//!   WRAM pages `$C7..$CA` (`[C7, C8, C7, C8, C9, CA, C9, CA]`).

use std::fs;
use std::path::Path;

use oracle_rom::GameId;

/// Room flag bit 0 (`0x01`): Top locked door / north passage unlocked.
pub const ROOMFLAG_BIT_DOOR_UP: u8 = 1 << 0;
/// Room flag bit 1 (`0x02`): Right locked door / east passage unlocked.
pub const ROOMFLAG_BIT_DOOR_RIGHT: u8 = 1 << 1;
/// Room flag bit 2 (`0x04`): Bottom locked door / south passage unlocked.
pub const ROOMFLAG_BIT_DOOR_DOWN: u8 = 1 << 2;
/// Room flag bit 3 (`0x08`): Left locked door / west passage unlocked.
pub const ROOMFLAG_BIT_DOOR_LEFT: u8 = 1 << 3;
/// Room flag bit 4 (`0x10`): Room visited / explored on dungeon & overworld map.
pub const ROOMFLAG_BIT_VISITED: u8 = 1 << 4;
/// Room flag bit 5 (`0x20`): Room treasure chest / key item collected.
pub const ROOMFLAG_BIT_ITEM: u8 = 1 << 5;
/// Room flag bit 6 (`0x40`): Keyblock unlocked / room switch puzzle solved.
pub const ROOMFLAG_BIT_KEYBLOCK: u8 = 1 << 6;
/// Room flag bit 7 (`0x80`): Room "after event" bit checked by `$F4`/`$F5` object streams.
pub const ROOMFLAG_BIT_EVENT: u8 = 1 << 7;

const SAVE_MAGIC: &[u8; 4] = b"ZORA";
const SAVE_VERSION: u16 = 1;

/// Exact 4 × 256-byte `wRoomFlags` storage (`$C700..$CAFF`, 1,024 bytes) for one campaign.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomFlagsStore {
    pub pages: [[u8; 256]; 4],
}

impl Default for RoomFlagsStore {
    fn default() -> Self {
        Self::new()
    }
}

impl RoomFlagsStore {
    pub const fn new() -> Self {
        Self {
            pages: [[0u8; 256]; 4],
        }
    }

    /// Maps `(game, group)` to the canonical `0..=3` page index matching SM83 `00:09A8` (Seasons)
    /// and `00:09CC` (Ages).
    pub const fn page_for_group(game: GameId, group: u8) -> usize {
        let g = (group & 7) as usize;
        match game {
            GameId::Seasons => [0, 1, 1, 1, 2, 3, 2, 3][g],
            GameId::Ages => [0, 1, 0, 1, 2, 3, 2, 3][g],
        }
    }

    #[inline]
    pub const fn get(&self, game: GameId, group: u8, room_id: u8) -> u8 {
        self.pages[Self::page_for_group(game, group)][room_id as usize]
    }

    #[inline]
    pub const fn has_flag(&self, game: GameId, group: u8, room_id: u8, mask: u8) -> bool {
        (self.get(game, group, room_id) & mask) != 0
    }

    #[inline]
    pub fn set_flag(&mut self, game: GameId, group: u8, room_id: u8, mask: u8) {
        self.pages[Self::page_for_group(game, group)][room_id as usize] |= mask;
    }

    #[inline]
    pub fn clear_flag(&mut self, game: GameId, group: u8, room_id: u8, mask: u8) {
        self.pages[Self::page_for_group(game, group)][room_id as usize] &= !mask;
    }

    pub fn clear_all(&mut self) {
        self.pages = [[0u8; 256]; 4];
    }
}

/// 128 global story/progression flags (`$C6D0..$C6DF` `wGlobalFlags`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GlobalFlags {
    pub bits: [u8; 16],
}

impl GlobalFlags {
    pub const fn new() -> Self {
        Self { bits: [0u8; 16] }
    }

    #[inline]
    pub const fn get(&self, flag_id: u8) -> bool {
        let byte_idx = ((flag_id >> 3) & 0x0F) as usize;
        let bit_mask = 1u8 << (flag_id & 7);
        (self.bits[byte_idx] & bit_mask) != 0
    }

    #[inline]
    pub fn set(&mut self, flag_id: u8) {
        let byte_idx = ((flag_id >> 3) & 0x0F) as usize;
        let bit_mask = 1u8 << (flag_id & 7);
        self.bits[byte_idx] |= bit_mask;
    }

    #[inline]
    pub fn clear(&mut self, flag_id: u8) {
        let byte_idx = ((flag_id >> 3) & 0x0F) as usize;
        let bit_mask = 1u8 << (flag_id & 7);
        self.bits[byte_idx] &= !bit_mask;
    }
}

/// Complete persistent save slot for a single Seasons or Ages campaign.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveSlot {
    pub game: GameId,
    pub slot_index: u8,
    pub hero_name: String,
    pub is_linked_game: bool,
    pub linked_source_slot: Option<u8>,
    pub active_group: u8,
    pub active_room: u8,
    pub active_season: u8,
    pub spawn_tile_col: u8,
    pub spawn_tile_row: u8,
    pub hearts_quarter: u8,
    pub max_hearts_quarter: u8,
    pub rupees: u16,
    pub keys: u8,
    pub dungeon_keys: [u8; 16],
    pub essences_mask: u8,
    pub play_time_ticks: u64,
    pub room_flags: RoomFlagsStore,
    pub global_flags: GlobalFlags,
}

impl SaveSlot {
    /// Creates a fresh starting campaign slot for `game` at its canonical opening room.
    pub fn new_campaign(game: GameId, slot_index: u8, hero_name: impl Into<String>) -> Self {
        let (active_room, spawn_tile_col, spawn_tile_row) = match game {
            GameId::Seasons => (0xE8, 5, 5), // Horon Village Square
            GameId::Ages => (0x78, 5, 6),    // Lynna City
        };
        Self {
            game,
            slot_index: slot_index.min(2),
            hero_name: hero_name.into(),
            is_linked_game: false,
            linked_source_slot: None,
            active_group: 0,
            active_room,
            active_season: 0,
            spawn_tile_col,
            spawn_tile_row,
            hearts_quarter: 12,
            max_hearts_quarter: 12,
            rupees: 0,
            keys: 0,
            dungeon_keys: [0; 16],
            essences_mask: 0,
            play_time_ticks: 0,
            room_flags: RoomFlagsStore::new(),
            global_flags: GlobalFlags::new(),
        }
    }

    /// Serializes this save slot into a deterministic, checksummed binary buffer.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1120);
        out.extend_from_slice(SAVE_MAGIC);
        out.extend_from_slice(&SAVE_VERSION.to_le_bytes());
        out.push(match self.game {
            GameId::Seasons => 0,
            GameId::Ages => 1,
        });
        out.push(self.slot_index);

        let name_bytes = self.hero_name.as_bytes();
        let name_len = name_bytes.len().min(32) as u8;
        out.push(name_len);
        out.extend_from_slice(&name_bytes[..usize::from(name_len)]);

        out.push(u8::from(self.is_linked_game));
        out.push(self.linked_source_slot.unwrap_or(0xFF));
        out.push(self.active_group);
        out.push(self.active_room);
        out.push(self.active_season);
        out.push(self.spawn_tile_col);
        out.push(self.spawn_tile_row);
        out.push(self.hearts_quarter);
        out.push(self.max_hearts_quarter);
        out.extend_from_slice(&self.rupees.to_le_bytes());
        out.push(self.keys);
        out.extend_from_slice(&self.dungeon_keys);
        out.push(self.essences_mask);
        out.extend_from_slice(&self.play_time_ticks.to_le_bytes());

        for page in &self.room_flags.pages {
            out.extend_from_slice(page);
        }
        out.extend_from_slice(&self.global_flags.bits);

        let checksum = fnv1a_32(&out);
        out.extend_from_slice(&checksum.to_le_bytes());
        out
    }

    /// Deserializes and checksum-verifies a `SaveSlot` from binary bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 16 {
            return Err("save buffer too short".to_string());
        }
        let payload_len = bytes.len() - 4;
        let expected_crc = u32::from_le_bytes([
            bytes[payload_len],
            bytes[payload_len + 1],
            bytes[payload_len + 2],
            bytes[payload_len + 3],
        ]);
        let actual_crc = fnv1a_32(&bytes[..payload_len]);
        if actual_crc != expected_crc {
            return Err(format!(
                "save checksum mismatch (expected 0x{expected_crc:08X}, got 0x{actual_crc:08X})"
            ));
        }

        let mut cur = 0usize;
        let read_u8 = |cur: &mut usize| -> Result<u8, String> {
            if *cur >= payload_len {
                return Err("unexpected EOF in save".to_string());
            }
            let v = bytes[*cur];
            *cur += 1;
            Ok(v)
        };
        let read_slice = |cur: &mut usize, len: usize| -> Result<&[u8], String> {
            if *cur + len > payload_len {
                return Err("unexpected EOF reading slice in save".to_string());
            }
            let s = &bytes[*cur..*cur + len];
            *cur += len;
            Ok(s)
        };

        let magic = read_slice(&mut cur, 4)?;
        if magic != SAVE_MAGIC {
            return Err("invalid save magic header".to_string());
        }
        let ver_b = read_slice(&mut cur, 2)?;
        let version = u16::from_le_bytes([ver_b[0], ver_b[1]]);
        if version != SAVE_VERSION {
            return Err(format!("unsupported save version {version}"));
        }
        let game = match read_u8(&mut cur)? {
            0 => GameId::Seasons,
            1 => GameId::Ages,
            other => return Err(format!("invalid game id {other}")),
        };
        let slot_index = read_u8(&mut cur)?;
        let name_len = usize::from(read_u8(&mut cur)?);
        let name_bytes = read_slice(&mut cur, name_len)?;
        let hero_name = String::from_utf8(name_bytes.to_vec())
            .map_err(|e| format!("invalid UTF-8 hero name: {e}"))?;

        let is_linked_game = read_u8(&mut cur)? != 0;
        let linked_raw = read_u8(&mut cur)?;
        let linked_source_slot = if linked_raw == 0xFF {
            None
        } else {
            Some(linked_raw)
        };
        let active_group = read_u8(&mut cur)?;
        let active_room = read_u8(&mut cur)?;
        let active_season = read_u8(&mut cur)?;
        let spawn_tile_col = read_u8(&mut cur)?;
        let spawn_tile_row = read_u8(&mut cur)?;
        let hearts_quarter = read_u8(&mut cur)?;
        let max_hearts_quarter = read_u8(&mut cur)?;
        let rupees_b = read_slice(&mut cur, 2)?;
        let rupees = u16::from_le_bytes([rupees_b[0], rupees_b[1]]);
        let keys = read_u8(&mut cur)?;
        let mut dungeon_keys = [0u8; 16];
        dungeon_keys.copy_from_slice(read_slice(&mut cur, 16)?);
        let essences_mask = read_u8(&mut cur)?;
        let play_b = read_slice(&mut cur, 8)?;
        let play_time_ticks = u64::from_le_bytes([
            play_b[0], play_b[1], play_b[2], play_b[3], play_b[4], play_b[5], play_b[6], play_b[7],
        ]);

        let mut room_flags = RoomFlagsStore::new();
        for page in &mut room_flags.pages {
            page.copy_from_slice(read_slice(&mut cur, 256)?);
        }
        let mut global_flags = GlobalFlags::new();
        global_flags.bits.copy_from_slice(read_slice(&mut cur, 16)?);

        Ok(Self {
            game,
            slot_index,
            hero_name,
            is_linked_game,
            linked_source_slot,
            active_group,
            active_room,
            active_season,
            spawn_tile_col,
            spawn_tile_row,
            hearts_quarter,
            max_hearts_quarter,
            rupees,
            keys,
            dungeon_keys,
            essences_mask,
            play_time_ticks,
            room_flags,
            global_flags,
        })
    }

    pub fn save_to_file(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create save dir: {e}"))?;
            }
        }
        fs::write(path, self.to_bytes()).map_err(|e| format!("failed to write save: {e}"))
    }

    pub fn load_from_file(path: &Path) -> Result<Self, String> {
        let data = fs::read(path).map_err(|e| format!("failed to read save: {e}"))?;
        Self::from_bytes(&data)
    }
}

fn fnv1a_32(data: &[u8]) -> u32 {
    let mut hash: u32 = 0x811C_9DC5;
    for &b in data {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_flags_page_mapping_matches_both_roms() {
        // Seasons (`00:09A8`): groups 1/2/3 share page 1 (`$C800`).
        let mut flags = RoomFlagsStore::new();
        flags.set_flag(GameId::Seasons, 1, 0x35, ROOMFLAG_BIT_ITEM);
        assert!(flags.has_flag(GameId::Seasons, 2, 0x35, ROOMFLAG_BIT_ITEM));
        assert!(!flags.has_flag(GameId::Seasons, 0, 0x35, ROOMFLAG_BIT_ITEM));

        // Ages (`00:09CC`): group 0 & 2 share page 0 (`$C700`), group 1 & 3 share page 1 (`$C800`).
        let mut aflags = RoomFlagsStore::new();
        aflags.set_flag(GameId::Ages, 0, 0x78, ROOMFLAG_BIT_VISITED);
        assert!(aflags.has_flag(GameId::Ages, 2, 0x78, ROOMFLAG_BIT_VISITED));
        assert!(!aflags.has_flag(GameId::Ages, 1, 0x78, ROOMFLAG_BIT_VISITED));
    }

    #[test]
    fn save_slot_binary_roundtrip_and_checksum() {
        let mut slot = SaveSlot::new_campaign(GameId::Seasons, 1, "Link");
        slot.rupees = 125;
        slot.keys = 2;
        slot.essences_mask = 0b0000_0101;
        slot.room_flags
            .set_flag(GameId::Seasons, 4, 0x10, ROOMFLAG_BIT_ITEM | ROOMFLAG_BIT_VISITED);
        slot.global_flags.set(42);
        slot.global_flags.set(127);

        let bytes = slot.to_bytes();
        let decoded = SaveSlot::from_bytes(&bytes).expect("valid save roundtrip");
        assert_eq!(decoded, slot);
        assert!(decoded.global_flags.get(42));
        assert!(decoded.global_flags.get(127));
        assert!(!decoded.global_flags.get(41));

        // Corrupt a single byte and confirm checksum catches it.
        let mut corrupted = bytes;
        corrupted[10] ^= 0xFF;
        assert!(SaveSlot::from_bytes(&corrupted).is_err());
    }
}
