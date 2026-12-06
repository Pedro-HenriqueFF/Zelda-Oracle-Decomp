//! Signpost text lookup (`06:40BC`), per-room chest contents (`00:109A` S / `00:10CC` A),
//! and `treasureObjectData` (`15:5129` S / `16:5332` A) parsers for both `AZ7E` and `AZ8E`.

use crate::rom::{BankAddr, OracleRom, RomError};
use crate::tables::tables_for;

/// Signpost text group used by `06:40E0` (`ld b, $2e`) in both Seasons and Ages.
pub const SIGNPOST_TEXT_GROUP: u8 = 0x2E;

/// Fallback text `(0x09, 0x01)` when a signpost tile has no entry (`06:40E7`).
pub const SIGNPOST_FALLBACK_TEXT: (u8, u8) = (0x09, 0x01);

/// Wrong-side signpost text `(0x51, 0x0E)` when Link is not facing Up (`06:40B7`).
pub const SIGNPOST_WRONG_SIDE_TEXT: (u8, u8) = (0x51, 0x0E);

/// Wrong-side chest text `(0x51, 0x0D)` when Link is not facing Up (`06:4032`).
pub const CHEST_WRONG_SIDE_TEXT: (u8, u8) = (0x51, 0x0D);

/// Treasure item-get text group (`TX_00xx` — `group = 0x00`).
pub const TREASURE_TEXT_GROUP: u8 = 0x00;

/// Authentic `SND_OPENCHEST` SFX ID (`06:4054`: `ld a, $6c`).
pub const OPEN_CHEST_SFX_ID: u8 = 0x6C;

/// A signpost text entry from Bank `06` (`06:7552` S / `06:7784` A).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignpostEntry {
    /// Tile position byte `(row << 4) | col` in the room.
    pub tile_pos: u8,
    /// Room ID `0x00..=0xFF` within the group.
    pub room_id: u8,
    /// Text group (always `0x2E`).
    pub text_group: u8,
    /// Text index within group `0x2E`.
    pub text_index: u8,
}

/// Loads all signpost text entries for `group` (`0..=5`) from Bank `06`.
pub fn load_group_signposts(rom: &OracleRom, group: u8) -> Result<Vec<SignpostEntry>, RomError> {
    if group > 5 {
        return Ok(Vec::new());
    }
    let spec = tables_for(rom.game_id());
    let ptr = rom.read_u16_le(spec.signpost_text_table.offset(u16::from(group) * 2))?;
    let mut cur = BankAddr::new(spec.signpost_text_table.bank(), ptr);
    let mut out = Vec::new();
    for _ in 0..256 {
        let tile_pos = rom.read_u8(cur)?;
        if tile_pos == 0x00 {
            break;
        }
        let room_id = rom.read_u8(cur.offset(1))?;
        let text_index = rom.read_u8(cur.offset(2))?;
        out.push(SignpostEntry {
            tile_pos,
            room_id,
            text_group: SIGNPOST_TEXT_GROUP,
            text_index,
        });
        cur = cur.offset(3);
    }
    Ok(out)
}

/// Looks up the exact `(text_group, text_index)` for a signpost at `(group, room_id, tile_pos)`
/// following `06:40BC..06:40EE` (identical in both Seasons and Ages).
pub fn lookup_signpost_text(
    rom: &OracleRom,
    group: u8,
    room_id: u8,
    tile_pos: u8,
) -> Result<(u8, u8), RomError> {
    let entries = load_group_signposts(rom, group)?;
    if let Some(e) = entries
        .iter()
        .find(|e| e.tile_pos == tile_pos && e.room_id == room_id)
    {
        return Ok((e.text_group, e.text_index));
    }
    Ok(SIGNPOST_FALLBACK_TEXT)
}

/// A per-room treasure chest entry from `chestData` (`15:4F6C` S / `16:5108` A).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChestEntry {
    /// Tile position byte `(row << 4) | col` in the room.
    pub tile_pos: u8,
    /// Room ID `0x00..=0xFF` within the group.
    pub room_id: u8,
    /// Treasure ID (`TREASURE_*`).
    pub treasure_id: u8,
    /// Treasure subid (passed to `treasureObjectData`).
    pub treasure_subid: u8,
}

/// Loads all chest entries for `group` (`0..=7`) from `chestDataGroupTable`.
pub fn load_group_chests(rom: &OracleRom, group: u8) -> Result<Vec<ChestEntry>, RomError> {
    if group > 7 {
        return Ok(Vec::new());
    }
    let spec = tables_for(rom.game_id());
    let ptr = rom.read_u16_le(spec.chest_data_table.offset(u16::from(group) * 2))?;
    let mut cur = BankAddr::new(spec.chest_data_table.bank(), ptr);
    let mut out = Vec::new();
    for _ in 0..256 {
        let tile_pos = rom.read_u8(cur)?;
        if tile_pos == 0xFF {
            break;
        }
        let room_id = rom.read_u8(cur.offset(1))?;
        let treasure_id = rom.read_u8(cur.offset(2))?;
        let treasure_subid = rom.read_u8(cur.offset(3))?;
        out.push(ChestEntry {
            tile_pos,
            room_id,
            treasure_id,
            treasure_subid,
        });
        cur = cur.offset(4);
    }
    Ok(out)
}

/// Looks up the treasure chest contents for `(group, room_id)` mirroring `00:109A` (S) / `00:10CC` (A).
pub fn lookup_room_chest(
    rom: &OracleRom,
    group: u8,
    room_id: u8,
) -> Result<Option<ChestEntry>, RomError> {
    let entries = load_group_chests(rom, group)?;
    Ok(entries.into_iter().find(|e| e.room_id == room_id))
}

/// Decoded `treasureObjectData` record (`15:5129` S / `16:5332` A, read by `15:463F` S / `16:4525` A).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreasureObjectInfo {
    pub treasure_id: u8,
    pub subid: u8,
    /// Spawn mode (`(byte0 >> 4) & 0x07`): `3` = chest pop-out, `0` = instant, etc.
    pub spawn_mode: u8,
    /// Collect mode (`byte0 & 0x07`): `0`=touch, `1`=pickup, `2`=1-hand hold-up, `3`=chest/2-hand hold-up.
    pub collect_mode: u8,
    /// Whether collecting sets `ROOMFLAG_BIT_ITEM` (`(byte0 & 0x08) != 0`).
    pub set_room_flag: bool,
    /// Reward parameter (e.g., item level, rupee index into `rupeeValues`, small key count, bomb count).
    pub param: u8,
    /// Item-get text index in group `0x00` (`None` when raw byte is `0xFF`).
    pub text_index: Option<u8>,
    /// `Interaction 0x60` OAM graphic subid.
    pub gfx_index: u8,
}

impl TreasureObjectInfo {
    /// Returns Link's exact SM83 hold-up pose per `09:4211..09:425E` (`Interaction 0x60`):
    /// - `None` (`collect_mode == 0`): Link stays facing Up; item floats above the open chest.
    /// - `Some(false)` (`collect_mode == 1 | 4`): 1-hand hold-up (`1A:4DA0`), item at `(-4, -14)`.
    /// - `Some(true)` (`collect_mode == 2 | 3 | 5`): 2-hand hold-up (`1A:4DE0`), item at `(0, -14)`.
    pub const fn link_hold_up_pose(&self) -> Option<bool> {
        match self.collect_mode {
            1 | 4 => Some(false),
            2 | 3 | 5 => Some(true),
            _ => None,
        }
    }
}

/// Looks up `treasureObjectData` for `(treasure_id, subid)` mirroring `15:463F` (S) / `16:4525` (A).
pub fn lookup_treasure_object(
    rom: &OracleRom,
    treasure_id: u8,
    subid: u8,
) -> Result<TreasureObjectInfo, RomError> {
    let spec = tables_for(rom.game_id());
    let bank = spec.treasure_object_data_table.bank();
    let mut entry_addr = spec
        .treasure_object_data_table
        .offset(u16::from(treasure_id) * 4);

    let b0 = rom.read_u8(entry_addr)?;
    if (b0 & 0x80) != 0 {
        let sub_ptr = rom.read_u16_le(entry_addr.offset(1))?;
        entry_addr = BankAddr::new(bank, sub_ptr).offset(u16::from(subid) * 4);
    }

    let raw = rom.slice(entry_addr, 4)?;
    Ok(TreasureObjectInfo {
        treasure_id,
        subid,
        spawn_mode: (raw[0] >> 4) & 0x07,
        collect_mode: raw[0] & 0x07,
        set_room_flag: (raw[0] & 0x08) != 0,
        param: raw[1],
        text_index: if raw[2] == 0xFF { None } else { Some(raw[2]) },
        gfx_index: raw[3],
    })
}

/// Decodes a BCD rupee value from Bank `00` `rupeeValues` (`00:176A` S / `00:1791` A).
pub fn lookup_rupee_value(rom: &OracleRom, rupee_index: u8) -> Result<u16, RomError> {
    let spec = tables_for(rom.game_id());
    let addr = spec.rupee_values_table.offset(u16::from(rupee_index) * 2);
    let lo = rom.read_u8(addr)?;
    let hi = rom.read_u8(addr.offset(1))?;
    let bcd = |b: u8| u16::from((b >> 4) * 10 + (b & 0x0F));
    Ok(bcd(hi) * 100 + bcd(lo))
}
