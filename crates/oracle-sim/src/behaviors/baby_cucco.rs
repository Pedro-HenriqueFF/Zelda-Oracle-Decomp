//! SM83-exact Baby Cucco (`0x33`, `0D:488D` S / `0E:486E` A).

use oracle_rom::sprites::Facing;

use crate::behaviors::{
    ecom_apply_velocity_topdown, object_get_angle_toward_point, step_knockback,
};
use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

fn baby_cucco_angle_toward_link(entity: &Entity, ctx: &SimContext<'_>) -> u8 {
    let (rw, rh) = ctx.room_size_px;
    let ox = i32::from(entity.home_room.col) * rw;
    let oy = i32::from(entity.home_room.row) * rh;
    let src_x = (entity.pos.pixel_x() - ox) as u8;
    let src_y = (entity.pos.pixel_y() - oy) as u8;
    let dst_x = (ctx.link.pos.pixel_x() - ox) as u8;
    let dst_y = (ctx.link.pos.pixel_y() - oy) as u8;
    object_get_angle_toward_point(src_y, src_x, dst_y, dst_x)
}

/// `0D:4939` (S) / `0E:491A` (A): horizontal facing from 32-dir `angle` (`< 0x10` -> `1`, else `0`).
#[inline]
fn baby_cucco_update_facing(entity: &mut Entity) {
    let dir = if entity.angle < 0x10 { 1 } else { 0 };
    entity.facing = Facing::from_index(dir);
}

/// `00:1F60` (S) / `00:1FA2` (A): returns true when `|lx - ex| + |ly - ey| < dist` (`cp c; ret nc`).
#[inline]
fn baby_cucco_manhattan_within(entity: &Entity, ctx: &SimContext<'_>, dist: i32) -> bool {
    let dx = (ctx.link.pos.pixel_x() - entity.pos.pixel_x()).abs();
    let dy = (ctx.link.pos.pixel_y() - entity.pos.pixel_y()).abs();
    dx + dy < dist
}

/// `00:1F04` (S) / `00:1F46` (A): `objectUpdateSpeedZ` with gravity `c = $12` (`18`).
#[inline]
fn baby_cucco_update_z(entity: &mut Entity, gravity: i32) -> bool {
    entity.z_subpx += entity.vel_z;
    entity.vel_z -= gravity;
    if entity.z_subpx <= 0 {
        entity.z_subpx = 0;
        entity.vel_z = 0;
        true
    } else {
        false
    }
}

fn init_baby_cucco(entity: &mut Entity) {
    // `0D:48A5` (S) / `0E:4886` (A): `ecom_setSpeedAndState8AndVisible(speed = $0A)`.
    entity.speed = 0x0A;
    entity.state = 0x08;
    entity.contact_damage = 0;
}

pub struct BabyCuccoBehavior;

impl EntityBehavior for BabyCuccoBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        init_baby_cucco(entity);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            0x00 => init_baby_cucco(entity),
            // State 0x08 (`0D:4904` S / `0E:48E5` A): follow Link at `$0A`; within `$10` px hop on `(rand & $3F) == 0`.
            0x08 => {
                entity.angle = baby_cucco_angle_toward_link(entity, ctx);
                baby_cucco_update_facing(entity);
                if baby_cucco_manhattan_within(entity, ctx, 0x10) {
                    if (ctx.next_random_byte() & 0x3F) == 0 {
                        entity.state = 0x09;
                        // `0D:4920` (S) / `0E:4901` (A): `speedZ = -$00C0` (`$FF40`).
                        entity.vel_z = 0x00C0;
                    }
                } else {
                    ecom_apply_velocity_topdown(entity, ctx);
                    entity.timer = entity.timer.wrapping_add(1);
                    entity.anim_frame = ((entity.timer / 8) & 1) as u8;
                }
            }
            // State 0x09 (`0D:492E` S / `0E:490F` A): hop arc (`g = $12`); return to `0x08` on land.
            0x09 => {
                if baby_cucco_update_z(entity, 0x12) {
                    entity.state = 0x08;
                } else {
                    entity.timer = entity.timer.wrapping_add(1);
                    entity.anim_frame = ((entity.timer / 8) & 1) as u8;
                }
            }
            _ => {}
        }
    }
}
