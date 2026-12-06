//! Bank 04 warp source & destination table parsers for both Oracle of Seasons and Oracle of Ages.

use crate::rom::{BankAddr, OracleRom, RomError};
use crate::sprites::Facing;
use crate::tables::tables_for;

/// How a warp entry in a room is triggered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarpTrigger {
    /// Specific `(col, row)` metatile coordinate inside the room (from a pointed subtable).
    Tile { col: u8, row: u8 },
    /// Any door/staircase entrance tile in the room (whole-room door warp).
    AnyDoorTile,
    /// Walking off one of the room edges (bit 0 = Up, 1 = Right, 2 = Down, 3 = Left).
    RoomEdge { mask: u8 },
}

/// A resolved warp leading from a room to a target `(dest_group, dest_room, dest_col, dest_row)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedWarp {
    pub trigger: WarpTrigger,
    pub dest_group: u8,
    pub dest_room: u8,
    pub dest_col: u8,
    pub dest_row: u8,
    pub transition: u8,
}

impl ResolvedWarp {
    /// Returns true if the destination is an indoor/cave room (groups 2..=3, or Subrosia indoor rooms).
    pub fn is_indoor_cave(&self) -> bool {
        matches!(self.dest_group, 2 | 3)
    }

    /// Resolves Link's room-local spawn `(x_px, y_px)` inside the destination room (`rw x rh`),
    /// faithfully decoding Capcom's `05:4AC3` (`wWarpDestPos`) entrance sentinels:
    /// - `dest_row == 0x0F && dest_col == 0x0F` (`0xFF`): bottom-center entrance (`rw / 2`, `rh - 22`)
    /// - `dest_row == 0x0F && dest_col < 0x0F` (`0xF0..=0xFE`): bottom doorway at `dest_col`
    /// - otherwise: center of `(dest_col, dest_row)` clamped safely inside the room.
    pub fn spawn_pixels(&self, dest_rw: i32, dest_rh: i32) -> (i32, i32) {
        let max_x = (dest_rw - 12).max(8);
        let max_y = (dest_rh - 18).max(8);
        if self.dest_row == 0x0F && self.dest_col == 0x0F {
            // `05:4B19`: small room = (80, bottom), large room = (120, bottom).
            (dest_rw / 2, (dest_rh - 22).max(16))
        } else if self.dest_row == 0x0F {
            // `05:4B01`: bottom doorway at specific column `dest_col`.
            let x = (i32::from(self.dest_col) * 16 + 8).clamp(12, max_x);
            (x, (dest_rh - 22).max(16))
        } else {
            let x = (i32::from(self.dest_col) * 16 + 8).clamp(8, max_x);
            let y = (i32::from(self.dest_row) * 16 + 8).clamp(8, max_y);
            (x, y)
        }
    }
}

/// Checks whether `tile_id` is a doorway, cave entrance, or stairs warp trigger tile for
/// `collision_group` (`0..=5`), directly reading Bank `01`'s `01:60E8` (Seasons) / `01:6238` (Ages)
/// warp-tile lookup tables.
pub fn is_warp_door_tile(
    rom: &OracleRom,
    collision_group: u8,
    tile_id: u8,
) -> Result<bool, RomError> {
    if tile_id == 0x00 || collision_group >= 6 {
        return Ok(false);
    }
    let spec = tables_for(rom.game_id());
    let bank = spec.warp_tile_table.bank();
    let list_ptr =
        rom.read_u16_le(spec.warp_tile_table.offset(u16::from(collision_group) * 2))?;
    let mut cur = BankAddr::new(bank, list_ptr);
    for _ in 0..64 {
        let tid = rom.read_u8(cur)?;
        if tid == 0x00 {
            break;
        }
        if tid == tile_id {
            return Ok(true);
        }
        cur = cur.offset(2);
    }
    Ok(false)
}

/// Checks whether `tile_id` is a jumpable cliff ledge in `collision_group` (`0..=5`) directly from
/// Capcom's Bank `05` cliff-ledge tables (`05:7C9A` Seasons / `05:7D09` Ages, called by `05:4742`),
/// returning the exact cardinal `Facing` direction Link must push to leap off the ledge.
pub fn cliff_ledge_direction(
    rom: &OracleRom,
    collision_group: u8,
    tile_id: u8,
) -> Result<Option<Facing>, RomError> {
    if tile_id == 0x00 || collision_group >= 6 {
        return Ok(None);
    }
    // `05:473E`: tile `0xDD` is a special downward jump ledge in Seasons.
    if tile_id == 0xDD && rom.game_id() == crate::rom::GameId::Seasons && collision_group == 0 {
        return Ok(Some(Facing::Down));
    }
    let spec = tables_for(rom.game_id());
    let bank = spec.cliff_ledge_table.bank();
    let list_ptr =
        rom.read_u16_le(spec.cliff_ledge_table.offset(u16::from(collision_group) * 2))?;
    let mut cur = BankAddr::new(bank, list_ptr);
    for _ in 0..64 {
        let tid = rom.read_u8(cur)?;
        if tid == 0x00 {
            break;
        }
        let angle = rom.read_u8(cur.offset(1))?;
        if tid == tile_id {
            let dir = match angle {
                0x00 => Some(Facing::Up),
                0x08 => Some(Facing::Right),
                0x10 => Some(Facing::Down),
                0x18 => Some(Facing::Left),
                _ => None,
            };
            return Ok(dir);
        }
        cur = cur.offset(2);
    }
    Ok(None)
}

/// Resolves a `(dest_group, dest_index)` pair through `warpDestinationsTable` in Bank 04.
pub fn resolve_warp_destination(
    rom: &OracleRom,
    dest_group: u8,
    dest_index: u8,
) -> Result<(u8, u8, u8, u8), RomError> {
    let spec = tables_for(rom.game_id());
    let bank = spec.warp_destinations_table.bank();
    let grp_ptr =
        rom.read_u16_le(spec.warp_destinations_table.offset(u16::from(dest_group & 0x07) * 2))?;
    let entry_addr = BankAddr::new(bank, grp_ptr.wrapping_add(u16::from(dest_index) * 3));
    let b = rom.slice(entry_addr, 3)?;
    let dest_room = b[0];
    let pos_yx = b[1];
    let dest_row = pos_yx >> 4;
    let dest_col = pos_yx & 0x0F;
    let transition = b[2];
    Ok((dest_room, dest_col, dest_row, transition))
}

/// Loads all resolved warp triggers for `(group, room_id)` from `warpSourcesTable` in Bank 04.
pub fn load_room_warps(
    rom: &OracleRom,
    group: u8,
    room_id: u8,
) -> Result<Vec<ResolvedWarp>, RomError> {
    let spec = tables_for(rom.game_id());
    let bank = spec.warp_sources_table.bank();
    let tbl_ptr =
        rom.read_u16_le(spec.warp_sources_table.offset(u16::from(group & 0x07) * 2))?;
    let mut cur = BankAddr::new(bank, tbl_ptr);
    let mut warps = Vec::new();

    for _ in 0..512 {
        let flags = rom.read_u8(cur)?;
        if flags == 0xFF {
            break;
        }
        let rec = rom.slice(cur, 4)?;
        let is_end = (flags & 0x80) != 0;
        let is_pointed = (flags & 0x40) != 0;

        if rec[1] == room_id {
            if is_pointed {
                let sub_ptr = u16::from_le_bytes([rec[2], rec[3]]);
                let mut sub_cur = BankAddr::new(bank, sub_ptr);
                for _ in 0..64 {
                    let sflags = rom.read_u8(sub_cur)?;
                    if sflags == 0xFF {
                        break;
                    }
                    let srec = rom.slice(sub_cur, 4)?;
                    let tile_yx = srec[1];
                    let dest_idx = srec[2];
                    let dest_group = (srec[3] >> 4) & 0x07;
                    let col = tile_yx & 0x0F;
                    let row = tile_yx >> 4;
                    if let Ok((dest_room, dest_col, dest_row, transition)) =
                        resolve_warp_destination(rom, dest_group, dest_idx)
                    {
                        let trigger = if (sflags & 0x0F) != 0 {
                            WarpTrigger::RoomEdge { mask: sflags & 0x0F }
                        } else {
                            WarpTrigger::Tile { col, row }
                        };
                        warps.push(ResolvedWarp {
                            trigger,
                            dest_group,
                            dest_room,
                            dest_col,
                            dest_row,
                            transition,
                        });
                    }
                    if (sflags & 0x80) != 0 {
                        break;
                    }
                    sub_cur = sub_cur.offset(4);
                }
            } else {
                let dest_idx = rec[2];
                let dest_group = (rec[3] >> 4) & 0x07;
                if let Ok((dest_room, dest_col, dest_row, transition)) =
                    resolve_warp_destination(rom, dest_group, dest_idx)
                {
                    let edge_mask = flags & 0x0F;
                    let trigger = if edge_mask != 0 {
                        WarpTrigger::RoomEdge { mask: edge_mask }
                    } else {
                        WarpTrigger::AnyDoorTile
                    };
                    warps.push(ResolvedWarp {
                        trigger,
                        dest_group,
                        dest_room,
                        dest_col,
                        dest_row,
                        transition,
                    });
                }
            }
        }

        if is_end {
            break;
        }
        cur = cur.offset(4);
    }

    Ok(warps)
}
