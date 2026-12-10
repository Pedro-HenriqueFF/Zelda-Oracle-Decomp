//! SM83-exact Tektite (`0x30`, `0D:450F` S / `0E:44F0` A).

use crate::behaviors::{
    ecom_apply_velocity_topdown, ecom_bounce_off_screen_boundary, object_get_angle_toward_point,
    step_knockback,
};
use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

fn tektite_angle_toward_link(entity: &Entity, ctx: &SimContext<'_>) -> u8 {
    let (rw, rh) = ctx.room_size_px;
    let ox = i32::from(entity.home_room.col) * rw;
    let oy = i32::from(entity.home_room.row) * rh;
    let src_x = (entity.pos.pixel_x() - ox) as u8;
    let src_y = (entity.pos.pixel_y() - oy) as u8;
    let dst_x = (ctx.link.pos.pixel_x() - ox) as u8;
    let dst_y = (ctx.link.pos.pixel_y() - oy) as u8;
    object_get_angle_toward_point(src_y, src_x, dst_y, dst_x)
}

fn init_tektite(entity: &mut Entity, ctx: &SimContext<'_>) {
    // `0D:453B` (S) / `0E:451C` (A): `var31` = `$5A` (even subid) or `$2D` (odd subid),
    // `counter1 = (rand & 0x7F) + 1`, `speed = $32`, `state = 0x08`.
    entity.vars_30_3f[1] = if (entity.subid & 1) == 0 { 0x5A } else { 0x2D };
    entity.counter1 = (ctx.next_random_byte() & 0x7F).wrapping_add(1);
    entity.speed = 0x32;
    entity.state = 0x08;
}

pub struct TektiteBehavior;

impl EntityBehavior for TektiteBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        init_tektite(entity, ctx);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            0x00 => init_tektite(entity, ctx),
            // State 0x08 (`0D:456C` S / `0E:454D` A): idle on ground until `counter1 == 0`.
            0x08 => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 != 0 {
                    entity.timer = entity.timer.wrapping_add(1);
                    entity.anim_frame = ((entity.timer / 16) & 1) as u8;
                    return;
                }
                let r = ctx.next_random_byte() & 0x7F;
                entity.state = 0x09;
                entity.counter1 = r.wrapping_add(entity.vars_30_3f[1]);
                entity.counter2 = 0x18;
                entity.anim_frame = 1;
            }
            // State 0x09 (`0D:4589` S / `0E:456A` A): 24-tick crouch windup (`counter2`).
            0x09 => {
                entity.counter2 = entity.counter2.wrapping_sub(1);
                if entity.counter2 == 0 {
                    entity.state = 0x0A;
                    entity.anim_frame = 2;
                }
            }
            // State 0x0A (`0D:4594` S / `0E:4575` A): launch leap toward Link.
            0x0A => {
                entity.state = 0x0B;
                // `0D:45BA`/`0D:45BD` (S) / `0E:459B`/`0E:459E` (A):
                // 7/8 chance: `vel_z = +342` (`-$0156`), `gravity = 0x0E`
                // 1/8 chance: `vel_z = +384` (`-$0180`), `gravity = 0x0C`
                if (ctx.next_random_byte() & 0x07) != 0 {
                    entity.vel_z = 0x0156;
                    entity.vars_30_3f[0] = 0x0E;
                } else {
                    entity.vel_z = 0x0180;
                    entity.vars_30_3f[0] = 0x0C;
                }
                entity.angle = tektite_angle_toward_link(entity, ctx);
                events.push(SimEvent::PlaySfx(0x8F));
            }
            // State 0x0B (`0D:45C0` S / `0E:45A1` A): airborne arc with screen-boundary bounce.
            0x0B => {
                ecom_bounce_off_screen_boundary(entity, ctx);
                let gravity = i32::from(entity.vars_30_3f[0]);
                entity.z_subpx += entity.vel_z;
                entity.vel_z -= gravity;
                if entity.z_subpx > 0 {
                    let _ = ecom_apply_velocity_topdown(entity, ctx);
                } else {
                    entity.z_subpx = 0;
                    entity.vel_z = 0;
                    let r = ctx.next_random_byte() & 0x7F;
                    entity.counter1 = r.wrapping_add(entity.vars_30_3f[1]);
                    entity.state = 0x08;
                    entity.anim_frame = 0;
                }
            }
            _ => {}
        }
    }
}
