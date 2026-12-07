//! Keese (`0x32`, Bank `0D:473B`) flying bat behavior.
//!
//! SM83 verified details (`0D:4778..4797`):
//! - `state == 0`: perched/resting (selects rest animation `0`).
//! - `state == 1`: flying (`enemy_anim_index` selects flapping animation `1`), speed `SPEED_1E`
//!   (`120` subpx/tick), 32-direction curved flight for `192..=255` ticks (`0xC0 + (rng & 0x3F)`),
//!   ignoring ground tile collisions!

use crate::behaviors::{sim_rand_byte, step_knockback};
use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

/// 16-direction fixed-point unit vectors scaled by 128 (`128 == 1.0`).
const DIR16_TABLE: [(i32, i32); 16] = [
    (0, -128),
    (49, -118),
    (91, -91),
    (118, -49),
    (128, 0),
    (118, 49),
    (91, 91),
    (49, 118),
    (0, 128),
    (-49, 118),
    (-91, 91),
    (-118, 49),
    (-128, 0),
    (-118, -49),
    (-91, -91),
    (-49, -118),
];

const KEESE_FLY_SPEED: i32 = 120; // SPEED_1E

pub struct KeeseBehavior;

impl EntityBehavior for KeeseBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        let r = u32::from(sim_rand_byte(ctx));
        entity.state = 0; // Perched
        entity.custom[0] = 36 + (r % 54) as i32; // Rest timer
        entity.custom[1] = (r & 15) as i32; // Flight angle 0..15
        entity.custom[2] = if (r & 16) == 0 { 1 } else { -1 }; // Curve turn direction
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            // State 0: Perched & motionless until timer expires or Link nears.
            0 => {
                entity.anim_frame = 0;
                entity.custom[0] -= 1;
                let dx = (ctx.link.pos.pixel_x() - entity.pos.pixel_x()).abs();
                let dy = (ctx.link.pos.pixel_y() - entity.pos.pixel_y()).abs();
                if entity.custom[0] <= 0 || (dx <= 56 && dy <= 56 && entity.timer > 15) {
                    let r = u32::from(sim_rand_byte(ctx));
                    entity.state = 1;
                    entity.custom[0] = 192 + (r & 0x3F) as i32; // Authentic 0xC0 + (rand & 0x3F)
                    entity.custom[1] = (r & 15) as i32;
                    entity.custom[2] = if (r & 64) == 0 { 1 } else { -1 };
                }
            }
            // State 1: Curved flight ignoring ground tile collisions.
            _ => {
                entity.anim_frame = ((entity.timer / 4) & 1) as u8;
                entity.custom[0] -= 1;

                // Curve flight angle every 14 ticks.
                if entity.timer.is_multiple_of(14) {
                    let r = u32::from(sim_rand_byte(ctx));
                    if (r & 3) == 0 {
                        entity.custom[2] = -entity.custom[2];
                    }
                    entity.custom[1] = (entity.custom[1] + entity.custom[2]).rem_euclid(16);
                }

                // Gentle ramp-down during final 24 ticks before perching.
                let speed = if entity.custom[0] < 24 {
                    (KEESE_FLY_SPEED * entity.custom[0].max(0)) / 24
                } else {
                    KEESE_FLY_SPEED
                };

                let (ux, uy) = DIR16_TABLE[(entity.custom[1] as usize) & 15];
                let dx = (ux * speed) >> 7;
                let dy = (uy * speed) >> 7;

                // Keep flying Keese loosely tethered near its home room (2-room radius).
                let (rw, rh) = ctx.region.room_pixel_size();
                let home_cx = i32::from(entity.home_room.col) * rw + rw / 2;
                let home_cy = i32::from(entity.home_room.row) * rh + rh / 2;
                let next_x = entity.pos.x_subpx + dx;
                let next_y = entity.pos.y_subpx + dy;
                if ((next_x >> 8) - home_cx).abs() > rw + 32
                    || ((next_y >> 8) - home_cy).abs() > rh + 32
                {
                    entity.custom[1] = (entity.custom[1] + 8) & 15;
                } else {
                    entity.pos.x_subpx = next_x;
                    entity.pos.y_subpx = next_y;
                }

                if entity.custom[0] <= 0 {
                    let r = u32::from(sim_rand_byte(ctx));
                    entity.state = 0;
                    entity.custom[0] = 45 + (r % 60) as i32;
                }
            }
        }
    }
}
