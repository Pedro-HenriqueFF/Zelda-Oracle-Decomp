//! SM83-exact Rope (`0x10`, `0C:4E2A` S / `0D:4E0B` A).

use oracle_rom::sprites::Facing;

use crate::behaviors::{
    ecom_apply_velocity_topdown, ecom_cardinal_angle_toward_link, object_check_centered_with_link,
    step_knockback,
};
use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

/// `0C:4FF6` (S) / `0D:4FD7` (A): updates horizontal facing/animation (`direction = 0` Left,
/// `direction = 1` Right); vertical angles (`0x00`/`0x10`) leave `direction` unchanged.
fn rope_update_anim_from_angle(entity: &mut Entity) {
    if (entity.angle & 0x0F) == 0 {
        return;
    }
    let dir = ((entity.angle & 0x10) >> 4) ^ 1;
    entity.facing = Facing::from_index(dir);
}

/// `0C:4FE6` (S) / `0D:4FC7` (A): picks random cardinal angle and walk timer `0x70 + (l & 0x70)`.
fn rope_pick_random_angle_and_timer(entity: &mut Entity, ctx: &SimContext<'_>) {
    let (_, h, l) = ctx.next_random_ahl();
    entity.angle = h & 0x18;
    entity.counter1 = (l & 0x70).wrapping_add(0x70);
    rope_update_anim_from_angle(entity);
}

fn init_rope(entity: &mut Entity) {
    // `0C:4E65` (S) / `0D:4E46` (A): `speed = $0F` (`96` subpx/t), `state = 0x08`, `var3f |= 0x10`.
    entity.speed = 0x0F;
    entity.state = 0x08;
    if entity.subid != 1 {
        entity.vars_30_3f[15] |= 0x10;
    }
}

pub struct RopeBehavior;

impl EntityBehavior for RopeBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        init_rope(entity);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            0x00 => init_rope(entity),
            // State 0x08 (`0C:4EC9` S / `0D:4EAA` A): enable collisions (`var30 |= 0x80`), enter `0x09` and run it.
            0x08 => {
                entity.state = 0x09;
                entity.vars_30_3f[0] |= 0x80;
                step_rope_patrol(entity, ctx);
            }
            // State 0x09 (`0C:4ED4` S / `0D:4EB5` A): patrol at `$0F`; charge if aligned with Link (`b = $0A`).
            0x09 => step_rope_patrol(entity, ctx),
            // State 0x0A (`0C:4EFC` S / `0D:4EDD` A): charge at `$32` until wall collision.
            0x0A => {
                if ecom_apply_velocity_topdown(entity, ctx) {
                    entity.timer = entity.timer.wrapping_add(1);
                    entity.anim_frame = ((entity.timer / 4) & 1) as u8;
                } else {
                    entity.state = 0x09;
                    entity.speed = 0x0F;
                    entity.counter2 = 0x40;
                    rope_pick_random_angle_and_timer(entity, ctx);
                }
            }
            _ => {}
        }
    }
}

fn step_rope_patrol(entity: &mut Entity, ctx: &SimContext<'_>) {
    if object_check_centered_with_link(entity, ctx, 0x0A) && entity.counter2 == 0 {
        entity.angle = ecom_cardinal_angle_toward_link(entity, ctx);
        entity.state = 0x0A;
        entity.speed = 0x32;
        rope_update_anim_from_angle(entity);
        return;
    }

    // `0C:4EEE` (S) / `0D:4ECF` (A): saturating `counter2--`, wrapping `counter1--`.
    entity.counter2 = entity.counter2.saturating_sub(1);
    entity.counter1 = entity.counter1.wrapping_sub(1);
    if entity.counter1 == 0 || !ecom_apply_velocity_topdown(entity, ctx) {
        rope_pick_random_angle_and_timer(entity, ctx);
    } else {
        entity.timer = entity.timer.wrapping_add(1);
        entity.anim_frame = ((entity.timer / 8) & 1) as u8;
    }
}
