//! SM83-exact Lynel (`0x0D`, `0C:4A96` S / `0D:4A77` A) and Lynel Beam (`Part 0x1B`, `10:51AF` S / `11:514C` A).

use oracle_rom::objects::EnemySpawnFlags;
use oracle_rom::sprites::Facing;

use crate::behaviors::{
    apply_cardinal_speed, ecom_apply_velocity_topdown, ecom_cardinal_angle_toward_link,
    step_knockback, PART_LYNEL_BEAM,
};
use crate::entity::{
    Entity, EntityBehavior, EntityKind, EntitySpawnRequest, Hitbox, SimContext, SimEvent,
};
use crate::WorldPos;

/// `0C:4B05` (S) / `0D:4AE6` (A): per-subid RNG mask stored in `var30` (`$B0`).
const LYNEL_VAR30_MASKS: [u8; 3] = [0x07, 0x03, 0x01];

/// `10:40FE` (S) / `11:40FE` (A): `(dy, dx, ry, rx)` spawn offsets & hitboxes for cardinal projectiles.
const BEAM_SPAWN_OFFSETS: [(i32, i32, i32, i32); 4] = [
    (-8, -5, 6, 3), // Up
    (2, 8, 3, 6),   // Right
    (8, 5, 6, 3),   // Down
    (2, -8, 3, 6),  // Left
];

/// Exact `00:1FAC` (S) / `00:1FEE` (A) `objectCheckCenteredWithLink` with `b = radius`.
fn object_check_centered_with_link(entity: &Entity, ctx: &SimContext<'_>, radius: u8) -> bool {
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

/// `0C:4B80` (S) / `0D:4B61` (A): chooses next cardinal angle (aiming at Link with probability
/// `1 / (var30 + 1)`), and selects charge speed `$28` if centered & facing Link else `$14`.
fn lynel_choose_angle_and_speed(entity: &mut Entity, ctx: &SimContext<'_>) {
    // `0C:4BB0` (S) / `0D:4B91` (A)
    let mask = entity.vars_30_3f[0];
    if (ctx.next_random_byte() & mask) != 0 {
        entity.angle = ctx.next_random_byte() & 0x18;
    } else {
        entity.angle = ecom_cardinal_angle_toward_link(entity, ctx);
    }

    let charge = object_check_centered_with_link(entity, ctx, 0x0E)
        && ecom_cardinal_angle_toward_link(entity, ctx) == entity.angle;
    entity.speed = if charge { 0x28 } else { 0x14 };
    entity.facing = Facing::from_index(entity.angle >> 3);
}

fn init_lynel(entity: &mut Entity, ctx: &SimContext<'_>) {
    // `0C:4AD8` (S) / `0D:4AB9` (A)
    let mask = LYNEL_VAR30_MASKS
        .get(usize::from(entity.subid))
        .copied()
        .unwrap_or(0x07);
    entity.vars_30_3f[0] = mask;
    let c = ctx.next_random_byte() & 0x30;
    entity.vars_30_3f[15] |= 0x10;
    entity.state = 0x09;
    entity.counter1 = 0x30u8.wrapping_add(c);
    lynel_choose_angle_and_speed(entity, ctx);
}

pub struct LynelBehavior;

impl EntityBehavior for LynelBehavior {
    fn on_spawn(&self, entity: &mut Entity, ctx: &SimContext<'_>) {
        init_lynel(entity, ctx);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            0x00 => init_lynel(entity, ctx),
            // State 0x08 (`0C:4B26` S / `0D:4B07` A): decide whether to shoot (`0x0A`) or walk (`0x09`).
            0x08 => {
                let (_, h, l) = ctx.next_random_ahl();
                let b = h & entity.vars_30_3f[0];
                let c = l & 0x30;
                if b == 0 {
                    entity.state = 0x0A;
                    entity.counter1 = 0x08;
                    entity.angle = ecom_cardinal_angle_toward_link(entity, ctx);
                    entity.facing = Facing::from_index(entity.angle >> 3);
                } else {
                    entity.state = 0x09;
                    entity.counter1 = 0x30u8.wrapping_add(c);
                    lynel_choose_angle_and_speed(entity, ctx);
                }
            }
            // State 0x09 (`0C:4B4B` S / `0D:4B2C` A): walk/charge until `counter1 == 0` or blocked.
            0x09 => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 {
                    entity.state = 0x08;
                } else if !ecom_apply_velocity_topdown(entity, ctx) {
                    lynel_choose_angle_and_speed(entity, ctx);
                }
                entity.timer = entity.timer.wrapping_add(1);
                entity.anim_frame = ((entity.timer / 8) & 1) as u8;
            }
            // State 0x0A (`0C:4B58` S / `0D:4B39` A): 8-tick windup, then fire `Part 0x1B`.
            0x0A => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 != 0 {
                    entity.timer = entity.timer.wrapping_add(1);
                    entity.anim_frame = ((entity.timer / 8) & 1) as u8;
                    return;
                }
                events.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                    kind: EntityKind::Projectile,
                    game: entity.game,
                    rom_id: PART_LYNEL_BEAM,
                    subid: 0,
                    var03: 0,
                    home_room: entity.home_room,
                    pos: WorldPos::from_pixels(entity.pos.pixel_x(), entity.pos.pixel_y()),
                    facing: Facing::from_index(entity.angle >> 3),
                    flags: EnemySpawnFlags::default(),
                }));
                entity.counter1 = (ctx.next_random_byte() & 0x30).wrapping_add(0x30);
                entity.speed = 0x14;
                entity.state = 0x09;
                entity.timer = entity.timer.wrapping_add(1);
                entity.anim_frame = ((entity.timer / 8) & 1) as u8;
            }
            _ => {}
        }
    }
}

/// Lynel Beam projectile (`Part 0x1B`, `10:51AF` S / `11:514C` A).
pub struct LynelBeamBehavior;

impl EntityBehavior for LynelBeamBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        if entity.angle == 0xFF {
            entity.angle = (entity.facing.index() as u8) << 3;
        }
        if entity.contact_damage == 0 {
            entity.contact_damage = 4;
        }
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        match entity.state {
            // State 0 (`10:51D7` S / `11:5174` A): `speed = $78`, apply `10:40FE` offset & hitbox.
            0 => {
                entity.state = 1;
                entity.speed = 0x78;
                let dir = usize::from((entity.angle.wrapping_add(4) & 0x18) >> 3);
                let (dy, dx, ry, rx) = BEAM_SPAWN_OFFSETS[dir & 3];
                entity.pos.x_subpx += dx << 8;
                entity.pos.y_subpx += dy << 8;
                entity.hitbox = Hitbox::centered(rx, ry);
                entity.facing = Facing::from_index(entity.angle >> 3);
            }
            // State 1 (`10:51C1` S / `11:515E` A): `00:2142` camera-relative screen bounds, fly at `3.0 px/t`.
            _ => {
                let (rw, rh) = ctx.room_size_px;
                let ox = i32::from(entity.home_room.col) * rw;
                let oy = i32::from(entity.home_room.row) * rh;
                let lx = entity.pos.pixel_x() - ox;
                let ly = entity.pos.pixel_y() - oy;
                let link_lx = ctx.link.pos.pixel_x() - ox;
                let link_ly = ctx.link.pos.pixel_y() - oy;
                let cam_x = (link_lx - 80).clamp(0, (rw - 160).max(0));
                let cam_y = (link_ly - 64).clamp(0, (rh - 128).max(0));
                let in_y = ((ly - cam_y).wrapping_add(7) as u8) < 0x8F;
                let in_x = ((lx - cam_x).wrapping_add(7) as u8) < 0xAF;
                if !in_y || !in_x {
                    entity.alive = false;
                    return;
                }
                apply_cardinal_speed(entity);
                if (ctx.frame_counter & 3) == 0 {
                    entity.oam_flags ^= 0x07;
                }
            }
        }
    }
}
