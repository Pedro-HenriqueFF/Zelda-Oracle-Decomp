//! Stalfos (`0x31`, Bank `0D:45E4` S / `0E:45C5` A) skeleton warrior behavior.
//!
//! SM83 verified details (`0D:465D..4718` S):
//! - Patrols in 4 cardinal directions (`~96` subpx/tick).
//! - When Link begins a sword swing nearby, leaps backward/away in a jump arc (`z_subpx`,
//!   `vel_z = 384`, gravity `32`) to dodge the blade!

use crate::behaviors::{
    facing_from_u32, facing_unit_vec, sim_rand_byte, step_knockback, try_move_ground,
};
use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

const STALFOS_WALK_SPEED: i32 = 96;
const STALFOS_JUMP_SPEED: i32 = 192;
const STALFOS_JUMP_VZ: i32 = 384;
const STALFOS_GRAVITY: i32 = 32;

pub struct StalfosBehavior;

impl EntityBehavior for StalfosBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        let r = u32::from(sim_rand_byte(ctx));
        entity.facing = facing_from_u32(r);
        entity.state = 0; // Patrol
        entity.custom[0] = 32 + (r % 44) as i32;
        entity.custom[1] = 0; // Jump cooldown
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);
        if entity.custom[1] > 0 {
            entity.custom[1] -= 1;
        }
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            // State 0: Cardinal patrol with reactive dodge-jump on nearby Link sword swing.
            0 => {
                entity.anim_frame = ((entity.timer / 8) & 1) as u8;

                // Reactive dodge-jump when Link swings sword within 48 px.
                if entity.custom[1] == 0 && ctx.link.sword_timer >= 12 {
                    let dx = entity.pos.pixel_x() - ctx.link.pos.pixel_x();
                    let dy = entity.pos.pixel_y() - ctx.link.pos.pixel_y();
                    if dx.abs() <= 48 && dy.abs() <= 48 {
                        let jump_vx = if dx == 0 {
                            0
                        } else if dx > 0 {
                            STALFOS_JUMP_SPEED
                        } else {
                            -STALFOS_JUMP_SPEED
                        };
                        let jump_vy = if dy == 0 {
                            0
                        } else if dy > 0 {
                            STALFOS_JUMP_SPEED
                        } else {
                            -STALFOS_JUMP_SPEED
                        };
                        entity.vel_x = jump_vx;
                        entity.vel_y = jump_vy;
                        entity.vel_z = STALFOS_JUMP_VZ;
                        entity.state = 1;
                        entity.custom[1] = 45;
                        return;
                    }
                }

                let (ux, uy) = facing_unit_vec(entity.facing);
                let moved =
                    try_move_ground(entity, ux * STALFOS_WALK_SPEED, uy * STALFOS_WALK_SPEED, ctx);
                entity.custom[0] -= 1;

                if !moved || entity.custom[0] <= 0 {
                    let r = u32::from(sim_rand_byte(ctx));
                    entity.facing = facing_from_u32((entity.facing.index() as u32) + 1 + (r % 3));
                    entity.custom[0] = 32 + (r % 48) as i32;
                }
            }
            // State 1: Airborne dodge leap.
            _ => {
                entity.anim_frame = 1;
                let _ = try_move_ground(entity, entity.vel_x, entity.vel_y, ctx);
                entity.z_subpx += entity.vel_z;
                entity.vel_z -= STALFOS_GRAVITY;
                if entity.z_subpx <= 0 {
                    entity.z_subpx = 0;
                    entity.vel_z = 0;
                    entity.vel_x = 0;
                    entity.vel_y = 0;
                    entity.state = 0;
                    let r = u32::from(sim_rand_byte(ctx));
                    entity.facing = facing_from_u32(r);
                    entity.custom[0] = 28 + (r % 36) as i32;
                }
            }
        }
    }
}
