//! Collectible `Part 0x01` pickups (Hearts, Fairies, Rupees, Bombs, Seeds) and transient
//! cut-bush leaf / enemy death poof particles (`Interaction 0x00`).

use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

const PICKUP_LIFETIME_TICKS: u16 = 360;
const PICKUP_COLLECT_GRACE_TICKS: u16 = 8;
const PICKUP_GRAVITY: i32 = 32;
/// Authentic 8 frames × 4 ticks = 32 ticks (`14:5b3f`: `04 00 00 | 04 02 00 | ... | 04 0e 00`).
const PARTICLE_LIFETIME_TICKS: u16 = 32;

/// Sound effect ID for collecting a heart/rupee pickup.
pub const PICKUP_COLLECT_SFX_ID: u8 = 0x55;

pub struct PickupBehavior;

impl EntityBehavior for PickupBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        if entity.subid == 0x00 {
            // Fairy (`Part 0x01, subid 0x00`): hovers & flutters above ground.
            entity.z_subpx = 10 << 8;
            entity.vel_z = 0;
            entity.custom[0] = ((entity.id.0.wrapping_mul(37)) & 7) as i32; // Flight direction 0..7
            entity.custom[1] = 28; // Ticks until next gentle turn
        } else {
            entity.vel_z = 320; // Authentic upward pop on spawn
            entity.z_subpx = 0;
            entity.custom[0] = 0; // Bounce counter
        }
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);

        if entity.subid == 0x00 {
            // Authentic GBC Fairy flight: rapid 2-frame wing flap, gentle vertical bobbing, and
            // smooth wandering drift across open air until caught or despawned.
            entity.anim_frame = ((entity.timer / 4) & 1) as u8;
            let phase = ((entity.timer / 3) % 12) as i32;
            let bob_px = if phase <= 6 { phase } else { 12 - phase };
            entity.z_subpx = (10 + bob_px) << 8;

            entity.custom[1] -= 1;
            if entity.custom[1] <= 0 {
                let hash = entity
                    .id
                    .0
                    .wrapping_mul(1103515245)
                    .wrapping_add(u32::from(entity.timer) * 12345);
                let turn = ((hash >> 16) % 3) as i32 - 1; // -1, 0, or +1 octant
                entity.custom[0] = (entity.custom[0] + turn).rem_euclid(8);
                entity.custom[1] = 24 + ((hash >> 8) % 28) as i32;
            }
            const DIRS: [(i32, i32); 8] = [
                (0, -112),
                (80, -80),
                (112, 0),
                (80, 80),
                (0, 112),
                (-80, 80),
                (-112, 0),
                (-80, -80),
            ];
            let (vx, vy) = DIRS[(entity.custom[0] as usize) & 7];
            let nx = entity.pos.x_subpx + vx;
            let ny = entity.pos.y_subpx + vy;
            if ctx.world.collision_at_world_px(nx >> 8, ny >> 8) == 0 {
                entity.pos.x_subpx = nx;
                entity.pos.y_subpx = ny;
            } else {
                // Reverse direction gently if bumping a wall.
                entity.custom[0] = (entity.custom[0] + 4) & 7;
            }
        } else {
            entity.anim_frame = ((entity.timer / 8) & 1) as u8;

            // Parabolic bounce physics on spawn (1 small rebound).
            if entity.z_subpx > 0 || entity.vel_z != 0 {
                entity.z_subpx += entity.vel_z;
                entity.vel_z -= PICKUP_GRAVITY;
                if entity.z_subpx <= 0 {
                    entity.z_subpx = 0;
                    if entity.custom[0] == 0 {
                        entity.custom[0] = 1;
                        entity.vel_z = 144;
                    } else {
                        entity.vel_z = 0;
                    }
                }
            }
        }

        // Check pickup collection against Link's body hitbox after brief pop-up grace.
        if entity.timer >= PICKUP_COLLECT_GRACE_TICKS
            && entity
                .hitbox
                .overlaps(entity.pos, ctx.link.body_hitbox(), ctx.link.pos)
        {
            if let Some(info) = ctx.data.pickup_info(entity.subid) {
                if info.heal_quarter_hearts > 0 {
                    events.push(SimEvent::HealLinkQuarterHearts(info.heal_quarter_hearts));
                }
                if info.rupee_value > 0 {
                    events.push(SimEvent::GiveLinkRupees(info.rupee_value));
                }
            }
            events.push(SimEvent::PlaySfx(PICKUP_COLLECT_SFX_ID));
            entity.alive = false;
            return;
        }

        if entity.timer >= PICKUP_LIFETIME_TICKS {
            entity.alive = false;
        }
    }
}

pub struct ParticleBehavior;

impl EntityBehavior for ParticleBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        // Outward leaf scatter is already baked into the 8-frame OAM piece offsets (`13:4b9b`).
        entity.vel_z = 0;
        entity.z_subpx = 0;
    }

    fn step(&self, entity: &mut Entity, _ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);
        entity.anim_frame = ((entity.timer - 1) / 4).min(7) as u8;

        if entity.timer >= PARTICLE_LIFETIME_TICKS {
            entity.alive = false;
        }
    }
}
