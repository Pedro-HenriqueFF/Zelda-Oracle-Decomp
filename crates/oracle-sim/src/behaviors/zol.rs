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
    cardinal_toward_link, facing_from_u32, facing_unit_vec, sim_rand_byte, step_knockback,
    try_move_ground, ENEMY_GEL,
};
use crate::entity::{
    DamageEvent, DamageSource, Entity, EntityBehavior, EntityKind, EntitySpawnRequest, SimContext,
    SimEvent,
};
use crate::WorldPos;

const ZOL_SPEED: i32 = 80;
const GREEN_ZOL_HOP_SPEED: i32 = 112;
const GEL_HOP_SPEED: i32 = 96;
const ZOL_SPLIT_STATE: u8 = 0x0A;
const ZOL_SPLIT_TICKS: i32 = 30;
const GRAVITY: i32 = 28;

pub struct ZolBehavior;

impl EntityBehavior for ZolBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        let r = u32::from(sim_rand_byte(ctx));
        entity.facing = facing_from_u32(r);
        entity.state = 0; // Pause
        entity.custom[0] = 20 + (r % 30) as i32;
    }

    fn on_damaged(&self, entity: &mut Entity, dmg: DamageEvent, _events: &mut Vec<SimEvent>) {
        if entity.invuln_timer > 0 || !entity.alive {
            return;
        }
        // Authentic Red Zol (`subid != 0`) split reaction (`0D:4A5A` S / `0E:4A3B` A).
        if entity.subid != 0
            && entity.state != ZOL_SPLIT_STATE
            && matches!(dmg.source, DamageSource::PlayerSword)
        {
            entity.state = ZOL_SPLIT_STATE;
            entity.custom[0] = ZOL_SPLIT_TICKS;
            entity.invuln_timer = ZOL_SPLIT_TICKS as u8;
            entity.knockback_timer = 0;
            entity.vel_x = 0;
            entity.vel_y = 0;
            return;
        }
        entity.apply_damage(dmg);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);

        // State 0x0A: Splitting shake -> spawn 2 Gels (`0x43`) and despawn.
        if entity.state == ZOL_SPLIT_STATE {
            entity.anim_frame = ((entity.timer / 3) & 1) as u8;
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

        match entity.state {
            // State 0: Idle wobble before hopping/sliding toward Link.
            0 => {
                entity.anim_frame = ((entity.timer / 16) & 1) as u8;
                entity.custom[0] -= 1;
                if entity.custom[0] <= 0 {
                    let r = u32::from(sim_rand_byte(ctx));
                    let dx = (ctx.link.pos.pixel_x() - entity.pos.pixel_x()).abs();
                    let dy = (ctx.link.pos.pixel_y() - entity.pos.pixel_y()).abs();
                    entity.facing = if dx <= 112 && dy <= 112 && (r & 3) != 0 {
                        cardinal_toward_link(entity, ctx)
                    } else {
                        facing_from_u32(r)
                    };
                    entity.state = 1;
                    if entity.subid != 0 {
                        entity.custom[0] = 28 + (r % 24) as i32;
                    } else {
                        // Green Zol (`subid == 0`) leaps with vertical arc.
                        entity.vel_z = 300;
                        entity.custom[0] = 32;
                    }
                }
            }
            // State 1: Slide / Hop.
            _ => {
                entity.anim_frame = ((entity.timer / 6) & 1) as u8;
                let (ux, uy) = facing_unit_vec(entity.facing);
                let speed = if entity.subid != 0 {
                    ZOL_SPEED
                } else {
                    GREEN_ZOL_HOP_SPEED
                };
                let _ = try_move_ground(entity, ux * speed, uy * speed, ctx);

                if entity.subid == 0 {
                    entity.z_subpx += entity.vel_z;
                    entity.vel_z -= GRAVITY;
                    if entity.z_subpx <= 0 {
                        entity.z_subpx = 0;
                        entity.vel_z = 0;
                        entity.state = 0;
                        let r = u32::from(sim_rand_byte(ctx));
                        entity.custom[0] = 28 + (r % 32) as i32;
                    }
                } else {
                    entity.custom[0] -= 1;
                    if entity.custom[0] <= 0 {
                        entity.state = 0;
                        let r = u32::from(sim_rand_byte(ctx));
                        entity.custom[0] = 24 + (r % 28) as i32;
                    }
                }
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
