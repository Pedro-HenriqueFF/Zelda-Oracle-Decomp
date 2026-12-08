//! Moblin family behaviors verified from Bank `0D:5586` S / `0E:5560` A (Sword/Pig Moblin `0x3D`)
//! and `0C:498A` S / `0D:496B` A (shared by Arrow Moblin `0x0C` and Masked Moblin `0x20`), plus
//! Moblin Arrow projectile (`Part 0x1A`).

use oracle_rom::objects::EnemySpawnFlags;
use oracle_rom::sprites::Facing;

use crate::behaviors::{
    apply_cardinal_speed, ecom_apply_velocity_topdown, ecom_cardinal_angle_toward_link,
    facing_from_u32, facing_unit_vec, is_quadrant_solid_for_projectile, sim_rand_byte,
    step_knockback, try_move_ground, PART_MOBLIN_ARROW,
};
use crate::entity::{
    Entity, EntityBehavior, EntityKind, EntitySpawnRequest, Hitbox, SimContext, SimEvent,
};
use crate::WorldPos;

const MOBLIN_WALK_SPEED: i32 = 80;
const PIG_MOBLIN_CHARGE_SPEED: i32 = 160;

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

/// `0C:4A79` (S) / `0D:4A5A` (A): resets `counter1 = 0x30 + (rand & 0x3F)`, `state = 0x08`,
/// and updates `facing` from `angle`.
fn arrow_moblin_set_walk_timer(entity: &mut Entity, ctx: &SimContext<'_>) {
    entity.counter1 = (ctx.next_random_byte() & 0x3F).wrapping_add(0x30);
    entity.state = 0x08;
    entity.facing = Facing::from_index(entity.angle >> 3);
}

fn init_arrow_moblin(entity: &mut Entity, ctx: &SimContext<'_>) {
    entity.vars_30_3f[15] |= 0x10;
    entity.speed = 0x14;
    entity.angle = ctx.next_random_byte() & 0x18;
    arrow_moblin_set_walk_timer(entity, ctx);
}

/// Arrow Moblin (`0x0C`, `0C:498A` S / `0D:496B` A) and Masked Moblin (`0x20`).
pub struct ArrowMoblinBehavior;

impl EntityBehavior for ArrowMoblinBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        init_arrow_moblin(entity, ctx);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            0x00 => {
                init_arrow_moblin(entity, ctx);
            }
            // State 0x08 (`0C:4A01` S / `0D:49E2` A): walk in cardinal direction.
            0x08 => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 || !ecom_apply_velocity_topdown(entity, ctx) {
                    entity.state = 0x09;
                    entity.counter1 = 0x08;
                } else {
                    entity.timer = entity.timer.wrapping_add(1);
                    entity.anim_frame = ((entity.timer / 8) & 1) as u8;
                }
            }
            // State 0x09 (`0C:4A15` S / `0D:49F6` A): pause 8 ticks, turn, and fire if aligned.
            0x09 => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 != 0 {
                    return;
                }
                entity.angle = ctx.next_random_byte() & 0x18;
                arrow_moblin_set_walk_timer(entity, ctx);
                entity.vars_30_3f[0] = entity.vars_30_3f[0].wrapping_add(1);
                if (entity.vars_30_3f[0] & 1) == 0 {
                    return;
                }
                let toward = ecom_cardinal_angle_toward_link(entity, ctx);
                if toward == entity.angle {
                    events.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                        kind: EntityKind::Projectile,
                        game: entity.game,
                        rom_id: PART_MOBLIN_ARROW,
                        subid: 0,
                        var03: 0,
                        home_room: entity.home_room,
                        pos: WorldPos::from_pixels(entity.pos.pixel_x(), entity.pos.pixel_y()),
                        facing: Facing::from_index(entity.angle >> 3),
                        flags: EnemySpawnFlags::default(),
                    }));
                }
            }
            _ => {}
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

/// `10:40FE` (S) / `11:40FE` (A): `[dy, dx, ry, rx]` per cardinal direction.
const ARROW_SPAWN_OFFSETS: [(i32, i32, i32, i32); 4] = [
    (-8, -5, 6, 3), // Up
    (2, 8, 3, 6),   // Right
    (8, 5, 6, 3),   // Down
    (2, -8, 3, 6),  // Left
];

pub struct MoblinArrowBehavior;

impl EntityBehavior for MoblinArrowBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        if entity.angle == 0xFF {
            entity.angle = (entity.facing.index() as u8) << 3;
        }
        if entity.contact_damage == 0 {
            entity.contact_damage = 2;
        }
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        match entity.state {
            // State 0 (`10:5141` S / `11:50DE` A): init speed `$50`, apply `10:40FE` offset & hitbox.
            0 => {
                entity.state = 1;
                entity.speed = 0x50;
                let dir = usize::from((entity.angle.wrapping_add(4) & 0x18) >> 3);
                let (dy, dx, ry, rx) = ARROW_SPAWN_OFFSETS[dir & 3];
                entity.pos.x_subpx += dx << 8;
                entity.pos.y_subpx += dy << 8;
                entity.hitbox = Hitbox::centered(rx, ry);
                entity.facing = Facing::from_index(entity.angle >> 3);
            }
            // State 1 (`10:515D` S / `11:50FA` A): fly at `2.0 px/t` until out of bounds or solid tile.
            1 => {
                let (rw, rh) = ctx.region.room_pixel_size();
                let ox = i32::from(entity.home_room.col) * rw;
                let oy = i32::from(entity.home_room.row) * rh;
                let lx = entity.pos.pixel_x() - ox;
                let ly = entity.pos.pixel_y() - oy;
                if lx < 0 || lx >= rw || ly < 0 || ly >= rh {
                    entity.alive = false;
                    return;
                }
                let px = entity.pos.pixel_x();
                let py = entity.pos.pixel_y();
                let col = ctx.world.collision_at_world_px(px, py);
                if is_quadrant_solid_for_projectile(col, px.rem_euclid(16), py.rem_euclid(16)) {
                    entity.state = 2;
                    entity.contact_damage = 0;
                    entity.vel_z = 224; // -$00E0 upward
                    entity.counter1 = 0x20;
                    entity.speed = 0x0A;
                    entity.angle ^= 0x10;
                    return;
                }
                apply_cardinal_speed(entity);
            }
            // State 2 (`10:40CF`): bounce back `0x20` ticks with gravity `$0E`, then despawn.
            _ => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 {
                    entity.alive = false;
                    return;
                }
                entity.z_subpx += entity.vel_z;
                entity.vel_z -= 0x0E;
                if entity.z_subpx < 0 {
                    entity.z_subpx = 0;
                }
                apply_cardinal_speed(entity);
            }
        }
    }
}
