//! SM83-grounded core enemy AI, projectiles, pickups, and particle behaviors for
//! both Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`).

pub mod baby_cucco;
pub mod gibdo;
pub mod keese;
pub mod leever;
pub mod lynel;
pub mod moblin;
pub mod octorok;
pub mod pickups;
pub mod rope;
pub mod spark;
pub mod stalfos;
pub mod tektite;
pub mod zol;

use oracle_rom::sprites::Facing;
use oracle_world::is_quadrant_solid;

use crate::entity::{BehaviorRegistry, Entity, EntityKind, SimContext};

// Canonical ROM IDs verified against Bank 3F (`enemyData`/`enemyStatTable`) and Bank 0C/0D/0E
// in both Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`).
// Note: `0x0B` = Leever, `0x12` = Gibdo, `0x1B` = Spiny Beetle, `0x1E` = Hardhat Beetle.
pub const ENEMY_OCTOROK: u8 = 0x09;
pub const ENEMY_LEEVER: u8 = 0x0B;
pub const ENEMY_ARROW_MOBLIN: u8 = 0x0C;
pub const ENEMY_LYNEL: u8 = 0x0D;
pub const ENEMY_ROPE: u8 = 0x10;
pub const ENEMY_GIBDO: u8 = 0x12;
pub const ENEMY_SPARK: u8 = 0x13;
pub const ENEMY_MASKED_MOBLIN: u8 = 0x20;
pub const ENEMY_TEKTITE: u8 = 0x30;
pub const ENEMY_STALFOS: u8 = 0x31;
pub const ENEMY_KEESE: u8 = 0x32;
pub const ENEMY_BABY_CUCCO: u8 = 0x33;
pub const ENEMY_ZOL: u8 = 0x34;
pub const ENEMY_PIG_MOBLIN: u8 = 0x3D; // Sword/Pig Moblin (0D:5586 S / 0E:5560 A)
pub const ENEMY_SWORD_MOBLIN: u8 = 0x3D;
pub const ENEMY_GEL: u8 = 0x43;

pub const PART_PICKUP: u8 = 0x01;
pub const PART_OCTOROK_ROCK: u8 = 0x18;
pub const PART_MOBLIN_ARROW: u8 = 0x1A;
pub const PART_LYNEL_BEAM: u8 = 0x1B;

pub const INTERACTION_BUSH_LEAVES: u8 = 0x00;
pub const INTERACTION_KILL_ENEMY_PUFF: u8 = 0x02;

/// Registers all core overworld enemy, projectile, pickup, and particle behaviors.
pub fn register_core_behaviors(registry: &mut BehaviorRegistry) {
    registry.register_shared(EntityKind::Enemy, ENEMY_OCTOROK, octorok::OctorokBehavior);
    registry.register_shared(EntityKind::Enemy, ENEMY_LYNEL, lynel::LynelBehavior);
    registry.register_shared(
        EntityKind::Projectile,
        PART_LYNEL_BEAM,
        lynel::LynelBeamBehavior,
    );
    registry.register_shared(EntityKind::Part, PART_LYNEL_BEAM, lynel::LynelBeamBehavior);
    registry.register_shared(EntityKind::Enemy, ENEMY_ROPE, rope::RopeBehavior);
    registry.register_shared(EntityKind::Enemy, ENEMY_GIBDO, gibdo::GibdoBehavior);
    registry.register_shared(EntityKind::Enemy, ENEMY_SPARK, spark::SparkBehavior);
    registry.register_shared(EntityKind::Enemy, ENEMY_LEEVER, leever::LeeverBehavior);
    registry.register_shared(
        EntityKind::Projectile,
        PART_OCTOROK_ROCK,
        octorok::OctorokRockBehavior,
    );
    registry.register_shared(
        EntityKind::Part,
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
    registry.register_shared(
        EntityKind::Part,
        PART_MOBLIN_ARROW,
        moblin::MoblinArrowBehavior,
    );

    registry.register_shared(EntityKind::Enemy, ENEMY_ZOL, zol::ZolBehavior);
    registry.register_shared(EntityKind::Enemy, ENEMY_GEL, zol::GelBehavior);
    registry.register_shared(EntityKind::Enemy, ENEMY_KEESE, keese::KeeseBehavior);
    registry.register_shared(
        EntityKind::Enemy,
        ENEMY_BABY_CUCCO,
        baby_cucco::BabyCuccoBehavior,
    );
    registry.register_shared(EntityKind::Enemy, ENEMY_TEKTITE, tektite::TektiteBehavior);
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

/// Advances the shared Bank `00` SM83 RNG (`$FF94/$FF95`) via `SimContext`.
#[inline]
pub fn sim_rand_byte(ctx: &SimContext<'_>) -> u8 {
    ctx.next_random_byte()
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

/// Exact Bank `00` `objectGetAngleTowardPoint` (`00:1E62..00:1F02`, table at `00:1EC3`).
/// Returns a 32-direction angle (`0x00..=0x1F`) from `(src_y, src_x)` toward `(dst_y, dst_x)`.
pub fn object_get_angle_toward_point(src_y: u8, src_x: u8, dst_y: u8, dst_x: u8) -> u8 {
    const ANGLE_TABLE: [u8; 64] = [
        0x18, 0x19, 0x1A, 0x1B, 0x1C, 0, 0, 0,
        0x00, 0x1F, 0x1E, 0x1D, 0x1C, 0, 0, 0,
        0x08, 0x07, 0x06, 0x05, 0x04, 0, 0, 0,
        0x00, 0x01, 0x02, 0x03, 0x04, 0, 0, 0,
        0x18, 0x17, 0x16, 0x15, 0x14, 0, 0, 0,
        0x10, 0x11, 0x12, 0x13, 0x14, 0, 0, 0,
        0x08, 0x09, 0x0A, 0x0B, 0x0C, 0, 0, 0,
        0x10, 0x0F, 0x0E, 0x0D, 0x0C, 0, 0, 0,
    ];

    let b = dst_y.wrapping_add(8);
    let c = dst_x.wrapping_add(8);
    let mut e = 0u8;

    let (mut dy, _) = src_y.wrapping_add(8).overflowing_sub(b);
    if src_y.wrapping_add(8) < b {
        dy = dy.wrapping_neg();
        e = 4;
    }

    let (mut dx, _) = src_x.wrapping_add(8).overflowing_sub(c);
    if src_x.wrapping_add(8) < c {
        dx = dx.wrapping_neg();
        e += 2;
    }

    let (major, minor) = if dx < dy {
        e += 1;
        (dy, dx)
    } else {
        (dx, dy)
    };

    let step = (major >> 3).wrapping_mul(2);
    let mut idx = 0u8;
    let mut acc = step;
    if acc < minor {
        idx += 1;
        acc = acc.wrapping_add(step);
        if acc < minor {
            idx += 1;
            acc = acc.wrapping_add(step);
            if acc < minor {
                idx += 1;
                acc = acc.wrapping_add(step);
                if acc < minor {
                    idx += 1;
                }
            }
        }
    }

    ANGLE_TABLE[usize::from(e) * 8 + usize::from(idx)]
}

/// Exact `00:1FAC` (S) / `00:1FEE` (A) `objectCheckCenteredWithLink` with `b = radius`.
/// Returns `true` if `|link_y - entity_y| <= radius` OR `|link_x - entity_x| <= radius` (u8 wrap).
pub fn object_check_centered_with_link(entity: &Entity, ctx: &SimContext<'_>, radius: u8) -> bool {
    let c = radius.wrapping_shl(1).wrapping_add(1);
    let (rw, rh) = ctx.room_size_px;
    let ox = i32::from(entity.home_room.col) * rw;
    let oy = i32::from(entity.home_room.row) * rh;
    let ey = (entity.pos.pixel_y() - oy) as u8;
    let ex = (entity.pos.pixel_x() - ox) as u8;
    let ly = (ctx.link.pos.pixel_y() - oy) as u8;
    let lx = (ctx.link.pos.pixel_x() - ox) as u8;
    if ly.wrapping_sub(ey).wrapping_add(radius) < c {
        return true;
    }
    lx.wrapping_sub(ex).wrapping_add(radius) < c
}

/// Exact `00:1F60` (S) / `00:1FA2` (A): returns `true` when Manhattan distance to Link
/// satisfies strict `<`: `|link_x - entity_x| + |link_y - entity_y| < dist` (`cp c; ret nc`).
#[inline]
pub fn object_manhattan_within(entity: &Entity, ctx: &SimContext<'_>, dist: i32) -> bool {
    let dx = (ctx.link.pos.pixel_x() - entity.pos.pixel_x()).abs();
    let dy = (ctx.link.pos.pixel_y() - entity.pos.pixel_y()).abs();
    dx + dy < dist
}

/// Exact `ecom_updateCardinalAngleTowardTarget` (`0C:43B4` S / `0D:43B4` A).
pub fn ecom_cardinal_angle_toward_link(entity: &Entity, ctx: &SimContext<'_>) -> u8 {
    let (rw, rh) = ctx.room_size_px;
    let ox = i32::from(entity.home_room.col) * rw;
    let oy = i32::from(entity.home_room.row) * rh;
    let src_x = (entity.pos.pixel_x() - ox) as u8;
    let src_y = (entity.pos.pixel_y() - oy) as u8;
    let dst_x = (ctx.link.pos.pixel_x() - ox) as u8;
    let dst_y = (ctx.link.pos.pixel_y() - oy) as u8;
    object_get_angle_toward_point(src_y, src_x, dst_y, dst_x).wrapping_add(4) & 0x18
}

/// Exact Bank `03` (`03:404B`) cardinal velocity in 8.8 subpixels/tick for `speed`.
pub const fn bank03_cardinal_speed_subpx(speed: u8) -> i32 {
    match speed {
        0x0A => 64,
        0x14 => 128,
        0x1E => 192,
        0x28 => 256,
        0x32 => 320,
        0x3C => 384,
        0x50 => 512,
        _ => (speed as i32 * 256) / 40,
    }
}

/// Applies `entity.speed` along cardinal `entity.angle & 0x18` (`00:1FDB` `objectApplySpeed`).
pub fn apply_cardinal_speed(entity: &mut Entity) {
    let s = bank03_cardinal_speed_subpx(entity.speed);
    match entity.angle & 0x18 {
        0x00 => entity.pos.y_subpx -= s,
        0x08 => entity.pos.x_subpx += s,
        0x10 => entity.pos.y_subpx += s,
        _ => entity.pos.x_subpx -= s,
    }
}

/// Exact Bank `03` (`03:404B`, `00:1FFF`) 32-direction `(dx, dy)` velocity in 8.8 subpixels/tick.
pub fn bank03_speed_vec(speed: u8, angle: u8) -> (i32, i32) {
    const Q_05: [i32; 9] = [32, 31, 29, 26, 22, 17, 12, 6, 0];
    const Q_0A: [i32; 9] = [64, 62, 59, 53, 45, 35, 24, 12, 0];
    const Q_14: [i32; 9] = [128, 125, 118, 106, 90, 71, 48, 24, 0];
    const Q_1E: [i32; 9] = [192, 188, 177, 159, 135, 106, 73, 37, 0];
    const Q_28: [i32; 9] = [256, 251, 236, 212, 181, 142, 97, 49, 0];
    const Q_32: [i32; 9] = [320, 313, 295, 266, 226, 177, 122, 62, 0];

    let q: &[i32; 9] = match speed {
        0x00 => return (0, 0),
        0x05 => &Q_05,
        0x0A => &Q_0A,
        0x14 => &Q_14,
        0x1E => &Q_1E,
        0x28 => &Q_28,
        0x32 => &Q_32,
        _ => {
            let s = bank03_cardinal_speed_subpx(speed);
            return match angle & 0x18 {
                0x00 => (0, -s),
                0x08 => (s, 0),
                0x10 => (0, s),
                _ => (-s, 0),
            };
        }
    };

    let eval_dy = |a: u8| -> i32 {
        let a = usize::from(a & 0x1F);
        if a <= 8 {
            -q[a]
        } else if a <= 16 {
            q[16 - a]
        } else if a <= 24 {
            q[a - 16]
        } else {
            -q[32 - a]
        }
    };

    let dy = eval_dy(angle);
    let dx = eval_dy(angle.wrapping_add(8));
    (dx, dy)
}

/// Applies `entity.speed` along 32-direction `entity.angle` (`00:1FDB` `objectApplySpeed`).
pub fn apply_speed_32dir(entity: &mut Entity, ctx: &SimContext<'_>) {
    let (dx, dy) = ctx.data.speed_vec_32dir(entity.speed, entity.angle);
    entity.pos.x_subpx += dx;
    entity.pos.y_subpx += dy;
}

/// Exact `ecom_bounceOffScreenBoundary` (`0D:42E5` S / `0E:42E5` A, tables `0D:431F`/`432F`).
pub fn ecom_bounce_off_screen_boundary(entity: &mut Entity, ctx: &SimContext<'_>) {
    ecom_bounce_with_mode(entity, ctx, false);
}

/// Exact `ecom_bounceOffWallsAndHoles` (`0D:42DE` S / `0E:42DE` A, tables `0D:431F`/`432F`).
pub fn ecom_bounce_off_walls_and_holes(entity: &mut Entity, ctx: &SimContext<'_>) {
    ecom_bounce_with_mode(entity, ctx, true);
}

fn ecom_bounce_with_mode(entity: &mut Entity, ctx: &SimContext<'_>, check_tiles: bool) {
    let (rw, rh) = ctx.room_size_px;
    let ox = i32::from(entity.home_room.col) * rw;
    let oy = i32::from(entity.home_room.row) * rh;
    let lx = entity.pos.pixel_x() - ox;
    let ly = entity.pos.pixel_y() - oy;

    // Exact `0C:4253` 8-direction probe index: cardinal angles (0,8,16,24) -> 0,2,4,6;
    // any non-cardinal angle snaps to the quadrant diagonal (1,3,5,7).
    let a = entity.angle & 0x1F;
    let dir8 = if (a & 0x07) == 0 {
        usize::from(a >> 2)
    } else {
        usize::from(((a >> 3) * 2) + 1)
    };
    let probes: [(i32, i32); 4] = match dir8 {
        0 => [(-5, -4), (4, -4), (0, 0), (0, 0)],
        1 => [(-5, -4), (4, -4), (6, -1), (6, 5)],
        2 => [(0, 0), (0, 0), (6, -1), (6, 5)],
        3 => [(-5, 7), (4, 7), (6, -1), (6, 5)],
        4 => [(-5, 7), (4, 7), (0, 0), (0, 0)],
        5 => [(-5, 7), (4, 7), (-7, -1), (-7, 5)],
        6 => [(0, 0), (0, 0), (-7, -1), (-7, 5)],
        _ => [(-5, -4), (4, -4), (-7, -1), (-7, 5)],
    };

    let mut walls = 0u8;
    for (dx, dy) in probes {
        let px = lx + dx;
        let py = ly + dy;
        let mut hit = px < 0 || px >= rw || py < 0 || py >= rh;
        if !hit && check_tiles {
            let wx = ox + px;
            let wy = oy + py;
            let col = ctx.world.collision_at_world_px(wx, wy);
            hit = is_quadrant_solid(col, wx.rem_euclid(16), wy.rem_euclid(16));
        }
        walls = (walls << 1) | u8::from(hit);
    }

    let mut c = 0u8;
    if (walls & 0x03) != 0 {
        c |= 1;
    }
    if (walls & 0x0C) != 0 {
        c |= 4;
    }
    if c == 0 {
        return;
    }
    if c == 5 {
        entity.angle = entity.angle.wrapping_add(0x10) & 0x1F;
    } else if (c & 1) != 0 {
        entity.angle = (0x20u8.wrapping_sub(entity.angle)) & 0x1F;
    } else {
        entity.angle = (0x10u8.wrapping_sub(entity.angle)) & 0x1F;
    }
}

/// Exact Bank `00` projectile/object tile collision (`00:14CA` + `00:14D6`), where `0x10`
/// (pits/water) is passable (`0x00`) and `0x0F` is solid.
pub const fn is_quadrant_solid_for_projectile(col: u8, local_x: i32, local_y: i32) -> bool {
    const PROJ_STRIP: [u8; 16] = [
        0x00, 0xC3, 0x03, 0xC0, 0x00, 0xC3, 0xC3, 0x00, 0x00, 0xC3, 0x03, 0xC0, 0xC0, 0xC1, 0xFF,
        0x00,
    ];
    if col < 0x10 {
        let bit = match (local_x >= 8, local_y >= 8) {
            (false, false) => 0x08,
            (true, false) => 0x04,
            (false, true) => 0x02,
            (true, true) => 0x01,
        };
        (col & bit) != 0
    } else {
        let idx = (col & 0x0F) as usize;
        let shift = if idx < 8 { local_x >> 1 } else { local_y >> 1 };
        let clamped = if shift < 0 { 0 } else if shift > 7 { 7 } else { shift as u32 };
        let mask = 0x80u8 >> clamped;
        (PROJ_STRIP[idx] & mask) != 0
    }
}

/// Exact Bank `0C` `ecom_applyVelocityForTopDownEnemyNoHoles` (`0C:414C..0C:42DE` S / `0D:414C` A).
/// Checks the 4 directional probes from `0C:429E`, updates position or applies `±0x60` subpixel
/// corner-nudge, and returns `true` if movement occurred (`$FF8D != 0`).
pub fn ecom_apply_velocity_topdown_no_holes(entity: &mut Entity, ctx: &SimContext<'_>) -> bool {
    let dir = (entity.angle & 0x18) >> 3;
    let probes: [(i32, i32); 4] = match dir {
        0 => [(-6, -9), (5, -9), (0, 0), (0, 0)], // Up
        1 => [(0, 0), (0, 0), (8, -6), (8, 5)],   // Right
        2 => [(-6, 8), (5, 8), (0, 0), (0, 0)],   // Down
        _ => [(0, 0), (0, 0), (-9, -6), (-9, 5)], // Left
    };
    ecom_apply_velocity_with_probes(entity, ctx, probes)
}

/// Exact Bank `0C` `ecom_applyVelocityForTopDownEnemy` (`0C:4156..0C:42DE` S / `0D:4156` A).
/// Uses the `0C:4253`/`0C:425E` 8-direction 4-probe table and `±0x60` corner-nudge; returns `true` if movement occurred.
pub fn ecom_apply_velocity_topdown(entity: &mut Entity, ctx: &SimContext<'_>) -> bool {
    let a = entity.angle & 0x1F;
    let dir8 = if (a & 0x07) == 0 {
        usize::from(a >> 2)
    } else {
        usize::from(((a >> 3) * 2) + 1)
    };
    let probes: [(i32, i32); 4] = match dir8 {
        0 => [(-5, -4), (4, -4), (0, 0), (0, 0)],
        1 => [(-5, -4), (4, -4), (6, -1), (6, 5)],
        2 => [(0, 0), (0, 0), (6, -1), (6, 5)],
        3 => [(-5, 7), (4, 7), (6, -1), (6, 5)],
        4 => [(-5, 7), (4, 7), (0, 0), (0, 0)],
        5 => [(-5, 7), (4, 7), (-7, -1), (-7, 5)],
        6 => [(0, 0), (0, 0), (-7, -1), (-7, 5)],
        _ => [(-5, -4), (4, -4), (-7, -1), (-7, 5)],
    };
    ecom_apply_velocity_with_probes(entity, ctx, probes)
}

fn ecom_apply_velocity_with_probes(
    entity: &mut Entity,
    ctx: &SimContext<'_>,
    probes: [(i32, i32); 4],
) -> bool {
    let cx = entity.pos.pixel_x();
    let cy = entity.pos.pixel_y();
    let mut walls = 0u8;
    for (dx, dy) in probes {
        let px = cx + dx;
        let py = cy + dy;
        let col = ctx.world.collision_at_world_px(px, py);
        let solid = is_quadrant_solid(col, px.rem_euclid(16), py.rem_euclid(16));
        walls = (walls << 1) | u8::from(solid);
    }

    let (vx, vy) = ctx.data.speed_vec_32dir(entity.speed, entity.angle);
    let min_sub: u8 = if entity.speed < 0x32 { 0x20 } else { 0x60 };
    let mut moved = false;

    // Vertical component (`walls & 0x0C`)
    let v_walls = walls & 0x0C;
    if v_walls == 0 {
        let old_int = entity.pos.y_subpx >> 8;
        entity.pos.y_subpx += vy;
        let new_int = entity.pos.y_subpx >> 8;
        let b = (vy & 0xFF) as u8;
        if new_int != old_int || b >= min_sub {
            moved = true;
        }
    } else if v_walls != 0x0C {
        let bit3 = (v_walls & 0x08) != 0;
        let nudge_x = if bit3 { 0x60 } else { -0x60 };
        let test_angle = if bit3 { entity.angle } else { entity.angle ^ 0x10 };
        if test_angle < 0x11 {
            entity.pos.x_subpx += nudge_x;
            if entity.speed < 0x32 {
                moved = true;
            }
        }
    }

    // Horizontal component (`walls & 0x03`)
    let h_walls = walls & 0x03;
    if h_walls == 0 {
        let old_int = entity.pos.x_subpx >> 8;
        entity.pos.x_subpx += vx;
        let new_int = entity.pos.x_subpx >> 8;
        let b = (vx & 0xFF) as u8;
        if new_int != old_int || b >= min_sub {
            moved = true;
        }
    } else if h_walls != 0x03 {
        let bit0 = (h_walls & 0x01) != 0;
        let nudge_y = if bit0 { -0x60 } else { 0x60 };
        let test_angle = if bit0 {
            entity.angle.wrapping_sub(0x10)
        } else {
            entity.angle
        };
        if test_angle.wrapping_add(8) & 0x1F < 0x11 {
            entity.pos.y_subpx += nudge_y;
            if entity.speed < 0x32 {
                moved = true;
            }
        }
    }

    moved
}
