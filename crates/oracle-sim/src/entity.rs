//! Core entity model, hitboxes, combat damage types, simulation events, and the extensible
//! `EntityBehavior` / `BehaviorRegistry` dispatch table for `oracle-sim`.
//!
//! Designed so Phase 3B+ enemy AI, NPC interactions, dungeon parts, pickups, and projectiles can
//! each live in isolated modules and register cleanly against `(Option<GameId>, EntityKind, u8)`.

use std::cell::Cell;
use std::collections::HashMap;

use oracle_rom::enemies::{EnemyStatEntry, PartStatEntry};
use oracle_rom::objects::{EnemySpawnFlags, ObjectKind};
use oracle_rom::sprites::Facing;
use oracle_rom::GameId;
use oracle_world::{RoomCoord, WorldRegion};

use crate::rng::OracleRng;
use crate::tile_world::SimDataProvider;
use crate::{CollisionWorld, LinkState, WorldPos};

/// Monotonic handle identifying a live entity inside `WorldSim`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityId(pub u32);

/// Broad entity category, extending Capcom's 3 WRAM object pools (`Interaction`, `Enemy`, `Part`)
/// with native runtime pools for pickups, projectiles, and particles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityKind {
    Interaction,
    Enemy,
    Part,
    Pickup,
    Projectile,
    Particle,
}

impl From<ObjectKind> for EntityKind {
    fn from(kind: ObjectKind) -> Self {
        match kind {
            ObjectKind::Interaction => Self::Interaction,
            ObjectKind::Enemy => Self::Enemy,
            ObjectKind::Part => Self::Part,
        }
    }
}

/// Axis-aligned bounding box in world pixels relative to an entity's center `(pos.pixel_x(), pos.pixel_y())`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hitbox {
    pub offset_x: i32,
    pub offset_y: i32,
    pub half_w: i32,
    pub half_h: i32,
}

impl Hitbox {
    pub const ZERO: Self = Self {
        offset_x: 0,
        offset_y: 0,
        half_w: 0,
        half_h: 0,
    };

    pub const fn centered(half_w: i32, half_h: i32) -> Self {
        Self {
            offset_x: 0,
            offset_y: 0,
            half_w,
            half_h,
        }
    }

    /// Returns `(min_x, min_y, max_x, max_y)` in world pixels.
    pub const fn aabb_at(self, pos: WorldPos) -> (i32, i32, i32, i32) {
        let cx = pos.pixel_x() + self.offset_x;
        let cy = pos.pixel_y() + self.offset_y;
        (cx - self.half_w, cy - self.half_h, cx + self.half_w, cy + self.half_h)
    }

    pub const fn is_empty(self) -> bool {
        self.half_w <= 0 || self.half_h <= 0
    }

    /// Returns true if two hitboxes at `pos_a` and `pos_b` overlap under exact SM83
    /// `checkObjectsCollided` (`00:1BCA..00:1BED`) half-open bounds `[-sum, sum)`.
    pub const fn overlaps(self, pos_a: WorldPos, other: Self, pos_b: WorldPos) -> bool {
        if self.is_empty() || other.is_empty() {
            return false;
        }
        let sum_x = self.half_w + other.half_w;
        let sum_y = self.half_h + other.half_h;
        let dx = (pos_b.pixel_x() + other.offset_x) - (pos_a.pixel_x() + self.offset_x);
        let dy = (pos_b.pixel_y() + other.offset_y) - (pos_a.pixel_y() + self.offset_y);
        dx >= -sum_x && dx < sum_x && dy >= -sum_y && dy < sum_y
    }
}

/// Source category for combat damage so behaviors can distinguish sword vs boomerang vs fire, etc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DamageSource {
    PlayerSword,
    PlayerProjectile,
    PlayerBomb,
    PlayerThrown,
    PlayerFire,
    PlayerGale,
    EnemyContact,
    EnemyProjectile,
    Hazard,
}

/// Well-known `EntityKind::Projectile` / `EntityKind::Particle` runtime IDs for Track C1 items.
pub const ITEM_ENT_BOMB: u8 = 0xE0;
pub const ITEM_ENT_EXPLOSION: u8 = 0xE1;
pub const ITEM_ENT_THROWN_TILE: u8 = 0xE2;
pub const ITEM_ENT_EMBER_FIRE: u8 = 0xE3;
pub const ITEM_ENT_SCENT_SEED: u8 = 0xE4;
pub const ITEM_ENT_GALE_WIND: u8 = 0xE5;
pub const ITEM_ENT_PEGASUS_DUST: u8 = 0xE6;
pub const ITEM_ENT_MYSTERY_SEED: u8 = 0xE7;

/// Damage & knockback payload delivered to an entity or Link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamageEvent {
    pub amount: i16,
    pub knockback_vx: i32,
    pub knockback_vy: i32,
    pub source: DamageSource,
}

/// Request to spawn a new runtime entity (projectile, pickup, particle, etc.) via `SimEvent`.
#[derive(Debug, Clone)]
pub struct EntitySpawnRequest {
    pub kind: EntityKind,
    pub game: GameId,
    pub rom_id: u8,
    pub subid: u8,
    pub var03: u8,
    pub home_room: RoomCoord,
    pub pos: WorldPos,
    pub facing: Facing,
    pub flags: EnemySpawnFlags,
}

/// Side-effect commands emitted during entity ticks and processed deterministically by `WorldSim`.
#[derive(Debug, Clone)]
pub enum SimEvent {
    SpawnEntity(EntitySpawnRequest),
    /// Spawns a linked child entity and links `parent.related_obj2 = Some(child_id)` and
    /// `child.related_obj1 = Some(parent_id)` (SM83 `0C:46F5`/`4789` S, `0D:46D6`/`476A` A).
    SpawnLinkedChild {
        parent_id: EntityId,
        request: EntitySpawnRequest,
    },
    /// Explicitly sets or clears `related_obj1` on `target_id`.
    SetRelatedObj1 {
        target_id: EntityId,
        related: Option<EntityId>,
    },
    /// Explicitly sets or clears `related_obj2` on `target_id`.
    SetRelatedObj2 {
        target_id: EntityId,
        related: Option<EntityId>,
    },
    DamageLink {
        quarter_hearts: u8,
        knockback_vx: i32,
        knockback_vy: i32,
    },
    HealLinkQuarterHearts(u8),
    GiveLinkRupees(u16),
    GiveLinkKeys(u8),
    /// Requests the host world/renderer to replace a room metatile (e.g., cut bush -> stump/grass,
    /// pushed block, opened chest, lit torch, pressed floor switch, unlocked door).
    ReplaceTile {
        room: RoomCoord,
        col: u8,
        row: u8,
        new_tile_id: u8,
    },
    /// Sets one or more persistent `wRoomFlags` bits (`oracle_world::ROOMFLAG_BIT_*`) on `room`.
    SetRoomFlag {
        room: RoomCoord,
        flag_mask: u8,
    },
    /// Sets a persistent global story flag (`0..=127`) in `wGlobalFlags`.
    SetGlobalFlag(u8),
    /// Requests a Capcom sound effect ID (ready for Phase 5 `oracle-audio`).
    PlaySfx(u8),
    /// Requests displaying a decoded ROM dialogue or item-get box (`TX_GGII`).
    ShowText {
        group: u8,
        index: u8,
        item_get: bool,
    },
    /// Deducts Rupees from Link (e.g., shop purchase flow).
    SpendRupees(u16),
    /// Grants an authentic ROM treasure `(treasure_id, subid)` to Link (script `giveitem` / shop).
    GiveTreasure {
        treasure_id: u8,
        subid: u8,
    },
    /// Locks or unlocks player movement/menu input during scripted cutscenes (`0xB8..=0xBE`).
    SetInputLock(bool),
}

/// Live entity instance simulated at 60 Hz across active widescreen rooms.
#[derive(Debug, Clone)]
pub struct Entity {
    pub id: EntityId,
    pub kind: EntityKind,
    pub game: GameId,
    /// Original ROM ID (`enemy_id`, `interaction_id`, `part_id`, or custom pickup/particle ID).
    pub rom_id: u8,
    pub subid: u8,
    pub var03: u8,
    /// Room that originally spawned this entity (for widescreen streaming lifetime).
    pub home_room: RoomCoord,
    pub pos: WorldPos,
    pub prev_pos: WorldPos,
    pub vel_x: i32,
    pub vel_y: i32,
    /// Vertical height above ground in 24.8 subpixels (for jumps, bouncing drops, flying enemies).
    pub z_subpx: i32,
    pub vel_z: i32,
    /// Raw SM83 `$Dx88` (`direction`) byte: `0..=3` cardinal, `4..=7` charge/special animations
    /// (e.g. Lynel `0x0D`), or `0xFF` unset (e.g. Rope `0x10` before first horizontal move).
    pub direction: u8,
    /// GBC `relatedObj1` (`$96..$97` Enemy / `$D6..$D7` Part / `$56..$57` Interaction):
    /// stable handle to a linked parent/peer entity.
    pub related_obj1: Option<EntityId>,
    /// GBC `relatedObj2` (`$98..$99` Enemy / `$D8..$D9` Part / `$58..$59` Interaction):
    /// stable handle to a linked child/peer entity.
    pub related_obj2: Option<EntityId>,
    pub hp: i16,
    pub max_hp: i16,
    /// Contact damage dealt to Link in quarter-hearts (populated from Bank `3F` `enemyStatTable`).
    pub contact_damage: u8,
    pub invuln_timer: u8,
    pub knockback_timer: u8,
    pub state: u8,
    pub substate: u8,
    /// GBC `$Dx05` (`state2`): secondary state machine index.
    pub state2: u8,
    /// GBC `$Dx06` (`counter1`): primary frame countdown timer.
    pub counter1: u8,
    /// GBC `$Dx07` (`counter2`): secondary frame countdown timer.
    pub counter2: u8,
    /// GBC `$Dx09` (`angle`): 32-direction movement angle (`0x00..=0x1F`, or `0xFF` stationary).
    pub angle: u8,
    /// GBC `$Dx10` (`speed`): Bank `03` speed units (e.g. `$28` = `1.0 px/tick`).
    pub speed: u8,
    /// GBC `$Dx1C` (`oamFlags`): active OAM palette/attributes.
    pub oam_flags: u8,
    /// GBC `$Dx1D` (`oamTileIndexBase`): base VRAM tile index added to OAM pieces.
    pub oam_tile_base: u8,
    pub timer: u16,
    pub anim_frame: u8,
    pub hitbox: Hitbox,
    pub flags: EnemySpawnFlags,
    /// Whether this entity was spawned with concrete world coordinates (vs `$F1` position-less trigger).
    pub has_position: bool,
    pub alive: bool,
    /// Deterministic per-entity scratch registers (matching GBC `var30..var3f` without heap allocs).
    pub custom: [i32; 4],
    /// Exact GBC `$Dx30..$Dx3F` byte registers (`var30..=var3f`).
    pub vars_30_3f: [u8; 16],
    /// Original GBC WRAM address when loaded from a WRAM snapshot (e.g. `0xD080`), else `0`.
    pub wram_addr: u16,
}

impl Entity {
    /// Creates a new entity with sensible defaults for its `EntityKind`.
    pub fn new(id: EntityId, req: EntitySpawnRequest, has_position: bool) -> Self {
        let (default_hp, default_hitbox) = match req.kind {
            EntityKind::Enemy => (2, Hitbox::centered(6, 6)),
            EntityKind::Interaction => (1, Hitbox::centered(7, 7)),
            EntityKind::Part => (1, Hitbox::centered(6, 6)),
            EntityKind::Pickup => (1, Hitbox::centered(5, 5)),
            EntityKind::Projectile => (1, Hitbox::centered(4, 4)),
            EntityKind::Particle => (1, Hitbox::ZERO),
        };
        Self {
            id,
            kind: req.kind,
            game: req.game,
            rom_id: req.rom_id,
            subid: req.subid,
            var03: req.var03,
            home_room: req.home_room,
            pos: req.pos,
            prev_pos: req.pos,
            vel_x: 0,
            vel_y: 0,
            z_subpx: 0,
            vel_z: 0,
            direction: req.facing.index() as u8,
            related_obj1: None,
            related_obj2: None,
            hp: default_hp,
            max_hp: default_hp,
            contact_damage: if matches!(req.kind, EntityKind::Enemy | EntityKind::Projectile) {
                2
            } else {
                0
            },
            invuln_timer: 0,
            knockback_timer: 0,
            state: 0,
            substate: 0,
            state2: 0,
            counter1: 0,
            counter2: 0,
            angle: 0xFF,
            speed: 0,
            oam_flags: 0,
            oam_tile_base: 0,
            timer: 0,
            anim_frame: 0,
            hitbox: default_hitbox,
            flags: req.flags,
            has_position,
            alive: true,
            custom: [0; 4],
            vars_30_3f: [0; 16],
            wram_addr: 0,
        }
    }

    /// Cardinal `Facing` derived from the raw SM83 `direction` byte (`$88`).
    /// Maps `0..=3` and `4..=7` via `direction & 3`; `0xFF` (unset) defaults to `Facing::Down`.
    #[inline]
    pub const fn facing(&self) -> Facing {
        if self.direction == 0xFF {
            Facing::Down
        } else {
            Facing::from_index(self.direction)
        }
    }

    /// Sets `direction` from a cardinal `Facing` (`0..=3`).
    #[inline]
    pub const fn set_facing(&mut self, facing: Facing) {
        self.direction = facing.index() as u8;
    }

    /// Interpolated world pixel position `(x, y)` for high-refresh-rate rendering.
    pub fn interpolated_pos(&self, alpha: f32) -> (f32, f32) {
        let (x0, y0) = self.prev_pos.to_pixels_f32();
        let (x1, y1) = self.pos.to_pixels_f32();
        (x0 + (x1 - x0) * alpha, y0 + (y1 - y0) * alpha)
    }

    /// Returns the room currently containing this entity's center.
    pub fn current_room(&self, region: WorldRegion) -> RoomCoord {
        let (rw, rh) = region.room_pixel_size();
        let col = self.pos.pixel_x().div_euclid(rw).clamp(0, 15) as u8;
        let row = self.pos.pixel_y().div_euclid(rh).clamp(0, 15) as u8;
        RoomCoord::new(col, row)
    }

    /// Applies decoded Bank `3F` `EnemyStatEntry` values (HP, contact damage, collision radius)
    /// directly onto this entity. Non-visual spawner/controller enemies (`gfx_id == 0` with
    /// `contact_damage == 0`, like `0x59`/`0x5A`) are kept passive.
    pub fn apply_enemy_stats(&mut self, stats: EnemyStatEntry) {
        let hp = i16::from(stats.health.max(1));
        self.hp = hp;
        self.max_hp = hp;
        self.contact_damage = if stats.gfx_id == 0 {
            0
        } else {
            stats.contact_damage_quarter_hearts
        };
        let rx = i32::from(stats.collision_radius_x).max(3);
        let ry = i32::from(stats.collision_radius_y).max(3);
        self.oam_flags = stats.oam_flags;
        self.oam_tile_base = stats.oam_tile_base;
        self.hitbox = if stats.gfx_id == 0 {
            Hitbox::ZERO
        } else {
            Hitbox::centered(rx, ry)
        };
    }

    /// Applies decoded Bank `3F` `PartStatEntry` collision radii, damage, and OAM defaults.
    pub fn apply_part_stats(&mut self, stats: PartStatEntry) {
        if stats.contact_damage_quarter_hearts > 0 {
            self.contact_damage = stats.contact_damage_quarter_hearts;
        }
        self.oam_flags = stats.oam_flags;
        self.oam_tile_base = stats.oam_tile_base;
        self.hitbox = if !stats.collision_enabled
            || stats.collision_radius_x == 0
            || stats.collision_radius_y == 0
        {
            Hitbox::ZERO
        } else {
            Hitbox::centered(
                i32::from(stats.collision_radius_x),
                i32::from(stats.collision_radius_y),
            )
        };
    }

    /// Returns true if this entity is a combat-targetable enemy (excluding `0x59` item-drop spawners).
    pub const fn is_damageable_enemy(&self) -> bool {
        matches!(self.kind, EntityKind::Enemy) && self.rom_id != 0x59 && self.has_position
    }

    /// Returns true if touching this entity should deal contact damage to Link.
    pub const fn deals_contact_damage(&self) -> bool {
        self.alive
            && self.has_position
            && self.contact_damage > 0
            && matches!(self.kind, EntityKind::Enemy | EntityKind::Projectile)
            && self.rom_id != 0x59
    }

    /// Standard Capcom-style damage helper: applies HP loss, invulnerability frames, and knockback.
    /// Returns `true` if the hit was fatal (`hp <= 0`).
    pub fn apply_damage(&mut self, dmg: DamageEvent) -> bool {
        if self.invuln_timer > 0 || !self.alive {
            return false;
        }
        self.hp -= dmg.amount;
        // Authentic Capcom enemy invulnerability duration (~28 ticks = 4 crisp 4-tick OBJ[5] flashes
        // starting immediately on impact since `28 & 4 != 0`).
        self.invuln_timer = 28;
        self.knockback_timer = 10;
        self.vel_x = dmg.knockback_vx;
        self.vel_y = dmg.knockback_vy;
        if self.hp <= 0 {
            self.alive = false;
            true
        } else {
            false
        }
    }
}

/// Zero-allocation read-only lookup across live entities in `WorldSim` during a tick.
#[derive(Clone, Copy)]
pub struct EntityLookup<'a> {
    pub before: &'a [Entity],
    pub after: &'a [Entity],
}

impl<'a> EntityLookup<'a> {
    pub const EMPTY: Self = Self {
        before: &[],
        after: &[],
    };

    pub const fn from_slice(entities: &'a [Entity]) -> Self {
        Self {
            before: entities,
            after: &[],
        }
    }

    pub fn get(&self, id: EntityId) -> Option<&'a Entity> {
        self.before
            .iter()
            .chain(self.after.iter())
            .find(|e| e.id == id && e.alive)
    }

    pub fn is_alive(&self, id: EntityId) -> bool {
        self.get(id).is_some()
    }
}

/// Read-only context passed into every `EntityBehavior` callback during a 60 Hz tick.
pub struct SimContext<'a> {
    pub tick: u64,
    pub frame_counter: u8,
    pub room_size_px: (i32, i32),
    pub region: WorldRegion,
    pub link: &'a LinkState,
    pub world: &'a dyn CollisionWorld,
    pub data: &'a dyn SimDataProvider,
    pub rng: &'a Cell<OracleRng>,
    pub entities: EntityLookup<'a>,
}

impl<'a> SimContext<'a> {
    /// Looks up a live entity by `EntityId`.
    #[inline]
    pub fn entity(&self, id: EntityId) -> Option<&'a Entity> {
        self.entities.get(id)
    }

    /// Returns `true` if `id` refers to a currently live entity.
    #[inline]
    pub fn is_entity_alive(&self, id: EntityId) -> bool {
        self.entities.is_alive(id)
    }

    /// Returns the live entity referenced by `entity.related_obj1`, if any.
    #[inline]
    pub fn related_obj1(&self, entity: &Entity) -> Option<&'a Entity> {
        entity.related_obj1.and_then(|id| self.entities.get(id))
    }

    /// Returns the live entity referenced by `entity.related_obj2`, if any.
    #[inline]
    pub fn related_obj2(&self, entity: &Entity) -> Option<&'a Entity> {
        entity.related_obj2.and_then(|id| self.entities.get(id))
    }

    /// Advances the shared Bank `00` SM83 RNG (`$FF94/$FF95`) and returns the next random byte.
    #[inline]
    pub fn next_random_byte(&self) -> u8 {
        let mut r = self.rng.get();
        let out = r.next_byte();
        self.rng.set(r);
        out
    }

    /// Advances the shared Bank `00` SM83 RNG (`$FF94/$FF95`) and returns `(A, H, L)` after `3 * HL`.
    #[inline]
    pub fn next_random_ahl(&self) -> (u8, u8, u8) {
        let mut r = self.rng.get();
        let out = r.next_byte_with_hl();
        self.rng.set(r);
        out
    }
}

/// Behavior hook implemented by individual enemy AI, NPCs, parts, pickups, and projectiles.
pub trait EntityBehavior: Send + Sync {
    /// Called once immediately after an entity is spawned into `WorldSim`.
    fn on_spawn(&self, _entity: &mut Entity, _ctx: &SimContext<'_>) {}

    /// Advances the entity by one deterministic 60 Hz tick.
    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, events: &mut Vec<SimEvent>);

    /// Called when the entity takes damage (e.g., Link's sword or projectile).
    fn on_damaged(&self, entity: &mut Entity, dmg: DamageEvent, _events: &mut Vec<SimEvent>) {
        entity.apply_damage(dmg);
    }
}

/// Default idle/knockback fallback behavior for ROM entities whose bespoke AI isn't registered yet.
struct DefaultBehavior;

impl EntityBehavior for DefaultBehavior {
    fn step(&self, entity: &mut Entity, ctx: &SimContext<'_>, _events: &mut Vec<SimEvent>) {
        entity.timer = entity.timer.wrapping_add(1);

        // Any transient particle (`Interaction 0x00` leaves, grass, sparks, etc.) without a
        // bespoke handler plays its 8-frame (32-tick) OAM animation in place and expires cleanly.
        if entity.kind == EntityKind::Particle {
            entity.anim_frame = ((entity.timer - 1) / 4).min(7) as u8;
            if entity.timer >= 32 {
                entity.alive = false;
            }
            return;
        }

        entity.anim_frame = ((entity.timer / 16) & 1) as u8;

        if entity.knockback_timer > 0 {
            entity.knockback_timer -= 1;
            let next_x = entity.pos.x_subpx + entity.vel_x;
            let next_y = entity.pos.y_subpx + entity.vel_y;
            if ctx.world.collision_at_world_px(next_x >> 8, entity.pos.pixel_y()) == 0 {
                entity.pos.x_subpx = next_x;
            }
            if ctx.world.collision_at_world_px(entity.pos.pixel_x(), next_y >> 8) == 0 {
                entity.pos.y_subpx = next_y;
            }
            if entity.knockback_timer == 0 {
                entity.vel_x = 0;
                entity.vel_y = 0;
            }
        }
    }
}

/// Dispatch registry mapping `(Option<GameId>, EntityKind, rom_id)` to concrete `EntityBehavior`
/// implementations. Game-specific entries override shared cross-game entries.
pub struct BehaviorRegistry {
    behaviors: HashMap<(Option<GameId>, EntityKind, u8), Box<dyn EntityBehavior>>,
    fallback: DefaultBehavior,
}

impl Default for BehaviorRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl BehaviorRegistry {
    pub fn new() -> Self {
        Self {
            behaviors: HashMap::new(),
            fallback: DefaultBehavior,
        }
    }

    /// Registers a shared behavior that applies to both Oracle of Seasons and Oracle of Ages.
    pub fn register_shared(
        &mut self,
        kind: EntityKind,
        rom_id: u8,
        behavior: impl EntityBehavior + 'static,
    ) {
        self.behaviors
            .insert((None, kind, rom_id), Box::new(behavior));
    }

    /// Registers a game-specific behavior overriding any shared handler for `(game, kind, rom_id)`.
    pub fn register_for_game(
        &mut self,
        game: GameId,
        kind: EntityKind,
        rom_id: u8,
        behavior: impl EntityBehavior + 'static,
    ) {
        self.behaviors
            .insert((Some(game), kind, rom_id), Box::new(behavior));
    }

    /// Resolves the active behavior for an entity (game-specific -> shared -> fallback).
    pub fn resolve(&self, entity: &Entity) -> &dyn EntityBehavior {
        if let Some(b) = self
            .behaviors
            .get(&(Some(entity.game), entity.kind, entity.rom_id))
        {
            return b.as_ref();
        }
        if let Some(b) = self.behaviors.get(&(None, entity.kind, entity.rom_id)) {
            return b.as_ref();
        }
        &self.fallback
    }
}
