//! SM83-exact Keese (`0x32`, `0D:473B` S / `0E:471C` A).

use crate::behaviors::{apply_speed_32dir, ecom_bounce_off_screen_boundary, step_knockback};
use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

/// `0D:4860` (S) / `0E:4841` (A): deceleration speed table during State `0x0A` landing.
const KEESE_DECEL_SPEEDS: [u8; 8] = [0x1E, 0x14, 0x0A, 0x0A, 0x05, 0x05, 0x05, 0x05];

fn init_keese(entity: &mut Entity) {
    entity.state = 0x08;
    if entity.subid == 0 {
        entity.counter1 = 0x20;
    }
}

pub struct KeeseBehavior;

impl EntityBehavior for KeeseBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        init_keese(entity);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            0x00 => init_keese(entity),
            // State 0x08 (`0D:4778` S / `0E:4759` A): perched; wait until `counter1 == 0`, then launch.
            0x08 => {
                entity.anim_frame = 0;
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 != 0 {
                    return;
                }
                let (_, h, l) = ctx.next_random_ahl();
                entity.state = 0x09;
                entity.angle = h & 0x1F;
                entity.speed = 0x1E;
                entity.counter1 = 0xC0u8.wrapping_add(l & 0x3F);
            }
            // State 0x09 (`0D:4799` S / `0E:477A` A): curved 32-dir flight, bouncing off room bounds.
            0x09 => {
                entity.timer = entity.timer.wrapping_add(1);
                entity.anim_frame = ((entity.timer / 4) & 1) as u8;
                apply_speed_32dir(entity, ctx);
                ecom_bounce_off_screen_boundary(entity, ctx);
                if (ctx.frame_counter & 1) != 0 {
                    return;
                }
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 {
                    entity.state = 0x0A;
                    return;
                }
                let (_, h, l) = ctx.next_random_ahl();
                if (h & 0x0F) == 0 {
                    entity.angle = l & 0x1F;
                }
            }
            // State 0x0A (`0D:47BF` S / `0E:47A0` A): slow down and return to perched State `0x08`.
            0x0A => {
                entity.timer = entity.timer.wrapping_add(1);
                entity.anim_frame = ((entity.timer / 4) & 1) as u8;
                if entity.counter1 < 0x68 {
                    apply_speed_32dir(entity, ctx);
                    ecom_bounce_off_screen_boundary(entity, ctx);
                }
                if (entity.counter1 & 0x0F) == 0 {
                    let idx = usize::from((entity.counter1 >> 4) & 0x07);
                    entity.speed = KEESE_DECEL_SPEEDS[idx];
                }
                entity.counter1 = entity.counter1.wrapping_add(1);
                if entity.counter1 == 0x7F {
                    entity.state = 0x08;
                    entity.counter1 = (ctx.next_random_byte() & 0x7F).wrapping_add(0x20);
                }
            }
            _ => {}
        }
    }
}
