//! SM83-exact Stalfos (`0x31`, `0D:45E4` S / `0E:45C5` A).

use crate::behaviors::{
    apply_speed_32dir, ecom_bounce_off_walls_and_holes, object_get_angle_toward_point,
    step_knockback,
};
use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

fn stalfos_angle_toward_link(entity: &Entity, ctx: &SimContext<'_>) -> u8 {
    let (rw, rh) = ctx.room_size_px;
    let ox = i32::from(entity.home_room.col) * rw;
    let oy = i32::from(entity.home_room.row) * rh;
    let src_x = (entity.pos.pixel_x() - ox) as u8;
    let src_y = (entity.pos.pixel_y() - oy) as u8;
    let dst_x = (ctx.link.pos.pixel_x() - ox) as u8;
    let dst_y = (ctx.link.pos.pixel_y() - oy) as u8;
    object_get_angle_toward_point(src_y, src_x, dst_y, dst_x)
}

fn stalfos_manhattan_within(entity: &Entity, ctx: &SimContext<'_>, dist: i32) -> bool {
    let dx = (ctx.link.pos.pixel_x() - entity.pos.pixel_x()).abs();
    let dy = (ctx.link.pos.pixel_y() - entity.pos.pixel_y()).abs();
    dx + dy <= dist
}

/// `0D:46CA` (S) / `0E:46AB` (A): enters walking State `0x09` with random duration & angle.
fn stalfos_enter_walk(entity: &mut Entity, ctx: &SimContext<'_>) {
    let (a, h, l) = ctx.next_random_ahl();
    entity.state = 0x09;
    entity.speed = 0x14;
    entity.counter1 = 0x20u8.wrapping_add(a & 0x30);
    entity.angle = if (l & 0x0F) == 1 {
        stalfos_angle_toward_link(entity, ctx)
    } else {
        h & 0x1F
    };
}

fn init_stalfos(entity: &mut Entity) {
    entity.state = 0x08;
}

pub struct StalfosBehavior;

impl EntityBehavior for StalfosBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        init_stalfos(entity);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        // `0D:4718` (S) / `0E:46F9` (A): reactive dodge-jump when `subid != 0` and Link swings sword nearby.
        if entity.subid != 0
            && entity.state >= 0x08
            && entity.state < 0x0A
            && ctx.link.sword_timer > 0
            && stalfos_manhattan_within(entity, ctx, 0x2C)
        {
            entity.state = 0x0A;
        }

        match entity.state {
            0x00 => init_stalfos(entity),
            // State 0x08 (`0D:462F` S / `0E:4610` A): choose next walk or bone-throw (`subid == 2`).
            0x08 => {
                let _r = ctx.next_random_byte();
                stalfos_enter_walk(entity, ctx);
            }
            // State 0x09 (`0D:4648` S / `0E:4629` A): walk and bounce off walls/holes.
            0x09 => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 {
                    entity.state = 0x08;
                }
                ecom_bounce_off_walls_and_holes(entity, ctx);
                apply_speed_32dir(entity, ctx);
            }
            // State 0x0A (`0D:465D` S / `0E:463E` A): launch dodge-jump away from Link.
            0x0A => {
                entity.vel_z = 512; // -$0200 upward
                entity.state = 0x0B;
                entity.contact_damage = 0;
                entity.speed = 0x32;
                entity.angle = stalfos_angle_toward_link(entity, ctx).wrapping_add(0x10) & 0x1F;
                events.push(SimEvent::PlaySfx(0x8F));
            }
            // State 0x0B (`0D:4673` S / `0E:4654` A): airborne dodge leap (`g = 0x20`).
            0x0B => {
                entity.z_subpx += entity.vel_z;
                entity.vel_z -= 0x20;
                if entity.z_subpx > 0 {
                    apply_speed_32dir(entity, ctx);
                } else {
                    entity.z_subpx = 0;
                    entity.vel_z = 0;
                    entity.state = 0x08;
                    entity.contact_damage = ctx
                        .data
                        .enemy_stats(entity.rom_id, entity.subid)
                        .map_or(2, |s| s.contact_damage_quarter_hearts);
                }
            }
            _ => {}
        }
    }
}
