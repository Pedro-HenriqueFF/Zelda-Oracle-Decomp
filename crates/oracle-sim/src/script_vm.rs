//! Headless-testable Capcom Oracle Script Bytecode VM (`00:250C`/`0B:4000` Seasons,
//! `00:2552`/`0C:4000` Ages) + authentic Shop Purchase flow (`Interaction 0x46`/`0x47`).
//!
//! Zero GPU/windowing dependencies — can be driven deterministically at 60 Hz against both
//! real `.gbc` ROM scripts (via `RomSimProvider`) and in-memory bytecode unit tests.

use std::cell::Cell;

use oracle_rom::objects::EnemySpawnFlags;
use oracle_rom::scripts::{
    standard_talk_loop_addr, NpcScriptBinding, ScriptInstruction, ShopItemEntry,
};
use oracle_rom::sprites::Facing;
use oracle_rom::GameId;
use oracle_world::{GlobalFlags, RoomCoord, RoomFlagsStore, WorldRegion};

use crate::behaviors::INTERACTION_KILL_ENEMY_PUFF;
use crate::entity::{Entity, EntityKind, EntitySpawnRequest, SimEvent};
use crate::rng::OracleRng;
use crate::tile_world::SimDataProvider;
use crate::WorldPos;

/// Per-entity Oracle Script VM execution state mirroring WRAM `$D_46..$D_7F`.
#[derive(Debug, Clone)]
pub struct ScriptState {
    pub bank: u8,
    pub pc: u16,
    /// Single-level subscript return address (`$D_75/$D_76`, `callscript` / `retscript`).
    pub return_pc: Option<u16>,
    /// Optional preset high text group (`$D_70/$D_73`, `interactionSetHighTextIndex`).
    pub high_text_index: Option<u8>,
    /// Loaded text ID (`$D_72/$D_73`, set by `settextid` / `runscript_settext`).
    pub loaded_text: (u8, u8),
    /// `$D_46` (`counter1`): remaining delay frames before fetching next opcode.
    pub delay_ticks: u8,
    /// `$D_47` (`counter2`): remaining movement ticks applying `(angle, speed)`.
    pub move_ticks: u8,
    /// `$D_50`: movement speed in Capcom units (`0x28` ≈ 1.0 px/tick = 256 subpx/tick).
    pub speed: u8,
    /// `$D_49`: movement angle (`0x00=U, 0x08=R, 0x10=D, 0x18=L`).
    pub angle: u8,
    /// True once `makeabuttonsensitive` (`0x9B`) or `initcollisions` (`0xEB`) has armed talk.
    pub talkable: bool,
    /// `$D_71`: set to `true` when Link presses A facing this NPC; consumed by `0x9E`.
    pub a_pressed: bool,
    /// True when the script is actively running (not yet hit `0x00` `scriptend`).
    pub active: bool,
    /// True once `0x00` (`scriptend`) has been reached.
    pub ended: bool,
    /// Scratch interaction struct bytes (`$D_00..$D_7F`) for `0x8E`/`0x94`/`0xCC`.
    pub obj_bytes: [u8; 128],
}

impl ScriptState {
    pub fn from_binding(binding: NpcScriptBinding) -> Self {
        Self {
            bank: binding.bank,
            pc: binding.addr,
            return_pc: None,
            high_text_index: binding.high_text_index,
            loaded_text: (binding.high_text_index.unwrap_or(0), 0),
            delay_ticks: 0,
            move_ticks: 0,
            speed: 0x28,
            angle: 0x10,
            talkable: false,
            a_pressed: false,
            active: true,
            ended: false,
            obj_bytes: [0u8; 128],
        }
    }

    /// Converts Capcom speed byte (`$28` = 1.0 px/tick, `$50` = 2.0 px/tick) to 24.8 subpixels/tick.
    #[inline]
    pub fn speed_subpx(&self) -> i32 {
        (i32::from(self.speed) * 256) / 0x28
    }

    /// Converts Capcom 5-bit angle (`0x00=U, 0x08=R, 0x10=D, 0x18=L`) to `Facing`.
    #[inline]
    pub const fn angle_to_facing(angle: u8) -> Facing {
        match ((angle.wrapping_add(4)) >> 3) & 3 {
            0 => Facing::Up,
            1 => Facing::Right,
            2 => Facing::Down,
            _ => Facing::Left,
        }
    }

    /// Returns cardinal `(dx, dy)` unit vector for Capcom angle.
    #[inline]
    pub const fn angle_delta(angle: u8) -> (i32, i32) {
        match Self::angle_to_facing(angle) {
            Facing::Up => (0, -1),
            Facing::Right => (1, 0),
            Facing::Down => (0, 1),
            Facing::Left => (-1, 0),
        }
    }
}

/// Shared world/campaign state exposed to the Oracle Script VM during each 60 Hz tick.
pub struct ScriptHostContext<'a> {
    pub game: GameId,
    pub group: u8,
    pub region: WorldRegion,
    pub link_pos: WorldPos,
    pub link_rupees: u16,
    pub text_active: bool,
    pub selected_text_option: u8,
    pub is_linked_game: bool,
    pub num_enemies: usize,
    pub obtained_treasures: &'a [u8],
    pub room_flags: &'a mut RoomFlagsStore,
    pub global_flags: &'a mut GlobalFlags,
    pub tmp_cfc0: &'a mut u8,
    pub input_locked: &'a mut bool,
    pub rng_state: &'a Cell<OracleRng>,
}

/// Pending shop purchase prompt state (`Interaction 0x47` + `0x46` shopkeeper flow).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingShopPurchase {
    pub item: ShopItemEntry,
    pub entity_room: RoomCoord,
}

/// Resolves a completed Yes/No (`OK` = 0, `No thanks` = 1) shop purchase prompt!
///
/// Mirrors `08:4878`/`08:4925` (Seasons) and `09:40xx` (Ages):
/// - If `selected_option != 0` (`No thanks`), cancels silently.
/// - If `link_rupees < item.price`, displays `TX_0E06` ("You don't have enough Rupees.").
/// - Otherwise deducts `item.price` (`SimEvent::SpendRupees`), plays purchase chime (`SFX 0x4D`),
///   and grants `(item.treasure_id, item.treasure_subid)` (`SimEvent::GiveTreasure`).
pub fn resolve_shop_purchase(
    purchase: PendingShopPurchase,
    selected_option: u8,
    link_rupees: u16,
    events: &mut Vec<SimEvent>,
) -> bool {
    if selected_option != 0 {
        return false;
    }
    if link_rupees < purchase.item.price {
        events.push(SimEvent::PlaySfx(0x5A)); // error buzz
        events.push(SimEvent::ShowText {
            group: 0x0E,
            index: 0x06, // "You don't have enough Rupees." (verified in both AZ7E & AZ8E!)
            item_get: false,
        });
        return false;
    }
    events.push(SimEvent::SpendRupees(purchase.item.price));
    events.push(SimEvent::PlaySfx(0x4D));
    events.push(SimEvent::GiveTreasure {
        treasure_id: purchase.item.treasure_id,
        subid: purchase.item.treasure_subid,
    });
    true
}

/// Executes one 60 Hz tick of `script` for `entity`, mirroring `00:250C` (`runScript`) and
/// `00:24D2` (`executeScript`) in Seasons / `00:2552` & `00:2518` in Ages.
///
/// Loops multiple non-yielding opcodes per tick (exact `jr c, $24dc` carry-loop semantics)
/// up to a safety cap of `64` instructions per tick to guarantee termination.
pub fn step_entity_script(
    entity: &mut Entity,
    script: &mut ScriptState,
    host: &mut ScriptHostContext<'_>,
    data: &dyn SimDataProvider,
    events: &mut Vec<SimEvent>,
) {
    if !script.active || script.ended {
        return;
    }

    // 00:2511: Pause script while dialogue box is open (`wTextIsActive != 0`), EXCEPT allow
    // movement/delay to resume once text closes.
    if host.text_active {
        return;
    }

    // 00:2519: Decrement `$D_46` (`counter1` delay timer).
    if script.delay_ticks > 0 {
        script.delay_ticks -= 1;
        if script.delay_ticks > 0 {
            return;
        }
    }

    // 00:2521: Decrement `$D_47` (`counter2` movement timer), applying speed each tick!
    if script.move_ticks > 0 {
        script.move_ticks -= 1;
        let (dx, dy) = ScriptState::angle_delta(script.angle);
        let spd = script.speed_subpx();
        entity.pos.x_subpx += dx * spd;
        entity.pos.y_subpx += dy * spd;
        entity.set_facing(ScriptState::angle_to_facing(script.angle));
        entity.anim_frame = (script.move_ticks / 8) & 1;
        if script.move_ticks > 0 {
            return;
        }
    }

    let (rw, rh) = host.region.room_pixel_size();
    let room_origin_x = i32::from(entity.home_room.col) * rw;
    let room_origin_y = i32::from(entity.home_room.row) * rh;

    for _ in 0..64 {
        let Some((inst, next_pc)) =
            data.decode_script(script.bank, script.pc, script.high_text_index.is_some())
        else {
            script.ended = true;
            script.active = false;
            return;
        };

        let mut continue_loop = false;
        let mut advance_pc = true;

        match inst {
            ScriptInstruction::End => {
                script.pc = next_pc;
                script.ended = true;
                script.active = false;
                return;
            }
            ScriptInstruction::Jump(target) => {
                script.pc = target;
                advance_pc = false;
                continue_loop = true;
            }
            ScriptInstruction::SetState(val) => {
                if val == 0xFF {
                    entity.state = entity.state.wrapping_add(1);
                } else {
                    entity.state = val;
                }
            }
            ScriptInstruction::SetState2(val) => {
                if val == 0xFF {
                    entity.substate = entity.substate.wrapping_add(1);
                } else {
                    entity.substate = val;
                }
                entity.state2 = entity.substate;
            }
            ScriptInstruction::LoadScript { bank, addr } => {
                script.bank = bank;
                script.pc = addr;
                advance_pc = false;
                continue_loop = true;
            }
            ScriptInstruction::SpawnInteraction { id, subid, y, x } => {
                events.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                    kind: EntityKind::Interaction,
                    game: host.game,
                    rom_id: id,
                    subid,
                    var03: 0,
                    home_room: entity.home_room,
                    pos: WorldPos::from_pixels(
                        room_origin_x + i32::from(x),
                        room_origin_y + i32::from(y),
                    ),
                    facing: Facing::Down,
                    flags: EnemySpawnFlags::default(),
                }));
            }
            ScriptInstruction::SpawnEnemy { id, subid, y, x } => {
                events.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                    kind: EntityKind::Enemy,
                    game: host.game,
                    rom_id: id,
                    subid,
                    var03: 0,
                    home_room: entity.home_room,
                    pos: WorldPos::from_pixels(
                        room_origin_x + i32::from(x),
                        room_origin_y + i32::from(y),
                    ),
                    facing: Facing::Down,
                    flags: EnemySpawnFlags::default(),
                }));
            }
            ScriptInstruction::SpawnEnemyHere { id, subid } => {
                events.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                    kind: EntityKind::Enemy,
                    game: host.game,
                    rom_id: id,
                    subid,
                    var03: 0,
                    home_room: entity.home_room,
                    pos: entity.pos,
                    facing: Facing::Down,
                    flags: EnemySpawnFlags::default(),
                }));
            }
            ScriptInstruction::SetCoords { y, x } => {
                entity.pos = WorldPos::from_pixels(
                    room_origin_x + i32::from(x),
                    room_origin_y + i32::from(y),
                );
            }
            ScriptInstruction::SetAngle(angle) => {
                script.angle = angle;
                entity.angle = angle;
                entity.set_facing(ScriptState::angle_to_facing(angle));
            }
            ScriptInstruction::TurnToFaceLink => {
                let dx = host.link_pos.pixel_x() - entity.pos.pixel_x();
                let dy = host.link_pos.pixel_y() - entity.pos.pixel_y();
                let facing = if dx.abs() > dy.abs() {
                    if dx >= 0 {
                        Facing::Right
                    } else {
                        Facing::Left
                    }
                } else if dy >= 0 {
                    Facing::Down
                } else {
                    Facing::Up
                };
                entity.set_facing(facing);
                script.angle = match facing {
                    Facing::Up => 0x00,
                    Facing::Right => 0x08,
                    Facing::Down => 0x10,
                    Facing::Left => 0x18,
                };
                continue_loop = true;
            }
            ScriptInstruction::SetSpeed(spd) => {
                script.speed = spd;
                entity.speed = spd;
            }
            ScriptInstruction::MoveWait(ticks) => {
                if script.move_ticks > 0 {
                    // Still moving: stall on this instruction.
                    return;
                }
                script.move_ticks = ticks;
            }
            ScriptInstruction::SetCollisionRadii { ry, rx } => {
                entity.hitbox.half_h = i32::from(ry.max(4));
                entity.hitbox.half_w = i32::from(rx.max(4));
            }
            ScriptInstruction::WriteObjectByte { offset, value } => {
                if let Some(slot) = script.obj_bytes.get_mut(usize::from(offset)) {
                    *slot = value;
                }
            }
            ScriptInstruction::AddObjectByte { offset, delta } => {
                if let Some(slot) = script.obj_bytes.get_mut(usize::from(offset)) {
                    *slot = slot.wrapping_add(delta);
                }
                continue_loop = true;
            }
            ScriptInstruction::GetRandomBits { offset, mask } => {
                let mut r = host.rng_state.get();
                let val = r.next_byte() & mask;
                host.rng_state.set(r);
                if let Some(slot) = script.obj_bytes.get_mut(usize::from(offset)) {
                    *slot = val;
                }
            }
            ScriptInstruction::CpLinkX(offset) => {
                let val = u8::from(entity.pos.pixel_x() < host.link_pos.pixel_x());
                if let Some(slot) = script.obj_bytes.get_mut(usize::from(offset)) {
                    *slot = val;
                }
                continue_loop = true;
            }
            ScriptInstruction::SetZSpeed(vz) => {
                entity.vel_z = i32::from(vz);
                continue_loop = true;
            }
            ScriptInstruction::SetAngleAndAnimation(angle) => {
                script.angle = angle;
                entity.set_facing(ScriptState::angle_to_facing(angle));
                continue_loop = true;
            }
            ScriptInstruction::RunScriptSetText { group, index } => {
                let g = group.unwrap_or_else(|| script.high_text_index.unwrap_or(0));
                script.loaded_text = (g, index);
                script.talkable = true;
                script.pc = standard_talk_loop_addr(host.game);
                advance_pc = false;
                continue_loop = false;
            }
            ScriptInstruction::ShowText { group, index }
            | ScriptInstruction::ShowTextNonExitable { group, index } => {
                let g = group.unwrap_or_else(|| script.high_text_index.unwrap_or(0));
                events.push(SimEvent::ShowText {
                    group: g,
                    index,
                    item_get: false,
                });
                script.pc = next_pc;
                return;
            }
            ScriptInstruction::CheckText => {
                if host.text_active {
                    return;
                }
            }
            ScriptInstruction::MakeAButtonSensitive | ScriptInstruction::InitCollisionsTalk => {
                script.talkable = true;
                continue_loop = true;
            }
            ScriptInstruction::SetTextId { group, index } => {
                script.loaded_text = (group, index);
                continue_loop = true;
            }
            ScriptInstruction::ShowLoadedText => {
                events.push(SimEvent::ShowText {
                    group: script.loaded_text.0,
                    index: script.loaded_text.1,
                    item_get: false,
                });
                script.pc = next_pc;
                return;
            }
            ScriptInstruction::CheckAButton => {
                script.talkable = true;
                if !script.a_pressed {
                    return;
                }
                script.a_pressed = false;
                continue_loop = true;
            }
            ScriptInstruction::ShowTextDifferentForLinked {
                group,
                normal_index,
                linked_index,
            } => {
                let index = if host.is_linked_game {
                    linked_index
                } else {
                    normal_index
                };
                events.push(SimEvent::ShowText {
                    group,
                    index,
                    item_get: false,
                });
                script.pc = next_pc;
                return;
            }
            ScriptInstruction::WaitForBit(bit) => {
                if (*host.tmp_cfc0 & (1u8 << (bit & 7))) == 0 {
                    return;
                }
            }
            ScriptInstruction::XorBit(bit) => {
                *host.tmp_cfc0 ^= 1u8 << (bit & 7);
            }
            ScriptInstruction::JumpIfRoomFlagSet { mask, target } => {
                if host.room_flags.has_flag(
                    host.game,
                    host.group,
                    entity.home_room.to_room_index(),
                    mask,
                ) {
                    script.pc = target;
                    advance_pc = false;
                }
                continue_loop = true;
            }
            ScriptInstruction::OrRoomFlag(mask) => {
                host.room_flags.set_flag(
                    host.game,
                    host.group,
                    entity.home_room.to_room_index(),
                    mask,
                );
                events.push(SimEvent::SetRoomFlag {
                    room: entity.home_room,
                    flag_mask: mask,
                });
            }
            ScriptInstruction::JumpIfGlobalFlagSet { flag, target } => {
                if host.global_flags.get(flag) {
                    script.pc = target;
                    advance_pc = false;
                }
                continue_loop = true;
            }
            ScriptInstruction::SetGlobalFlag { flag, value } => {
                if value {
                    host.global_flags.set(flag);
                    events.push(SimEvent::SetGlobalFlag(flag));
                } else {
                    host.global_flags.clear(flag);
                }
                continue_loop = true;
            }
            ScriptInstruction::LockInput => {
                *host.input_locked = true;
                events.push(SimEvent::SetInputLock(true));
                continue_loop = true;
            }
            ScriptInstruction::UnlockInput => {
                *host.input_locked = false;
                events.push(SimEvent::SetInputLock(false));
                continue_loop = true;
            }
            ScriptInstruction::CallScript(target) => {
                script.return_pc = Some(next_pc);
                script.pc = target;
                advance_pc = false;
                continue_loop = true;
            }
            ScriptInstruction::RetScript => {
                if let Some(ret) = script.return_pc.take() {
                    script.pc = ret;
                    advance_pc = false;
                    continue_loop = true;
                } else {
                    script.ended = true;
                    script.active = false;
                    return;
                }
            }
            ScriptInstruction::JumpIfTextOpt { option, target } => {
                if host.selected_text_option == option {
                    script.pc = target;
                    advance_pc = false;
                }
                continue_loop = true;
            }
            ScriptInstruction::JumpRandom(a, b) => {
                let mut r = host.rng_state.get();
                let byte = r.next_byte();
                host.rng_state.set(r);
                script.pc = if (byte & 1) == 0 { a } else { b };
                advance_pc = false;
                continue_loop = true;
            }
            ScriptInstruction::JumpIfNoEnemies(target) => {
                if host.num_enemies == 0 {
                    script.pc = target;
                    advance_pc = false;
                }
            }
            ScriptInstruction::JumpIfObjectByteEq {
                offset,
                value,
                target,
            } => {
                let cur = script.obj_bytes.get(usize::from(offset)).copied().unwrap_or(0);
                if cur == value {
                    script.pc = target;
                    advance_pc = false;
                }
                continue_loop = true;
            }
            ScriptInstruction::JumpIfMemoryEq {
                addr,
                value,
                target,
            } => {
                // Handle common WRAM checks like `$CC01` (`wIsLinkedGame`) cleanly.
                let cur = match addr {
                    0xCC01 => u8::from(host.is_linked_game),
                    _ => 0,
                };
                if cur == value {
                    script.pc = target;
                    advance_pc = false;
                }
                continue_loop = true;
            }
            ScriptInstruction::CheckRoomFlagOrEnd(mask) => {
                if host.room_flags.has_flag(
                    host.game,
                    host.group,
                    entity.home_room.to_room_index(),
                    mask,
                ) {
                    script.ended = true;
                    script.active = false;
                    return;
                }
                continue_loop = true;
            }
            ScriptInstruction::WaitLinkCollision => {
                let dx = (host.link_pos.pixel_x() - entity.pos.pixel_x()).abs();
                let dy = (host.link_pos.pixel_y() - entity.pos.pixel_y()).abs();
                if dx > 14 || dy > 14 {
                    return;
                }
            }
            ScriptInstruction::WaitLinkNotColliding => {
                let dx = (host.link_pos.pixel_x() - entity.pos.pixel_x()).abs();
                let dy = (host.link_pos.pixel_y() - entity.pos.pixel_y()).abs();
                if dx <= 14 && dy <= 14 {
                    return;
                }
            }
            ScriptInstruction::Delay(ticks) => {
                script.delay_ticks = ticks;
                script.pc = next_pc;
                return;
            }
            ScriptInstruction::WaitForCounter2 => {
                if script.move_ticks > 0 {
                    return;
                }
            }
            ScriptInstruction::GiveItem {
                treasure_id, subid, ..
            } => {
                events.push(SimEvent::GiveTreasure { treasure_id, subid });
            }
            ScriptInstruction::JumpIfItemObtained {
                treasure_id,
                target,
            } => {
                if host.obtained_treasures.contains(&treasure_id) {
                    script.pc = target;
                    advance_pc = false;
                }
                continue_loop = true;
            }
            ScriptInstruction::CreatePuff => {
                events.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                    kind: EntityKind::Particle,
                    game: host.game,
                    rom_id: INTERACTION_KILL_ENEMY_PUFF,
                    subid: 0,
                    var03: 0,
                    home_room: entity.home_room,
                    pos: entity.pos,
                    facing: Facing::Down,
                    flags: EnemySpawnFlags::default(),
                }));
            }
            ScriptInstruction::PlaySound(sfx) => {
                events.push(SimEvent::PlaySfx(sfx));
            }
            ScriptInstruction::SetTileAt { pos, tile_id } => {
                let col = pos & 0x0F;
                let row = pos >> 4;
                events.push(SimEvent::ReplaceTile {
                    room: entity.home_room,
                    col,
                    row,
                    new_tile_id: tile_id,
                });
                continue_loop = true;
            }
            ScriptInstruction::SetTileHere(tile_id) => {
                let col = ((entity.pos.pixel_x() - room_origin_x) / 16).clamp(0, 15) as u8;
                let row = ((entity.pos.pixel_y() - room_origin_y) / 16).clamp(0, 15) as u8;
                events.push(SimEvent::ReplaceTile {
                    room: entity.home_room,
                    col,
                    row,
                    new_tile_id: tile_id,
                });
                continue_loop = true;
            }
            ScriptInstruction::MoveDir { angle, ticks } => {
                script.angle = angle;
                entity.set_facing(ScriptState::angle_to_facing(angle));
                script.move_ticks = ticks;
                script.pc = next_pc;
                return;
            }
            // Non-blocking / handled-elsewhere opcodes advance PC cleanly.
            ScriptInstruction::ShowPasswordScreen(_)
            | ScriptInstruction::SetAnimation { .. }
            | ScriptInstruction::WriteMemory { .. }
            | ScriptInstruction::OrMemory { .. }
            | ScriptInstruction::JumpIfC6BitSet { .. }
            | ScriptInstruction::SetC6Byte { .. }
            | ScriptInstruction::DisableMenu
            | ScriptInstruction::JumpIfMemorySet { .. }
            | ScriptInstruction::JumpIfTradeItemEq { .. }
            | ScriptInstruction::JumpIfLinkVarNeq { .. }
            | ScriptInstruction::CheckPaletteFadeDone
            | ScriptInstruction::CheckHeartDisplayUpdated
            | ScriptInstruction::CheckRupeeDisplayUpdated
            | ScriptInstruction::Asm15 { .. }
            | ScriptInstruction::SetMusic(_)
            | ScriptInstruction::SetDisabledObjects(_)
            | ScriptInstruction::UpdateLinkRespawnPosition
            | ScriptInstruction::ShakeScreen(_)
            | ScriptInstruction::Nop(_) => {}
        }

        if advance_pc {
            script.pc = next_pc;
        }
        if !continue_loop {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile_world::DefaultSimProvider;

    struct VecScriptProvider {
        ops: Vec<(u16, ScriptInstruction, u16)>,
    }

    impl SimDataProvider for VecScriptProvider {
        fn enemy_stats(&self, id: u8, s: u8) -> Option<oracle_rom::enemies::EnemyStatEntry> {
            DefaultSimProvider.enemy_stats(id, s)
        }
        fn enemy_drop_spec(&self, id: u8) -> Option<oracle_rom::drops::DropSpec> {
            DefaultSimProvider.enemy_drop_spec(id)
        }
        fn tile_drop_spec(&self, c: u8) -> Option<oracle_rom::drops::DropSpec> {
            DefaultSimProvider.tile_drop_spec(c)
        }
        fn pickup_info(&self, s: u8) -> Option<oracle_rom::drops::PickupInfo> {
            DefaultSimProvider.pickup_info(s)
        }
        fn breakable_tile(
            &self,
            g: u8,
            t: u8,
        ) -> Option<oracle_rom::tiles_breakable::BreakableTileRule> {
            DefaultSimProvider.breakable_tile(g, t)
        }
        fn sword_tile_probes(
            &self,
            f: Facing,
            p: u8,
        ) -> (u16, Vec<oracle_rom::tiles_breakable::SwordTileProbe>) {
            DefaultSimProvider.sword_tile_probes(f, p)
        }
        fn decode_script(
            &self,
            _bank: u8,
            pc: u16,
            _has_high_text_index: bool,
        ) -> Option<(ScriptInstruction, u16)> {
            self.ops
                .iter()
                .find(|(addr, _, _)| *addr == pc)
                .map(|(_, inst, next)| (inst.clone(), *next))
        }
    }

    #[test]
    fn script_vm_executes_flags_call_ret_move_delay_lock_spawn_and_giveitem() {
        let provider = VecScriptProvider {
            ops: vec![
                (0x4000, ScriptInstruction::LockInput, 0x4001),
                (0x4001, ScriptInstruction::OrRoomFlag(0x80), 0x4003),
                (
                    0x4003,
                    ScriptInstruction::SetGlobalFlag {
                        flag: 0x12,
                        value: true,
                    },
                    0x4005,
                ),
                (0x4005, ScriptInstruction::CallScript(0x4100), 0x4008),
                (0x4008, ScriptInstruction::SetSpeed(0x28), 0x400A),
                (
                    0x400A,
                    ScriptInstruction::MoveDir {
                        angle: 0x08, // Right
                        ticks: 4,
                    },
                    0x400C,
                ),
                (0x400C, ScriptInstruction::Delay(2), 0x400E),
                (
                    0x400E,
                    ScriptInstruction::SpawnInteraction {
                        id: 0x22,
                        subid: 0x01,
                        y: 0x40,
                        x: 0x50,
                    },
                    0x4013,
                ),
                (
                    0x4013,
                    ScriptInstruction::GiveItem {
                        treasure_id: 0x03,
                        subid: 0x00,
                        at_link: true,
                    },
                    0x4016,
                ),
                (0x4016, ScriptInstruction::UnlockInput, 0x4017),
                (0x4017, ScriptInstruction::End, 0x4018),
                // Subscript at 0x4100: checks global flag 0x12 -> jumps to RetScript
                (
                    0x4100,
                    ScriptInstruction::JumpIfGlobalFlagSet {
                        flag: 0x12,
                        target: 0x4105,
                    },
                    0x4104,
                ),
                (0x4104, ScriptInstruction::End, 0x4105),
                (0x4105, ScriptInstruction::RetScript, 0x4106),
            ],
        };

        let mut entity = Entity::new(
            crate::EntityId(1),
            EntitySpawnRequest {
                kind: EntityKind::Interaction,
                game: GameId::Seasons,
                rom_id: 0x3D,
                subid: 0,
                var03: 0,
                home_room: RoomCoord::new(0, 0),
                pos: WorldPos::from_pixels(40, 40),
                facing: Facing::Down,
                flags: EnemySpawnFlags::default(),
            },
            true,
        );
        let mut script = ScriptState::from_binding(NpcScriptBinding {
            bank: 0x0B,
            addr: 0x4000,
            high_text_index: None,
        });
        let mut room_flags = RoomFlagsStore::new();
        let mut global_flags = GlobalFlags::new();
        let mut tmp_cfc0 = 0u8;
        let mut input_locked = false;
        let rng = Cell::new(OracleRng::boot_default());
        let mut all_events = Vec::new();

        for _ in 0..20 {
            let mut host = ScriptHostContext {
                game: GameId::Seasons,
                group: 0,
                region: WorldRegion::Holodrum(oracle_world::Season::Spring),
                link_pos: WorldPos::from_pixels(40, 56),
                link_rupees: 50,
                text_active: false,
                selected_text_option: 0,
                is_linked_game: false,
                num_enemies: 0,
                obtained_treasures: &[],
                room_flags: &mut room_flags,
                global_flags: &mut global_flags,
                tmp_cfc0: &mut tmp_cfc0,
                input_locked: &mut input_locked,
                rng_state: &rng,
            };
            step_entity_script(&mut entity, &mut script, &mut host, &provider, &mut all_events);
        }

        assert!(script.ended);
        assert!(!input_locked, "UnlockInput must restore input_locked=false");
        assert!(room_flags.has_flag(GameId::Seasons, 0, 0, 0x80));
        assert!(global_flags.get(0x12));
        assert_eq!(entity.pos.pixel_x(), 44, "MoveDir Right 4 ticks at speed $28 moves +4 px");
        assert!(all_events
            .iter()
            .any(|e| matches!(e, SimEvent::SpawnEntity(req) if req.rom_id == 0x22)));
        assert!(all_events
            .iter()
            .any(|e| matches!(e, SimEvent::GiveTreasure { treasure_id: 0x03, .. })));
    }
}
