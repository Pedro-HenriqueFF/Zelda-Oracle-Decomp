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

/// Authentic SM83 `wWarpTransition` (`05:49DF` S / `05:4A26` A) entry/exit choreography
/// executed when Link arrives in a destination room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarpChoreography {
    /// Instant arrival (`trans_type == 0x00`): Link appears at spawn facing `facing`.
    Instant { facing: Facing },
    /// Doorway / cave walk-in (`trans_type == 0x02 | 0x03`, `05:4A5E` S / `05:4AA5` A):
    /// Link walks 16 px (`counter1 = 0x10`) into the room along `facing` at 1 px/tick.
    WalkIn { facing: Facing, ticks: u8 },
    /// Stairs emerge (`trans_type == 0x01 | 0x04`, `05:4A12` / `05:4B21`):
    /// Link emerges onto the stairs tile facing `facing` with a brief settle lock.
    StairsEmerge { facing: Facing, ticks: u8 },
    /// Drop-in from ceiling (`trans_type == 0x05 | 0x06`, `05:4B32` / `05:4B83`):
    /// Link drops from `start_z_subpx` with gravity `gravity_subpx` per tick until landing.
    DropIn {
        facing: Facing,
        start_z_subpx: i32,
        gravity_subpx: i32,
    },
    /// Walk-out (`trans_type == 0x07`, `05:4BDE`): Link walks Down (`speed=$28`) out of doorway.
    WalkOut { facing: Facing, ticks: u8 },
}

/// Decoded tile hazard class from Bank `05` `hazardCollisionTable` (`05:7BAD` S / `05:7C6E` A).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileHazard {
    None,
    /// Pit / bottomless hole (`0x01` / `0x02`): triggers `05:5DD9` center suction & 36-tick fall.
    Pit,
    /// Shallow water / puddle (`0x05`): walkable with animated wading ripples at Link's feet.
    ShallowWater,
    /// Deep water / river / whirlpool (`0x11` / `0x07` / `0x17`): triggers drowning without Flippers.
    DeepWater,
    /// Tall grass (`0x08`).
    TallGrass,
    /// Other ROM hazard ID (ice, lava, conveyor, etc.).
    Other(u8),
}

impl ResolvedWarp {
    /// Returns true if the destination is an indoor/cave room (groups 2..=3, or Subrosia indoor rooms).
    pub fn is_indoor_cave(&self) -> bool {
        matches!(self.dest_group, 2 | 3)
    }

    /// Decodes the exact SM83 `wWarpTransition` choreography (`05:49DF` S / `05:4A26` A) from
    /// `self.transition` (`$CC65` S / `$CC49` A):
    /// - `trans_type = transition & 0x0F`
    /// - `bit 6 (0x40)`: `0` = walk/enter Up from bottom doorway; `1` = walk/enter Down from top
    /// - `bits 4..=5`: directional hint (`0=Up, 1=Right, 2=Down, 3=Left`)
    pub fn choreography(&self) -> WarpChoreography {
        let trans_type = self.transition & 0x0F;
        let bit6_down = (self.transition & 0x40) != 0;
        let dir_bits = (self.transition >> 4) & 0x03;
        let hint_facing = match dir_bits {
            0 => Facing::Up,
            1 => Facing::Right,
            2 => Facing::Down,
            _ => Facing::Left,
        };
        match trans_type {
            // `05:4A5E` S / `05:4AA5` A: Walk-in choreography (`counter1 = 0x10`, `05:4A91`:
            // bit6==0 -> Facing::Up, bit6==1 -> Facing::Down).
            0x02 | 0x03 => WarpChoreography::WalkIn {
                facing: if bit6_down { Facing::Down } else { Facing::Up },
                ticks: 0x10,
            },
            // `05:4A12` / `05:4B21`: Stairs emerge (brief settle, facing Down by default unless hinted).
            0x01 | 0x04 => WarpChoreography::StairsEmerge {
                facing: if self.dest_row == 0x0F {
                    if bit6_down { Facing::Down } else { Facing::Up }
                } else {
                    Facing::Down
                },
                ticks: 12,
            },
            // `05:4B32` / `05:4B83`: Drop-in from ceiling (`z` drops with gravity `$20` or `$18`).
            0x05 | 0x06 => WarpChoreography::DropIn {
                facing: Facing::Down,
                start_z_subpx: 48 << 8,
                gravity_subpx: if trans_type == 0x05 { 0x20 } else { 0x18 },
            },
            // `05:4BDE`: Walk-out (`dir=Down`, `0x10` ticks).
            0x07 => WarpChoreography::WalkOut {
                facing: Facing::Down,
                ticks: 0x10,
            },
            _ => WarpChoreography::Instant {
                facing: if self.dest_row == 0x0F {
                    if bit6_down { Facing::Down } else { Facing::Up }
                } else {
                    hint_facing
                },
            },
        }
    }

    /// Resolves Link's room-local spawn `(x_px, y_px)` inside the destination room (`rw x rh`),
    /// faithfully decoding Capcom's `05:4AC3` (S) / `05:4B0A` (A) `wWarpDestPos` + `05:4B19` table:
    /// - `dest_row == 0x0F && dest_col == 0x0F` (`0xFF`):
    ///   - `bit 6 == 0` (bottom entrance): `(rw / 2, rh - 12)` (walks Up 16 px via `WalkIn`)
    ///   - `bit 6 == 1` (top entrance):    `(rw / 2, 12)` (walks Down 16 px via `WalkIn`)
    /// - `dest_row == 0x0F && dest_col < 0x0F` (`0xF0..=0xFE`):
    ///   - X = `dest_col * 16 + 8`, Y = bottom (`rh - 12`) or top (`12`) per `bit 6`
    /// - otherwise: center of `(dest_col, dest_row)` clamped safely inside the room.
    pub fn spawn_pixels(&self, dest_rw: i32, dest_rh: i32) -> (i32, i32) {
        let max_x = (dest_rw - 12).max(8);
        let max_y = (dest_rh - 14).max(8);
        let bit6_top = (self.transition & 0x40) != 0;
        let is_walk_in = matches!(self.transition & 0x0F, 0x02 | 0x03);
        let edge_y = if bit6_top {
            if is_walk_in { 8 } else { 20 }
        } else if is_walk_in {
            (dest_rh - 10).max(16)
        } else {
            (dest_rh - 22).max(16)
        };
        if self.dest_row == 0x0F && self.dest_col == 0x0F {
            // `05:4B19`: small room = (0x50=80, edge_y), large room = (0x78=120, edge_y).
            (dest_rw / 2, edge_y)
        } else if self.dest_row == 0x0F {
            // `05:4B01`: doorway at specific column `dest_col`.
            let x = (i32::from(self.dest_col) * 16 + 8).clamp(12, max_x);
            (x, edge_y)
        } else {
            let x = (i32::from(self.dest_col) * 16 + 8).clamp(8, max_x);
            let y = (i32::from(self.dest_row) * 16 + 8).clamp(8, max_y);
            (x, y)
        }
    }
}

/// Looks up the exact ROM tile hazard for `(collision_group, tile_id)` directly from Bank `05`'s
/// `hazardCollisionTable` (`05:7BAD` Seasons / `05:7C6E` Ages).
pub fn tile_hazard(
    rom: &OracleRom,
    collision_group: u8,
    tile_id: u8,
) -> Result<TileHazard, RomError> {
    if tile_id == 0x00 || collision_group >= 6 {
        return Ok(TileHazard::None);
    }
    let spec = tables_for(rom.game_id());
    let bank = spec.hazard_collision_table.bank();
    let list_ptr =
        rom.read_u16_le(spec.hazard_collision_table.offset(u16::from(collision_group) * 2))?;
    let mut cur = BankAddr::new(bank, list_ptr);
    for _ in 0..96 {
        let tid = rom.read_u8(cur)?;
        if tid == 0x00 {
            break;
        }
        let hazard_id = rom.read_u8(cur.offset(1))?;
        if tid == tile_id {
            return Ok(match hazard_id {
                0x01 | 0x02 => TileHazard::Pit,
                0x05 => TileHazard::TallGrass,
                0x06 => TileHazard::Other(0x06), // Stairs (`0xD0` overworld, `0x50..0x53` dungeon)
                0x11 => TileHazard::ShallowWater, // Puddle / shallow wading water (`0xFA` S, `0xF9` A)
                0x07 | 0x17 => TileHazard::DeepWater, // Deep water (`0xFD` S, `0xFA`/`0xFE`/`0xFF` A)
                0x08 => TileHazard::Other(0x08),
                other => TileHazard::Other(other),
            });
        }
        cur = cur.offset(2);
    }
    Ok(TileHazard::None)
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
    // `05:473E` (Seasons): tile `0xDD` is a special downward jump ledge.
    // `05:4763` (Ages): tile `0xD4` is a special downward jump ledge.
    if collision_group == 0
        && ((tile_id == 0xDD && rom.game_id() == crate::rom::GameId::Seasons)
            || (tile_id == 0xD4 && rom.game_id() == crate::rom::GameId::Ages))
    {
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
