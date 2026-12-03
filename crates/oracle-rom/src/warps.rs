//! Bank 04 warp source & destination table parsers for both Oracle of Seasons and Oracle of Ages.

use crate::rom::{BankAddr, OracleRom, RomError};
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
