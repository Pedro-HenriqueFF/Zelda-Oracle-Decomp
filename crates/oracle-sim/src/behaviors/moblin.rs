//! Moblin family behaviors verified from Bank `0D:5586` S / `0E:5560` A (Sword/Pig Moblin `0x3D`)
//! and `0C:498A` S / `0D:496B` A (shared by Arrow Moblin `0x0C` and Masked Moblin `0x20`), plus
//! Moblin Arrow projectile (`Part 0x1A`).

use oracle_rom::objects::EnemySpawnFlags;
use oracle_rom::sprites::Facing;

use crate::behaviors::{
    collides_solid, facing_from_u32, facing_unit_vec, sim_rand_byte, step_knockback,
    try_move_ground, ENEMY_MASKED_MOBLIN, PART_MOBLIN_ARROW,
};
use crate::entity::{Entity, EntityBehavior, EntityKind, EntitySpawnRequest, SimContext, SimEvent};
use crate::WorldPos;

const MOBLIN_WALK_SPEED: i32 = 80;
const MASKED_MOBLIN_SPEED: i32 = 120;
const PIG_MOBLIN_CHARGE_SPEED: i32 = 160;
const ARROW_SPEED: i32 = 448;
const ARROW_LIFETIME_TICKS: u16 = 160;

/// Checks if Link is roughly aligned along a cardinal axis within `max_dist` pixels.
fn aligned_facing_toward_link(entity: &Entity, ctx: &SimContext<'_>, max_dist: i32) -> Option<Facing> {
    let dx = ctx.link.pos.pixel_x() - entity.pos.pixel_x();
    let dy = ctx.link.pos.pixel_y() - entity.pos.pixel_y();
    if dx.abs() <= 14 && dy.abs() > 8 && dy.abs() <= max_dist {
        Some(if dy < 0 { Facing::Up } else { Facing::Down })
    } else if dy.abs() <= 14 && dx.abs() > 8 && dx.abs() <= max_dist {
        Some(if dx < 0 { Facing::Left } else { Facing::Right })
    } else {
        None
    }
}

/// Arrow Moblin (`0x0C`) and Masked Moblin (`0x20`) — patrol and fire arrows (`Part 0x1A`) when
/// aligned with Link or at patrol turn points.
pub struct ArrowMoblinBehavior;

impl EntityBehavior for ArrowMoblinBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        let r = u32::from(sim_rand_byte(ctx));
        entity.facing = facing_from_u32(r);
        entity.state = 0;
        entity.custom[0] = 40 + (r % 56) as i32;
        entity.custom[1] = 30; // Shoot cooldown
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);
        if entity.custom[1] > 0 {
            entity.custom[1] -= 1;
        }
        if step_knockback(entity, ctx) {
            return;
        }

        let speed = if entity.rom_id == ENEMY_MASKED_MOBLIN {
            MASKED_MOBLIN_SPEED
        } else {
            MOBLIN_WALK_SPEED
        };

        match entity.state {
            // State 0: Cardinal patrol.
            0 => {
                entity.anim_frame = ((entity.timer / 10) & 1) as u8;
                let (ux, uy) = facing_unit_vec(entity.facing);
                let moved = try_move_ground(entity, ux * speed, uy * speed, ctx);
                entity.custom[0] -= 1;

                if entity.custom[1] == 0 {
                    if let Some(dir) = aligned_facing_toward_link(entity, ctx, 112) {
                        entity.facing = dir;
                        entity.state = 1;
                        entity.custom[0] = 18;
                        return;
                    }
                }

                if !moved || entity.custom[0] <= 0 {
                    let r = u32::from(sim_rand_byte(ctx));
                    if !moved {
                        entity.facing = facing_from_u32((entity.facing.index() as u32) + 1 + (r % 3));
                        entity.custom[0] = 36 + (r % 48) as i32;
                    } else if entity.custom[1] == 0 && (r & 1) == 0 {
                        entity.state = 1;
                        entity.custom[0] = 16;
                    } else {
                        entity.facing = facing_from_u32(r >> 2);
                        entity.custom[0] = 40 + (r % 56) as i32;
                    }
                }
            }
            // State 1: Aim windup -> shoot arrow (`Part 0x1A`).
            1 => {
                entity.anim_frame = 0;
                entity.custom[0] -= 1;
                if entity.custom[0] <= 0 {
                    let (ux, uy) = facing_unit_vec(entity.facing);
                    let spawn_pos = WorldPos::from_pixels(
                        entity.pos.pixel_x() + ux * 8,
                        entity.pos.pixel_y() + uy * 8,
                    );
                    events.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                        kind: EntityKind::Projectile,
                        game: entity.game,
                        rom_id: PART_MOBLIN_ARROW,
                        subid: 0,
                        var03: 0,
                        home_room: entity.home_room,
                        pos: spawn_pos,
                        facing: entity.facing,
                        flags: EnemySpawnFlags::default(),
                    }));
                    entity.state = 2;
                    entity.custom[0] = 26;
                    entity.custom[1] = 60;
                }
            }
            // State 2: Recovery pause -> resume patrol.
            _ => {
                entity.anim_frame = 0;
                entity.custom[0] -= 1;
                if entity.custom[0] <= 0 {
                    let r = u32::from(sim_rand_byte(ctx));
                    entity.facing = facing_from_u32(r);
                    entity.state = 0;
                    entity.custom[0] = 40 + (r % 56) as i32;
                }
            }
        }
    }
}

/// Sword / Pig Moblin (`0x3D`): patrols (`state = 0`), spots Link (`state = 1`), and charges
/// (`state = 2`) at `SPEED_28`.
pub struct PigMoblinBehavior;

impl EntityBehavior for PigMoblinBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        let r = u32::from(sim_rand_byte(ctx));
        entity.facing = facing_from_u32(r);
        entity.state = 0;
        entity.custom[0] = 36 + (r % 48) as i32;
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            // State 0: Patrol.
            0 => {
                entity.anim_frame = ((entity.timer / 10) & 1) as u8;
                let (ux, uy) = facing_unit_vec(entity.facing);
                let moved = try_move_ground(entity, ux * MOBLIN_WALK_SPEED, uy * MOBLIN_WALK_SPEED, ctx);
                entity.custom[0] -= 1;

                if let Some(dir) = aligned_facing_toward_link(entity, ctx, 96) {
                    entity.facing = dir;
                    entity.state = 1;
                    entity.custom[0] = 12;
                    return;
                }

                if !moved || entity.custom[0] <= 0 {
                    let r = u32::from(sim_rand_byte(ctx));
                    entity.facing = facing_from_u32((entity.facing.index() as u32) + 1 + (r % 3));
                    entity.custom[0] = 36 + (r % 48) as i32;
                }
            }
            // State 1: Alert windup before charging.
            1 => {
                entity.anim_frame = ((entity.timer / 4) & 1) as u8;
                entity.custom[0] -= 1;
                if entity.custom[0] <= 0 {
                    entity.state = 2;
                    entity.custom[0] = 42;
                }
            }
            // State 2: Charge at Link.
            _ => {
                entity.anim_frame = ((entity.timer / 5) & 1) as u8;
                let (ux, uy) = facing_unit_vec(entity.facing);
                let moved = try_move_ground(
                    entity,
                    ux * PIG_MOBLIN_CHARGE_SPEED,
                    uy * PIG_MOBLIN_CHARGE_SPEED,
                    ctx,
                );
                entity.custom[0] -= 1;
                if !moved || entity.custom[0] <= 0 {
                    let r = u32::from(sim_rand_byte(ctx));
                    entity.facing = facing_from_u32(r);
                    entity.state = 0;
                    entity.custom[0] = 36 + (r % 44) as i32;
                }
            }
        }
    }
}

pub struct MoblinArrowBehavior;

impl EntityBehavior for MoblinArrowBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        let (ux, uy) = facing_unit_vec(entity.facing);
        entity.vel_x = ux * ARROW_SPEED;
        entity.vel_y = uy * ARROW_SPEED;
        entity.contact_damage = 2;
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);
        entity.anim_frame = 0;

        let nx = entity.pos.x_subpx + entity.vel_x;
        let ny = entity.pos.y_subpx + entity.vel_y;
        if collides_solid(nx, ny, 3, 3, ctx) || entity.timer >= ARROW_LIFETIME_TICKS {
            entity.alive = false;
            return;
        }
        entity.pos.x_subpx = nx;
        entity.pos.y_subpx = ny;
    }
}
