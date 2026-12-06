//! Deterministic 60 Hz fixed-timestep gameplay simulation (headless-testable, zero GPU deps):
//! Link physics, quadrant tile collision with classic 2D Zelda corner-nudging, warp detection,
//! framed cave/house overlay sessions, multi-room `Entity` / `WorldSim` simulation, and the
//! day/night ambient clock.

pub mod behaviors;
pub mod entity;
pub mod tile_world;
pub mod world_sim;

pub use behaviors::register_core_behaviors;
pub use entity::{
    BehaviorRegistry, DamageEvent, DamageSource, Entity, EntityBehavior, EntityId, EntityKind,
    EntitySpawnRequest, Hitbox, SimContext, SimEvent,
};
pub use tile_world::{DefaultSimProvider, RomSimProvider, SimDataProvider, TileWorld};
pub use world_sim::{RoomObjectProvider, WorldSim};

use oracle_rom::sprites::Facing;
use oracle_rom::warps::{ResolvedWarp, WarpTrigger};
use oracle_world::{is_quadrant_solid_for_link, RoomCoord, WorldRegion};

/// Fixed simulation step matching original 60 Hz feel (with interpolated rendering at any refresh rate).
pub const FIXED_DT_SECS: f64 = 1.0 / 60.0;

/// Link's cardinal walk speed in subpixels per 60 Hz tick (`256` = 1.0 world px/tick = 60 px/sec).
pub const LINK_WALK_SPEED_SUBPX: i32 = 256;
/// Diagonal component (`256 / sqrt(2) ≈ 181` subpx/tick).
pub const LINK_DIAG_SPEED_SUBPX: i32 = 181;

/// Fixed-point world position in 24.8 subpixels (256 subpixels per world pixel, matching GBC feel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorldPos {
    pub x_subpx: i32,
    pub y_subpx: i32,
}

impl WorldPos {
    pub const fn from_pixels(x: i32, y: i32) -> Self {
        Self {
            x_subpx: x << 8,
            y_subpx: y << 8,
        }
    }

    pub fn from_pixels_f32(x: f32, y: f32) -> Self {
        Self {
            x_subpx: (x * 256.0).round() as i32,
            y_subpx: (y * 256.0).round() as i32,
        }
    }

    pub fn to_pixels_f32(self) -> (f32, f32) {
        (self.x_subpx as f32 / 256.0, self.y_subpx as f32 / 256.0)
    }

    pub const fn pixel_x(self) -> i32 {
        self.x_subpx >> 8
    }

    pub const fn pixel_y(self) -> i32 {
        self.y_subpx >> 8
    }
}

/// Abstract read-only world collision sampler so `oracle-sim` stays decoupled from ROM/GPU caches.
pub trait CollisionWorld {
    /// Returns the Capcom `$DB00` collision byte for the metatile at world pixel `(wx, wy)`.
    /// Returns `0x0F` (solid) if out of playable bounds.
    fn collision_at_world_px(&self, wx: i32, wy: i32) -> u8;
}

/// Abstract button/directional input sampled per 60 Hz tick.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlayerInput {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub action_a: bool,
    pub action_b: bool,
}

/// Playable Link runtime state.
#[derive(Debug, Clone)]
pub struct LinkState {
    pub pos: WorldPos,
    pub prev_pos: WorldPos,
    /// Vertical lift above ground in 8.8 subpixels (positive = airborne, e.g. cliff ledge hop).
    pub z_subpx: i32,
    pub facing: Facing,
    pub walk_timer: u32,
    pub moving: bool,
    pub sword_timer: u8,
    /// True while holding `action_b` (`X`/`K`) to raise the Wooden Shield.
    pub shield_active: bool,
    pub invuln_timer: u8,
    pub knockback_timer: u8,
    pub knockback_vx: i32,
    pub knockback_vy: i32,
    pub warp_cooldown: u8,
    /// Consecutive ticks pushing Down against a one-way `0x10` cliff ledge.
    pub ledge_push_timer: u8,
    /// Remaining ticks of an active 16-tick cliff-ledge hop (`0` = grounded).
    pub ledge_hop_timer: u8,
    pub ledge_hop_vx: i32,
    pub ledge_hop_vy: i32,
    /// Remaining ticks of a brief pit-fall animation before respawning at `last_safe_pos`.
    pub pit_fall_timer: u8,
    /// Remaining ticks of a 0-heart death/respawn pause (`0` = alive).
    pub death_timer: u8,
    /// Last verified dry walkable ground position for pit/hazard recovery.
    pub last_safe_pos: WorldPos,
    /// Safe spawn anchor for 0-heart respawn (updated on room spawn/warp).
    pub respawn_pos: WorldPos,
    pub hearts_quarter: u8,
    pub max_hearts_quarter: u8,
    pub rupees: u16,
    pub keys: u8,
}

impl LinkState {
    pub fn spawn_at(pos: WorldPos) -> Self {
        Self {
            pos,
            prev_pos: pos,
            z_subpx: 0,
            facing: Facing::Down,
            walk_timer: 0,
            moving: false,
            sword_timer: 0,
            shield_active: false,
            invuln_timer: 0,
            knockback_timer: 0,
            knockback_vx: 0,
            knockback_vy: 0,
            warp_cooldown: 20,
            ledge_push_timer: 0,
            ledge_hop_timer: 0,
            ledge_hop_vx: 0,
            ledge_hop_vy: 0,
            pit_fall_timer: 0,
            death_timer: 0,
            last_safe_pos: pos,
            respawn_pos: pos,
            hearts_quarter: 12,     // 3 full hearts
            max_hearts_quarter: 12, // 3 heart containers
            rupees: 0,
            keys: 0,
        }
    }

    /// Current vertical lift in floating-point pixels (for rendering Link airborne on ledge hops).
    #[inline]
    pub fn z_pixels(&self) -> f32 {
        (self.z_subpx as f32) / 256.0
    }

    /// Returns true if an incoming hit from `src_pos` approaches Link's raised Wooden Shield
    /// front hemisphere.
    pub fn is_blocked_by_shield(&self, src_pos: WorldPos) -> bool {
        if !self.shield_active || self.death_timer > 0 || self.pit_fall_timer > 0 {
            return false;
        }
        let dx = src_pos.pixel_x() - self.pos.pixel_x();
        let dy = src_pos.pixel_y() - self.pos.pixel_y();
        match self.facing {
            Facing::Up => dy <= 2 && dx.abs() <= dy.abs() + 4,
            Facing::Down => dy >= -2 && dx.abs() <= dy.abs() + 4,
            Facing::Left => dx <= 2 && dy.abs() <= dx.abs() + 4,
            Facing::Right => dx >= -2 && dy.abs() <= dx.abs() + 4,
        }
    }

    /// Interpolated world pixel position for smooth high-refresh-rate rendering (120/144/240 Hz).
    pub fn interpolated_pos(&self, alpha: f32) -> (f32, f32) {
        let (px0, py0) = self.prev_pos.to_pixels_f32();
        let (px1, py1) = self.pos.to_pixels_f32();
        (px0 + (px1 - px0) * alpha, py0 + (py1 - py0) * alpha)
    }

    /// Current 2-frame walk animation index (`0` or `1`).
    pub fn walk_frame(&self) -> usize {
        ((self.walk_timer / 8) & 1) as usize
    }

    /// Current room coordinate containing Link's feet center.
    pub fn current_room(&self, region: WorldRegion) -> RoomCoord {
        let (rw, rh) = region.room_pixel_size();
        let col = self.pos.pixel_x().div_euclid(rw).clamp(0, 15) as u8;
        let row = self.pos.pixel_y().div_euclid(rh).clamp(0, 15) as u8;
        RoomCoord::new(col, row)
    }

    /// Link's `(col, row)` metatile coordinate inside his current room.
    pub fn current_tile_in_room(&self, region: WorldRegion) -> (u8, u8) {
        let (rw, rh) = region.room_pixel_size();
        let lx = self.pos.pixel_x().rem_euclid(rw);
        let ly = self.pos.pixel_y().rem_euclid(rh);
        ((lx / 16) as u8, (ly / 16) as u8)
    }

    /// Link's 10x10 body hitbox used for enemy/projectile contact damage and pickup collection.
    pub const fn body_hitbox(&self) -> Hitbox {
        Hitbox {
            offset_x: 0,
            offset_y: 1,
            half_w: 5,
            half_h: 5,
        }
    }

    /// Maps `sword_timer` (`17` down to `1`, matching `06:5D1E`: `3 + 3 + 8 + 3` ticks) onto
    /// the active 3-phase sweep (`0` = windup, `1` = diagonal, `2` = full thrust).
    pub const fn sword_swing_phase(&self) -> Option<u8> {
        match self.sword_timer {
            15..=17 => Some(0),
            12..=14 => Some(1),
            4..=11 => Some(2),
            _ => None,
        }
    }

    /// Returns Link's active Wooden Sword hitbox during the swing window (`sword_timer` in `1..=17`),
    /// using the exact Bank `07` (`07:5E79` S / `07:60FA` A) per-phase `[ry, rx, dy, dx]` offsets.
    pub fn sword_hitbox(&self) -> Option<(WorldPos, Hitbox)> {
        if self.sword_timer == 0 {
            return None;
        }
        let phase = match self.sword_timer {
            15..=255 => 0,
            12..=14 => 1,
            4..=11 => 2,
            1..=3 => 3,
            0 => return None,
        };
        let (ry, rx, dy, dx) = match (self.facing, phase) {
            (Facing::Up, 0) => (9, 6, -2, 16),
            (Facing::Up, 1) => (7, 7, -11, 13),
            (Facing::Up, 2) => (9, 6, -17, -4),
            (Facing::Up, _) => (9, 6, -10, -4),
            (Facing::Right, 0) => (6, 9, -14, 0),
            (Facing::Right, 1) => (7, 7, -11, 13),
            (Facing::Right, 2) => (6, 9, 2, 19),
            (Facing::Right, _) => (4, 9, 2, 12),
            (Facing::Down, 0) => (9, 6, 0, -15),
            (Facing::Down, 1) => (7, 7, 17, -13),
            (Facing::Down, 2) => (9, 6, 21, 3),
            (Facing::Down, _) => (9, 6, 16, 3),
            (Facing::Left, 0) => (6, 9, -14, 0),
            (Facing::Left, 1) => (7, 7, -11, -13),
            (Facing::Left, 2) => (6, 9, 2, -19),
            (Facing::Left, _) => (6, 9, 2, -12),
        };
        let hb = Hitbox {
            offset_x: dx,
            offset_y: dy,
            half_w: rx,
            half_h: ry,
        };
        Some((self.pos, hb))
    }

    /// Applies damage & knockback to Link if he is not currently invulnerable or dying.
    pub fn apply_damage(&mut self, quarter_hearts: u8, knockback_vx: i32, knockback_vy: i32) {
        if self.invuln_timer > 0 || self.death_timer > 0 || self.pit_fall_timer > 0 {
            return;
        }
        self.hearts_quarter = self.hearts_quarter.saturating_sub(quarter_hearts);
        self.invuln_timer = 45;
        if self.hearts_quarter == 0 {
            self.death_timer = 45;
            self.sword_timer = 0;
            self.shield_active = false;
            self.knockback_timer = 0;
            self.knockback_vx = 0;
            self.knockback_vy = 0;
            return;
        }
        self.knockback_timer = 10;
        self.knockback_vx = knockback_vx;
        self.knockback_vy = knockback_vy;
    }

    /// Advances Link by one deterministic 60 Hz tick using collision-only queries.
    pub fn step(&mut self, input: PlayerInput, world: &impl CollisionWorld) {
        struct NoTileWorld<'a, W: CollisionWorld>(&'a W);
        impl<W: CollisionWorld> CollisionWorld for NoTileWorld<'_, W> {
            fn collision_at_world_px(&self, wx: i32, wy: i32) -> u8 {
                self.0.collision_at_world_px(wx, wy)
            }
        }
        impl<W: CollisionWorld> TileWorld for NoTileWorld<'_, W> {
            fn tile_at_world_px(&self, _wx: i32, _wy: i32) -> Option<(RoomCoord, u8, u8, u8)> {
                None
            }
        }
        self.step_with_tiles(input, &NoTileWorld(world));
    }

    /// Full 60 Hz Link physics step with quadrant collision, corner-nudging, deep-water shoreline
    /// blocking, pit-fall recovery, Wooden Shield raising, and 0-heart death/respawn.
    pub fn step_with_tiles(&mut self, input: PlayerInput, world: &impl TileWorld) {
        self.step_with_sim_data(input, world, &DefaultSimProvider);
    }

    /// Full 60 Hz Link physics step using live ROM cliff-ledge tables (`05:7C9A` S / `05:7D09` A)
    /// alongside exact SM83 `$DB00` Link collisions (`00:1517..00:1532`), pit-fall recovery,
    /// deep-water blocking, Wooden Shield guard, and 0-heart death/respawn.
    pub fn step_with_sim_data(
        &mut self,
        input: PlayerInput,
        world: &impl TileWorld,
        data: &dyn SimDataProvider,
    ) {
        self.prev_pos = self.pos;

        if self.warp_cooldown > 0 {
            self.warp_cooldown -= 1;
        }
        if self.invuln_timer > 0 {
            self.invuln_timer -= 1;
        }

        // 0-heart death & respawn cycle.
        if self.death_timer > 0 {
            self.death_timer -= 1;
            self.moving = false;
            self.shield_active = false;
            self.sword_timer = 0;
            if self.death_timer == 0 {
                self.hearts_quarter = self.max_hearts_quarter.max(12);
                self.pos = self.respawn_pos;
                self.prev_pos = self.respawn_pos;
                self.last_safe_pos = self.respawn_pos;
                self.z_subpx = 0;
                self.invuln_timer = 60;
                self.warp_cooldown = 24;
            }
            return;
        }
        if self.hearts_quarter == 0 {
            self.death_timer = 45;
            self.moving = false;
            self.shield_active = false;
            self.sword_timer = 0;
            return;
        }

        // Brief pit-fall recovery animation -> 1/2-heart penalty & snap back to last safe ground.
        if self.pit_fall_timer > 0 {
            self.pit_fall_timer -= 1;
            self.moving = false;
            self.shield_active = false;
            self.sword_timer = 0;
            if self.pit_fall_timer == 0 {
                self.pos = self.last_safe_pos;
                self.prev_pos = self.last_safe_pos;
                self.z_subpx = 0;
                self.hearts_quarter = self.hearts_quarter.saturating_sub(2);
                self.invuln_timer = 45;
                if self.hearts_quarter == 0 {
                    self.death_timer = 45;
                }
            }
            return;
        }

        // Active one-way cliff-ledge hop (16 ticks, parabolic Z arc).
        if self.ledge_hop_timer > 0 {
            self.ledge_hop_timer -= 1;
            self.pos.x_subpx += self.ledge_hop_vx;
            self.pos.y_subpx += self.ledge_hop_vy;
            let t = i32::from(16 - self.ledge_hop_timer);
            self.z_subpx = (t * (16 - t) * 40).max(0);
            self.moving = true;
            self.shield_active = false;
            if self.ledge_hop_timer == 0 {
                self.z_subpx = 0;
                self.ledge_push_timer = 0;
            }
            return;
        }

        if self.knockback_timer > 0 {
            self.knockback_timer -= 1;
            self.shield_active = false;
            let next_x = self.pos.x_subpx + self.knockback_vx;
            if !collides_link_world(next_x, self.pos.y_subpx, world) {
                self.pos.x_subpx = next_x;
            }
            let next_y = self.pos.y_subpx + self.knockback_vy;
            if !collides_link_world(self.pos.x_subpx, next_y, world) {
                self.pos.y_subpx = next_y;
            }
            if self.knockback_timer == 0 {
                self.knockback_vx = 0;
                self.knockback_vy = 0;
            }
            self.moving = false;
            return;
        }

        if self.sword_timer > 0 {
            self.sword_timer -= 1;
        } else if input.action_a {
            self.sword_timer = oracle_rom::sprites::WOODEN_SWORD_SWING_TICKS;
        }

        self.shield_active = input.action_b && self.sword_timer == 0;

        let mut dx: i32 = 0;
        let mut dy: i32 = 0;
        if input.left {
            dx -= 1;
        }
        if input.right {
            dx += 1;
        }
        if input.up {
            dy -= 1;
        }
        if input.down {
            dy += 1;
        }

        if self.sword_timer > 4 {
            // Brief classic stop while mid-swing.
            self.moving = false;
            return;
        }

        if dx == 0 && dy == 0 {
            self.moving = false;
            self.ledge_push_timer = 0;
            return;
        }

        self.moving = true;
        self.walk_timer = self.walk_timer.wrapping_add(1);

        // Update facing direction (preserve facing on diagonals if still pressing that axis).
        match (dx, dy) {
            (0, -1) => self.facing = Facing::Up,
            (0, 1) => self.facing = Facing::Down,
            (-1, 0) => self.facing = Facing::Left,
            (1, 0) => self.facing = Facing::Right,
            _ => {
                let keep = matches!(
                    (self.facing, dx, dy),
                    (Facing::Up, _, -1)
                        | (Facing::Down, _, 1)
                        | (Facing::Left, -1, _)
                        | (Facing::Right, 1, _)
                );
                if !keep {
                    self.facing = if dx < 0 { Facing::Left } else { Facing::Right };
                }
            }
        }

        let base_speed = if dx != 0 && dy != 0 {
            LINK_DIAG_SPEED_SUBPX
        } else {
            LINK_WALK_SPEED_SUBPX
        };
        let speed = if self.shield_active {
            (base_speed * 3) / 4
        } else {
            base_speed
        };

        // Move X axis with corner-nudge assist and ROM cliff-ledge hopping (`05:4717`).
        let mut pushed_ledge = false;
        if dx != 0 {
            let next_x = self.pos.x_subpx + dx * speed;
            if !collides_link_world(next_x, self.pos.y_subpx, world) {
                self.pos.x_subpx = next_x;
            } else if dy == 0 {
                let push_dir = if dx < 0 { Facing::Left } else { Facing::Right };
                if let Some((hop_vx, hop_vy)) = try_cliff_ledge_hop(self.pos, push_dir, world, data) {
                    pushed_ledge = true;
                    self.ledge_push_timer = self.ledge_push_timer.saturating_add(1);
                    if self.ledge_push_timer >= 6 {
                        self.ledge_hop_timer = 16;
                        self.ledge_hop_vx = hop_vx;
                        self.ledge_hop_vy = hop_vy;
                        self.ledge_push_timer = 0;
                    }
                }
                if !pushed_ledge {
                    let nudge = 160;
                    if !collides_link_world(next_x, self.pos.y_subpx - (5 << 8), world)
                        && !collides_link_world(self.pos.x_subpx, self.pos.y_subpx - nudge, world)
                    {
                        self.pos.y_subpx -= nudge;
                    } else if !collides_link_world(next_x, self.pos.y_subpx + (5 << 8), world)
                        && !collides_link_world(self.pos.x_subpx, self.pos.y_subpx + nudge, world)
                    {
                        self.pos.y_subpx += nudge;
                    }
                }
            }
        }

        // Move Y axis with corner-nudge assist and ROM cliff-ledge hopping (`05:4717`).
        if dy != 0 {
            let next_y = self.pos.y_subpx + dy * speed;
            if !collides_link_world(self.pos.x_subpx, next_y, world) {
                self.pos.y_subpx = next_y;
            } else if dx == 0 {
                let push_dir = if dy < 0 { Facing::Up } else { Facing::Down };
                if let Some((hop_vx, hop_vy)) = try_cliff_ledge_hop(self.pos, push_dir, world, data) {
                    pushed_ledge = true;
                    self.ledge_push_timer = self.ledge_push_timer.saturating_add(1);
                    if self.ledge_push_timer >= 6 {
                        self.ledge_hop_timer = 16;
                        self.ledge_hop_vx = hop_vx;
                        self.ledge_hop_vy = hop_vy;
                        self.ledge_push_timer = 0;
                    }
                }
                if !pushed_ledge {
                    let nudge = 160;
                    if !collides_link_world(self.pos.x_subpx - (5 << 8), next_y, world)
                        && !collides_link_world(self.pos.x_subpx - nudge, self.pos.y_subpx, world)
                    {
                        self.pos.x_subpx -= nudge;
                    } else if !collides_link_world(self.pos.x_subpx + (5 << 8), next_y, world)
                        && !collides_link_world(self.pos.x_subpx + nudge, self.pos.y_subpx, world)
                    {
                        self.pos.x_subpx += nudge;
                    }
                }
            }
        }
        if !pushed_ledge {
            self.ledge_push_timer = 0;
        }

        // Check pit hazard at Link's center feet (`05:6E51`: `0xF3` overworld, `0xF3..=0xF7`
        // caves/dungeons) and update `last_safe_pos`.
        let cx = self.pos.pixel_x();
        let cy = self.pos.pixel_y() + 2;
        let col_type = world.collision_type_at_world_px(cx, cy);
        if let Some((_, _, _, tid)) = world.tile_at_world_px(cx, cy) {
            if is_pit_tile(tid, col_type) {
                self.pit_fall_timer = 18;
            } else if !is_deep_water_tile(tid, world.collision_at_world_px(cx, cy))
                && world.collision_at_world_px(cx, cy) == 0x00
            {
                self.last_safe_pos = self.pos;
            }
        }
    }
}

/// Checks Capcom's SM83 `05:4717` / `05:4771` cliff-ledge jump probe against the ROM's Bank `05`
/// cliff-ledge table (`05:7C9A` S / `05:7D09` A) and computes the 16-tick hop velocity `(vx, vy)`
/// needed to land cleanly on open non-pit ground beyond the cliff wall (supporting both 1-tile and
/// 2-tile tall cliff faces such as `CF:03` over `54:0F`).
fn try_cliff_ledge_hop(
    pos: WorldPos,
    push_dir: Facing,
    world: &impl TileWorld,
    data: &dyn SimDataProvider,
) -> Option<(i32, i32)> {
    let cx = pos.pixel_x();
    let cy = pos.pixel_y();
    // Exact `05:4771` `(dx, dy)` probe offsets for Up, Right, Down, Left.
    let (pdx, pdy, step_x, step_y) = match push_dir {
        Facing::Up => (0, -6, 0, -1),
        Facing::Right => (4, 0, 1, 0),
        Facing::Down => (0, 8, 0, 1),
        Facing::Left => (-5, 0, -1, 0),
    };
    let px = cx + pdx;
    let py = cy + pdy;
    let col_type = world.collision_type_at_world_px(px, py);
    let (_, _, _, tid) = world.tile_at_world_px(px, py)?;
    if data.cliff_ledge_direction(col_type, tid) != Some(push_dir) {
        return None;
    }
    // Scan 24, 32, or 40 px ahead for the first open dry landing spot past the cliff wall.
    for dist_px in [26i32, 34, 42] {
        let land_x = pos.x_subpx + ((step_x * dist_px) << 8);
        let land_y = pos.y_subpx + ((step_y * dist_px) << 8);
        let lx = land_x >> 8;
        let ly = land_y >> 8;
        let lct = world.collision_type_at_world_px(lx, ly);
        let land_is_pit = world
            .tile_at_world_px(lx, ly)
            .is_some_and(|(_, _, _, lt)| is_pit_tile(lt, lct));
        if !land_is_pit && !collides_link_world(land_x, land_y, world) {
            return Some(((step_x * dist_px * 256) / 16, (step_y * dist_px * 256) / 16));
        }
    }
    None
}

/// Deep water / river / ocean tiles that block Link on foot (without Flippers/Mermaid Suit).
/// In both ROMs, river/lake/ocean tiles (`0xFA..=0xFF` with `col == 0x10`, or `0xFB..=0xFF`)
/// block walking on foot while pits (`0xF3..=0xF7` with `col == 0x10`) remain steppable so Link
/// can fall into them.
#[inline]
pub const fn is_deep_water_tile(tile_id: u8, col_byte: u8) -> bool {
    tile_id >= 0xFB || (col_byte == 0x10 && tile_id >= 0xFA)
}

/// Pit / bottomless hole tiles (`05:6E51`: `0xF3` on overworld `col_type == 0`, `0xF3..=0xF7` in
/// caves/dungeons `col_type >= 1`).
#[inline]
pub const fn is_pit_tile(tile_id: u8, collision_type: u8) -> bool {
    if collision_type >= 1 {
        matches!(tile_id, 0xF3..=0xF7)
    } else {
        tile_id == 0xF3
    }
}

/// Checks Link's compact 8x8 feet hitbox (`x-4..=x+3`, `y-2..=y+5`) against Capcom's exact
/// SM83 Link `$DB00` collision table (`00:1517..00:1532`, where `0x10` pits are walkable) and
/// deep-water shorelines.
fn collides_link_world(x_subpx: i32, y_subpx: i32, world: &impl TileWorld) -> bool {
    let cx = x_subpx >> 8;
    let cy = y_subpx >> 8;
    let samples = [
        (cx - 4, cy - 2),
        (cx + 3, cy - 2),
        (cx - 4, cy + 5),
        (cx + 3, cy + 5),
    ];
    for (sx, sy) in samples {
        let col_byte = world.collision_at_world_px(sx, sy);
        if is_quadrant_solid_for_link(col_byte, sx.rem_euclid(16), sy.rem_euclid(16)) {
            return true;
        }
        if let Some((_, _, _, tid)) = world.tile_at_world_px(sx, sy) {
            if is_deep_water_tile(tid, col_byte) {
                return true;
            }
        }
    }
    false
}

/// Checks if Link is currently standing on a matching tile or room-edge warp trigger.
pub fn check_warp_trigger(
    link: &LinkState,
    region: WorldRegion,
    warps: &[ResolvedWarp],
) -> Option<ResolvedWarp> {
    if link.warp_cooldown > 0 {
        return None;
    }
    let (rw, rh) = region.room_pixel_size();
    let lx = link.pos.pixel_x().rem_euclid(rw);
    let ly = link.pos.pixel_y().rem_euclid(rh);

    for &warp in warps {
        match warp.trigger {
            WarpTrigger::Tile { col, row } => {
                // Match SM83 `01:6014..01:6032`: check both Link's center and slightly above feet
                // (`ly - 3`) so partial-solid house doorways (`col = 0x03`) trigger cleanly when
                // Link walks up into the threshold.
                let cx = i32::from(col) * 16 + 8;
                let cy = i32::from(row) * 16 + 8;
                let dx = (lx - cx).abs();
                let dy_center = (ly - cy).abs();
                let dy_up = (ly - 3 - cy).abs();
                if dx <= 7 && (dy_center <= 7 || (link.facing == Facing::Up && dy_up <= 6)) {
                    return Some(warp);
                }
            }
            WarpTrigger::RoomEdge { mask } => {
                // Exact SM83 `04:4722..04:473B` edge-warp bit layout:
                //   bit 0 (0x01) = Top-Left  (x < split)   bit 1 (0x02) = Top-Right    (x >= split)
                //   bit 2 (0x04) = Bot-Left  (x < split)   bit 3 (0x08) = Bot-Right    (x >= split)
                // where `split = 96` for small (160x128) rooms and `128` for large (240x176) rooms.
                let split_x = if rw > 160 { 128 } else { 96 };
                let at_top = ly <= 6 || (link.facing == Facing::Up && ly <= 10);
                let at_bot = ly >= rh - 7 || (link.facing == Facing::Down && ly >= rh - 14);
                let hit_top_left = (mask & 0x01) != 0 && at_top && lx < split_x;
                let hit_top_right = (mask & 0x02) != 0 && at_top && lx >= split_x;
                let hit_bot_left = (mask & 0x04) != 0 && at_bot && lx < split_x;
                let hit_bot_right = (mask & 0x08) != 0 && at_bot && lx >= split_x;
                if hit_top_left || hit_top_right || hit_bot_left || hit_bot_right {
                    return Some(warp);
                }
            }
            WarpTrigger::AnyDoorTile => {}
        }
    }
    None
}

/// Full SM83-grounded warp trigger check (`01:600f..01:60e8` S / `01:61c7..01:626e` A) supporting
/// `WarpTrigger::AnyDoorTile` (73 overworld warps in Seasons, 39 in Ages) via Bank `01`'s doorway
/// tile table, as well as `WarpTrigger::Tile` and `WarpTrigger::RoomEdge`.
pub fn check_warp_trigger_with_world(
    link: &LinkState,
    region: WorldRegion,
    warps: &[ResolvedWarp],
    world: &impl TileWorld,
    data: &dyn SimDataProvider,
) -> Option<ResolvedWarp> {
    if link.warp_cooldown > 0 {
        return None;
    }
    if let Some(hit) = check_warp_trigger(link, region, warps) {
        return Some(hit);
    }

    let any_door_warp = warps
        .iter()
        .copied()
        .find(|w| matches!(w.trigger, WarpTrigger::AnyDoorTile))?;

    let wx = link.pos.pixel_x();
    let wy = link.pos.pixel_y();
    // Sample Link's center tile plus his forward threshold (`wy - 3` when walking Up into a
    // partial-solid house door lintel, matching `01:6014..01:6032`).
    let probes: [(i32, i32); 2] = if link.facing == Facing::Up {
        [(wx, wy), (wx, wy - 3)]
    } else {
        [(wx, wy), (wx, wy + 2)]
    };

    for (px, py) in probes {
        let Some((_, col, row, tile_id)) = world.tile_at_world_px(px, py) else {
            continue;
        };
        let col_type = world.collision_type_at_world_px(px, py);
        if !data.is_warp_door_tile(col_type, tile_id) {
            continue;
        }
        let tile_col_byte = world.collision_at_world_px(px, py);
        let (rw, rh) = region.room_pixel_size();
        let lx = link.pos.pixel_x().rem_euclid(rw);
        let ly = link.pos.pixel_y().rem_euclid(rh);
        let cx = i32::from(col) * 16 + 8;
        let cy = i32::from(row) * 16 + 8;
        let dx = (lx - cx).abs();
        let dy = (ly - cy).abs();
        let dy_up = (ly - 3 - cy).abs();
        // Partial-solid doors (`col != 0`) allow slightly wider X tolerance (`01:601a`), while
        // open stairs/caves (`col == 0`) require stepping near the tile center (`01:601c`).
        let aligned = if tile_col_byte != 0 {
            dx <= 7 && (dy <= 8 || dy_up <= 6)
        } else {
            dx <= 6 && dy <= 6
        };
        if aligned {
            return Some(any_door_warp);
        }
    }
    None
}

/// Active Framed Cave / House Picture-in-Picture overlay rendered over the live overworld view.
pub struct CaveOverlayState {
    pub group: u8,
    pub room_id: u8,
    pub link: LinkState,
    /// Dedicated simulation instance hosting the interior room's NPCs, shopkeepers, and objects.
    pub world_sim: WorldSim,
    /// Where to return Link on the overworld when exiting the cave/house.
    pub return_pos: WorldPos,
}

/// Day/Night ambient lighting cycle state (`time_hours` in `0.0..24.0`).
#[derive(Debug, Clone)]
pub struct DayNightClock {
    /// Current in-game hour (`0.0 = midnight`, `6.0 = dawn`, `12.0 = noon`, `18.5 = sunset`).
    pub time_hours: f32,
    /// Whether time advances automatically during gameplay.
    pub auto_cycle: bool,
    /// In-game hours elapsed per real-world minute (default `1.0` = 24-minute full day/night cycle).
    pub hours_per_minute: f32,
}

impl Default for DayNightClock {
    fn default() -> Self {
        Self {
            time_hours: 11.5, // Bright late morning by default
            auto_cycle: true,
            hours_per_minute: 2.0,
        }
    }
}

impl DayNightClock {
    pub fn advance(&mut self, dt_secs: f32) {
        if self.auto_cycle {
            self.time_hours = (self.time_hours + dt_secs * (self.hours_per_minute / 60.0)) % 24.0;
        }
    }

    /// Computes `(ambient_rgb, darkness_0_to_1)` for the current hour of day.
    /// Daytime is crisp, faithful GBC color `(1.0, 1.0, 1.0)`; dawn/sunset add warm golden/amber
    /// light; night brings deep moonlit blue-indigo so dynamic point lights pop beautifully!
    pub fn lighting_params(&self) -> ([f32; 3], f32) {
        let t = self.time_hours.rem_euclid(24.0);
        // Keyframe table: (hour, r, g, b, darkness)
        // Night is deep & moody so dynamic lantern, torch, and village window lights truly shine!
        const KEYS: &[(f32, [f32; 3], f32)] = &[
            (0.0, [0.10, 0.14, 0.28], 0.92),  // Deep midnight
            (4.8, [0.12, 0.16, 0.30], 0.88),  // Pre-dawn
            (6.5, [1.04, 0.72, 0.56], 0.30),  // Golden sunrise
            (8.5, [1.00, 0.99, 0.96], 0.00),  // Morning
            (16.5, [1.00, 0.99, 0.96], 0.00), // Afternoon
            (18.5, [1.06, 0.62, 0.42], 0.36), // Warm sunset
            (20.2, [0.16, 0.20, 0.38], 0.84), // Dusk -> Dark night
            (24.0, [0.10, 0.14, 0.28], 0.92), // Midnight wrap
        ];

        for w in KEYS.windows(2) {
            let (t0, c0, d0) = w[0];
            let (t1, c1, d1) = w[1];
            if t >= t0 && t <= t1 {
                let f = ((t - t0) / (t1 - t0).max(1e-4)).clamp(0.0, 1.0);
                // Smoothstep for natural transitions
                let s = f * f * (3.0 - 2.0 * f);
                return (
                    [
                        c0[0] + (c1[0] - c0[0]) * s,
                        c0[1] + (c1[1] - c0[1]) * s,
                        c0[2] + (c1[2] - c0[2]) * s,
                    ],
                    d0 + (d1 - d0) * s,
                );
            }
        }
        ([1.0, 1.0, 1.0], 0.0)
    }

    pub fn formatted_clock(&self) -> String {
        let total_mins = (self.time_hours.rem_euclid(24.0) * 60.0) as u32;
        format!("{:02}:{:02}", (total_mins / 60) % 24, total_mins % 60)
    }
}

/// Fixed-timestep accumulator supporting arbitrary high-refresh display frame deltas.
#[derive(Debug, Clone)]
pub struct SimulationClock {
    accumulator: f64,
    pub tick: u64,
}

impl Default for SimulationClock {
    fn default() -> Self {
        Self::new()
    }
}

impl SimulationClock {
    pub fn new() -> Self {
        Self {
            accumulator: 0.0,
            tick: 0,
        }
    }

    /// Advances the accumulator by `frame_dt_secs` (clamped to avoid spiral of death)
    /// and invokes `step_fn` once per deterministic 60 Hz tick. Returns render interpolation alpha `[0, 1)`.
    pub fn advance(&mut self, frame_dt_secs: f64, mut step_fn: impl FnMut(u64)) -> f32 {
        let clamped_dt = frame_dt_secs.clamp(0.0, 0.25);
        self.accumulator += clamped_dt;
        while self.accumulator >= FIXED_DT_SECS {
            self.accumulator -= FIXED_DT_SECS;
            self.tick += 1;
            step_fn(self.tick);
        }
        (self.accumulator / FIXED_DT_SECS) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OpenWorld;
    impl CollisionWorld for OpenWorld {
        fn collision_at_world_px(&self, _wx: i32, _wy: i32) -> u8 {
            0x00
        }
    }

    struct WallAtX48;
    impl CollisionWorld for WallAtX48 {
        fn collision_at_world_px(&self, wx: i32, _wy: i32) -> u8 {
            if wx >= 48 { 0x0F } else { 0x00 }
        }
    }

    #[test]
    fn fixed_timestep_accumulator_steps_deterministically() {
        let mut clock = SimulationClock::new();
        let mut steps = 0;
        let alpha = clock.advance(2.5 * FIXED_DT_SECS, |_| steps += 1);
        assert_eq!(steps, 2);
        assert_eq!(clock.tick, 2);
        assert!((alpha - 0.5).abs() < 1e-4);
    }

    #[test]
    fn link_moves_and_stops_cleanly_at_solid_walls() {
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(32, 32));
        let input = PlayerInput { right: true, ..Default::default() };
        for _ in 0..30 {
            link.step(input, &WallAtX48);
        }
        // Hitbox right edge is cx + 4, so center stops at x = 43 before solid wall at x = 48.
        assert!(link.pos.pixel_x() < 48);
        assert!(link.pos.pixel_x() >= 42);
    }

    #[test]
    fn link_crosses_room_border_seamlessly() {
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(155, 64));
        let input = PlayerInput { right: true, ..Default::default() };
        for _ in 0..10 {
            link.step(input, &OpenWorld);
        }
        assert_eq!(link.pos.pixel_x(), 165);
        assert_eq!(
            link.current_room(WorldRegion::Holodrum(oracle_world::Season::Spring)),
            RoomCoord::new(1, 0)
        );
    }

    #[test]
    fn day_night_cycle_noon_vs_midnight() {
        let mut clk = DayNightClock { time_hours: 12.0, ..Default::default() };
        let (noon_rgb, noon_dark) = clk.lighting_params();
        assert!(noon_dark < 0.01);
        assert!(noon_rgb[0] > 0.95);

        clk.time_hours = 0.0;
        let (night_rgb, night_dark) = clk.lighting_params();
        assert!(night_dark > 0.7);
        assert!(night_rgb[2] > night_rgb[0]);
    }

    #[test]
    fn world_sim_streams_rooms_and_resolves_sword_combat() {
        use oracle_rom::objects::{
            EnemySpawnFlags, EventPhase, ObjectKind, ObjectPosition, RoomObjectList,
            RoomObjectSpawn,
        };
        use oracle_rom::{BankAddr, GameId};

        struct MockProvider;
        impl RoomObjectProvider for MockProvider {
            fn game_id(&self) -> GameId {
                GameId::Seasons
            }
            fn room_objects(&self, room: RoomCoord) -> Option<RoomObjectList> {
                let mut spawns = Vec::new();
                if room == RoomCoord::new(0, 0) {
                    spawns.push(RoomObjectSpawn {
                        kind: ObjectKind::Enemy,
                        id: 0x09, // Octorok
                        subid: 0x00,
                        var03: None,
                        position: ObjectPosition::Exact { x: 48, y: 32 },
                        flags: EnemySpawnFlags::default(),
                        condition_mask: 0xFF,
                        event_phase: EventPhase::Always,
                        source_opcode: 0xF7,
                    });
                } else if room == RoomCoord::new(1, 0) {
                    spawns.push(RoomObjectSpawn {
                        kind: ObjectKind::Enemy,
                        id: 0x10,
                        subid: 0x00,
                        var03: None,
                        position: ObjectPosition::Random { count: 2 },
                        flags: EnemySpawnFlags::default(),
                        condition_mask: 0xFF,
                        event_phase: EventPhase::Always,
                        source_opcode: 0xF6,
                    });
                }
                Some(RoomObjectList {
                    group: 0,
                    room_id: room.to_room_index(),
                    stream_addr: BankAddr::new(0x11, 0x4000),
                    spawns,
                })
            }
        }

        struct RewardOnDeathBehavior;
        impl EntityBehavior for RewardOnDeathBehavior {
            fn step(&self, _entity: &mut Entity, _ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {}
            fn on_damaged(
                &self,
                entity: &mut Entity,
                dmg: DamageEvent,
                events: &mut Vec<SimEvent>,
            ) {
                if entity.apply_damage(dmg) {
                    events.push(SimEvent::GiveLinkRupees(5));
                }
            }
        }

        let region = WorldRegion::Holodrum(oracle_world::Season::Spring);
        let mut sim = WorldSim::new();
        sim.registry
            .register_shared(EntityKind::Enemy, 0x09, RewardOnDeathBehavior);
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(36, 32));
        link.facing = Facing::Right;

        // Stream two neighboring rooms simultaneously (true widescreen active window!).
        sim.sync_active_rooms(
            region,
            &[RoomCoord::new(0, 0), RoomCoord::new(1, 0)],
            0,
            &link,
            &MockProvider,
            &OpenWorld,
        );
        assert_eq!(sim.active_room_count(), 2);
        assert_eq!(sim.entities().len(), 3); // 1 exact Octorok + 2 random enemies in neighbor room

        // Swing to defeat the Octorok right in front of Link (and let death poof expire).
        for _swing in 0..2 {
            let input = PlayerInput { action_a: true, ..Default::default() };
            sim.step(&mut link, input, region, &OpenWorld);
            for _ in 0..20 {
                sim.step(&mut link, PlayerInput::default(), region, &OpenWorld);
            }
        }

        let live_enemies = sim
            .entities()
            .iter()
            .filter(|e| e.kind == EntityKind::Enemy)
            .count();
        assert_eq!(live_enemies, 2); // Octorok defeated, neighbor room's 2 enemies still alive
        assert_eq!(link.rupees, 5);

        // Despawn room (1, 0) from window -> its 2 enemies leave cleanly.
        sim.sync_active_rooms(
            region,
            &[RoomCoord::new(0, 0)],
            0,
            &link,
            &MockProvider,
            &OpenWorld,
        );
        assert_eq!(
            sim.entities()
                .iter()
                .filter(|e| e.kind == EntityKind::Enemy)
                .count(),
            0
        );
    }
}
