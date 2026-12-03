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
use oracle_world::{is_quadrant_solid, RoomCoord, WorldRegion};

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
    pub facing: Facing,
    pub walk_timer: u32,
    pub moving: bool,
    pub sword_timer: u8,
    pub invuln_timer: u8,
    pub knockback_timer: u8,
    pub knockback_vx: i32,
    pub knockback_vy: i32,
    pub warp_cooldown: u8,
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
            facing: Facing::Down,
            walk_timer: 0,
            moving: false,
            sword_timer: 0,
            invuln_timer: 0,
            knockback_timer: 0,
            knockback_vx: 0,
            knockback_vy: 0,
            warp_cooldown: 20,
            hearts_quarter: 12,     // 3 full hearts
            max_hearts_quarter: 12, // 3 heart containers
            rupees: 0,
            keys: 0,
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

    /// Maps `sword_timer` (`14` down to `1`) onto the 3-phase 90-degree sweep (`0` = windup,
    /// `1` = diagonal, `2` = thrust), matching `wooden_sword_tile_probes`.
    pub const fn sword_swing_phase(&self) -> Option<u8> {
        match self.sword_timer {
            11..=14 => Some(0),
            7..=10 => Some(1),
            3..=6 => Some(2),
            _ => None,
        }
    }

    /// Returns Link's active Wooden Sword hitbox during the swing window (`sword_timer` in `3..=12`),
    /// matching the 3-phase 90-degree sweep arc.
    pub fn sword_hitbox(&self) -> Option<(WorldPos, Hitbox)> {
        if !(3..=12).contains(&self.sword_timer) {
            return None;
        }
        let hb = match self.facing {
            Facing::Up => Hitbox { offset_x: 0, offset_y: -13, half_w: 9, half_h: 7 },
            Facing::Down => Hitbox { offset_x: 0, offset_y: 13, half_w: 9, half_h: 7 },
            Facing::Left => Hitbox { offset_x: -13, offset_y: 1, half_w: 7, half_h: 9 },
            Facing::Right => Hitbox { offset_x: 13, offset_y: 1, half_w: 7, half_h: 9 },
        };
        Some((self.pos, hb))
    }

    /// Applies damage & knockback to Link if he is not currently invulnerable.
    pub fn apply_damage(&mut self, quarter_hearts: u8, knockback_vx: i32, knockback_vy: i32) {
        if self.invuln_timer > 0 {
            return;
        }
        self.hearts_quarter = self.hearts_quarter.saturating_sub(quarter_hearts);
        self.invuln_timer = 45;
        self.knockback_timer = 10;
        self.knockback_vx = knockback_vx;
        self.knockback_vy = knockback_vy;
    }

    /// Advances Link by one deterministic 60 Hz tick with quadrant collision & classic 2D Zelda
    /// corner-nudging.
    pub fn step(&mut self, input: PlayerInput, world: &impl CollisionWorld) {
        self.prev_pos = self.pos;

        if self.warp_cooldown > 0 {
            self.warp_cooldown -= 1;
        }
        if self.invuln_timer > 0 {
            self.invuln_timer -= 1;
        }
        if self.knockback_timer > 0 {
            self.knockback_timer -= 1;
            let next_x = self.pos.x_subpx + self.knockback_vx;
            if !collides_hitbox(next_x, self.pos.y_subpx, world) {
                self.pos.x_subpx = next_x;
            }
            let next_y = self.pos.y_subpx + self.knockback_vy;
            if !collides_hitbox(self.pos.x_subpx, next_y, world) {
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
            self.sword_timer = 14;
        }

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

        let speed = if dx != 0 && dy != 0 {
            LINK_DIAG_SPEED_SUBPX
        } else {
            LINK_WALK_SPEED_SUBPX
        };

        // Move X axis with corner-nudge assist when moving purely horizontally.
        if dx != 0 {
            let next_x = self.pos.x_subpx + dx * speed;
            if !collides_hitbox(next_x, self.pos.y_subpx, world) {
                self.pos.x_subpx = next_x;
            } else if dy == 0 {
                // Classic 2D Zelda corner-nudging around 8px/16px obstacles.
                let nudge = 160;
                if !collides_hitbox(next_x, self.pos.y_subpx - (5 << 8), world)
                    && !collides_hitbox(self.pos.x_subpx, self.pos.y_subpx - nudge, world)
                {
                    self.pos.y_subpx -= nudge;
                } else if !collides_hitbox(next_x, self.pos.y_subpx + (5 << 8), world)
                    && !collides_hitbox(self.pos.x_subpx, self.pos.y_subpx + nudge, world)
                {
                    self.pos.y_subpx += nudge;
                }
            }
        }

        // Move Y axis with corner-nudge assist when moving purely vertically.
        if dy != 0 {
            let next_y = self.pos.y_subpx + dy * speed;
            if !collides_hitbox(self.pos.x_subpx, next_y, world) {
                self.pos.y_subpx = next_y;
            } else if dx == 0 {
                let nudge = 160;
                if !collides_hitbox(self.pos.x_subpx - (5 << 8), next_y, world)
                    && !collides_hitbox(self.pos.x_subpx - nudge, self.pos.y_subpx, world)
                {
                    self.pos.x_subpx -= nudge;
                } else if !collides_hitbox(self.pos.x_subpx + (5 << 8), next_y, world)
                    && !collides_hitbox(self.pos.x_subpx + nudge, self.pos.y_subpx, world)
                {
                    self.pos.x_subpx += nudge;
                }
            }
        }
    }
}

/// Checks Link's compact 10x10 feet hitbox (centered at `(x_subpx, y_subpx)`, slightly lower so
/// Link's head overlaps walls/roofs naturally just like the original GBC games).
fn collides_hitbox(x_subpx: i32, y_subpx: i32, world: &impl CollisionWorld) -> bool {
    let cx = x_subpx >> 8;
    let cy = y_subpx >> 8;
    // Sample 4 corners of Link's feet box: x in [cx-4, cx+4], y in [cy-1, cy+6]
    let samples = [
        (cx - 4, cy - 1),
        (cx + 4, cy - 1),
        (cx - 4, cy + 6),
        (cx + 4, cy + 6),
    ];
    for (sx, sy) in samples {
        let col_byte = world.collision_at_world_px(sx, sy);
        if is_quadrant_solid(col_byte, sx.rem_euclid(16), sy.rem_euclid(16)) {
            return true;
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
    let tile_col = (lx / 16) as u8;
    let tile_row = (ly / 16) as u8;

    for &warp in warps {
        match warp.trigger {
            WarpTrigger::Tile { col, row } if col == tile_col && row == tile_row => {
                // Require Link to be reasonably centered on the doorway tile.
                let dx = (lx - (i32::from(col) * 16 + 8)).abs();
                let dy = (ly - (i32::from(row) * 16 + 8)).abs();
                if dx <= 6 && dy <= 6 {
                    return Some(warp);
                }
            }
            WarpTrigger::RoomEdge { mask } => {
                let hit_up = (mask & 0x01) != 0 && ly <= 6;
                let hit_right = (mask & 0x02) != 0 && lx >= rw - 7;
                let hit_down = (mask & 0x04) != 0 && ly >= rh - 7;
                let hit_left = (mask & 0x08) != 0 && lx <= 6;
                if hit_up || hit_right || hit_down || hit_left {
                    return Some(warp);
                }
            }
            _ => {}
        }
    }
    None
}

/// Active Framed Cave / House Picture-in-Picture overlay rendered over the live overworld view.
#[derive(Debug, Clone)]
pub struct CaveOverlayState {
    pub group: u8,
    pub room_id: u8,
    pub link: LinkState,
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

        // Swing twice to defeat the 2-HP Octorok right in front of Link.
        for swing in 0..2 {
            let input = PlayerInput { action_a: true, ..Default::default() };
            sim.step(&mut link, input, region, &OpenWorld);
            for _ in 0..16 {
                sim.step(&mut link, PlayerInput::default(), region, &OpenWorld);
            }
            if swing == 0 {
                assert_eq!(sim.entities().len(), 3);
            }
        }

        assert_eq!(sim.entities().len(), 2); // Octorok defeated, neighbor room's 2 enemies still alive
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
        assert_eq!(sim.entities().len(), 0);
    }
}
