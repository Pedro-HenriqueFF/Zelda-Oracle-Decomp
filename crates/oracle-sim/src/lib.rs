//! Deterministic 60 Hz fixed-timestep gameplay simulation (headless-testable, zero GPU deps):
//! Link physics, quadrant tile collision with classic 2D Zelda corner-nudging, warp detection,
//! framed cave/house overlay sessions, multi-room `Entity` / `WorldSim` simulation, and the
//! day/night ambient clock.

pub mod behaviors;
pub mod entity;
pub mod rng;
pub mod script_vm;
pub mod tile_world;
pub mod world_sim;

pub use behaviors::register_core_behaviors;
pub use entity::{
    BehaviorRegistry, DamageEvent, DamageSource, Entity, EntityBehavior, EntityId, EntityKind,
    EntityLookup, EntitySpawnRequest, Hitbox, SimContext, SimEvent,
};
pub use rng::OracleRng;
pub use script_vm::{
    resolve_shop_purchase, step_entity_script, PendingShopPurchase, ScriptHostContext, ScriptState,
};
pub use tile_world::{
    ChestRewardInfo, DefaultSimProvider, RomSimProvider, SimDataProvider, TileWorld,
};
pub use world_sim::{
    ParityMode, RoomObjectProvider, SlidingBlock, WorldSim, WramLinkSnapshot, WramObjectSnapshot,
    WramSnapshot,
};

use oracle_rom::sprites::Facing;
use oracle_rom::warps::{ResolvedWarp, TileHazard, WarpChoreography, WarpTrigger};
use oracle_world::{
    is_quadrant_solid_for_link, is_wall_probe_solid_for_link, RoomCoord, WorldRegion,
};

/// Fixed simulation step matching original 60 Hz feel (with interpolated rendering at any refresh rate).
pub const FIXED_DT_SECS: f64 = 1.0 / 60.0;

/// Link's cardinal walk speed in subpixels per 60 Hz tick (`256` = 1.0 world px/tick = 60 px/sec).
pub const LINK_WALK_SPEED_SUBPX: i32 = 256;
/// Diagonal component (`256 / sqrt(2) ≈ 181` subpx/tick).
pub const LINK_DIAG_SPEED_SUBPX: i32 = 181;
/// Exact SM83 cliff-ledge jump initial upward velocity (`05:6DFB`: `ld bc, $fe80` = `1.5 px/tick`).
pub const CLIFF_JUMP_SPEED_Z_SUBPX: i32 = 0x180;
/// Exact SM83 jump gravity (`05:5A3B`: `ld c, $20; call $1f04` = `0.125 px/tick^2`).
pub const CLIFF_JUMP_GRAVITY_SUBPX: i32 = 0x20;
/// Total airborne ticks for `v0 = 0x180, g = 0x20` (`2 * 0x180 / 0x20 = 24` ticks).
pub const CLIFF_JUMP_DURATION_TICKS: u8 = 24;
/// Exact SM83 Roc's Feather initial upward velocity (`06:5165`: `ld bc, $fe20` = `1.875 px/tick`, 30-tick arc).
pub const ROCS_FEATHER_SPEED_Z_SUBPX: i32 = 0x1E0;
/// Pegasus Seed cardinal walk speed (`1.5x` normal = `384` subpx/tick).
pub const PEGASUS_WALK_SPEED_SUBPX: i32 = 384;
/// Pegasus Seed diagonal walk speed (`03:440B`: `0x010F = 271` subpx/tick).
pub const PEGASUS_DIAG_SPEED_SUBPX: i32 = 271;
/// Exact SM83 Pegasus Seed boost duration (`06:4DA0`: `480` ticks = 8 seconds).
pub const PEGASUS_DURATION_TICKS: u16 = 480;
/// Exact SM83 Bomb fuse duration (`itemAnimationTable`: `79 + 9 * 4` = 115 game-loop ticks `f1` -> `f116`).
pub const BOMB_FUSE_TICKS: u8 = 115;
/// Exact SM83 Bomb explosion active duration (`07:545A` / `itemAnimationTable`: 35 ticks `f116..=f150`).
pub const BOMB_EXPLOSION_TICKS: u8 = 35;
/// Power Bracelet grab hold duration (`12` ticks) before lifting a tile.
pub const BRACELET_GRAB_TICKS: u8 = 12;
/// Exact SM83 3-frame pit-fall duration (`06:5C59`: `16 + 10 + 10 = 36` ticks).
pub const PIT_FALL_TICKS: u8 = 36;
/// Exact SM83 deep-water drowning splash duration (`06:5C40`: `6 + 16 + 6 = 28` ticks).
pub const DROWN_TICKS: u8 = 28;
/// Exact SM83 post-hazard respawn invulnerability (`05:4F90`: `0x3C = 60` ticks).
pub const HAZARD_RESPAWN_INVULN_TICKS: u8 = 60;
/// Push delay in 60 Hz ticks before a pushable block (`0x18..=0x1D`) slides 16 px.
pub const PUSH_BLOCK_DELAY_TICKS: u8 = 16;
/// Push delay in 60 Hz ticks before a locked door (`0x70..=0x73`) or keyblock (`0x1E`) unlocks.
pub const UNLOCK_DOOR_DELAY_TICKS: u8 = 8;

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

/// Equippable equipment item in Link's inventory subscreen (assignable to A or B quick-equip slots).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EquipmentItem {
    Sword,
    Shield,
    Bombs,
    PowerBracelet,
    SeedSatchel,
    RocsFeather,
    Shovel,
    Boomerang,
    /// Rod of Seasons (`AZ7E`) or Harp of Ages (`AZ8E`).
    SignatureItem,
}

impl EquipmentItem {
    /// Canonical 9-item order displayed in the interactive equipment grid.
    pub const ALL: [Self; 9] = [
        Self::Sword,
        Self::Shield,
        Self::Bombs,
        Self::PowerBracelet,
        Self::SeedSatchel,
        Self::RocsFeather,
        Self::Shovel,
        Self::Boomerang,
        Self::SignatureItem,
    ];

    /// Authentic ROM `TREASURE_*` ID used by `treasureObjectData` (`15:5129` S / `16:5332` A).
    pub const fn treasure_id(self, game: oracle_rom::GameId) -> u8 {
        match self {
            Self::Sword => 0x05,
            Self::Shield => 0x01,
            Self::Bombs => 0x03,
            Self::PowerBracelet => 0x16,
            Self::SeedSatchel => 0x19,
            Self::RocsFeather => 0x17,
            Self::Shovel => 0x15,
            Self::Boomerang => 0x06,
            Self::SignatureItem => match game {
                oracle_rom::GameId::Seasons => 0x07, // Rod of Seasons
                oracle_rom::GameId::Ages => 0x11,    // Harp of Ages
            },
        }
    }

    pub const fn from_treasure_id(id: u8) -> Option<Self> {
        match id {
            0x05 => Some(Self::Sword),
            0x01 => Some(Self::Shield),
            0x03 => Some(Self::Bombs),
            0x16 => Some(Self::PowerBracelet),
            0x19 => Some(Self::SeedSatchel),
            0x17 => Some(Self::RocsFeather),
            0x15 => Some(Self::Shovel),
            0x06 => Some(Self::Boomerang),
            0x07 | 0x11 => Some(Self::SignatureItem),
            _ => None,
        }
    }

    pub const fn label(self, game: oracle_rom::GameId) -> &'static str {
        match self {
            Self::Sword => "WOODEN SWORD",
            Self::Shield => "WOODEN SHIELD",
            Self::Bombs => "BOMBS",
            Self::PowerBracelet => "POWER BRACELET",
            Self::SeedSatchel => "SEED SATCHEL",
            Self::RocsFeather => "ROC'S FEATHER",
            Self::Shovel => "SHOVEL",
            Self::Boomerang => "BOOMERANG",
            Self::SignatureItem => match game {
                oracle_rom::GameId::Seasons => "ROD OF SEASONS",
                oracle_rom::GameId::Ages => "HARP OF AGES",
            },
        }
    }
}

/// The 5 Mystical Seed types (`0x20..=0x24`) usable with the Seed Satchel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SeedKind {
    #[default]
    Ember = 0,
    Scent = 1,
    Pegasus = 2,
    Gale = 3,
    Mystery = 4,
}

impl SeedKind {
    pub const ALL: [Self; 5] = [
        Self::Ember,
        Self::Scent,
        Self::Pegasus,
        Self::Gale,
        Self::Mystery,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn treasure_id(self) -> u8 {
        0x20 + (self as u8)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ember => "EMBER SEEDS",
            Self::Scent => "SCENT SEEDS",
            Self::Pegasus => "PEGASUS SEEDS",
            Self::Gale => "GALE SEEDS",
            Self::Mystery => "MYSTERY SEEDS",
        }
    }
}

/// An object (pot, bush, rock, or lit bomb) currently carried overhead by Link via Power Bracelet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarriedObject {
    pub tile_id: u8,
    pub replacement_tile_id: u8,
    pub drop_category: u8,
    pub particle_interaction_id: Option<u8>,
    pub particle_subid: u8,
    pub is_bomb: bool,
    pub bomb_fuse_remaining: u8,
}

/// Link's collected equipment, A/B quick-equip slots, dungeon items, and obtained ROM treasures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkInventory {
    pub collected: Vec<EquipmentItem>,
    pub slot_a: Option<EquipmentItem>,
    pub slot_b: Option<EquipmentItem>,
    pub bombs: u8,
    pub seeds: [u8; 5],
    pub selected_seed: SeedKind,
    pub has_dungeon_map: bool,
    pub has_compass: bool,
    pub has_boss_key: bool,
    pub obtained_treasures: Vec<u8>,
}

impl Default for LinkInventory {
    fn default() -> Self {
        Self {
            collected: vec![EquipmentItem::Sword, EquipmentItem::Shield],
            slot_a: Some(EquipmentItem::Sword),
            slot_b: Some(EquipmentItem::Shield),
            bombs: 0,
            seeds: [0; 5],
            selected_seed: SeedKind::Ember,
            has_dungeon_map: false,
            has_compass: false,
            has_boss_key: false,
            obtained_treasures: vec![0x05, 0x01],
        }
    }
}

impl LinkInventory {
    pub fn has_item(&self, item: EquipmentItem) -> bool {
        self.collected.contains(&item)
    }

    pub fn seed_count(&self, seed: SeedKind) -> u8 {
        self.seeds[seed.index()]
    }

    pub fn selected_seed_count(&self) -> u8 {
        self.seeds[self.selected_seed.index()]
    }

    pub fn consume_bomb(&mut self) -> bool {
        if self.bombs > 0 {
            self.bombs -= 1;
            true
        } else {
            false
        }
    }

    pub fn consume_seed(&mut self, seed: SeedKind) -> bool {
        let slot = &mut self.seeds[seed.index()];
        if *slot > 0 {
            *slot -= 1;
            true
        } else {
            false
        }
    }

    pub fn cycle_selected_seed(&mut self) {
        let start = self.selected_seed.index();
        for offset in 1..=5 {
            let cand = SeedKind::ALL[(start + offset) % 5];
            if self.seeds[cand.index()] > 0 {
                self.selected_seed = cand;
                return;
            }
        }
        self.selected_seed = SeedKind::ALL[(start + 1) % 5];
    }

    pub fn grant_item(&mut self, item: EquipmentItem, game: oracle_rom::GameId) {
        if !self.collected.contains(&item) {
            self.collected.push(item);
        }
        let tid = item.treasure_id(game);
        if !self.obtained_treasures.contains(&tid) {
            self.obtained_treasures.push(tid);
        }
        if item == EquipmentItem::Bombs {
            self.bombs = (self.bombs + 10).min(30);
        } else if item == EquipmentItem::SeedSatchel && self.seeds[0] == 0 {
            self.seeds[0] = 20;
        }
    }

    pub fn grant_treasure(&mut self, treasure_id: u8, game: oracle_rom::GameId) {
        if !self.obtained_treasures.contains(&treasure_id) {
            self.obtained_treasures.push(treasure_id);
        }
        if let Some(item) = EquipmentItem::from_treasure_id(treasure_id) {
            self.grant_item(item, game);
        }
        match treasure_id {
            0x20..=0x24 => {
                let idx = usize::from(treasure_id - 0x20);
                self.seeds[idx] = (self.seeds[idx] + 10).min(50);
                if !self.has_item(EquipmentItem::SeedSatchel) {
                    self.grant_item(EquipmentItem::SeedSatchel, game);
                }
            }
            0x31 => self.has_boss_key = true,
            0x32 => self.has_compass = true,
            0x33 => self.has_dungeon_map = true,
            _ => {}
        }
    }

    /// Assigns `item` to quick-equip slot A (swapping with slot B if already there, matching GBC).
    pub fn assign_slot_a(&mut self, item: EquipmentItem) -> bool {
        if !self.has_item(item) {
            return false;
        }
        if self.slot_b == Some(item) {
            self.slot_b = self.slot_a;
        }
        self.slot_a = Some(item);
        true
    }

    /// Assigns `item` to quick-equip slot B (swapping with slot A if already there, matching GBC).
    pub fn assign_slot_b(&mut self, item: EquipmentItem) -> bool {
        if !self.has_item(item) {
            return false;
        }
        if self.slot_a == Some(item) {
            self.slot_a = self.slot_b;
        }
        self.slot_b = Some(item);
        true
    }
}

/// Playable Link runtime state.
#[derive(Debug, Clone)]
pub struct LinkState {
    pub pos: WorldPos,
    pub prev_pos: WorldPos,
    /// Vertical lift above ground in 8.8 subpixels (positive = airborne, e.g. cliff ledge hop).
    pub z_subpx: i32,
    /// Vertical velocity in 8.8 subpixels/tick (positive = rising; gravity `$20` subtracts each tick).
    pub z_vel_subpx: i32,
    pub facing: Facing,
    pub walk_timer: u32,
    pub moving: bool,
    pub sword_timer: u8,
    /// True if Link has the Wooden Shield equipped (displays passive Bank 06 shield sprite).
    pub has_shield: bool,
    /// True while holding `action_b` (`X`/`K`) to raise the Wooden Shield.
    pub shield_active: bool,
    pub invuln_timer: u8,
    pub knockback_timer: u8,
    pub knockback_vx: i32,
    pub knockback_vy: i32,
    pub warp_cooldown: u8,
    /// Remaining ticks of an automated `05:4AC3` warp walk-in / stairs-emerge / walk-out choreography.
    pub warp_walk_timer: u8,
    pub warp_walk_vx: i32,
    pub warp_walk_vy: i32,
    /// Active drop-in gravity (`$20` or `$18`) when arriving via `WarpChoreography::DropIn`.
    pub drop_gravity_subpx: i32,
    /// Consecutive ticks pushing against a one-way cliff ledge (`05:4717`).
    pub ledge_push_timer: u8,
    /// Remaining ticks of an active cliff-ledge jump (`05:6DF0`, `v0 = $180, g = $20`).
    pub ledge_hop_timer: u8,
    pub ledge_hop_vx: i32,
    pub ledge_hop_vy: i32,
    /// Consecutive ticks standing on a pit tile (`05:5DD9` `$CCB5` center-suction counter).
    pub pit_suction_counter: u8,
    /// Remaining ticks of the 36-tick 3-frame falling-into-pit animation (`06:5C59`).
    pub pit_fall_timer: u8,
    /// Remaining ticks of the 28-tick deep-water drowning splash animation (`06:5C40`).
    pub drown_timer: u8,
    /// True while Link is walking through shallow water / puddles (`05:7BAD` hazard `0x06`, `0xD0`).
    pub wading: bool,
    /// True while Link is walking through tall grass (`05:7BAD` hazard `0x05`, `0xF8`/`0xF9`).
    pub in_tall_grass: bool,
    /// True while Link is pushing cardinally against a solid wall or pushable block (`Anim 0x05`/`0x06`).
    pub pushing: bool,
    /// Consecutive ticks pushing a pushable block (`0x18..=0x1D`) or locked door (`0x70..=0x73`/`0x1E`).
    pub push_block_timer: u8,
    /// Remaining ticks of Link's item-get presentation lock (`09:4211`).
    pub item_hold_timer: u8,
    /// Exact SM83 `09:4211` hold-up pose: `None` = Link stays standing (item floats above chest),
    /// `Some(false)` = 1-hand (`1A:4DA0`), `Some(true)` = 2-hand (`1A:4DE0`).
    pub item_hold_pose: Option<bool>,
    /// `Interaction 0x60` OAM graphic subid of the item being displayed.
    pub item_hold_gfx_id: Option<u8>,
    /// Optional fixed world position `(x, y)` for chest-popped items (`collect_mode == 0`).
    pub item_hold_world_pos: Option<(f32, f32)>,
    /// Previous tick's `action_a` state for rising-edge chest/signpost interaction detection.
    pub prev_action_a: bool,
    /// Previous tick's `action_b` state for rising-edge item activation.
    pub prev_action_b: bool,
    /// True while airborne from Roc's Feather (`06:5165`, `v0 = 0x1E0`, `g = 0x20`).
    pub rocs_feather_jump: bool,
    /// Elapsed ticks in current Roc's Feather jump (`0..30`, matching `Anim 0x18` `06:5CD6`).
    pub jump_elapsed_ticks: u8,
    /// Remaining ticks of Pegasus Seed 1.5x speed boost (`06:4DA0`: 480 ticks).
    pub pegasus_timer: u16,
    /// Consecutive ticks gripping a liftable tile with Power Bracelet (`0..=BRACELET_GRAB_TICKS`).
    pub grab_timer: u8,
    /// Remaining ticks of Power Bracelet lift-up animation (`Anim 0x12`: 11 ticks).
    pub lift_timer: u8,
    /// Remaining ticks of Power Bracelet throw follow-through (`Anim 0x13`: 10 ticks).
    pub throw_timer: u8,
    /// Remaining ticks of Seed Satchel / Bomb drop arm-swing (`Anim 0x21`: 8 ticks).
    pub item_use_timer: u8,
    /// Currently carried pot/bush/rock/bomb overhead via Power Bracelet.
    pub carrying: Option<CarriedObject>,
    /// Remaining ticks of a 0-heart death/respawn pause (`0` = alive).
    pub death_timer: u8,
    /// Last verified dry walkable ground position for pit/water hazard recovery.
    pub last_safe_pos: WorldPos,
    /// Safe spawn anchor for 0-heart respawn (updated on room spawn/warp).
    pub respawn_pos: WorldPos,
    /// Link's 8-point adjacent wall bitmask (`$D033`, `05:5D53` S / `05:5E62` A).
    pub adjacent_walls: u8,
    /// Link's current 32-direction movement angle (`$D009`, `0xFF` = stationary).
    pub angle: u8,
    pub hearts_quarter: u8,
    pub max_hearts_quarter: u8,
    pub rupees: u16,
    pub keys: u8,
    pub inventory: LinkInventory,
}

impl LinkState {
    pub fn spawn_at(pos: WorldPos) -> Self {
        Self {
            pos,
            prev_pos: pos,
            z_subpx: 0,
            z_vel_subpx: 0,
            facing: Facing::Down,
            walk_timer: 0,
            moving: false,
            sword_timer: 0,
            has_shield: true,
            shield_active: false,
            invuln_timer: 0,
            knockback_timer: 0,
            knockback_vx: 0,
            knockback_vy: 0,
            warp_cooldown: 20,
            warp_walk_timer: 0,
            warp_walk_vx: 0,
            warp_walk_vy: 0,
            drop_gravity_subpx: 0,
            ledge_push_timer: 0,
            ledge_hop_timer: 0,
            ledge_hop_vx: 0,
            ledge_hop_vy: 0,
            pit_suction_counter: 0,
            pit_fall_timer: 0,
            drown_timer: 0,
            wading: false,
            in_tall_grass: false,
            pushing: false,
            push_block_timer: 0,
            item_hold_timer: 0,
            item_hold_pose: None,
            item_hold_gfx_id: None,
            item_hold_world_pos: None,
            prev_action_a: false,
            prev_action_b: false,
            rocs_feather_jump: false,
            jump_elapsed_ticks: 0,
            pegasus_timer: 0,
            grab_timer: 0,
            lift_timer: 0,
            throw_timer: 0,
            item_use_timer: 0,
            carrying: None,
            death_timer: 0,
            last_safe_pos: pos,
            respawn_pos: pos,
            adjacent_walls: 0,
            angle: 0xFF,
            hearts_quarter: 12,     // 3 full hearts
            max_hearts_quarter: 12, // 3 heart containers
            rupees: 0,
            keys: 0,
            inventory: LinkInventory::default(),
        }
    }

    /// Applies an authentic SM83 `05:49DF`/`05:4AC3` warp arrival choreography (walk-in, stairs
    /// emerge, ceiling drop-in, or walk-out) after placing Link at the destination spawn point.
    pub fn apply_warp_choreography(&mut self, choreo: WarpChoreography) {
        self.sword_timer = 0;
        self.shield_active = false;
        self.knockback_timer = 0;
        self.ledge_hop_timer = 0;
        self.ledge_push_timer = 0;
        self.pit_suction_counter = 0;
        self.pit_fall_timer = 0;
        self.drown_timer = 0;
        self.wading = false;
        self.in_tall_grass = false;
        self.z_subpx = 0;
        self.z_vel_subpx = 0;
        self.rocs_feather_jump = false;
        self.jump_elapsed_ticks = 0;
        self.grab_timer = 0;
        self.lift_timer = 0;
        self.throw_timer = 0;
        self.item_use_timer = 0;
        self.carrying = None;
        self.drop_gravity_subpx = 0;
        self.warp_walk_timer = 0;
        self.warp_walk_vx = 0;
        self.warp_walk_vy = 0;

        let dir_vel = |facing: Facing, speed: i32| -> (i32, i32) {
            match facing {
                Facing::Up => (0, -speed),
                Facing::Right => (speed, 0),
                Facing::Down => (0, speed),
                Facing::Left => (-speed, 0),
            }
        };

        match choreo {
            WarpChoreography::Instant { facing } => {
                self.facing = facing;
                self.warp_cooldown = 20;
            }
            WarpChoreography::WalkIn { facing, ticks } => {
                self.facing = facing;
                let (vx, vy) = dir_vel(facing, LINK_WALK_SPEED_SUBPX);
                self.warp_walk_timer = ticks;
                self.warp_walk_vx = vx;
                self.warp_walk_vy = vy;
                self.warp_cooldown = ticks.saturating_add(12);
            }
            WarpChoreography::StairsEmerge { facing, ticks } => {
                self.facing = facing;
                self.warp_walk_timer = ticks;
                self.warp_walk_vx = 0;
                self.warp_walk_vy = 0;
                self.warp_cooldown = ticks.saturating_add(12);
            }
            WarpChoreography::DropIn {
                facing,
                start_z_subpx,
                gravity_subpx,
            } => {
                self.facing = facing;
                self.z_subpx = start_z_subpx.max(0);
                self.z_vel_subpx = 0;
                self.drop_gravity_subpx = gravity_subpx.max(1);
                self.warp_cooldown = 36;
            }
            WarpChoreography::WalkOut { facing, ticks } => {
                self.facing = facing;
                let (vx, vy) = dir_vel(facing, 160);
                self.warp_walk_timer = ticks;
                self.warp_walk_vx = vx;
                self.warp_walk_vy = vy;
                self.warp_cooldown = ticks.saturating_add(12);
            }
        }
    }

    /// Maps `ledge_hop_timer` (`24` down to `1`) or Roc's Feather `jump_elapsed_ticks` (`0..30`)
    /// onto the exact 3-frame `Anim 0x18` (`06:5CD6`: `09 d8, 09 dc, 06 e0` = 9+9+6 ticks;
    /// ticks `24..30` return `None` for the upright landing pose!).
    pub const fn jump_anim_frame(&self) -> Option<usize> {
        if self.rocs_feather_jump {
            match self.jump_elapsed_ticks {
                0..=8 => Some(0),
                9..=17 => Some(1),
                18..=23 => Some(2),
                _ => None,
            }
        } else if self.ledge_hop_timer > 0 {
            Some(match self.ledge_hop_timer {
                16..=255 => 0,
                7..=15 => 1,
                _ => 2,
            })
        } else {
            None
        }
    }

    /// Maps `pit_fall_timer` (`36` down to `1`) onto the exact 3-frame Bank `1A` falling-into-pit
    /// animation (`06:5C59`: 16 ticks frame 0, 10 ticks frame 1, 10 ticks frame 2).
    pub const fn pit_fall_frame(&self) -> Option<usize> {
        match self.pit_fall_timer {
            21..=255 => Some(0),
            11..=20 => Some(1),
            1..=10 => Some(2),
            0 => None,
        }
    }

    /// Maps `drown_timer` (`28` down to `1`) onto the 2-frame Bank `1A` drowning splash (`06:5C40`).
    pub const fn drown_splash_frame(&self) -> Option<usize> {
        if self.drown_timer == 0 {
            None
        } else {
            Some((((DROWN_TICKS.saturating_sub(self.drown_timer)) / 6) & 1) as usize)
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
        if !self.shield_active
            || self.death_timer > 0
            || self.pit_fall_timer > 0
            || self.drown_timer > 0
        {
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

    /// Link's exact `$D026/$D027` (`6×6` radius) body hitbox for `00:1BCA` object collisions.
    pub const fn body_hitbox(&self) -> Hitbox {
        Hitbox {
            offset_x: 0,
            offset_y: 0,
            half_w: 6,
            half_h: 6,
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
        if self.invuln_timer > 0
            || self.death_timer > 0
            || self.pit_fall_timer > 0
            || self.drown_timer > 0
        {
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
        if self.pegasus_timer > 0 {
            self.pegasus_timer -= 1;
        }
        if self.lift_timer > 0 {
            self.lift_timer -= 1;
        }
        if self.throw_timer > 0 {
            self.throw_timer -= 1;
        }
        if self.item_use_timer > 0 {
            self.item_use_timer -= 1;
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

        // Item hold-up pose lock (`Anim 0x0E`/`0x0F`, `1A:4DA0`/`1A:4DE0`).
        if self.item_hold_timer > 0 {
            self.item_hold_timer -= 1;
            if self.item_hold_timer == 0 {
                self.item_hold_pose = None;
                self.item_hold_gfx_id = None;
                self.item_hold_world_pos = None;
            }
            self.moving = false;
            self.pushing = false;
            self.shield_active = false;
            self.sword_timer = 0;
            return;
        }

        // Ceiling drop-in warp choreography (`05:4B32` / `05:4B83`).
        if self.drop_gravity_subpx > 0 {
            self.moving = false;
            self.shield_active = false;
            self.wading = false;
            self.z_vel_subpx -= self.drop_gravity_subpx;
            self.z_subpx += self.z_vel_subpx;
            if self.z_subpx <= 0 {
                self.z_subpx = 0;
                self.z_vel_subpx = 0;
                self.drop_gravity_subpx = 0;
                self.last_safe_pos = self.pos;
            }
            return;
        }

        // Automated `05:4AC3` warp walk-in / stairs-emerge / walk-out choreography.
        if self.warp_walk_timer > 0 {
            self.warp_walk_timer -= 1;
            self.shield_active = false;
            self.sword_timer = 0;
            self.wading = false;
            if self.warp_walk_vx != 0 || self.warp_walk_vy != 0 {
                self.pos.x_subpx += self.warp_walk_vx;
                self.pos.y_subpx += self.warp_walk_vy;
                self.moving = true;
                self.walk_timer = self.walk_timer.wrapping_add(1);
            } else {
                self.moving = false;
            }
            if self.warp_walk_timer == 0 {
                self.warp_walk_vx = 0;
                self.warp_walk_vy = 0;
                self.last_safe_pos = self.pos;
                self.respawn_pos = self.pos;
            }
            return;
        }

        // 36-tick 3-frame falling-into-pit animation (`06:5C59`) -> 1/2-heart penalty & respawn.
        if self.pit_fall_timer > 0 {
            self.pit_fall_timer -= 1;
            self.moving = false;
            self.shield_active = false;
            self.sword_timer = 0;
            self.wading = false;
            if self.pit_fall_timer == 0 {
                self.pos = self.last_safe_pos;
                self.prev_pos = self.last_safe_pos;
                self.z_subpx = 0;
                self.z_vel_subpx = 0;
                self.pit_suction_counter = 0;
                self.hearts_quarter = self.hearts_quarter.saturating_sub(2);
                self.invuln_timer = HAZARD_RESPAWN_INVULN_TICKS;
                if self.hearts_quarter == 0 {
                    self.death_timer = 45;
                }
            }
            return;
        }

        // 28-tick deep-water drowning splash animation (`06:5C40`) -> 1/2-heart penalty & respawn.
        if self.drown_timer > 0 {
            self.drown_timer -= 1;
            self.moving = false;
            self.shield_active = false;
            self.sword_timer = 0;
            self.wading = false;
            if self.drown_timer == 0 {
                self.pos = self.last_safe_pos;
                self.prev_pos = self.last_safe_pos;
                self.z_subpx = 0;
                self.z_vel_subpx = 0;
                self.hearts_quarter = self.hearts_quarter.saturating_sub(2);
                self.invuln_timer = HAZARD_RESPAWN_INVULN_TICKS;
                if self.hearts_quarter == 0 {
                    self.death_timer = 45;
                }
            }
            return;
        }

        // Active one-way cliff-ledge jump (`05:6DF0`: `v0 = +$180`, `05:5A3B`: gravity `$20`).
        if self.ledge_hop_timer > 0 {
            self.ledge_hop_timer -= 1;
            self.pos.x_subpx += self.ledge_hop_vx;
            self.pos.y_subpx += self.ledge_hop_vy;
            self.z_subpx += self.z_vel_subpx;
            self.z_vel_subpx -= CLIFF_JUMP_GRAVITY_SUBPX;
            self.moving = true;
            self.shield_active = false;
            self.wading = false;
            if self.ledge_hop_timer == 0 || self.z_subpx <= 0 {
                self.z_subpx = 0;
                self.z_vel_subpx = 0;
                self.ledge_hop_timer = 0;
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

        let action_a_pressed = input.action_a && !self.prev_action_a;
        let action_b_pressed = input.action_b && !self.prev_action_b;
        self.prev_action_a = input.action_a;
        self.prev_action_b = input.action_b;

        let sword_input = (self.inventory.slot_a == Some(EquipmentItem::Sword) && input.action_a)
            || (self.inventory.slot_b == Some(EquipmentItem::Sword) && input.action_b);
        let shield_input = (self.inventory.slot_a == Some(EquipmentItem::Shield) && input.action_a)
            || (self.inventory.slot_b == Some(EquipmentItem::Shield) && input.action_b);
        let feather_pressed = (self.inventory.slot_a == Some(EquipmentItem::RocsFeather)
            && action_a_pressed)
            || (self.inventory.slot_b == Some(EquipmentItem::RocsFeather) && action_b_pressed);

        // Advance active Roc's Feather jump arc (`06:5165`: `v0 = 0x1E0`, gravity `0x20`).
        if self.rocs_feather_jump {
            self.z_subpx += self.z_vel_subpx;
            self.z_vel_subpx -= CLIFF_JUMP_GRAVITY_SUBPX;
            self.jump_elapsed_ticks = self.jump_elapsed_ticks.saturating_add(1);
            if self.z_subpx <= 0 {
                self.z_subpx = 0;
                self.z_vel_subpx = 0;
                self.rocs_feather_jump = false;
                self.jump_elapsed_ticks = 0;
            }
        } else if feather_pressed && self.z_subpx == 0 && self.carrying.is_none() && self.sword_timer == 0
        {
            self.z_vel_subpx = ROCS_FEATHER_SPEED_Z_SUBPX;
            self.rocs_feather_jump = true;
            self.jump_elapsed_ticks = 0;
            self.pit_suction_counter = 0;
        }

        if self.sword_timer > 0 {
            self.sword_timer -= 1;
        } else if sword_input && self.carrying.is_none() {
            self.sword_timer = oracle_rom::sprites::WOODEN_SWORD_SWING_TICKS;
        }

        self.shield_active =
            shield_input && self.has_shield && self.sword_timer == 0 && self.carrying.is_none();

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
            self.pushing = false;
            self.push_block_timer = 0;
            self.ledge_push_timer = 0;
            self.update_ground_hazards(world, data);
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

        let base_speed = if self.pegasus_timer > 0 {
            if dx != 0 && dy != 0 {
                PEGASUS_DIAG_SPEED_SUBPX
            } else {
                PEGASUS_WALK_SPEED_SUBPX
            }
        } else if dx != 0 && dy != 0 {
            LINK_DIAG_SPEED_SUBPX
        } else {
            LINK_WALK_SPEED_SUBPX
        };
        let mut speed = if self.shield_active {
            (base_speed * 3) / 4
        } else {
            base_speed
        };
        // Exact `05:4327` (`$CCAC = $80`): Link is slowed while being pulled by a pit so he cannot
        // sprint across a line of pits without Roc's Feather.
        if self.pit_suction_counter > 0 {
            speed /= 2;
        }

        // Exact Bank 05 `updateLinkPosition` (`05:5C88` S / `05:5D97` A):
        // 1) Compute 8-point adjacent wall mask `$D033` (`05:5D53` S / `05:5E62` A).
        // 2) Map D-pad `(dx, dy)` to 32-direction angle (`05:40E2`).
        // 3) Check one-way cliff-ledge hop (`05:4717`), else exact `checkCornerNudge` (`05:5D00`),
        //    which redirects at full `speed` with `eff_walls = 0`.
        // 4) Otherwise apply `wallMaskTable[angle]` (`05:5CE0`) and step Y/X axes.
        let walls = compute_link_adjacent_walls_for_game(self.pos, world, data.game_id());
        self.adjacent_walls = walls;
        let angle = input_delta_to_angle(dx, dy);
        self.angle = angle;

        let mut pushed_ledge = false;
        let mut pushed_wall = false;
        let eff_walls = walls & wall_mask_for_angle(angle);

        if dx != 0 && dy == 0 {
            let next_x = self.pos.x_subpx + dx * speed;
            if (eff_walls & 0x0F) != 0 || collides_link_world(next_x, self.pos.y_subpx, world) {
                let push_dir = if dx < 0 { Facing::Left } else { Facing::Right };
                if let Some((hop_vx, hop_vy)) = try_cliff_ledge_hop(self.pos, push_dir, world, data) {
                    pushed_ledge = true;
                    self.ledge_push_timer = self.ledge_push_timer.saturating_add(1);
                    if self.ledge_push_timer >= 6 {
                        self.ledge_hop_timer = CLIFF_JUMP_DURATION_TICKS;
                        self.z_vel_subpx = CLIFF_JUMP_SPEED_Z_SUBPX;
                        self.ledge_hop_vx = hop_vx;
                        self.ledge_hop_vy = hop_vy;
                        self.ledge_push_timer = 0;
                    }
                }
            }
        } else if dy != 0 && dx == 0 {
            let next_y = self.pos.y_subpx + dy * speed;
            if (eff_walls & 0xF0) != 0 || collides_link_world(self.pos.x_subpx, next_y, world) {
                let push_dir = if dy < 0 { Facing::Up } else { Facing::Down };
                if let Some((hop_vx, hop_vy)) = try_cliff_ledge_hop(self.pos, push_dir, world, data) {
                    pushed_ledge = true;
                    self.ledge_push_timer = self.ledge_push_timer.saturating_add(1);
                    if self.ledge_push_timer >= 6 {
                        self.ledge_hop_timer = CLIFF_JUMP_DURATION_TICKS;
                        self.z_vel_subpx = CLIFF_JUMP_SPEED_Z_SUBPX;
                        self.ledge_hop_vx = hop_vx;
                        self.ledge_hop_vy = hop_vy;
                        self.ledge_push_timer = 0;
                    }
                }
            }
        }

        if !pushed_ledge {
            if let Some(nudge_angle) = check_corner_nudge(angle, walls) {
                let (ndx, ndy) = angle_cardinal_delta(nudge_angle);
                // `05:5C9D` S / `05:5DAC` A: corner-nudge uses full `speed` with `eff_walls = 0`.
                if ndx != 0 {
                    self.pos.x_subpx += ndx * speed;
                }
                if ndy != 0 {
                    self.pos.y_subpx += ndy * speed;
                }
            } else {
                if dy != 0 {
                    let next_y = self.pos.y_subpx + dy * speed;
                    if (eff_walls & 0xF0) == 0 {
                        self.pos.y_subpx = next_y;
                    } else if dx == 0 {
                        pushed_wall = true;
                    }
                }
                if dx != 0 {
                    let next_x = self.pos.x_subpx + dx * speed;
                    if (eff_walls & 0x0F) == 0 {
                        self.pos.x_subpx = next_x;
                    } else if dy == 0 {
                        pushed_wall = true;
                    }
                }
            }
        }

        self.pushing = pushed_wall && !self.shield_active;
        if !pushed_ledge {
            self.ledge_push_timer = 0;
        }

        // Check exact Bank `05` tile hazards (`05:7BAD` S / `05:7C6E` A):
        // pit-center suction (`05:5DD9`), deep-water drowning (`05:436A`), and shallow-water wading.
        self.update_ground_hazards(world, data);
    }

    /// Evaluates Bank `05` ground hazards (`05:7BAD` S / `05:7C6E` A) at Link's feet:
    /// - `TileHazard::Pit`: exact `05:5DD9` pit-center suction (pull Y on `counter % 4 == 0`,
    ///   pull X on `counter % 4 == 1`, snap & trigger 36-tick 3-frame fall when within `7..=9`).
    /// - `TileHazard::DeepWater`: triggers 28-tick drowning splash, 1/2-heart penalty, safe respawn.
    /// - `TileHazard::ShallowWater`: sets `wading = true` for animated foot ripples.
    /// - Dry walkable `col == 0`: updates `last_safe_pos`.
    fn update_ground_hazards(&mut self, world: &impl TileWorld, data: &dyn SimDataProvider) {
        // Airborne Link (Roc's Feather or drop-in) is immune to ground hazards.
        if self.z_subpx > 0 {
            self.wading = false;
            self.in_tall_grass = false;
            self.pit_suction_counter = 0;
            return;
        }
        let cx = self.pos.pixel_x();
        let cy = self.pos.pixel_y() + 2;
        let col_type = world.collision_type_at_world_px(cx, cy);
        let Some((_, _, _, tid)) = world.tile_at_world_px(cx, cy) else {
            self.wading = false;
            self.pit_suction_counter = 0;
            return;
        };

        let hazard = data.tile_hazard(col_type, tid);
        match hazard {
            TileHazard::Pit => {
                self.wading = false;
                self.in_tall_grass = false;
                let phase = self.pit_suction_counter & 0x03;
                self.pit_suction_counter = self.pit_suction_counter.saturating_add(1);
                // Exact `05:5DF4..05:5E12` pit-center pull toward the active pit metatile `(cx, cy)`:
                //   phase 0: pull Y toward `(cy / 16) * 16 + 8` by +/-1 px
                //   phase 1: pull X toward `(cx / 16) * 16 + 8` by +/-1 px
                // Using `cy`'s tile row guarantees approaching a pit from below (Up) pulls Link
                // UP into the pit center rather than back down into the row below.
                let target_x = (cx.div_euclid(16)) * 16 + 8;
                let target_y = (cy.div_euclid(16)) * 16 + 8;
                let strong_pull = self.pit_suction_counter >= 10;
                if phase == 0 || (strong_pull && phase == 2) {
                    let py = self.pos.pixel_y();
                    if py < target_y {
                        self.pos.y_subpx += 256;
                    } else if py > target_y {
                        self.pos.y_subpx -= 256;
                    }
                }
                if phase == 1 || (strong_pull && phase == 3) {
                    let px = self.pos.pixel_x();
                    if px < target_x {
                        self.pos.x_subpx += 256;
                    } else if px > target_x {
                        self.pos.x_subpx -= 256;
                    }
                }
                // Exact `05:5E13..05:5E25`: trigger fall once within 1 px of the pit center.
                if (self.pos.pixel_x() - target_x).abs() <= 1
                    && (self.pos.pixel_y() - target_y).abs() <= 1
                {
                    self.pos = WorldPos::from_pixels(target_x, target_y);
                    self.pit_fall_timer = PIT_FALL_TICKS;
                    self.pit_suction_counter = 0;
                }
            }
            TileHazard::DeepWater => {
                self.wading = false;
                self.in_tall_grass = false;
                self.pit_suction_counter = 0;
                self.drown_timer = DROWN_TICKS;
            }
            TileHazard::ShallowWater => {
                self.wading = true;
                self.in_tall_grass = false;
                self.pit_suction_counter = 0;
            }
            TileHazard::TallGrass => {
                self.wading = false;
                self.in_tall_grass = true;
                self.pit_suction_counter = 0;
                if world.collision_at_world_px(cx, cy) == 0x00 {
                    self.last_safe_pos = self.pos;
                }
            }
            _ => {
                self.wading = false;
                self.in_tall_grass = false;
                self.pit_suction_counter = 0;
                if world.collision_at_world_px(cx, cy) == 0x00 {
                    self.last_safe_pos = self.pos;
                }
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
    // Exact `05:4771` `(dx, dy)` probe offsets for Up, Right, Down, Left, with a 1-pixel subpixel
    // tolerance fallback so subpixel stop positions (e.g. Left `cx - 5` vs `cx - 6`) never miss.
    let (probes, step_x, step_y): ([(i32, i32); 2], i32, i32) = match push_dir {
        Facing::Up => ([(0, -6), (0, -7)], 0, -1),
        Facing::Right => ([(4, 0), (5, 0)], 1, 0),
        Facing::Down => ([(0, 8), (0, 9)], 0, 1),
        Facing::Left => ([(-5, 0), (-6, 0)], -1, 0),
    };
    let mut matched = false;
    for (pdx, pdy) in probes {
        let px = cx + pdx;
        let py = cy + pdy;
        let col_type = world.collision_type_at_world_px(px, py);
        if let Some((_, _, _, tid)) = world.tile_at_world_px(px, py) {
            if data.cliff_ledge_direction(col_type, tid) == Some(push_dir) {
                matched = true;
                break;
            }
        }
    }
    if !matched {
        return None;
    }
    // Scan 20, 26, 34, or 42 px ahead for the first open dry landing spot past the cliff wall
    // (20 px cleanly clears half-tile ledges like `0x25` `col = 0x0A` without overshooting).
    for dist_px in [20i32, 26, 34, 42] {
        let land_x = pos.x_subpx + ((step_x * dist_px) << 8);
        let land_y = pos.y_subpx + ((step_y * dist_px) << 8);
        let lx = land_x >> 8;
        let ly = land_y >> 8;
        let lct = world.collision_type_at_world_px(lx, ly);
        let land_hazard = world
            .tile_at_world_px(lx, ly)
            .map_or(TileHazard::None, |(_, _, _, lt)| data.tile_hazard(lct, lt));
        if !matches!(land_hazard, TileHazard::Pit | TileHazard::DeepWater)
            && !collides_link_world(land_x, land_y, world)
        {
            let ticks = i32::from(CLIFF_JUMP_DURATION_TICKS);
            return Some((
                (step_x * dist_px * 256) / ticks,
                (step_y * dist_px * 256) / ticks,
            ));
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
/// SM83 Link `$DB00` collision table (`00:1517..00:1532`, where `0x10` pits & deep water are
/// walkable so Link can step into pits for `05:5DD9` suction or deep water for `05:436A` drowning).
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
    }
    false
}

/// Maps `(dx, dy)` input direction (`-1..=1`) to Capcom's 32-direction angle (`05:40E2` S / `05:40FE` A).
#[inline]
pub const fn input_delta_to_angle(dx: i32, dy: i32) -> u8 {
    match (dx, dy) {
        (0, -1) => 0x00,
        (1, -1) => 0x04,
        (1, 0) => 0x08,
        (1, 1) => 0x0C,
        (0, 1) => 0x10,
        (-1, 1) => 0x14,
        (-1, 0) => 0x18,
        (-1, -1) => 0x1C,
        _ => 0xFF,
    }
}

#[inline]
const fn angle_cardinal_delta(angle: u8) -> (i32, i32) {
    match angle {
        0x00 => (0, -1),
        0x08 => (1, 0),
        0x10 => (0, 1),
        0x18 => (-1, 0),
        _ => (0, 0),
    }
}

/// Exact Bank `05` `wallMaskTable[angle]` (`05:5CE0..05:5CFF` S / `05:5DEF..05:5E0E` A).
#[inline]
const fn wall_mask_for_angle(angle: u8) -> u8 {
    match angle & 0x1F {
        0x00 => 0xCF,
        0x01..=0x07 => 0xC3,
        0x08 => 0xF3,
        0x09..=0x0F => 0x33,
        0x10 => 0x3F,
        0x11..=0x17 => 0x3C,
        0x18 => 0xFC,
        _ => 0xCC,
    }
}

/// Computes Link's 8-point adjacent wall bitmask (`$D033`) via `05:5D53..05:5DC8` (S) /
/// `05:5E62..05:5EF1` (A) and `00:14BF`/`00:14D6` (`is_wall_probe_solid_for_link`).
pub fn compute_link_adjacent_walls(pos: WorldPos, world: &impl TileWorld) -> u8 {
    compute_link_adjacent_walls_for_game(pos, world, oracle_rom::GameId::Seasons)
}

/// Computes Link's 8-point adjacent wall bitmask (`$D033`), applying Ages' `05:5E8D`
/// post-filter (`0xDB => 0xC3`, `0xEE => 0xCC`) when `game == GameId::Ages`.
pub fn compute_link_adjacent_walls_for_game(
    pos: WorldPos,
    world: &impl TileWorld,
    game: oracle_rom::GameId,
) -> u8 {
    const PROBES: [(i32, i32, u8); 8] = [
        (-3, -3, 0x80), // Top-Left
        (2, -3, 0x40),  // Top-Right
        (-3, 7, 0x20),  // Bottom-Left
        (2, 7, 0x10),   // Bottom-Right
        (-5, 0, 0x08),  // Left-Top
        (-5, 5, 0x04),  // Left-Bottom
        (4, 0, 0x02),   // Right-Top
        (4, 5, 0x01),   // Right-Bottom
    ];
    let cx = pos.pixel_x();
    let cy = pos.pixel_y();
    let mut mask = 0u8;
    for (dx, dy, bit) in PROBES {
        let sx = cx + dx;
        let sy = cy + dy;
        let col_byte = world.collision_at_world_px(sx, sy);
        if is_wall_probe_solid_for_link(col_byte, sx.rem_euclid(16), sy.rem_euclid(16)) {
            mask |= bit;
        }
    }
    if game == oracle_rom::GameId::Ages {
        apply_ages_wall_post_filter(mask)
    } else {
        mask
    }
}

/// Exact Ages `05:5E8D` wall-mask post-filter (`0xDB => 0xC3`, `0xEE => 0xCC`).
#[inline]
pub const fn apply_ages_wall_post_filter(mask: u8) -> u8 {
    match mask {
        0xDB => 0xC3,
        0xEE => 0xCC,
        other => other,
    }
}

/// Exact Bank `05` `checkCornerNudge` (`05:5D00..05:5D52` S / `05:5E0F..05:5E61` A).
/// Only angles within ±1 of a cardinal (`00, 08, 10, 18`) can corner-nudge; pure diagonals never nudge.
#[inline]
pub const fn check_corner_nudge(angle: u8, walls: u8) -> Option<u8> {
    match angle & 0x1F {
        0x1F | 0x00 | 0x01 => {
            if (walls & 0xC3) == 0x80 {
                Some(0x08) // Nudge Right
            } else if (walls & 0xCC) == 0x40 {
                Some(0x18) // Nudge Left
            } else {
                None
            }
        }
        0x0F..=0x11 => {
            if (walls & 0x33) == 0x20 {
                Some(0x08) // Nudge Right
            } else if (walls & 0x3C) == 0x10 {
                Some(0x18) // Nudge Left
            } else {
                None
            }
        }
        0x07..=0x09 => {
            if (walls & 0xC3) == 0x01 {
                Some(0x00) // Nudge Up
            } else if (walls & 0x33) == 0x02 {
                Some(0x10) // Nudge Down
            } else {
                None
            }
        }
        0x17..=0x19 => {
            if (walls & 0xCC) == 0x04 {
                Some(0x00) // Nudge Up
            } else if (walls & 0x3C) == 0x08 {
                Some(0x10) // Nudge Down
            } else {
                None
            }
        }
        _ => None,
    }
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

    #[test]
    fn ages_wall_post_filter_05_5e8d() {
        assert_eq!(apply_ages_wall_post_filter(0xDB), 0xC3);
        assert_eq!(apply_ages_wall_post_filter(0xEE), 0xCC);
        assert_eq!(apply_ages_wall_post_filter(0x80), 0x80);
    }

    #[test]
    fn related_obj_parent_child_lifecycle() {
        struct ParentBehavior;
        impl EntityBehavior for ParentBehavior {
            fn step(&self, entity: &mut Entity, _ctx: &SimContext<'_>, events: &mut Vec<SimEvent>) {
                if entity.state == 0 {
                    entity.state = 1;
                    events.push(SimEvent::SpawnLinkedChild {
                        parent_id: entity.id,
                        request: EntitySpawnRequest {
                            kind: EntityKind::Part,
                            game: entity.game,
                            rom_id: 0x1A,
                            subid: 0,
                            var03: 0,
                            home_room: entity.home_room,
                            pos: entity.pos,
                            facing: Facing::Down,
                            flags: Default::default(),
                        },
                    });
                }
            }
        }

        struct ChildBehavior;
        impl EntityBehavior for ChildBehavior {
            fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
                if let Some(parent) = ctx.related_obj1(entity) {
                    entity.custom[0] = parent.pos.pixel_x();
                    entity.custom[1] = parent.pos.pixel_y();
                }
            }
        }

        let region = WorldRegion::Holodrum(oracle_world::Season::Spring);
        let mut sim = WorldSim::new();
        sim.registry.register_shared(EntityKind::Enemy, 0x0A, ParentBehavior);
        sim.registry.register_shared(EntityKind::Part, 0x1A, ChildBehavior);
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(20, 20));
        let world = OpenWorld;

        let parent_id = sim.spawn_entity(
            EntitySpawnRequest {
                kind: EntityKind::Enemy,
                game: oracle_rom::GameId::Seasons,
                rom_id: 0x0A,
                subid: 0,
                var03: 0,
                home_room: RoomCoord::new(0, 0),
                pos: WorldPos::from_pixels(64, 48),
                facing: Facing::Down,
                flags: Default::default(),
            },
            region,
            &link,
            &world,
        );

        // Tick 1: Parent spawns linked child Part, which runs on the same frame and reads parent's coords.
        sim.step(&mut link, PlayerInput::default(), region, &world);
        let parent = sim.entity(parent_id).expect("parent alive");
        let child_id = parent.related_obj2.expect("parent.related_obj2 set");
        let child = sim.entity(child_id).expect("child alive");
        assert_eq!(child.related_obj1, Some(parent_id));
        assert_eq!((child.custom[0], child.custom[1]), (64, 48));

        // Kill child -> parent.related_obj2 is automatically cleared on reap.
        sim.entity_mut(child_id).unwrap().alive = false;
        sim.step(&mut link, PlayerInput::default(), region, &world);
        assert!(sim.entity(child_id).is_none());
        assert_eq!(sim.entity(parent_id).unwrap().related_obj2, None);

        // Spawn a second linked child, kill parent -> child.related_obj1 is automatically cleared on reap.
        let child2_id = sim.spawn_linked_child(
            parent_id,
            EntitySpawnRequest {
                kind: EntityKind::Part,
                game: oracle_rom::GameId::Seasons,
                rom_id: 0x1A,
                subid: 0,
                var03: 0,
                home_room: RoomCoord::new(0, 0),
                pos: WorldPos::from_pixels(64, 48),
                facing: Facing::Down,
                flags: Default::default(),
            },
            region,
            &link,
            &world,
            &DefaultSimProvider,
        );
        assert_eq!(sim.entity(parent_id).unwrap().related_obj2, Some(child2_id));
        assert_eq!(sim.entity(child2_id).unwrap().related_obj1, Some(parent_id));

        sim.entity_mut(parent_id).unwrap().alive = false;
        sim.step(&mut link, PlayerInput::default(), region, &world);
        assert!(sim.entity(parent_id).is_none());
        assert_eq!(sim.entity(child2_id).unwrap().related_obj1, None);
    }

    #[test]
    fn entity_direction_preserves_raw_u8_values() {
        let req = EntitySpawnRequest {
            kind: EntityKind::Enemy,
            game: oracle_rom::GameId::Seasons,
            rom_id: 0x0D,
            subid: 0,
            var03: 0,
            home_room: RoomCoord::new(0, 0),
            pos: WorldPos::from_pixels(64, 64),
            facing: Facing::Right,
            flags: Default::default(),
        };
        let mut ent = Entity::new(EntityId(1), req, true);
        assert_eq!(ent.direction, 1);
        assert_eq!(ent.facing(), Facing::Right);

        ent.direction = 0xFF;
        assert_eq!(ent.direction, 0xFF);
        assert_eq!(ent.facing(), Facing::Down);

        for (raw, expected) in [
            (4u8, Facing::Up),
            (5u8, Facing::Right),
            (6u8, Facing::Down),
            (7u8, Facing::Left),
        ] {
            ent.direction = raw;
            assert_eq!(ent.direction, raw);
            assert_eq!(ent.facing(), expected);
        }
    }

    #[test]
    fn airborne_enemy_contact_damage_immunity() {
        assert!(world_sim::z_heights_overlap(0, 0));
        assert!(!world_sim::z_heights_overlap(0, 10 << 8));
        assert!(!world_sim::z_heights_overlap(8 << 8, 0));
        assert!(world_sim::z_heights_overlap(12 << 8, 12 << 8));

        let region = WorldRegion::Holodrum(oracle_world::Season::Spring);
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(64, 64));
        let initial_hearts = link.hearts_quarter;
        let world = OpenWorld;

        let enemy_id = sim.spawn_entity(
            EntitySpawnRequest {
                kind: EntityKind::Enemy,
                game: oracle_rom::GameId::Seasons,
                rom_id: 0x30,
                subid: 0,
                var03: 0,
                home_room: RoomCoord::new(0, 0),
                pos: WorldPos::from_pixels(64, 64),
                facing: Facing::Down,
                flags: Default::default(),
            },
            region,
            &link,
            &world,
        );

        // Airborne enemy (`z_subpx = 12 px`) does not damage grounded Link (`z_subpx = 0`).
        sim.entity_mut(enemy_id).unwrap().z_subpx = 12 << 8;
        sim.step(&mut link, PlayerInput::default(), region, &world);
        assert_eq!(link.hearts_quarter, initial_hearts);
        assert_eq!(link.invuln_timer, 0);

        // Grounded enemy (`z_subpx = 0`) deals contact damage.
        sim.entity_mut(enemy_id).unwrap().z_subpx = 0;
        sim.step(&mut link, PlayerInput::default(), region, &world);
        assert!(link.hearts_quarter < initial_hearts);
    }
}
