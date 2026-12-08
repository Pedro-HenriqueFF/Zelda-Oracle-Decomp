//! Zol (`0x34`, Bank `0D:494C` S / `0E:492D` A) and Gel (`0x43`, Bank `0D:5D6A` S / `0E:5D44` A) slime behaviors.
//!
//! SM83 verified details:
//! - Green Zol (`subid == 0`, `0D:49A9`): hops toward Link with parabolic `z_subpx` arc and dies normally.
//! - Red Zol (`subid != 0`, `0D:4A5A`): moves at `SPEED_14` (`80` subpx/tick); on sword hit,
//!   enters split state `0x0A` for 30 frames (`0x1E`), then splits into two Gels (`0x43`).
//! - Gel (`0x43`): nimble 1-HP slime hopping toward Link in short bursts.

use oracle_rom::objects::EnemySpawnFlags;
use oracle_rom::sprites::Facing;

use crate::behaviors::{
    apply_speed_32dir, cardinal_toward_link, ecom_apply_velocity_topdown,
    ecom_bounce_off_screen_boundary, facing_from_u32, facing_unit_vec, object_get_angle_toward_point,
    sim_rand_byte, step_knockback, try_move_ground, ENEMY_GEL,
};
use crate::entity::{
    DamageEvent, DamageSource, Entity, EntityBehavior, EntityKind, EntitySpawnRequest, SimContext,
    SimEvent,
};
use crate::WorldPos;

const GEL_HOP_SPEED: i32 = 96;
const GRAVITY: i32 = 28;

fn zol_angle_toward_link(entity: &Entity, ctx: &SimContext<'_>) -> u8 {
    let (rw, rh) = ctx.room_size_px;
    let ox = i32::from(entity.home_room.col) * rw;
    let oy = i32::from(entity.home_room.row) * rh;
    let src_x = (entity.pos.pixel_x() - ox) as u8;
    let src_y = (entity.pos.pixel_y() - oy) as u8;
    let dst_x = (ctx.link.pos.pixel_x() - ox) as u8;
    let dst_y = (ctx.link.pos.pixel_y() - oy) as u8;
    object_get_angle_toward_point(src_y, src_x, dst_y, dst_x)
}

fn zol_manhattan_within(entity: &Entity, ctx: &SimContext<'_>, dist: i32) -> bool {
    let dx = (ctx.link.pos.pixel_x() - entity.pos.pixel_x()).abs();
    let dy = (ctx.link.pos.pixel_y() - entity.pos.pixel_y()).abs();
    dx + dy <= dist
}

fn zol_update_z(entity: &mut Entity, gravity: i32) -> bool {
    entity.z_subpx += entity.vel_z;
    entity.vel_z -= gravity;
    if entity.z_subpx <= 0 {
        entity.z_subpx = 0;
        entity.vel_z = 0;
        false
    } else {
        true
    }
}

fn zol_restore_contact_damage(entity: &mut Entity, ctx: &SimContext<'_>) {
    entity.contact_damage = ctx
        .data
        .enemy_stats(entity.rom_id, entity.subid)
        .map_or(2, |s| s.contact_damage_quarter_hearts);
}

fn init_zol(entity: &mut Entity) {
    entity.state = 0x08;
    if entity.subid == 0 {
        entity.speed = 0x1E;
        entity.contact_damage = 0;
        entity.custom[0] = 33; // 32 ticks of `anim 0` (`0C:75E2`) + 1 check tick
    } else {
        entity.counter1 = 0x18;
    }
}

pub struct ZolBehavior;

impl EntityBehavior for ZolBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        init_zol(entity);
    }

    fn on_damaged(&self, entity: &mut Entity, dmg: DamageEvent, _events: &mut Vec<SimEvent>) {
        if entity.invuln_timer > 0 || !entity.alive {
            return;
        }
        // Authentic Red Zol (`subid != 0`) split reaction (`0D:495B` S / `0E:493C` A).
        if entity.subid != 0 && entity.state != 0x0C && matches!(dmg.source, DamageSource::PlayerSword) {
            entity.state = 0x0C;
            entity.contact_damage = 0;
            entity.custom[0] = 18;
            entity.invuln_timer = 18;
            entity.knockback_timer = 0;
            entity.vel_x = 0;
            entity.vel_y = 0;
            return;
        }
        entity.apply_damage(dmg);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
        if entity.subid != 0 && entity.state == 0x0C {
            entity.custom[0] -= 1;
            if entity.custom[0] <= 0 {
                for dx in [-6, 6] {
                    events.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                        kind: EntityKind::Enemy,
                        game: entity.game,
                        rom_id: ENEMY_GEL,
                        subid: 0,
                        var03: 0,
                        home_room: entity.home_room,
                        pos: WorldPos::from_pixels(entity.pos.pixel_x() + dx, entity.pos.pixel_y()),
                        facing: Facing::Down,
                        flags: EnemySpawnFlags::default(),
                    }));
                }
                entity.alive = false;
            }
            return;
        }

        if step_knockback(entity, ctx) {
            return;
        }

        if entity.state == 0x00 {
            init_zol(entity);
            return;
        }

        if entity.subid == 0 {
            // Green Zol (`0D:49A9` S / `0E:498A` A)
            match entity.state {
                0x08 => {
                    entity.contact_damage = 0;
                    if zol_manhattan_within(entity, ctx, 0x28) {
                        entity.vel_z = 512; // -$0200 upward
                        entity.state = 0x09;
                        entity.counter2 = 0x04;
                        entity.custom[0] = 33;
                    }
                }
                0x09 => {
                    entity.contact_damage = 0;
                    if entity.custom[0] > 0 {
                        entity.custom[0] -= 1;
                        return;
                    }
                    if entity.vars_30_3f[0] == 0 {
                        entity.vars_30_3f[0] = 1;
                        events.push(SimEvent::PlaySfx(0x8F));
                    }
                    if !zol_update_z(entity, 0x28) {
                        entity.state = 0x0A;
                        entity.counter1 = 0x30;
                        zol_restore_contact_damage(entity, ctx);
                    }
                }
                0x0A => {
                    entity.counter1 = entity.counter1.wrapping_sub(1);
                    if entity.counter1 == 0 {
                        entity.state = 0x0B;
                        entity.vel_z = 512;
                        entity.angle = zol_angle_toward_link(entity, ctx);
                        events.push(SimEvent::PlaySfx(0x8F));
                    }
                }
                0x0B => {
                    let (rw, rh) = ctx.room_size_px;
                    let ox = i32::from(entity.home_room.col) * rw;
                    let oy = i32::from(entity.home_room.row) * rh;
                    let lx = entity.pos.pixel_x() - ox;
                    let ly = entity.pos.pixel_y() - oy;
                    if (8..rw - 8).contains(&lx) && (8..rh - 8).contains(&ly) {
                        apply_speed_32dir(entity);
                    }
                    if !zol_update_z(entity, 0x28) {
                        entity.counter1 = 0x30;
                        entity.counter2 = entity.counter2.wrapping_sub(1);
                        if entity.counter2 != 0 {
                            entity.state = 0x0A;
                        } else {
                            entity.contact_damage = 0;
                            entity.state = 0x0C;
                            entity.custom[0] = 41; // 40 ticks of `anim 3` (`0C:75EB`) + 1
                        }
                    }
                }
                0x0C => {
                    entity.contact_damage = 0;
                    if entity.custom[0] > 0 {
                        entity.custom[0] -= 1;
                        return;
                    }
                    entity.state = 0x0D;
                    entity.counter1 = 0x28;
                    entity.vars_30_3f[0] = 0;
                }
                0x0D => {
                    entity.contact_damage = 0;
                    entity.counter1 = entity.counter1.wrapping_sub(1);
                    if entity.counter1 == 0 {
                        entity.state = 0x08;
                        entity.custom[0] = 33;
                    }
                }
                _ => {}
            }
        } else {
            // Red Zol (`0D:4A5A` S / `0E:4A3B` A)
            match entity.state {
                0x08 => {
                    entity.counter1 = entity.counter1.wrapping_sub(1);
                    if entity.counter1 != 0 {
                        return;
                    }
                    if (ctx.next_random_byte() & 0x07) == 0 {
                        entity.counter1 = 0x20;
                        entity.state = 0x0A;
                    } else {
                        entity.counter1 = 0x10;
                        entity.state = 0x09;
                        entity.speed = 0x14;
                        entity.angle = zol_angle_toward_link(entity, ctx);
                    }
                }
                0x09 => {
                    let _ = ecom_apply_velocity_topdown(entity, ctx);
                    ecom_bounce_off_screen_boundary(entity, ctx);
                    entity.counter1 = entity.counter1.wrapping_sub(1);
                    if entity.counter1 == 0 {
                        entity.counter1 = 0x18;
                        entity.state = 0x08;
                    }
                }
                0x0A => {
                    entity.counter1 = entity.counter1.wrapping_sub(1);
                    if entity.counter1 == 0 {
                        entity.state = 0x0B;
                        entity.vel_z = 512;
                        entity.speed = 0x28;
                        entity.angle = zol_angle_toward_link(entity, ctx);
                        events.push(SimEvent::PlaySfx(0x8F));
                    }
                }
                0x0B => {
                    apply_speed_32dir(entity);
                    if !zol_update_z(entity, 0x28) {
                        entity.counter1 = 0x18;
                        entity.state = 0x08;
                    }
                }
                _ => {}
            }
        }
    }
}

pub struct GelBehavior;

impl EntityBehavior for GelBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        let r = u32::from(sim_rand_byte(ctx));
        entity.facing = facing_from_u32(r);
        entity.state = 0;
        entity.custom[0] = 16 + (r % 24) as i32;
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            // State 0: Rest briefly between hops.
            0 => {
                entity.anim_frame = ((entity.timer / 12) & 1) as u8;
                entity.custom[0] -= 1;
                if entity.custom[0] <= 0 {
                    let r = u32::from(sim_rand_byte(ctx));
                    entity.facing = if (r & 1) == 0 {
                        cardinal_toward_link(entity, ctx)
                    } else {
                        facing_from_u32(r >> 1)
                    };
                    entity.vel_z = 220;
                    entity.state = 1;
                }
            }
            // State 1: Hop toward Link.
            _ => {
                entity.anim_frame = 1;
                let (ux, uy) = facing_unit_vec(entity.facing);
                let _ = try_move_ground(entity, ux * GEL_HOP_SPEED, uy * GEL_HOP_SPEED, ctx);
                entity.z_subpx += entity.vel_z;
                entity.vel_z -= GRAVITY;
                if entity.z_subpx <= 0 {
                    entity.z_subpx = 0;
                    entity.vel_z = 0;
                    entity.state = 0;
                    let r = u32::from(sim_rand_byte(ctx));
                    entity.custom[0] = 22 + (r % 28) as i32;
                }
            }
        }
    }
}
