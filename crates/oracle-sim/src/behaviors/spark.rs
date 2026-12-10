//! SM83-exact Spark (`0x13`, `0C:50A2` S / `0D:5083` A).

use oracle_world::is_quadrant_solid;

use crate::behaviors::{apply_cardinal_speed, step_knockback};
use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

/// `0C:51E3` (S) / `0D:51C4` (A): 4-byte wall probe table per cardinal angle (`0x00, 0x08, 0x10, 0x18`).
/// `(dy1, dx1, dy2_rel, dx2_rel)` where probe 1 = `(y + dy1, x + dx1)` and probe 2 = `(p1.y + dy2_rel, p1.x + dx2_rel)`.
const SPARK_WALL_PROBES: [(i8, i8, i8, i8); 4] = [
    (-9, -4, 0, 7),  // 0x00 Up:    (-9, -4), (-9, +3)
    (-4, 8, 7, 0),   // 0x08 Right: (-4, +8), (+3, +8)
    (8, -4, 0, 7),   // 0x10 Down:  (+8, -4), (+8, +3)
    (-4, -9, 7, 0),  // 0x18 Left:  (-4, -9), (+3, -9)
];

/// `00:14F0` (S) / `00:1502` (A): `checkTileCollisionAt_disallowHoles` for world pixel `(wx, wy)`.
#[inline]
fn spark_point_solid(ctx: &SimContext<'_>, wx: i32, wy: i32) -> bool {
    let col = ctx.world.collision_at_world_px(wx, wy);
    is_quadrant_solid(col, wx.rem_euclid(16), wy.rem_euclid(16))
}

/// `0C:51BF` (S) / `0D:51A0` (A): probes two points along `angle & 0x18` via `00:14F0`/`00:1502`.
fn spark_check_wall(entity: &Entity, ctx: &SimContext<'_>, angle: u8) -> bool {
    let idx = ((angle & 0x18) >> 3) as usize;
    let (dy1, dx1, dy2, dx2) = SPARK_WALL_PROBES[idx];
    let ey = entity.pos.pixel_y();
    let ex = entity.pos.pixel_x();
    let y1 = ey + dy1 as i32;
    let x1 = ex + dx1 as i32;
    if spark_point_solid(ctx, x1, y1) {
        return true;
    }
    spark_point_solid(ctx, x1 + dx2 as i32, y1 + dy2 as i32)
}

/// `0C:5197` (S) / `0D:5178` (A): selects initial wall-following angle based on adjacent wall.
fn spark_init_angle(entity: &Entity, ctx: &SimContext<'_>) -> u8 {
    if spark_check_wall(entity, ctx, 0x00) {
        0x08
    } else if spark_check_wall(entity, ctx, 0x08) {
        0x10
    } else if spark_check_wall(entity, ctx, 0x10) {
        0x18
    } else {
        0x00
    }
}

/// `0C:51AC` (S) / `0D:518D` (A): returns true when aligned to an 8-pixel grid along movement axis.
#[inline]
fn spark_aligned_8px(entity: &Entity) -> bool {
    if (entity.angle & 0x08) == 0 {
        (entity.pos.pixel_y() & 0x07) == 0
    } else {
        (entity.pos.pixel_x() & 0x07) == 0
    }
}

/// `0C:516A` (S) / `0D:514B` (A): left-hand wall-following turn decision.
fn spark_update_angle(entity: &mut Entity, ctx: &SimContext<'_>) {
    let left_angle = entity.angle.wrapping_sub(0x08) & 0x18;
    if !spark_check_wall(entity, ctx, left_angle) {
        if spark_aligned_8px(entity) {
            entity.angle = left_angle;
        }
    } else if spark_check_wall(entity, ctx, entity.angle) {
        entity.angle = entity.angle.wrapping_add(0x08) & 0x18;
    }
}

fn init_spark(entity: &mut Entity, ctx: &SimContext<'_>) {
    // `0C:50D9` (S) / `0D:50BA` (A): `angle = spark_init_angle`, `speed = $28`, `state = 0x08`.
    entity.angle = spark_init_angle(entity, ctx);
    entity.speed = 0x28;
    entity.state = 0x08;
}

pub struct SparkBehavior;

impl EntityBehavior for SparkBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        init_spark(entity, ctx);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            0x00 => init_spark(entity, ctx),
            // State 0x08 (`0C:50E8` S / `0D:50C9` A): wall-hug + `objectApplySpeed` (`$28`).
            0x08 => {
                spark_update_angle(entity, ctx);
                apply_cardinal_speed(entity);
                entity.timer = entity.timer.wrapping_add(1);
                entity.anim_frame = ((entity.timer / 4) & 1) as u8;
            }
            _ => {}
        }
    }
}
