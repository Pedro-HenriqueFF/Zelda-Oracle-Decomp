//! SM83-exact Gibdo (`0x12`, `0C:5021` S / `0D:5002` A).

use crate::behaviors::{ecom_apply_velocity_topdown, step_knockback};
use crate::entity::{Entity, EntityBehavior, SimContext, SimEvent};

fn init_gibdo(entity: &mut Entity) {
    // `0C:505D` (S) / `0D:503E` (A): `ld a, $14; jp $435e` (`ecom_setSpeedAndState8AndVisible`).
    entity.speed = 0x14;
    entity.state = 0x08;
}

pub struct GibdoBehavior;

impl EntityBehavior for GibdoBehavior {
    fn on_spawn(&self, entity: &mut Entity, _ctx: &SimContext<'_>) {
        init_gibdo(entity);
    }

    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        if step_knockback(entity, ctx) {
            return;
        }

        match entity.state {
            0x00 => init_gibdo(entity),
            // State 0x08 (`0C:506F` S / `0D:5050` A): choose random cardinal angle & walk timer.
            0x08 => {
                entity.state = 0x09;
                // `ld bc, $187f; call $434f` (`ecom_getRandomBits`)
                let (_, h, l) = ctx.next_random_ahl();
                entity.angle = h & 0x18;
                entity.counter1 = 0x40u8.wrapping_add(l & 0x7F);
                entity.timer = entity.timer.wrapping_add(1);
                entity.anim_frame = ((entity.timer / 8) & 1) as u8;
            }
            // State 0x09 (`0C:5084` S / `0D:5065` A): walk until `counter1 == 0` or wall collision.
            0x09 => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 || !ecom_apply_velocity_topdown(entity, ctx) {
                    entity.state = 0x08;
                }
                entity.timer = entity.timer.wrapping_add(1);
                entity.anim_frame = ((entity.timer / 8) & 1) as u8;
            }
            // State 0x0A (`0C:5091` S / `0D:5072` A): burning countdown before transforming to Stalfos.
            0x0A => {
                entity.counter1 = entity.counter1.wrapping_sub(1);
                if entity.counter1 == 0 {
                    entity.rom_id = crate::behaviors::ENEMY_STALFOS;
                    entity.subid = 0x02;
                    entity.state = 0x00;
                }
            }
            _ => {}
        }
    }
}
