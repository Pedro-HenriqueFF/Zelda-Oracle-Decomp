//! Clean-room per-room Object Spawn List parser for Oracle of Seasons (`AZ7E`) and
//! Oracle of Ages (`AZ8E`).
//!
//! Verified directly from SM83 disassembly:
//! - Seasons (`AZ7E`): `11:58B5` (`loadRoomObjects`), group table `11:5B3B`, streams in Bank `11`,
//!   opcodes `$F0..$F9`, `$FE`, `$FF`.
//! - Ages (`AZ8E`): `12:55B7` (`loadRoomObjects`), group table `15:432B` (via `15:4315`),
//!   streams in Bank `12`, opcodes `$F0..$FA`, `$FE`, `$FF`.

use crate::rom::{BankAddr, GameId, OracleRom, RomError};
use crate::tables::tables_for;

/// High-level Capcom object slot category matching WRAM `$D040/$D080/$D0C0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    /// Interactions (`$D040..$D07F`): NPCs, triggers, chests, cutscenes, switches, signs, doors.
    Interaction,
    /// Enemies (`$D080..$D0BF`): Monsters, bosses, traps, and item-drop spawners (`id = 0x59`).
    Enemy,
    /// Parts (`$D0C0..$D0FF`): Projectiles, levers, torches, switches, dungeon mechanisms.
    Part,
}

/// Spawn placement mode for a parsed room object entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectPosition {
    /// Position-less interaction (`$F1` NoValueInteraction) — scripts/triggers place themselves.
    None,
    /// Exact room-local pixel coordinates `(x, y)` (for `$F8`/`$FA`, unpacked from compact `YX`
    /// byte via `y = (yx & 0xF0) | 8`, `x = ((yx & 0x0F) << 4) | 8`).
    Exact { x: u8, y: u8 },
    /// Random walkable tile spawn (`$F6` RandomPositionEnemy) spawning `count` instances.
    Random { count: u8 },
}

/// Event phase filter from `$F3` (Always), `$F4` (BeforeEvent), and `$F5` (AfterEvent) sub-pointers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventPhase {
    Always,
    /// Only active when room flag bit 7 is clear (`$F4`).
    BeforeEvent,
    /// Only active when room flag bit 7 is set (`$F5`).
    AfterEvent,
}

/// Flags carried by `$F6`, `$F7`, and Ages `$FA` enemy spawn opcodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EnemySpawnFlags {
    /// Bit 0 (`0x01`): Spawn even if enemy was recently killed (`no_kill_check`).
    pub no_kill_check: bool,
    /// Bit 1 (`0x02`): Do not count toward the room's enemy-clear counter (`wNumEnemies`).
    pub uncounted: bool,
    /// Raw flags byte from the ROM stream (for `$F6`, low 5 bits; for `$F7`/`$FA`, full byte).
    pub raw: u8,
}

impl EnemySpawnFlags {
    pub const fn from_raw(raw: u8) -> Self {
        Self {
            no_kill_check: (raw & 0x01) != 0,
            uncounted: (raw & 0x02) != 0,
            raw,
        }
    }
}

/// A single decoded object spawn directive from a room's object stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomObjectSpawn {
    pub kind: ObjectKind,
    pub id: u8,
    pub subid: u8,
    /// Optional 3rd parameter byte (`var03`) present on `$F9` (6-byte generic object) entries.
    pub var03: Option<u8>,
    pub position: ObjectPosition,
    pub flags: EnemySpawnFlags,
    /// Bitmask from active `$F0` conditional block (`0xFF` = unconditional).
    /// Matches `(condition_mask & (1 << room_state_modifier)) != 0`.
    pub condition_mask: u8,
    /// Whether this spawn came from the main stream / `$F3` (`Always`), `$F4` (`BeforeEvent`),
    /// or `$F5` (`AfterEvent`).
    pub event_phase: EventPhase,
    /// Which opcode emitted this entry (`0xF1`, `0xF2`, `0xF6`, `0xF7`, `0xF8`, `0xF9`, `0xFA`).
    pub source_opcode: u8,
}

impl RoomObjectSpawn {
    /// Returns true if this spawn is active for the given room state modifier (`0..=7`, e.g.
    /// season `0..=3` in Holodrum) and room event completion flag (`bit 7` of room flags).
    pub const fn matches_state(&self, room_state: u8, after_event: bool) -> bool {
        let state_bit = 1u8.wrapping_shl((room_state & 7) as u32);
        if (self.condition_mask & state_bit) == 0 {
            return false;
        }
        match self.event_phase {
            EventPhase::Always => true,
            EventPhase::BeforeEvent => !after_event,
            EventPhase::AfterEvent => after_event,
        }
    }
}

/// Complete decoded object spawn list for a `(group, room_id)` pair.
#[derive(Debug, Clone)]
pub struct RoomObjectList {
    pub group: u8,
    pub room_id: u8,
    pub stream_addr: BankAddr,
    pub spawns: Vec<RoomObjectSpawn>,
}

impl RoomObjectList {
    /// Filters spawns for a specific `room_state` (`0..=7`) and `after_event` room flag.
    pub fn active_spawns(
        &self,
        room_state: u8,
        after_event: bool,
    ) -> impl Iterator<Item = &RoomObjectSpawn> {
        self.spawns
            .iter()
            .filter(move |s| s.matches_state(room_state, after_event))
    }
}

/// Unpacks Capcom's compact `YX` tile-center byte (`00:2076` / `setShortPosition`) into `(x, y)`
/// room-local pixel coordinates.
#[inline]
pub const fn unpack_compact_yx(yx: u8) -> (u8, u8) {
    let y = (yx & 0xF0) | 0x08;
    let x = ((yx & 0x0F) << 4) | 0x08;
    (x, y)
}

/// Resolves the ROM `BankAddr` of the object data stream for `(group, room_id)`.
pub fn room_object_stream_addr(
    rom: &OracleRom,
    group: u8,
    room_id: u8,
) -> Result<BankAddr, RomError> {
    if group >= 8 {
        return Err(RomError::InvalidFormat(format!(
            "object group {group} out of range (expected 0..8)"
        )));
    }
    let spec = tables_for(rom.game_id());
    let group_ptr_addr = spec.object_group_table.offset(u16::from(group) * 2);
    let room_table_ptr = rom.read_u16_le(group_ptr_addr)?;
    let room_entry_addr =
        BankAddr::new(spec.object_group_table.bank(), room_table_ptr).offset(u16::from(room_id) * 2);
    let stream_ptr = rom.read_u16_le(room_entry_addr)?;
    Ok(BankAddr::new(spec.object_data_bank, stream_ptr))
}

/// Parses the entire object spawn stream for `(group, room_id)`, expanding all `$F3` (`Pointer`),
/// `$F4` (`BeforeEventPointer`), and `$F5` (`AfterEventPointer`) sub-lists while preserving
/// `$F0` conditional masks and event-phase metadata.
pub fn load_room_objects(
    rom: &OracleRom,
    group: u8,
    room_id: u8,
) -> Result<RoomObjectList, RomError> {
    let stream_addr = room_object_stream_addr(rom, group, room_id)?;
    let mut spawns = Vec::new();
    parse_stream(
        rom,
        stream_addr,
        EventPhase::Always,
        0xFF,
        0,
        &mut spawns,
    )?;
    Ok(RoomObjectList {
        group,
        room_id,
        stream_addr,
        spawns,
    })
}

const MAX_POINTER_DEPTH: u8 = 8;

fn parse_stream(
    rom: &OracleRom,
    start: BankAddr,
    phase: EventPhase,
    initial_cond: u8,
    depth: u8,
    out: &mut Vec<RoomObjectSpawn>,
) -> Result<(), RomError> {
    if depth > MAX_POINTER_DEPTH {
        return Err(RomError::InvalidFormat(format!(
            "object pointer recursion exceeded {MAX_POINTER_DEPTH} at {start}"
        )));
    }

    let bank = start.bank();
    let mut addr = start;
    let mut cond_mask = initial_cond;
    let is_ages = rom.game_id() == GameId::Ages;

    // Hard safety cap so malformed streams can never infinite-loop.
    let mut steps = 0usize;
    loop {
        steps += 1;
        if steps > 4096 {
            return Err(RomError::InvalidFormat(format!(
                "object stream runaway at {addr} (started at {start})"
            )));
        }

        let op = rom.read_u8(addr)?;
        if op == 0xFF {
            // End of object list.
            return Ok(());
        }
        if op == 0xFE {
            // Return from sub-pointer (`$F3`/`$F4`/`$F5`).
            if depth == 0 {
                return Err(RomError::InvalidFormat(format!(
                    "unexpected $FE return at top level ({addr})"
                )));
            }
            return Ok(());
        }

        // Authentic SM83 dispatch (`11:58ea` in Seasons / `12:55df` in Ages):
        // The GBC loader masks `op & 0x0F` directly without checking the high nibble.
        // At least one retail ROM room (Seasons g4 r52, `11:4C33`) has stray `(y=0x58, x=0x88)`
        // bytes after `$F6` that silently no-op through opcode 8 because `0x58 & 0x0F == 8` and
        // `0x88` has bit 7 set. Mirroring the exact `0xF0 | (op & 0x0F)` dispatch faithfully
        // handles retail ROM quirks identically to original hardware.
        let canonical_op = 0xF0 | (op & 0x0F);

        addr = addr.offset(1);
        match canonical_op {
            // $F0: Conditional block — applies `mask` until next `$F0`, `$FE`, or `$FF`.
            0xF0 => {
                cond_mask = rom.read_u8(addr)?;
                addr = addr.offset(1);
            }

            // $F1: NoValueInteraction — repeating 2-byte `(id, subid)` while `next < 0xF0`.
            0xF1 => loop {
                let b0 = rom.read_u8(addr)?;
                if b0 >= 0xF0 {
                    break;
                }
                let subid = rom.read_u8(addr.offset(1))?;
                addr = addr.offset(2);
                out.push(RoomObjectSpawn {
                    kind: ObjectKind::Interaction,
                    id: b0,
                    subid,
                    var03: None,
                    position: ObjectPosition::None,
                    flags: EnemySpawnFlags::default(),
                    condition_mask: cond_mask,
                    event_phase: phase,
                    source_opcode: op,
                });
            },

            // $F2: DoubleValueInteraction — repeating 4-byte `(id, subid, y, x)` while `next < 0xF0`.
            0xF2 => loop {
                let b0 = rom.read_u8(addr)?;
                if b0 >= 0xF0 {
                    break;
                }
                let subid = rom.read_u8(addr.offset(1))?;
                let y = rom.read_u8(addr.offset(2))?;
                let x = rom.read_u8(addr.offset(3))?;
                addr = addr.offset(4);
                out.push(RoomObjectSpawn {
                    kind: ObjectKind::Interaction,
                    id: b0,
                    subid,
                    var03: None,
                    position: ObjectPosition::Exact { x, y },
                    flags: EnemySpawnFlags::default(),
                    condition_mask: cond_mask,
                    event_phase: phase,
                    source_opcode: op,
                });
            },

            // $F3 / $F4 / $F5: Sub-list pointer (Always / BeforeEvent / AfterEvent).
            0xF3..=0xF5 => {
                let target_ptr = rom.read_u16_le(addr)?;
                addr = addr.offset(2);
                let sub_phase = match (phase, canonical_op) {
                    (EventPhase::Always, 0xF3) => EventPhase::Always,
                    (EventPhase::Always, 0xF4) => EventPhase::BeforeEvent,
                    (EventPhase::Always, 0xF5) => EventPhase::AfterEvent,
                    // Nested event pointers keep the more specific enclosing phase unless overridden.
                    (p, 0xF3) => p,
                    (_, 0xF4) => EventPhase::BeforeEvent,
                    (_, 0xF5) => EventPhase::AfterEvent,
                    _ => unreachable!(),
                };
                parse_stream(
                    rom,
                    BankAddr::new(bank, target_ptr),
                    sub_phase,
                    cond_mask,
                    depth + 1,
                    out,
                )?;
            }

            // $F6: RandomPositionEnemy — 3 bytes `(flags_and_count, id, subid)`.
            0xF6 => {
                let flags_and_count = rom.read_u8(addr)?;
                let id = rom.read_u8(addr.offset(1))?;
                let subid = rom.read_u8(addr.offset(2))?;
                addr = addr.offset(3);
                let count = (flags_and_count >> 5) & 0x07;
                let flags = EnemySpawnFlags::from_raw(flags_and_count & 0x1F);
                out.push(RoomObjectSpawn {
                    kind: ObjectKind::Enemy,
                    id,
                    subid,
                    var03: None,
                    position: ObjectPosition::Random { count },
                    flags,
                    condition_mask: cond_mask,
                    event_phase: phase,
                    source_opcode: op,
                });
            }

            // $F7: SpecificEnemyA — 1-byte `flags`, then repeating 4-byte `(id, subid, y, x)`
            // while `bit 7 == 0` (`next < 0x80`).
            0xF7 => {
                let flags = EnemySpawnFlags::from_raw(rom.read_u8(addr)?);
                addr = addr.offset(1);
                loop {
                    let b0 = rom.read_u8(addr)?;
                    if (b0 & 0x80) != 0 {
                        break;
                    }
                    let subid = rom.read_u8(addr.offset(1))?;
                    let y = rom.read_u8(addr.offset(2))?;
                    let x = rom.read_u8(addr.offset(3))?;
                    addr = addr.offset(4);
                    out.push(RoomObjectSpawn {
                        kind: ObjectKind::Enemy,
                        id: b0,
                        subid,
                        var03: None,
                        position: ObjectPosition::Exact { x, y },
                        flags,
                        condition_mask: cond_mask,
                        event_phase: phase,
                        source_opcode: op,
                    });
                }
            }

            // $F8: Part — repeating 3-byte `(id, subid, yx_compact)` while `bit 7 == 0`.
            0xF8 => loop {
                let b0 = rom.read_u8(addr)?;
                if (b0 & 0x80) != 0 {
                    break;
                }
                let subid = rom.read_u8(addr.offset(1))?;
                let yx = rom.read_u8(addr.offset(2))?;
                addr = addr.offset(3);
                let (x, y) = unpack_compact_yx(yx);
                out.push(RoomObjectSpawn {
                    kind: ObjectKind::Part,
                    id: b0,
                    subid,
                    var03: None,
                    position: ObjectPosition::Exact { x, y },
                    flags: EnemySpawnFlags::default(),
                    condition_mask: cond_mask,
                    event_phase: phase,
                    source_opcode: op,
                });
            },

            // $F9: SpecificObjectWithParam — repeating 6-byte `(type, id, subid, var03, y, x)`
            // while `next < 0xF0`.
            0xF9 => loop {
                let obj_type = rom.read_u8(addr)?;
                if obj_type >= 0xF0 {
                    break;
                }
                let kind = match obj_type {
                    0 => ObjectKind::Interaction,
                    1 => ObjectKind::Enemy,
                    2 => ObjectKind::Part,
                    other => {
                        return Err(RomError::InvalidFormat(format!(
                            "unknown $F9 object type {other} at {addr}"
                        )));
                    }
                };
                let id = rom.read_u8(addr.offset(1))?;
                let subid = rom.read_u8(addr.offset(2))?;
                let var03 = rom.read_u8(addr.offset(3))?;
                let y = rom.read_u8(addr.offset(4))?;
                let x = rom.read_u8(addr.offset(5))?;
                addr = addr.offset(6);
                out.push(RoomObjectSpawn {
                    kind,
                    id,
                    subid,
                    var03: Some(var03),
                    position: ObjectPosition::Exact { x, y },
                    flags: EnemySpawnFlags::default(),
                    condition_mask: cond_mask,
                    event_phase: phase,
                    source_opcode: op,
                });
            },

            // $FA (Ages only): Compact ItemDrop spawner — 1-byte `flags`, then repeating 2-byte
            // `(subid, yx_compact)` spawning Enemy ID `0x59` while `bit 7 == 0`.
            0xFA if is_ages => {
                let flags = EnemySpawnFlags::from_raw(rom.read_u8(addr)?);
                addr = addr.offset(1);
                loop {
                    let subid = rom.read_u8(addr)?;
                    if (subid & 0x80) != 0 {
                        break;
                    }
                    let yx = rom.read_u8(addr.offset(1))?;
                    addr = addr.offset(2);
                    let (x, y) = unpack_compact_yx(yx);
                    out.push(RoomObjectSpawn {
                        kind: ObjectKind::Enemy,
                        id: 0x59,
                        subid,
                        var03: None,
                        position: ObjectPosition::Exact { x, y },
                        flags,
                        condition_mask: cond_mask,
                        event_phase: phase,
                        source_opcode: op,
                    });
                }
            }

            other => {
                return Err(RomError::InvalidFormat(format!(
                    "unsupported object opcode ${other:02X} for {} at {addr}",
                    rom.game_id()
                )));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_yx_unpacks_to_tile_center() {
        assert_eq!(unpack_compact_yx(0x23), (0x38, 0x28));
        assert_eq!(unpack_compact_yx(0x00), (0x08, 0x08));
        assert_eq!(unpack_compact_yx(0x79), (0x98, 0x78));
    }
}
