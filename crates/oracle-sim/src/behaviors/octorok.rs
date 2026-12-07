//! Octorok (`0x09`, Bank `0C:45AB`) and Octorok Rock projectile (`Part 0x18`).
//!
//! SM83 constants verified from `0C:45F7..4616`:
//! - Red Octorok (`subid & 1 == 0`): `SPEED_14` (`80` subpx/tick = `0.3125` px/tick).
//! - Blue Octorok (`subid & 1 == 1`): `SPEED_1E` (`120` subpx/tick = `0.46875` px/tick).
//! - Rock projectile (`Part 0x18`): linear `512` subpx/tick (`2.0` px/tick), 2 quarter-hearts damage.

use oracle_rom::objects::EnemySpawnFlags;

use crate::behaviors::{
    cardinal_toward_link, collides_solid, facing_from_u32, facing_unit_vec, sim_rand_byte,
    step_knockback, try_move_ground, PART_OCTOROK_ROCK,
};
use crate::entity::{Entity, EntityBehavior, EntityKind, EntitySpawnRequest, SimContext, SimEvent};
use crate::WorldPos;

const OCTOROK_RED_SPEED: i32 = 80;
const OCTOROK_BLUE_SPEED: i32 = 120;
const ROCK_SPEED: i32 = 512;
const ROCK_LIFETIME_TICKS: u16 = 150;

pub struct OctorokBehavior;

impl EntityBehavior for OctorokBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        let r = u32::from(sim_rand_byte(ctx));
        entity.facing = facing_from_u32(r);
        entity.state = 0; // Walk
        entity.custom[0] = 36 + (r % 48) as i32; // Walk timer
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);
        if step_knockback(entity, ctx) {
            return;
        }

        let speed = if (entity.subid & 1) == 0 {
            OCTOROK_RED_SPEED
        } else {
            OCTOROK_BLUE_SPEED
        };

        match entity.state {
            // State 0: Walk in current cardinal direction.
            0 => {
                entity.anim_frame = ((entity.timer / 10) & 1) as u8;
                let (ux, uy) = facing_unit_vec(entity.facing);
                let moved = try_move_ground(entity, ux * speed, uy * speed, ctx);
                entity.custom[0] -= 1;

                if !moved || entity.custom[0] <= 0 {
                    let r = u32::from(sim_rand_byte(ctx));
                    if !moved {
                        // Bounce off obstacle immediately into a new direction.
                        entity.facing = facing_from_u32((entity.facing.index() as u32) + 1 + (r % 3));
                        entity.custom[0] = 32 + (r % 44) as i32;
                        entity.custom[1] += 1;
                    } else if (r & 1) == 0 || entity.custom[1] >= 1 {
                        // Pause and aim to spit a rock (at most 2 patrol legs between shots).
                        entity.state = 1;
                        entity.custom[0] = 16;
                        entity.custom[1] = 0;
                    } else {
                        // Pick a fresh cardinal direction and keep patrolling.
                        entity.facing = facing_from_u32(r >> 2);
                        entity.custom[0] = 32 + (r % 56) as i32;
                        entity.custom[1] += 1;
                    }
                }
            }
            // State 1: Brief pause before firing rock (faces toward Link if nearby).
            1 => {
                entity.anim_frame = 0;
                entity.custom[0] -= 1;
                if entity.custom[0] == 10 {
                    let dx = (ctx.link.pos.pixel_x() - entity.pos.pixel_x()).abs();
                    let dy = (ctx.link.pos.pixel_y() - entity.pos.pixel_y()).abs();
                    if dx <= 128 && dy <= 128 {
                        entity.facing = cardinal_toward_link(entity, ctx);
                    }
                }
                if entity.custom[0] <= 0 {
                    let (ux, uy) = facing_unit_vec(entity.facing);
                    let spawn_pos = WorldPos::from_pixels(
                        entity.pos.pixel_x() + ux * 8,
                        entity.pos.pixel_y() + uy * 8,
                    );
                    events.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                        kind: EntityKind::Projectile,
                        game: entity.game,
                        rom_id: PART_OCTOROK_ROCK,
                        subid: 0,
                        var03: 0,
                        home_room: entity.home_room,
                        pos: spawn_pos,
                        facing: entity.facing,
                        flags: EnemySpawnFlags::default(),
                    }));
                    entity.state = 2;
                    entity.custom[0] = 24;
                }
            }
            // State 2: Post-shot cooldown before resuming patrol.
            _ => {
                entity.anim_frame = 0;
                entity.custom[0] -= 1;
                if entity.custom[0] <= 0 {
                    let r = u32::from(sim_rand_byte(ctx));
                    entity.facing = facing_from_u32(r);
                    entity.state = 0;
                    entity.custom[0] = 36 + (r % 54) as i32;
                }
            }
        }
    }
}

pub struct OctorokRockBehavior;

impl EntityBehavior for OctorokRockBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        let (ux, uy) = facing_unit_vec(entity.facing);
        entity.vel_x = ux * ROCK_SPEED;
        entity.vel_y = uy * ROCK_SPEED;
        entity.contact_damage = 2;
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);
        entity.anim_frame = ((entity.timer / 4) & 1) as u8;

        let nx = entity.pos.x_subpx + entity.vel_x;
        let ny = entity.pos.y_subpx + entity.vel_y;
        if collides_solid(nx, ny, 3, 3, ctx) || entity.timer >= ROCK_LIFETIME_TICKS {
            entity.alive = false;
            return;
        }
        entity.pos.x_subpx = nx;
        entity.pos.y_subpx = ny;
    }
}
