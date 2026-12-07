//! SM83-exact Octorok (`0x09`, `0C:45AB` S / `0D:458C` A) and Octorok Rock (`Part 0x18`,
//! `10:5089` S / `11:5026` A).

use oracle_rom::objects::EnemySpawnFlags;
use oracle_rom::sprites::Facing;

use crate::behaviors::{
    apply_cardinal_speed, ecom_apply_velocity_topdown_no_holes, ecom_cardinal_angle_toward_link,
    is_quadrant_solid_for_projectile, step_knockback, PART_OCTOROK_ROCK,
};
use crate::entity::{Entity, EntityBehavior, EntityKind, EntitySpawnRequest, SimContext, SimEvent};
use crate::WorldPos;

/// `0C:4632` (S) / `0D:4613` (A): shoot probability mask indexed by `subid` (`0..=4`).
const SHOOT_MASK_BY_SUBID: [u8; 5] = [0x07, 0x07, 0x03, 0x03, 0x01];
/// `0C:468B` (S) / `0D:466C` (A): pause timer table (`counter1`) before resuming walk or firing.
const WAIT_TIMERS: [u8; 8] = [0x1E, 0x2D, 0x3C, 0x4B, 0x2D, 0x3C, 0x4B, 0x5A];
/// `0C:46B6` (S) / `0D:4697` (A): walk duration table (`var30`).
const WALK_TIMERS: [u8; 4] = [0x19, 0x21, 0x29, 0x31];

fn init_octorok(entity: &mut Entity, ctx: &SimContext<'_>) {
    entity.speed = if (entity.subid & 1) == 0 { 0x14 } else { 0x1E };
    entity.state = 0x0A;
    entity.vars_30_3f[15] |= 0x10;
    let mask = SHOOT_MASK_BY_SUBID[usize::from(entity.subid.min(4))];
    entity.vars_30_3f[2] = mask;

    let (a, h, l) = ctx.next_random_ahl();
    entity.counter1 = WAIT_TIMERS[usize::from(a & mask)];
    entity.angle = h & 0x18;
    entity.vars_30_3f[0] = WALK_TIMERS[usize::from(l & 0x03)];
    entity.facing = Facing::from_index(entity.angle >> 3);
}

pub struct OctorokBehavior;

impl EntityBehavior for OctorokBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        init_octorok(entity, ctx);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            0x00 => {
                init_octorok(entity, ctx);
            }
            // State 0x08 (`0C:4662` S / `0D:4643` A): decide whether to shoot or wait.
            0x08 => {
                let r = ctx.next_random_byte() & entity.vars_30_3f[2];
                if r == 0 {
                    entity.state = 0x0B;
                    entity.counter1 = 0x10;
                    if entity.subid >= 2 {
                        entity.angle = ecom_cardinal_angle_toward_link(entity, ctx);
                        entity.facing = Facing::from_index(entity.angle >> 3);
                    }
                } else {
                    entity.state = 0x09;
                    entity.counter1 = WAIT_TIMERS[usize::from(r)];
                }
            }
            // State 0x09 (`0C:4693` S / `0D:4674` A): pause, then pick walk duration & direction.
            0x09 => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 {
                    entity.state = 0x0A;
                    let (a, h, l) = ctx.next_random_ahl();
                    entity.vars_30_3f[0] = WALK_TIMERS[usize::from(a & 0x03)];
                    entity.angle = l & 0x18;
                    if (h & 0x03) == 0 {
                        entity.angle = ecom_cardinal_angle_toward_link(entity, ctx);
                    }
                    entity.facing = Facing::from_index(entity.angle >> 3);
                }
            }
            // State 0x0A (`0C:46BA` S / `0D:469B` A): walk in cardinal direction.
            0x0A => {
                entity.vars_30_3f[0] = entity.vars_30_3f[0].wrapping_sub(1);
                if entity.vars_30_3f[0] == 0 {
                    entity.state = 0x08;
                } else {
                    if !ecom_apply_velocity_topdown_no_holes(entity, ctx) {
                        entity.angle = ctx.next_random_byte() & 0x18;
                        entity.facing = Facing::from_index(entity.angle >> 3);
                    }
                    entity.timer = entity.timer.wrapping_add(1);
                    entity.anim_frame = ((entity.timer / 8) & 1) as u8;
                }
            }
            // State 0x0B (`0C:46D2` S / `0D:46B3` A): windup 16 ticks, then fire `Part 0x18`.
            0x0B => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 {
                    entity.counter1 = 0x20;
                    entity.state = 0x09;
                    let spawn_pos =
                        WorldPos::from_pixels(entity.pos.pixel_x(), entity.pos.pixel_y());
                    events.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                        kind: EntityKind::Projectile,
                        game: entity.game,
                        rom_id: PART_OCTOROK_ROCK,
                        subid: 0,
                        var03: 0,
                        home_room: entity.home_room,
                        pos: spawn_pos,
                        facing: Facing::from_index(entity.angle >> 3),
                        flags: EnemySpawnFlags::default(),
                    }));
                    events.push(SimEvent::PlaySfx(0x51));
                }
            }
            _ => {}
        }
    }
}

pub struct OctorokRockBehavior;

impl EntityBehavior for OctorokRockBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        if entity.angle == 0xFF {
            entity.angle = (entity.facing.index() as u8) << 3;
        }
        if entity.contact_damage == 0 {
            entity.contact_damage = 2;
        }
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);
        entity.anim_frame = ((entity.timer / 4) & 1) as u8;

        match entity.state {
            // State 0 (`10:50A8` S / `11:5045` A): initialize speed `$50` and enter State 1.
            0 => {
                entity.state = 1;
                entity.speed = 0x50;
            }
            // State 1 (`10:50B3` S / `11:5050` A): fly at `2.0 px/t` until out of bounds or solid tile.
            1 => {
                let (rw, rh) = ctx.region.room_pixel_size();
                let ox = i32::from(entity.home_room.col) * rw;
                let oy = i32::from(entity.home_room.row) * rh;
                let lx = entity.pos.pixel_x() - ox;
                let ly = entity.pos.pixel_y() - oy;
                if lx < 0 || lx >= rw || ly < 0 || ly >= rh {
                    entity.alive = false;
                    return;
                }
                let px = entity.pos.pixel_x();
                let py = entity.pos.pixel_y();
                let col = ctx.world.collision_at_world_px(px, py);
                if is_quadrant_solid_for_projectile(col, px.rem_euclid(16), py.rem_euclid(16)) {
                    entity.state = 2;
                }
                apply_cardinal_speed(entity);
            }
            // State 2 (`10:50C9` S / `11:5066` A): enter shatter/bounce arc.
            2 => {
                entity.state = 3;
                entity.contact_damage = 0;
                entity.vel_z = 224; // -$00E0 upward
                entity.counter1 = 0x20;
                entity.speed = 0x0A;
                entity.angle ^= 0x10;
            }
            // State 3 (`10:40CF`): bounce back `0x20` ticks with gravity `$0E`, then despawn.
            _ => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 {
                    entity.alive = false;
                    return;
                }
                entity.z_subpx += entity.vel_z;
                entity.vel_z -= 0x0E;
                if entity.z_subpx < 0 {
                    entity.z_subpx = 0;
                }
                apply_cardinal_speed(entity);
            }
        }
    }
}
