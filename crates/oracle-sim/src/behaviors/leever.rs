//! Leever (`0x0B`) behavior verified from Bank `0C:47AB` (Seasons) / `0D:478C` (Ages).
//!
//! Subids:
//! - `0`: Red Leever (`0C:4814` S / `0D:47F5` A) — emerges ahead of Link's facing direction.
//! - `1`: Blue Leever (`0C:4876` S / `0D:4857` A) — emerges on random open tile `(rand & 0x77)`,
//!   randomly re-aims toward Link while chasing (`rand < 0x14`).
//! - `2`: Orange/Responsive Leever (`0C:4896` S / `0D:4877` A) — burrows in place, steers toward
//!   Link every 6 ticks (`0C:497E`).

use oracle_world::is_quadrant_solid;

use crate::behaviors::{
    apply_speed_32dir, ecom_apply_velocity_topdown, ecom_cardinal_angle_toward_link,
    object_get_angle_toward_point, step_knockback,
};
use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

/// `0C:496F` (S) / `0D:4950` (A): burrowed wait durations indexed by `rand & 3`.
const BURROW_WAIT_TABLE: [u8; 4] = [0x10, 0x30, 0x50, 0x70];

/// `0C:4946` (S) / `0D:4927` (A): signed tile-index offsets for Red Leever (`subid == 0`),
/// indexed by `(link_facing << 2) | (wFrameCounter & 3)`.
const RED_EMERGE_OFFSETS: [u8; 16] = [
    0xD0, 0xC0, 0xB0, 0xB0, // Up: -3, -4, -5, -5 rows
    0x03, 0x04, 0x05, 0x05, // Right: +3, +4, +5, +5 cols
    0x30, 0x40, 0x50, 0x50, // Down: +3, +4, +5, +5 rows
    0xFD, 0xFC, 0xFB, 0xFB, // Left: -3, -4, -5, -5 cols
];

/// Exact Bank `0C:741B` (S) / `0D:74AE` (A) `anim 0` emerge ticks until `animParameter == 1`:
/// `0x12 + 0x01 + 0x08 = 27` ticks of `enemyAnimate`, triggering on the 28th frame of State `0x09`.
const LEEVER_EMERGE_ANIM_TICKS: i32 = 27;

/// Exact Bank `0C:742C` (S) / `0D:74BF` (A) `anim 2` burrow ticks until `animParameter == 1`:
/// `0x08 + 0x01 + 0x0F = 24` ticks of `enemyAnimate`, triggering on the 25th frame of State `0x0B`.
const LEEVER_BURROW_ANIM_TICKS: i32 = 24;

/// `0C:4961` (S) / `0D:4942` (A): sets `counter1 = BURROW_WAIT_TABLE[rand & 3]`.
fn leever_set_burrow_wait(entity: &mut Entity, ctx: &SimContext<'_>) {
    let idx = usize::from(ctx.next_random_byte() & 0x03);
    entity.counter1 = BURROW_WAIT_TABLE[idx];
}

/// `0C:4973` (S) / `0D:4954` (A): sets `counter1 = (rand & 0x38) + 0x70`.
fn leever_set_chase_timer(entity: &mut Entity, ctx: &SimContext<'_>) {
    entity.counter1 = (ctx.next_random_byte() & 0x38).wrapping_add(0x70);
}

fn leever_restore_contact_damage(entity: &mut Entity, ctx: &SimContext<'_>) {
    entity.contact_damage = ctx
        .data
        .enemy_stats(entity.rom_id, entity.subid)
        .map(|s| s.contact_damage_quarter_hearts)
        .unwrap_or(4);
}

/// `0C:4204` with `a = 1` (`00:14F0` wall/hole/bounds check on `$429E` 8-dir probe table).
fn leever_check_wall_or_hole(entity: &Entity, ctx: &SimContext<'_>) -> bool {
    let (rw, rh) = ctx.room_size_px;
    let ox = i32::from(entity.home_room.col) * rw;
    let oy = i32::from(entity.home_room.row) * rh;
    let lx = entity.pos.pixel_x() - ox;
    let ly = entity.pos.pixel_y() - oy;

    let a = entity.angle & 0x1F;
    let dir8 = if (a & 0x07) == 0 {
        usize::from(a >> 2)
    } else {
        usize::from(((a >> 3) * 2) + 1)
    };
    let probes: [(i32, i32); 4] = match dir8 {
        0 => [(-6, -9), (5, -9), (0, 0), (0, 0)],
        1 => [(-6, -9), (5, -9), (8, -6), (8, 5)],
        2 => [(0, 0), (0, 0), (8, -6), (8, 5)],
        3 => [(-6, 8), (5, 8), (8, -6), (8, 5)],
        4 => [(-6, 8), (5, 8), (0, 0), (0, 0)],
        5 => [(-6, 8), (5, 8), (-9, -6), (-9, 5)],
        6 => [(0, 0), (0, 0), (-9, -6), (-9, 5)],
        _ => [(-6, -9), (5, -9), (-9, -6), (-9, 5)],
    };

    for (dx, dy) in probes {
        let px = lx + dx;
        let py = ly + dy;
        if px < 0 || px >= rw || py < 0 || py >= rh {
            return true;
        }
        let wx = ox + px;
        let wy = oy + py;
        let col = ctx.world.collision_at_world_px(wx, wy);
        if is_quadrant_solid(col, wx.rem_euclid(16), wy.rem_euclid(16)) {
            return true;
        }
    }
    false
}

/// `0C:4912` (S) / `0D:48F3` (A): picks a valid surface tile index `0xYX` (`wRoomCollisions[c] == 0`).
fn leever_pick_emerge_tile(entity: &Entity, ctx: &SimContext<'_>) -> Option<u8> {
    let (rw, rh) = ctx.room_size_px;
    let ox = i32::from(entity.home_room.col) * rw;
    let oy = i32::from(entity.home_room.row) * rh;

    let tile_idx = if entity.subid == 0 {
        let link_lx = (ctx.link.pos.pixel_x() - ox).clamp(0, rw - 1);
        let link_ly = (ctx.link.pos.pixel_y() - oy).clamp(0, rh - 1);
        let link_tile = ((link_ly as u8) & 0xF0) | (((link_lx as u8) >> 4) & 0x0F);
        let tbl_idx = (entity.facing_from_link(ctx) << 2) | (usize::from(ctx.frame_counter) & 3);
        let cand = link_tile.wrapping_add(RED_EMERGE_OFFSETS[tbl_idx]);
        if (cand & 0xF0) >= 0x80 || (cand & 0x0F) >= 0x0A {
            return None;
        }
        cand
    } else {
        ctx.next_random_byte() & 0x77
    };

    let col_idx = i32::from(tile_idx & 0x0F);
    let row_idx = i32::from(tile_idx >> 4);
    let col = ctx
        .world
        .collision_at_world_px(ox + col_idx * 16 + 8, oy + row_idx * 16 + 8);
    if col == 0 {
        Some(tile_idx)
    } else {
        None
    }
}

trait LinkFacingExt {
    fn facing_from_link(&self, ctx: &SimContext<'_>) -> usize;
}

impl LinkFacingExt for Entity {
    fn facing_from_link(&self, ctx: &SimContext<'_>) -> usize {
        ctx.link.facing.index() & 3
    }
}

/// `0C:4856` (S) / `0D:4837` (A): start burrowing back underground.
fn leever_start_burrow(entity: &mut Entity) {
    entity.state = entity.state.wrapping_add(1);
    entity.contact_damage = 0;
    entity.speed = 0x05;
    entity.custom[0] = LEEVER_BURROW_ANIM_TICKS;
}

/// `0C:4904` (S) / `0D:48E5` (A): check walls/holes -> burrow if blocked, else `objectApplySpeed`.
fn leever_move_or_burrow(entity: &mut Entity, ctx: &SimContext<'_>) {
    if leever_check_wall_or_hole(entity, ctx) {
        leever_start_burrow(entity);
    } else {
        apply_speed_32dir(entity, ctx);
        entity.timer = entity.timer.wrapping_add(1);
        entity.anim_frame = ((entity.timer / 4) & 1) as u8;
    }
}

/// `00:1F92` (`objectNudgeAngleTowards`) used by `subid == 2` (`0C:497E`).
fn nudge_angle_towards(current: u8, target: u8) -> u8 {
    let diff = target.wrapping_sub(current) & 0x1F;
    if diff == 0 {
        current & 0x1F
    } else if diff < 0x10 {
        current.wrapping_add(1) & 0x1F
    } else {
        current.wrapping_sub(1) & 0x1F
    }
}

pub struct LeeverBehavior;

impl EntityBehavior for LeeverBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        leever_set_burrow_wait(entity, ctx);
        entity.state = 0x08;
        entity.contact_damage = 0;
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        if entity.state == 0x00 {
            leever_set_burrow_wait(entity, ctx);
            entity.state = 0x08;
            entity.contact_damage = 0;
            return;
        }

        if entity.subid == 2 {
            // Orange/Responsive Leever (`0C:4896` S / `0D:4877` A)
            match entity.state {
                0x08 => {
                    entity.state = 0x09;
                    entity.counter1 = (entity.counter1 & 0x30).wrapping_add(0x60);
                    let (rw, rh) = ctx.room_size_px;
                    let ox = i32::from(entity.home_room.col) * rw;
                    let oy = i32::from(entity.home_room.row) * rh;
                    entity.vars_30_3f[0] = (entity.pos.pixel_y() - oy) as u8;
                    entity.vars_30_3f[1] = (entity.pos.pixel_x() - ox) as u8;
                }
                0x09 => {
                    entity.contact_damage = 0;
                    entity.counter1 = entity.counter1.wrapping_sub(1);
                    if entity.counter1 == 0 {
                        entity.counter2 = 0x06;
                        entity.state = 0x0A;
                        entity.custom[0] = LEEVER_EMERGE_ANIM_TICKS;
                    }
                }
                0x0A => {
                    entity.contact_damage = 0;
                    if entity.custom[0] > 0 {
                        entity.custom[0] -= 1;
                        return;
                    }
                    entity.state = 0x0B;
                    leever_restore_contact_damage(entity, ctx);
                    entity.speed = 0x19;
                    entity.angle = ecom_cardinal_angle_toward_link(entity, ctx);
                    leever_set_chase_timer(entity, ctx);
                }
                0x0B => {
                    entity.counter1 = entity.counter1.wrapping_sub(1);
                    if entity.counter1 == 0 {
                        leever_start_burrow(entity);
                        return;
                    }
                    if entity.counter2 > 0 {
                        entity.counter2 = entity.counter2.wrapping_sub(1);
                    }
                    if entity.counter2 == 0 {
                        entity.counter2 = 0x06;
                        let (rw, rh) = ctx.room_size_px;
                        let ox = i32::from(entity.home_room.col) * rw;
                        let oy = i32::from(entity.home_room.row) * rh;
                        let target = object_get_angle_toward_point(
                            (entity.pos.pixel_y() - oy) as u8,
                            (entity.pos.pixel_x() - ox) as u8,
                            (ctx.link.pos.pixel_y() - oy) as u8,
                            (ctx.link.pos.pixel_x() - ox) as u8,
                        );
                        entity.angle = nudge_angle_towards(entity.angle, target);
                    }
                    let _ = ecom_apply_velocity_topdown(entity, ctx);
                }
                0x0C => {
                    entity.contact_damage = 0;
                    if entity.custom[0] > 0 {
                        entity.custom[0] -= 1;
                        return;
                    }
                    entity.state = 0x09;
                    leever_set_burrow_wait(entity, ctx);
                }
                _ => {}
            }
            return;
        }

        // Red (`subid == 0`, `0C:4814` S / `0D:47F5` A) & Blue (`subid == 1`, `0C:4876` S / `0D:4857` A)
        match entity.state {
            // State 0x08 (`0C:4820` S / `0D:4801` A): burrowed countdown, then pick surface tile.
            0x08 => {
                entity.contact_damage = 0;
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 != 0 {
                    return;
                }
                entity.counter1 = 1;
                if let Some(tile_idx) = leever_pick_emerge_tile(entity, ctx) {
                    let (rw, rh) = ctx.room_size_px;
                    let ox = i32::from(entity.home_room.col) * rw;
                    let oy = i32::from(entity.home_room.row) * rh;
                    let ny = oy + i32::from((tile_idx & 0xF0) | 0x08);
                    let nx = ox + i32::from(((tile_idx & 0x0F) << 4) | 0x08);
                    // `00:2081` writes integer `yh`/`xh` while preserving subpixel low bytes.
                    entity.pos.y_subpx = (ny << 8) | (entity.pos.y_subpx & 0xFF);
                    entity.pos.x_subpx = (nx << 8) | (entity.pos.x_subpx & 0xFF);
                    entity.state = 0x09;
                    entity.custom[0] = LEEVER_EMERGE_ANIM_TICKS;
                }
            }
            // State 0x09 (`0C:4836` S / `0D:4817` A): emerging animation (`anim 0`).
            0x09 => {
                entity.contact_damage = 0;
                if entity.custom[0] > 0 {
                    entity.custom[0] -= 1;
                    return;
                }
                entity.state = 0x0A;
                leever_restore_contact_damage(entity, ctx);
                entity.speed = 0x14;
                entity.angle = ecom_cardinal_angle_toward_link(entity, ctx);
                leever_set_chase_timer(entity, ctx);
            }
            // State 0x0A: chasing on surface (`0C:4850` subid 0 / `0C:4882` subid 1).
            0x0A => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 {
                    leever_start_burrow(entity);
                    return;
                }
                if entity.subid != 0 && ctx.next_random_byte() < 0x14 {
                    entity.angle = ecom_cardinal_angle_toward_link(entity, ctx);
                }
                leever_move_or_burrow(entity, ctx);
            }
            // State 0x0B (`0C:4866` S / `0D:4847` A): burrowing back underground (`anim 2`).
            0x0B => {
                entity.contact_damage = 0;
                if entity.custom[0] > 0 {
                    entity.custom[0] -= 1;
                    return;
                }
                entity.state = 0x08;
                leever_set_burrow_wait(entity, ctx);
            }
            _ => {}
        }
    }
}
