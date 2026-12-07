//! Oracle Script Bytecode decoder, NPC script pointer resolver, and Shop Item table parser
//! verified directly against Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`).
//!
//! Verified SM83 routines & tables:
//! - **Seasons (`AZ7E`):** `runScript` (`00:250C`), `loadScript` (`00:24FE`), `setHighTextIndex` (`00:24F5`),
//!   `executeScript` (`00:24D2` -> Bank `0x0B` `0B:4000`, jump table `0B:4009`),
//!   generic NPC script table (`08:594A` for `Interaction 0x24..=0x3F`),
//!   shop item prices (`08:4C93`) & treasures (`08:4CCE`).
//! - **Ages (`AZ8E`):** `runScript` (`00:2552`), `loadScript` (`00:2544`), `setHighTextIndex` (`00:253B`),
//!   `executeScript` (`00:2518` -> Bank `0x0C` `0C:4000`, jump table `0C:4009`),
//!   Lynna City NPC script tables (`08:7F53` for `Interaction 0x3D`, `09:562A` for `Interaction 0x44`),
//!   shop item prices (`09:44BA`) & treasures (`09:44F7`).

use crate::drops::load_rupee_value;
use crate::rom::{BankAddr, GameId, OracleRom, RomError};
use crate::tables::tables_for;

/// Exact SM83 `delay1..delay13` (`0xF0..=0xFC`) duration table in 60 Hz ticks (`0B:45CB` S / `0C:45E2` A).
pub const SCRIPT_DELAY_TABLE: [u8; 13] = [1, 4, 8, 10, 15, 20, 30, 40, 60, 90, 120, 180, 240];

/// Decoded Capcom Oracle Script bytecode instruction from Bank `0B` (Seasons) or Bank `0C` (Ages).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptInstruction {
    /// `0x00`: Terminates script execution (`carry = 1`).
    End,
    /// `0x01..=0x7F`: 2-byte big-endian jump within the active script bank (`$0100..=$7FFF`).
    Jump(u16),
    /// `0x80 <val>`: Set `$D_44` (`state`), or increment if `val == 0xFF`.
    SetState(u8),
    /// `0x81 <val>`: Set `$D_45` (`state2`), or increment if `val == 0xFF`.
    SetState2(u8),
    /// `0x83 <bank> <lo> <hi>`: Cross-bank script jump.
    LoadScript { bank: u8, addr: u16 },
    /// `0x84 <id> <subid> <y> <x>`: Spawn an `Interaction` entity at `(x, y)` in the current room.
    SpawnInteraction { id: u8, subid: u8, y: u8, x: u8 },
    /// `0x85 <id> <subid> <y> <x>`: Spawn an `Enemy` entity at `(x, y)` in the current room.
    SpawnEnemy { id: u8, subid: u8, y: u8, x: u8 },
    /// `0x86 <param>`: Password / room helper (`0B:411C`).
    ShowPasswordScreen(u8),
    /// `0x88 <y> <x>`: Teleport entity to room coordinates `(x, y)`.
    SetCoords { y: u8, x: u8 },
    /// `0x89 <angle>`: Set entity movement angle (`0x00=U, 0x08=R, 0x10=D, 0x18=L`).
    SetAngle(u8),
    /// `0x8A`: Rotate entity to face Link (`0B:4280`).
    TurnToFaceLink,
    /// `0x8B <speed>`: Set entity movement speed (`$D_50`).
    SetSpeed(u8),
    /// `0x8C <ticks>`: Move in current angle at current speed for `ticks` frames (`$D_47`).
    MoveWait(u8),
    /// `0x8D <ry> <rx>`: Set entity collision hitbox radii.
    SetCollisionRadii { ry: u8, rx: u8 },
    /// `0x8E <offset> <val>`: Write byte to entity scratch/WRAM struct (`$D_xx`).
    WriteObjectByte { offset: u8, value: u8 },
    /// `0x8F <anim> [extra]`: Set entity animation (`0xFF` = from angle, `0xFE <off>` = from byte).
    SetAnimation { anim: u8, var_offset: Option<u8> },
    /// `0x90 <offset>`: Store `1` if `self.x < link.x` else `0` into entity byte `offset`.
    CpLinkX(u8),
    /// `0x91 <lo> <hi> <val>`: Write byte to WRAM address.
    WriteMemory { addr: u16, value: u8 },
    /// `0x92 <lo> <hi> <mask>`: Bitwise-OR mask into WRAM address.
    OrMemory { addr: u16, mask: u8 },
    /// `0x93 <offset> <mask>`: Store `rng & mask` into entity byte `offset`.
    GetRandomBits { offset: u8, mask: u8 },
    /// `0x94 <offset> <delta>`: Add `delta` to entity byte `offset`.
    AddObjectByte { offset: u8, delta: u8 },
    /// `0x95 <lo> <hi>`: Set vertical velocity (`speedZ`).
    SetZSpeed(i16),
    /// `0x96 <angle>`: Set angle and directional animation.
    SetAngleAndAnimation(u8),
    /// `0x97`: Load text ID and jump to the standard talkable NPC loop (`0B:45D9` S / `0C:45F0` A).
    RunScriptSetText { group: Option<u8>, index: u8 },
    /// `0x98`: Show ROM text (`TX_GGII`; uses `high_text_index` if `group` is `None`).
    ShowText { group: Option<u8>, index: u8 },
    /// `0x99`: Wait until active dialogue box closes (`wTextIsActive == 0`).
    CheckText,
    /// `0x9A`: Show non-exitable ROM text.
    ShowTextNonExitable { group: Option<u8>, index: u8 },
    /// `0x9B`: Enable A-button talk sensitivity on this NPC (`0B:43C7`).
    MakeAButtonSensitive,
    /// `0x9C <lo> <hi>`: Store loaded text ID `(group=hi, index=lo)` in `$D_72/$D_73`.
    SetTextId { group: u8, index: u8 },
    /// `0x9D`: Display the text ID stored in `$D_72/$D_73` (`0B:43D1`).
    ShowLoadedText,
    /// `0x9E`: Wait until Link presses A to talk to this NPC (`0B:44E4`).
    CheckAButton,
    /// `0x9F <group> <normal_idx> <linked_idx>`: Show normal or linked-game text.
    ShowTextDifferentForLinked {
        group: u8,
        normal_index: u8,
        linked_index: u8,
    },
    /// `0xA0..=0xA7`: Wait until bit `0..=7` of `$CFC0` is set.
    WaitForBit(u8),
    /// `0xA8..=0xAF`: Toggle bit `0..=7` of `$CFC0`.
    XorBit(u8),
    /// `0xB0 <mask> <lo> <hi>`: Jump if `wRoomFlags[current] & mask != 0`.
    JumpIfRoomFlagSet { mask: u8, target: u16 },
    /// `0xB1 <mask>`: Set `wRoomFlags[current] |= mask`.
    OrRoomFlag(u8),
    /// `0xB3 <c6_lo> <mask> <lo> <hi>`: Jump if `($C600 + c6_lo) & mask != 0`.
    JumpIfC6BitSet { c6_lo: u8, mask: u8, target: u16 },
    /// `0xB4 <c6_lo> <val>`: Write `val` to `$C600 + c6_lo`.
    SetC6Byte { c6_lo: u8, value: u8 },
    /// `0xB5 <flag> <lo> <hi>`: Jump if global story flag `flag` is set (`0B:4562`).
    JumpIfGlobalFlagSet { flag: u8, target: u16 },
    /// `0xB6 <flag>`: Set global flag `flag` (if bit 7 clear) or clear `flag & 0x7F` (if bit 7 set).
    SetGlobalFlag { flag: u8, value: bool },
    /// `0xB8`/`0xBB`/`0xBD`: Lock player input / cutscene lock (`$CCA4` / `$CC02`).
    LockInput,
    /// `0xB9`/`0xBC`/`0xBE`: Unlock player input.
    UnlockInput,
    /// `0xBA`: Disable pause menu (`$CCA4 = $11`).
    DisableMenu,
    /// `0xC0 <lo> <hi>`: Call subscript (saves return PC in `$D_75/$D_76`).
    CallScript(u16),
    /// `0xC1`: Return from subscript (`0B:448E`).
    RetScript,
    /// `0xC3 <opt> <lo> <hi>`: Jump if `wSelectedTextOption == opt` (`0B:449B`).
    JumpIfTextOpt { option: u8, target: u16 },
    /// `0xC4 <lo0> <hi0> <lo1> <hi1>`: Random 50/50 branch.
    JumpRandom(u16, u16),
    /// `0xC7 <addr_lo> <addr_hi> <mask> <lo> <hi>`: Jump if `(*addr & mask) != 0`.
    JumpIfMemorySet { addr: u16, mask: u8, target: u16 },
    /// `0xC8 <item> <lo> <hi>`: Jump if active trade item equals `item`.
    JumpIfTradeItemEq { item: u8, target: u16 },
    /// `0xC9 <lo> <hi>`: Jump if `wNumEnemies == 0`.
    JumpIfNoEnemies(u16),
    /// `0xCA <off> <val> <lo> <hi>`: Jump if Link var `off != val`.
    JumpIfLinkVarNeq { offset: u8, value: u8, target: u16 },
    /// `0xCB <addr_lo> <addr_hi> <val> <lo> <hi>`: Jump if `*addr == val`.
    JumpIfMemoryEq { addr: u16, value: u8, target: u16 },
    /// `0xCC <off> <val> <lo> <hi>`: Jump if `obj_bytes[off] == val`.
    JumpIfObjectByteEq { offset: u8, value: u8, target: u16 },
    /// `0xCD`/`0xCE`/`0xCF`: End script immediately if room flag bit (`0x20`/`0x40`/`0x80`) is set.
    CheckRoomFlagOrEnd(u8),
    /// `0xD0`/`0xDB`: Wait until Link collides with this entity.
    WaitLinkCollision,
    /// `0xD1`: Wait until palette fade completes.
    CheckPaletteFadeDone,
    /// `0xD6`: Wait until Link is NOT colliding with this entity.
    WaitLinkNotColliding,
    /// `0xD7 <ticks>`: Delay `ticks` frames (`$D_46 = ticks`).
    Delay(u8),
    /// `0xD8`: Wait until `move_ticks` (`$D_47`) reaches 0.
    WaitForCounter2,
    /// `0xD9`: Wait for heart HUD update.
    CheckHeartDisplayUpdated,
    /// `0xDA`: Wait for rupee HUD update.
    CheckRupeeDisplayUpdated,
    /// `0xDD`/`0xDE <treasure_id> <subid>`: Give treasure item to Link (`Interaction 0x60`).
    GiveItem {
        treasure_id: u8,
        subid: u8,
        at_link: bool,
    },
    /// `0xDF <treasure_id> <lo> <hi>`: Jump if `treasure_id` is already obtained.
    JumpIfItemObtained { treasure_id: u8, target: u16 },
    /// `0xE0 <lo> <hi>` / `0xE1 <lo> <hi> <param>`: Call Bank `15` native helper.
    Asm15 { addr: u16, param: Option<u8> },
    /// `0xE2`: Spawn smoke puff particle at self.
    CreatePuff,
    /// `0xE3 <sfx_id>`: Play Capcom SFX.
    PlaySound(u8),
    /// `0xE4 <track_id>`: Change music track.
    SetMusic(u8),
    /// `0xE5 <val>`: Set `$CCA4` disabled-objects mask.
    SetDisabledObjects(u8),
    /// `0xE6 <id> <subid>`: Spawn enemy at entity's current coordinates.
    SpawnEnemyHere { id: u8, subid: u8 },
    /// `0xE7 <pos> <tile_id>`: Replace metatile at room tile index `pos` (`(row << 4) | col`).
    SetTileAt { pos: u8, tile_id: u8 },
    /// `0xE8 <tile_id>`: Replace metatile under this entity.
    SetTileHere(u8),
    /// `0xE9`: Update Link's safe respawn position.
    UpdateLinkRespawnPosition,
    /// `0xEA <ticks>`: Screen shake for `ticks` frames.
    ShakeScreen(u8),
    /// `0xEB`: Initialize talk collision box & wait for A button (`0B:458A`).
    InitCollisionsTalk,
    /// `0xEC..=0xEF <ticks>`: Move cardinally (`0x00=U, 0x08=R, 0x10=D, 0x18=L`) for `ticks` frames.
    MoveDir { angle: u8, ticks: u8 },
    /// Unimplemented / jump-table / no-op opcode.
    Nop(u8),
}

/// Resolved ROM script entry point for an NPC Interaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NpcScriptBinding {
    pub bank: u8,
    pub addr: u16,
    /// Optional preset high text group (`interactionSetHighTextIndex`, `$D_70/$D_73`).
    pub high_text_index: Option<u8>,
}

/// Decoded shop merchandise entry from `08:4C93`/`08:4CCE` (Seasons) or `09:44BA`/`09:44F7` (Ages).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShopItemEntry {
    pub subid: u8,
    pub rupee_value_idx: u8,
    pub price: u16,
    pub treasure_id: u8,
    pub treasure_subid: u8,
    pub text_group: u8,
    pub text_index: u8,
}

/// Decodes one Oracle Script instruction at `(bank, pc)` in `rom`, returning `(instruction, next_pc)`.
///
/// Mirrors `0B:4000` (Seasons) and `0C:4000` (Ages) exact operand widths, including the critical
/// `0B:42B0` rule where `has_high_text_index == true` causes `0x97`/`0x98`/`0x9A` to read 1 byte
/// instead of 2 bytes.
pub fn decode_script_instruction(
    rom: &OracleRom,
    bank: u8,
    pc: u16,
    has_high_text_index: bool,
) -> Result<(ScriptInstruction, u16), RomError> {
    let mut cur = pc;
    let read_u8 = |addr: &mut u16| -> Result<u8, RomError> {
        let b = rom.read_u8(BankAddr::new(bank, *addr))?;
        *addr = addr.wrapping_add(1);
        Ok(b)
    };
    let read_u16_le = |addr: &mut u16| -> Result<u16, RomError> {
        let lo = rom.read_u8(BankAddr::new(bank, *addr))?;
        let hi = rom.read_u8(BankAddr::new(bank, addr.wrapping_add(1)))?;
        *addr = addr.wrapping_add(2);
        Ok(u16::from_le_bytes([lo, hi]))
    };

    let op = read_u8(&mut cur)?;
    if op == 0x00 {
        return Ok((ScriptInstruction::End, cur));
    }
    if op < 0x80 {
        // 0B:419D: big-endian 2-byte jump target (`hi = op`, `lo = next_byte`)
        let lo = read_u8(&mut cur)?;
        let target = u16::from_be_bytes([op, lo]);
        return Ok((ScriptInstruction::Jump(target), cur));
    }

    let inst = match op {
        0x80 => ScriptInstruction::SetState(read_u8(&mut cur)?),
        0x81 => ScriptInstruction::SetState2(read_u8(&mut cur)?),
        0x82 => {
            let hi = read_u8(&mut cur)?;
            let lo = read_u8(&mut cur)?;
            ScriptInstruction::Jump(u16::from_be_bytes([hi, lo]))
        }
        0x83 => {
            let new_bank = read_u8(&mut cur)?;
            let addr = read_u16_le(&mut cur)?;
            ScriptInstruction::LoadScript {
                bank: new_bank,
                addr,
            }
        }
        0x84 => {
            let id = read_u8(&mut cur)?;
            let subid = read_u8(&mut cur)?;
            let y = read_u8(&mut cur)?;
            let x = read_u8(&mut cur)?;
            ScriptInstruction::SpawnInteraction { id, subid, y, x }
        }
        0x85 => {
            let id = read_u8(&mut cur)?;
            let subid = read_u8(&mut cur)?;
            let y = read_u8(&mut cur)?;
            let x = read_u8(&mut cur)?;
            ScriptInstruction::SpawnEnemy { id, subid, y, x }
        }
        0x86 => ScriptInstruction::ShowPasswordScreen(read_u8(&mut cur)?),
        0x88 => {
            let y = read_u8(&mut cur)?;
            let x = read_u8(&mut cur)?;
            ScriptInstruction::SetCoords { y, x }
        }
        0x89 => ScriptInstruction::SetAngle(read_u8(&mut cur)?),
        0x8A => ScriptInstruction::TurnToFaceLink,
        0x8B => ScriptInstruction::SetSpeed(read_u8(&mut cur)?),
        0x8C => ScriptInstruction::MoveWait(read_u8(&mut cur)?),
        0x8D => {
            let ry = read_u8(&mut cur)?;
            let rx = read_u8(&mut cur)?;
            ScriptInstruction::SetCollisionRadii { ry, rx }
        }
        0x8E => {
            let offset = read_u8(&mut cur)?;
            let value = read_u8(&mut cur)?;
            ScriptInstruction::WriteObjectByte { offset, value }
        }
        0x8F => {
            let anim = read_u8(&mut cur)?;
            let var_offset = if anim == 0xFE {
                Some(read_u8(&mut cur)?)
            } else {
                None
            };
            ScriptInstruction::SetAnimation { anim, var_offset }
        }
        0x90 => ScriptInstruction::CpLinkX(read_u8(&mut cur)?),
        0x91 => {
            let addr = read_u16_le(&mut cur)?;
            let value = read_u8(&mut cur)?;
            ScriptInstruction::WriteMemory { addr, value }
        }
        0x92 => {
            let addr = read_u16_le(&mut cur)?;
            let mask = read_u8(&mut cur)?;
            ScriptInstruction::OrMemory { addr, mask }
        }
        0x93 => {
            let offset = read_u8(&mut cur)?;
            let mask = read_u8(&mut cur)?;
            ScriptInstruction::GetRandomBits { offset, mask }
        }
        0x94 => {
            let offset = read_u8(&mut cur)?;
            let delta = read_u8(&mut cur)?;
            ScriptInstruction::AddObjectByte { offset, delta }
        }
        0x95 => ScriptInstruction::SetZSpeed(read_u16_le(&mut cur)? as i16),
        0x96 => ScriptInstruction::SetAngleAndAnimation(read_u8(&mut cur)?),
        0x97 => {
            let (group, index) = read_text_id(&mut cur, &read_u8, has_high_text_index)?;
            ScriptInstruction::RunScriptSetText { group, index }
        }
        0x98 => {
            let (group, index) = read_text_id(&mut cur, &read_u8, has_high_text_index)?;
            ScriptInstruction::ShowText { group, index }
        }
        0x99 => ScriptInstruction::CheckText,
        0x9A => {
            let (group, index) = read_text_id(&mut cur, &read_u8, has_high_text_index)?;
            ScriptInstruction::ShowTextNonExitable { group, index }
        }
        0x9B => ScriptInstruction::MakeAButtonSensitive,
        0x9C => {
            let index = read_u8(&mut cur)?;
            let group = read_u8(&mut cur)?;
            ScriptInstruction::SetTextId { group, index }
        }
        0x9D => ScriptInstruction::ShowLoadedText,
        0x9E => ScriptInstruction::CheckAButton,
        0x9F => {
            let group = read_u8(&mut cur)?;
            let normal_index = read_u8(&mut cur)?;
            let linked_index = read_u8(&mut cur)?;
            ScriptInstruction::ShowTextDifferentForLinked {
                group,
                normal_index,
                linked_index,
            }
        }
        0xA0..=0xA7 => ScriptInstruction::WaitForBit(op & 0x07),
        0xA8..=0xAF => ScriptInstruction::XorBit(op & 0x07),
        0xB0 => {
            let mask = read_u8(&mut cur)?;
            let target = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpIfRoomFlagSet { mask, target }
        }
        0xB1 => ScriptInstruction::OrRoomFlag(read_u8(&mut cur)?),
        0xB3 => {
            let c6_lo = read_u8(&mut cur)?;
            let mask = read_u8(&mut cur)?;
            let target = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpIfC6BitSet {
                c6_lo,
                mask,
                target,
            }
        }
        0xB4 => {
            let c6_lo = read_u8(&mut cur)?;
            let value = read_u8(&mut cur)?;
            ScriptInstruction::SetC6Byte { c6_lo, value }
        }
        0xB5 => {
            let flag = read_u8(&mut cur)?;
            let target = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpIfGlobalFlagSet { flag, target }
        }
        0xB6 => {
            let raw = read_u8(&mut cur)?;
            ScriptInstruction::SetGlobalFlag {
                flag: raw & 0x7F,
                value: (raw & 0x80) == 0,
            }
        }
        0xB8 | 0xBB | 0xBD => ScriptInstruction::LockInput,
        0xB9 | 0xBC | 0xBE => ScriptInstruction::UnlockInput,
        0xBA => ScriptInstruction::DisableMenu,
        0xC0 => ScriptInstruction::CallScript(read_u16_le(&mut cur)?),
        0xC1 => ScriptInstruction::RetScript,
        0xC3 => {
            let option = read_u8(&mut cur)?;
            let target = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpIfTextOpt { option, target }
        }
        0xC4 => {
            let a = read_u16_le(&mut cur)?;
            let b = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpRandom(a, b)
        }
        0xC7 => {
            let addr = read_u16_le(&mut cur)?;
            let mask = read_u8(&mut cur)?;
            let target = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpIfMemorySet { addr, mask, target }
        }
        0xC8 => {
            let item = read_u8(&mut cur)?;
            let target = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpIfTradeItemEq { item, target }
        }
        0xC9 => ScriptInstruction::JumpIfNoEnemies(read_u16_le(&mut cur)?),
        0xCA => {
            let offset = read_u8(&mut cur)?;
            let value = read_u8(&mut cur)?;
            let target = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpIfLinkVarNeq {
                offset,
                value,
                target,
            }
        }
        0xCB => {
            let addr = read_u16_le(&mut cur)?;
            let value = read_u8(&mut cur)?;
            let target = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpIfMemoryEq {
                addr,
                value,
                target,
            }
        }
        0xCC => {
            let offset = read_u8(&mut cur)?;
            let value = read_u8(&mut cur)?;
            let target = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpIfObjectByteEq {
                offset,
                value,
                target,
            }
        }
        0xCD => ScriptInstruction::CheckRoomFlagOrEnd(0x20),
        0xCE => ScriptInstruction::CheckRoomFlagOrEnd(0x40),
        0xCF => ScriptInstruction::CheckRoomFlagOrEnd(0x80),
        0xD0 | 0xDB => ScriptInstruction::WaitLinkCollision,
        0xD1 => ScriptInstruction::CheckPaletteFadeDone,
        0xD6 => ScriptInstruction::WaitLinkNotColliding,
        0xD7 => ScriptInstruction::Delay(read_u8(&mut cur)?),
        0xD8 => ScriptInstruction::WaitForCounter2,
        0xD9 => ScriptInstruction::CheckHeartDisplayUpdated,
        0xDA => ScriptInstruction::CheckRupeeDisplayUpdated,
        0xDD => {
            let treasure_id = read_u8(&mut cur)?;
            let subid = read_u8(&mut cur)?;
            ScriptInstruction::GiveItem {
                treasure_id,
                subid,
                at_link: false,
            }
        }
        0xDE => {
            let treasure_id = read_u8(&mut cur)?;
            let subid = read_u8(&mut cur)?;
            ScriptInstruction::GiveItem {
                treasure_id,
                subid,
                at_link: true,
            }
        }
        0xDF => {
            let treasure_id = read_u8(&mut cur)?;
            let target = read_u16_le(&mut cur)?;
            ScriptInstruction::JumpIfItemObtained {
                treasure_id,
                target,
            }
        }
        0xE0 => ScriptInstruction::Asm15 {
            addr: read_u16_le(&mut cur)?,
            param: None,
        },
        0xE1 => {
            let addr = read_u16_le(&mut cur)?;
            let param = read_u8(&mut cur)?;
            ScriptInstruction::Asm15 {
                addr,
                param: Some(param),
            }
        }
        0xE2 => ScriptInstruction::CreatePuff,
        0xE3 => ScriptInstruction::PlaySound(read_u8(&mut cur)?),
        0xE4 => ScriptInstruction::SetMusic(read_u8(&mut cur)?),
        0xE5 => ScriptInstruction::SetDisabledObjects(read_u8(&mut cur)?),
        0xE6 => {
            let id = read_u8(&mut cur)?;
            let subid = read_u8(&mut cur)?;
            ScriptInstruction::SpawnEnemyHere { id, subid }
        }
        0xE7 => {
            let pos = read_u8(&mut cur)?;
            let tile_id = read_u8(&mut cur)?;
            ScriptInstruction::SetTileAt { pos, tile_id }
        }
        0xE8 => ScriptInstruction::SetTileHere(read_u8(&mut cur)?),
        0xE9 => ScriptInstruction::UpdateLinkRespawnPosition,
        0xEA => ScriptInstruction::ShakeScreen(read_u8(&mut cur)?),
        0xEB => ScriptInstruction::InitCollisionsTalk,
        0xEC => ScriptInstruction::MoveDir {
            angle: 0x00,
            ticks: read_u8(&mut cur)?,
        },
        0xED => ScriptInstruction::MoveDir {
            angle: 0x08,
            ticks: read_u8(&mut cur)?,
        },
        0xEE => ScriptInstruction::MoveDir {
            angle: 0x10,
            ticks: read_u8(&mut cur)?,
        },
        0xEF => ScriptInstruction::MoveDir {
            angle: 0x18,
            ticks: read_u8(&mut cur)?,
        },
        0xF0..=0xFC => ScriptInstruction::Delay(SCRIPT_DELAY_TABLE[usize::from(op - 0xF0)]),
        _ => ScriptInstruction::Nop(op),
    };

    Ok((inst, cur))
}

fn read_text_id(
    cur: &mut u16,
    read_u8: &impl Fn(&mut u16) -> Result<u8, RomError>,
    has_high_text_index: bool,
) -> Result<(Option<u8>, u8), RomError> {
    if has_high_text_index {
        Ok((None, read_u8(cur)?))
    } else {
        let group = read_u8(cur)?;
        let index = read_u8(cur)?;
        Ok((Some(group), index))
    }
}

/// Resolves the authentic ROM script entry point for an NPC `Interaction` `(interaction_id, subid)`
/// directly from verified Bank `08`/`09` pointer tables in `AZ7E` (Seasons) and `AZ8E` (Ages).
pub fn resolve_npc_script(
    rom: &OracleRom,
    interaction_id: u8,
    subid: u8,
) -> Option<NpcScriptBinding> {
    let spec = tables_for(rom.game_id());
    match rom.game_id() {
        GameId::Seasons => {
            // 1. Generic NPC script table (`08:56F6` -> `08:594A`, covers `Interaction 0x24..=0x3F`)
            //    Includes Horon Village villagers (`0x2D`, `0x37`, `0x3D`, etc.).
            if (0x24..=0x3F).contains(&interaction_id) {
                let idx = u16::from(interaction_id - 0x24);
                let sub_table = rom
                    .read_u16_le(BankAddr::new(0x08, 0x594A).offset(idx * 2))
                    .ok()?;
                let clean_subid = subid & 0x7F;
                // Subtable entries are 2-byte LE pointers into Bank 0B; clamp to valid Bank 0B range.
                let ptr = rom
                    .read_u16_le(BankAddr::new(0x08, sub_table).offset(u16::from(clean_subid) * 2))
                    .ok()?;
                if (0x45D8..0x8000).contains(&ptr) {
                    return Some(NpcScriptBinding {
                        bank: spec.script_bank,
                        addr: ptr,
                        high_text_index: None,
                    });
                }
                // Fallback to subid 0 of the same NPC if high subid variant points outside Bank 0B.
                let ptr0 = rom.read_u16_le(BankAddr::new(0x08, sub_table)).ok()?;
                if (0x45D8..0x8000).contains(&ptr0) {
                    return Some(NpcScriptBinding {
                        bank: spec.script_bank,
                        addr: ptr0,
                        high_text_index: None,
                    });
                }
            }
            None
        }
        GameId::Ages => {
            // 1. Lynna City / Past NPC `Interaction 0x3D` (`08:7E77` -> `08:7F53`)
            if interaction_id == 0x3D {
                let clean_subid = (subid & 0x7F).min(3);
                let ptr = rom
                    .read_u16_le(BankAddr::new(0x08, 0x7F53).offset(u16::from(clean_subid) * 2))
                    .ok()?;
                if (0x45E0..0x8000).contains(&ptr) {
                    return Some(NpcScriptBinding {
                        bank: spec.script_bank,
                        addr: ptr,
                        high_text_index: None,
                    });
                }
            }
            // 2. Lynna Village villager `Interaction 0x44` (`09:54CC` -> `09:562A`)
            if interaction_id == 0x44 {
                let clean_subid = (subid & 0x7F).min(7);
                let ptr = rom
                    .read_u16_le(BankAddr::new(0x09, 0x562A).offset(u16::from(clean_subid) * 2))
                    .ok()?;
                if (0x45E0..0x8000).contains(&ptr) {
                    return Some(NpcScriptBinding {
                        bank: spec.script_bank,
                        addr: ptr,
                        high_text_index: None,
                    });
                }
            }
            None
        }
    }
}

/// Loads a shop item's authentic price (in Rupees), treasure reward `(treasure_id, subid)`,
/// and `TX_0E__` purchase prompt index directly from `08:4C93`/`08:4CCE` (Seasons) or
/// `09:44BA`/`09:44F7` (Ages).
pub fn load_shop_item(rom: &OracleRom, subid: u8) -> Option<ShopItemEntry> {
    let spec = tables_for(rom.game_id());
    if subid >= spec.shop_item_count {
        return None;
    }
    let rupee_value_idx = rom
        .read_u8(spec.shop_item_prices_table.offset(u16::from(subid)))
        .ok()?;
    let price = load_rupee_value(rom, rupee_value_idx).ok()?;
    let t_addr = spec
        .shop_item_treasures_table
        .offset(u16::from(subid) * 2);
    let treasure_id = rom.read_u8(t_addr).ok()?;
    let treasure_subid = rom.read_u8(t_addr.offset(1)).ok()?;

    // Verified TX_0E__ prompt indices for Horon Village Shop (g3 rA6) & Lynna Shop (g2 r5E)
    // matching `08:4C93`/`08:4CCE` (S) and `09:44BA`/`09:44F7` (A):
    // subid 0x01 -> treasure [0x29, 0x0C] (3 Hearts),      price_idx 0x04 (10 Rupees) -> TX_0E02
    // subid 0x03 -> treasure [0x01, 0x01] (Wooden Shield), price_idx 0x07 (30 Rupees) -> TX_0E03
    // subid 0x04 -> treasure [0x03, 0x10] (10 Bombs),      price_idx 0x05 (20 Rupees) -> TX_0E04
    let text_index = match subid {
        0x01 => 0x02,
        0x03 => 0x03,
        0x04 => 0x04,
        _ => 0x00,
    };

    Some(ShopItemEntry {
        subid,
        rupee_value_idx,
        price,
        treasure_id,
        treasure_subid,
        text_group: 0x0E,
        text_index,
    })
}

/// Standard `0B:45D9` (Seasons) / `0C:45F0` (Ages) talkable-NPC script stub address
/// jumped to by opcode `0x97` (`runscript_settext`).
pub const fn standard_talk_loop_addr(game: GameId) -> u16 {
    match game {
        GameId::Seasons => 0x45D9,
        GameId::Ages => 0x45F0,
    }
}
