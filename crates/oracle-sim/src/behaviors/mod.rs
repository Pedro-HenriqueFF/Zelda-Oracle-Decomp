//! SM83-grounded core enemy AI, projectiles, pickups, and particle behaviors for
//! both Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`).

pub mod keese;
pub mod moblin;
pub mod octorok;
pub mod pickups;
pub mod stalfos;
pub mod zol;

use oracle_rom::sprites::Facing;
use oracle_world::is_quadrant_solid;

use crate::entity::{BehaviorRegistry, Entity, EntityKind, SimContext};

// Canonical ROM IDs verified in Milestone M1 (`oracle-rom/src/metasprites.rs`).
pub const ENEMY_OCTOROK: u8 = 0x09;
pub const ENEMY_PIG_MOBLIN: u8 = 0x0B;
pub const ENEMY_ARROW_MOBLIN: u8 = 0x0C;
pub const ENEMY_ZOL: u8 = 0x12;
pub const ENEMY_STALFOS: u8 = 0x1B;
pub const ENEMY_MASKED_MOBLIN: u8 = 0x20;
pub const ENEMY_GEL: u8 = 0x31;
pub const ENEMY_KEESE: u8 = 0x32;

pub const PART_PICKUP: u8 = 0x01;
pub const PART_OCTOROK_ROCK: u8 = 0x18;
pub const PART_MOBLIN_ARROW: u8 = 0x1A;

pub const INTERACTION_BUSH_LEAVES: u8 = 0x00;
pub const INTERACTION_KILL_ENEMY_PUFF: u8 = 0x02;

/// Registers all core overworld enemy, projectile, pickup, and particle behaviors.
pub fn register_core_behaviors(registry: &mut BehaviorRegistry) {
    registry.register_shared(EntityKind::Enemy, ENEMY_OCTOROK, octorok::OctorokBehavior);
    registry.register_shared(
        EntityKind::Projectile,
        PART_OCTOROK_ROCK,
        octorok::OctorokRockBehavior,
    );

    registry.register_shared(
        EntityKind::Enemy,
        ENEMY_PIG_MOBLIN,
        moblin::PigMoblinBehavior,
    );
    registry.register_shared(
        EntityKind::Enemy,
        ENEMY_ARROW_MOBLIN,
        moblin::ArrowMoblinBehavior,
    );
    registry.register_shared(
        EntityKind::Enemy,
        ENEMY_MASKED_MOBLIN,
        moblin::ArrowMoblinBehavior,
    );
    registry.register_shared(
        EntityKind::Projectile,
        PART_MOBLIN_ARROW,
        moblin::MoblinArrowBehavior,
    );

    registry.register_shared(EntityKind::Enemy, ENEMY_ZOL, zol::ZolBehavior);
    registry.register_shared(EntityKind::Enemy, ENEMY_GEL, zol::GelBehavior);
    registry.register_shared(EntityKind::Enemy, ENEMY_KEESE, keese::KeeseBehavior);
    registry.register_shared(EntityKind::Enemy, ENEMY_STALFOS, stalfos::StalfosBehavior);

    registry.register_shared(EntityKind::Pickup, PART_PICKUP, pickups::PickupBehavior);
    registry.register_shared(
        EntityKind::Particle,
        INTERACTION_BUSH_LEAVES,
        pickups::ParticleBehavior,
    );
    registry.register_shared(
        EntityKind::Particle,
        INTERACTION_KILL_ENEMY_PUFF,
        pickups::ParticleBehavior,
    );
}

/// Deterministic per-entity PRNG step stored inside `entity.custom[3]` (zero external deps).
pub fn entity_rand_u32(entity: &mut Entity) -> u32 {
    let mut s = (entity.custom[3] as u32)
        .wrapping_add(0x9E37_79B9)
        ^ (entity.id.0.wrapping_mul(0x85EB_CA6B));
    if s == 0 {
        s = 0xA5A5_1235 ^ entity.id.0;
    }
    s ^= s >> 16;
    s = s.wrapping_mul(0x7FEB_352D);
    s ^= s >> 15;
    s = s.wrapping_mul(0x846C_A68B);
    s ^= s >> 16;
    entity.custom[3] = s as i32;
    s
}

/// Converts a 2-bit index (`0..=3`) into `Facing`.
pub const fn facing_from_u32(v: u32) -> Facing {
    match v & 3 {
        0 => Facing::Up,
        1 => Facing::Right,
        2 => Facing::Down,
        _ => Facing::Left,
    }
}

/// Unit `(dx, dy)` vector for a cardinal facing direction.
pub const fn facing_unit_vec(facing: Facing) -> (i32, i32) {
    match facing {
        Facing::Up => (0, -1),
        Facing::Right => (1, 0),
        Facing::Down => (0, 1),
        Facing::Left => (-1, 0),
    }
}

/// Returns the cardinal `Facing` from `entity` toward `Link`.
pub fn cardinal_toward_link(entity: &Entity, ctx: &SimContext<'_>) -> Facing {
    let dx = ctx.link.pos.pixel_x() - entity.pos.pixel_x();
    let dy = ctx.link.pos.pixel_y() - entity.pos.pixel_y();
    if dx.abs() >= dy.abs() {
        if dx < 0 {
            Facing::Left
        } else {
            Facing::Right
        }
    } else if dy < 0 {
        Facing::Up
    } else {
        Facing::Down
    }
}

/// Checks if a solid `$DB00` tile quadrant blocks a box centered at `(x_subpx, y_subpx)`.
pub fn collides_solid(
    x_subpx: i32,
    y_subpx: i32,
    half_w: i32,
    half_h: i32,
    ctx: &SimContext<'_>,
) -> bool {
    let cx = x_subpx >> 8;
    let cy = y_subpx >> 8;
    let hw = half_w.max(2);
    let hh = half_h.max(2);
    let samples = [
        (cx - hw, cy - hh),
        (cx + hw, cy - hh),
        (cx - hw, cy + hh),
        (cx + hw, cy + hh),
    ];
    for (sx, sy) in samples {
        let col = ctx.world.collision_at_world_px(sx, sy);
        if is_quadrant_solid(col, sx.rem_euclid(16), sy.rem_euclid(16)) {
            return true;
        }
    }
    false
}

/// Attempts to move a ground entity by `(dx_subpx, dy_subpx)` with collision checking.
/// Returns `true` if movement succeeded on the primary axis, `false` if blocked.
pub fn try_move_ground(
    entity: &mut Entity,
    dx_subpx: i32,
    dy_subpx: i32,
    ctx: &SimContext<'_>,
) -> bool {
    let hw = entity.hitbox.half_w.clamp(3, 6);
    let hh = entity.hitbox.half_h.clamp(3, 6);
    let mut moved = false;

    if dx_subpx != 0 {
        let nx = entity.pos.x_subpx + dx_subpx;
        if !collides_solid(nx, entity.pos.y_subpx, hw, hh, ctx) {
            entity.pos.x_subpx = nx;
            moved = true;
        }
    }
    if dy_subpx != 0 {
        let ny = entity.pos.y_subpx + dy_subpx;
        if !collides_solid(entity.pos.x_subpx, ny, hw, hh, ctx) {
            entity.pos.y_subpx = ny;
            moved = true;
        }
    }
    moved
}

/// Advances knockback motion if `entity.knockback_timer > 0`. Returns `true` while in knockback
/// (so AI pauses until knockback completes).
pub fn step_knockback(entity: &mut Entity, ctx: &SimContext<'_>) -> bool {
    if entity.knockback_timer == 0 {
        return false;
    }
    entity.knockback_timer -= 1;
    let _ = try_move_ground(entity, entity.vel_x, entity.vel_y, ctx);
    if entity.knockback_timer == 0 {
        entity.vel_x = 0;
        entity.vel_y = 0;
    }
    true
}
