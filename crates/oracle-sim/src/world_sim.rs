//! Multi-room widescreen world simulation (`WorldSim`): streams active ROM room objects across
//! the visible widescreen room window, applies Bank `3F` enemy stats, steps Link and all live
//! entities deterministically at 60 Hz, resolves Wooden Sword tile cutting & enemy/projectile
//! combat, rolls authentic ROM item drops, and processes `SimEvent` commands.

use std::collections::HashSet;

use oracle_rom::objects::{ObjectPosition, RoomObjectList, RoomObjectSpawn};
use oracle_rom::sprites::Facing;
use oracle_rom::GameId;
use oracle_world::{RoomCoord, WorldRegion};

use crate::behaviors::{
    register_core_behaviors, INTERACTION_KILL_ENEMY_PUFF, PART_PICKUP,
};
use crate::entity::{
    BehaviorRegistry, DamageEvent, DamageSource, Entity, EntityId, EntityKind, EntitySpawnRequest,
    SimContext, SimEvent,
};
use crate::tile_world::{DefaultSimProvider, SimDataProvider, TileWorld};
use crate::{CollisionWorld, LinkState, PlayerInput, WorldPos};

/// Read-only provider supplying parsed `RoomObjectList` data for rooms entering the active window.
/// Decouples `oracle-sim` from ROM file I/O and GPU caches so tests can run completely headless.
pub trait RoomObjectProvider {
    fn game_id(&self) -> GameId;
    fn room_objects(&self, room: RoomCoord) -> Option<RoomObjectList>;
    /// Returns true if room flag bit 7 ("after event") is set for `room`.
    fn is_room_after_event(&self, _room: RoomCoord) -> bool {
        false
    }
}

/// Deterministic, multi-room entity & combat coordinator for a single active game world/region.
pub struct WorldSim {
    pub tick: u64,
    next_entity_id: u32,
    drop_rng: u64,
    active_rooms: HashSet<RoomCoord>,
    cut_tiles_this_swing: HashSet<(RoomCoord, u8, u8)>,
    entities: Vec<Entity>,
    pub registry: BehaviorRegistry,
}

impl Default for WorldSim {
    fn default() -> Self {
        Self::new()
    }
}

impl WorldSim {
    pub fn new() -> Self {
        let mut registry = BehaviorRegistry::new();
        register_core_behaviors(&mut registry);
        Self {
            tick: 0,
            next_entity_id: 1,
            drop_rng: splitmix_seed(0x00A2_7E8E),
            active_rooms: HashSet::new(),
            cut_tiles_this_swing: HashSet::new(),
            entities: Vec::new(),
            registry,
        }
    }

    /// Sets the deterministic RNG seed used for item drop rolls (useful in headless tests).
    pub fn set_drop_rng_seed(&mut self, seed: u64) {
        self.drop_rng = splitmix_seed(seed);
    }

    /// Clears all streamed rooms and live entities (called when switching games, groups, or seasons).
    pub fn reset(&mut self) {
        self.active_rooms.clear();
        self.cut_tiles_this_swing.clear();
        self.entities.clear();
    }

    pub fn entities(&self) -> &[Entity] {
        &self.entities
    }

    pub fn entities_mut(&mut self) -> &mut [Entity] {
        &mut self.entities
    }

    pub fn active_room_count(&self) -> usize {
        self.active_rooms.len()
    }

    pub fn entity_count_in_room(&self, room: RoomCoord, region: WorldRegion) -> usize {
        self.entities
            .iter()
            .filter(|e| e.alive && e.current_room(region) == room)
            .count()
    }

    /// Synchronizes the live entity set with `desired_rooms` using `DefaultSimProvider`.
    pub fn sync_active_rooms(
        &mut self,
        region: WorldRegion,
        desired_rooms: &[RoomCoord],
        room_state: u8,
        link: &LinkState,
        provider: &impl RoomObjectProvider,
        world: &impl CollisionWorld,
    ) {
        let wrapper = CollisionOnlyWorld(world);
        self.sync_active_rooms_with_data(
            region,
            desired_rooms,
            room_state,
            link,
            provider,
            &wrapper,
            &DefaultSimProvider,
        );
    }

    /// Synchronizes the live entity set with the current widescreen streaming window (`desired_rooms`),
    /// applying Bank `3F` ROM enemy stats via `data` and SM83 `10:608A` terrain validation via `world`.
    ///
    /// - Newly visible rooms spawn their active ROM objects (`RoomObjectList::active_spawns`).
    /// - Entities leave simulation only once BOTH their `home_room` AND their `current_room` are
    ///   outside `desired_rooms`, allowing enemies/projectiles to seamlessly cross room borders!
    #[allow(clippy::too_many_arguments)]
    pub fn sync_active_rooms_with_data(
        &mut self,
        region: WorldRegion,
        desired_rooms: &[RoomCoord],
        room_state: u8,
        link: &LinkState,
        provider: &impl RoomObjectProvider,
        world: &impl TileWorld,
        data: &dyn SimDataProvider,
    ) {
        let desired_set: HashSet<RoomCoord> = desired_rooms.iter().copied().collect();

        // Despawn entities whose home room AND current room have both left the streaming window.
        self.entities.retain(|e| {
            e.alive
                && (desired_set.contains(&e.home_room)
                    || desired_set.contains(&e.current_room(region)))
        });

        // Remove rooms no longer in the window from `active_rooms`.
        self.active_rooms.retain(|r| desired_set.contains(r));

        // Spawn objects for newly entered rooms in deterministic sorted order.
        let mut newly_entered: Vec<RoomCoord> = desired_rooms
            .iter()
            .copied()
            .filter(|r| !self.active_rooms.contains(r))
            .collect();
        newly_entered.sort_by_key(|r| (r.row, r.col));
        newly_entered.dedup();

        let game = provider.game_id();
        let (rw, rh) = region.room_pixel_size();

        for room in newly_entered {
            self.active_rooms.insert(room);
            let Some(list) = provider.room_objects(room) else {
                continue;
            };
            let after_event = provider.is_room_after_event(room);
            let origin_x = i32::from(room.col) * rw;
            let origin_y = i32::from(room.row) * rh;

            // Deterministic room-seeded PRNG for `$F6` random-position enemies.
            let mut rng = splitmix_seed(
                (u64::from(room.to_room_index()) << 16)
                    | (u64::from(room_state) << 8)
                    | u64::from(list.group),
            );

            for spawn in list.active_spawns(room_state, after_event) {
                self.spawn_from_rom_entry(
                    game,
                    region,
                    room,
                    origin_x,
                    origin_y,
                    spawn,
                    &mut rng,
                    link,
                    world,
                    data,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_from_rom_entry(
        &mut self,
        game: GameId,
        region: WorldRegion,
        room: RoomCoord,
        origin_x: i32,
        origin_y: i32,
        spawn: &RoomObjectSpawn,
        rng: &mut u64,
        link: &LinkState,
        world: &impl TileWorld,
        data: &dyn SimDataProvider,
    ) {
        let kind = EntityKind::from(spawn.kind);
        let (rw, rh) = region.room_pixel_size();
        match spawn.position {
            ObjectPosition::None => {
                let req = EntitySpawnRequest {
                    kind,
                    game,
                    rom_id: spawn.id,
                    subid: spawn.subid,
                    var03: spawn.var03.unwrap_or(0),
                    home_room: room,
                    pos: WorldPos::from_pixels(origin_x, origin_y),
                    facing: Facing::Down,
                    flags: spawn.flags,
                };
                self.spawn_entity_internal(req, false, region, link, world, data);
            }
            ObjectPosition::Exact { x, y } => {
                // On GBC, room coordinates outside `[0..rw, 0..rh)` (such as `y = 0xF8` off-screen
                // script actors in Seasons `g0 rA7`) are invisible off-screen until a script moves
                // them; never let them spill across room borders in widescreen mode!
                let in_room = i32::from(x) < rw && i32::from(y) < rh;
                let req = EntitySpawnRequest {
                    kind,
                    game,
                    rom_id: spawn.id,
                    subid: spawn.subid,
                    var03: spawn.var03.unwrap_or(0),
                    home_room: room,
                    pos: WorldPos::from_pixels(origin_x + i32::from(x), origin_y + i32::from(y)),
                    facing: Facing::Down,
                    flags: spawn.flags,
                };
                self.spawn_entity_internal(req, in_room, region, link, world, data);
            }
            ObjectPosition::Random { count } => {
                let tiles_w = (rw / 16).max(1);
                let tiles_h = (rh / 16).max(1);
                let mut used_tiles: Vec<(i32, i32)> = Vec::new();
                let water_only = matches!(kind, EntityKind::Enemy) && is_water_enemy(spawn.id);

                for _ in 0..count {
                    let pos = pick_random_spawn_tile(
                        origin_x,
                        origin_y,
                        tiles_w,
                        tiles_h,
                        water_only,
                        &used_tiles,
                        rng,
                        world,
                    );
                    if let Some((tx, ty)) = pos {
                        used_tiles.push((tx, ty));
                        let wx = origin_x + tx * 16 + 8;
                        let wy = origin_y + ty * 16 + 8;
                        let req = EntitySpawnRequest {
                            kind,
                            game,
                            rom_id: spawn.id,
                            subid: spawn.subid,
                            var03: spawn.var03.unwrap_or(0),
                            home_room: room,
                            pos: WorldPos::from_pixels(wx, wy),
                            facing: Facing::Down,
                            flags: spawn.flags,
                        };
                        self.spawn_entity_internal(req, true, region, link, world, data);
                    }
                }
            }
        }
    }

    fn spawn_entity_internal(
        &mut self,
        req: EntitySpawnRequest,
        has_position: bool,
        region: WorldRegion,
        link: &LinkState,
        world: &impl CollisionWorld,
        data: &dyn SimDataProvider,
    ) -> EntityId {
        let id = EntityId(self.next_entity_id);
        self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
        let mut entity = Entity::new(id, req, has_position);
        if matches!(entity.kind, EntityKind::Enemy) && entity.rom_id != 0x59 {
            if let Some(stats) = data.enemy_stats(entity.rom_id, entity.subid) {
                entity.apply_enemy_stats(stats);
            }
        }
        let ctx = SimContext {
            tick: self.tick,
            region,
            link,
            world,
            data,
        };
        let behavior = self.registry.resolve(&entity);
        behavior.on_spawn(&mut entity, &ctx);
        self.entities.push(entity);
        id
    }

    /// Spawns a runtime entity directly using `DefaultSimProvider`.
    pub fn spawn_entity(
        &mut self,
        req: EntitySpawnRequest,
        region: WorldRegion,
        link: &LinkState,
        world: &impl CollisionWorld,
    ) -> EntityId {
        self.spawn_entity_with_data(req, region, link, world, &DefaultSimProvider)
    }

    /// Spawns a runtime entity directly with ROM-backed stats via `data`.
    pub fn spawn_entity_with_data(
        &mut self,
        req: EntitySpawnRequest,
        region: WorldRegion,
        link: &LinkState,
        world: &impl CollisionWorld,
        data: &dyn SimDataProvider,
    ) -> EntityId {
        self.spawn_entity_internal(req, true, region, link, world, data)
    }

    /// Advances Link and ALL active multi-room entities by one deterministic 60 Hz tick using
    /// collision-only world queries and `DefaultSimProvider`.
    pub fn step(
        &mut self,
        link: &mut LinkState,
        input: PlayerInput,
        region: WorldRegion,
        world: &impl CollisionWorld,
    ) -> Vec<SimEvent> {
        let wrapper = CollisionOnlyWorld(world);
        self.step_with_world(link, input, region, &wrapper, &DefaultSimProvider)
    }

    /// Full Milestone M2 simulation tick: advances Link, cuts breakable tiles (`ReplaceTile` +
    /// leaf particles + authentic ROM drops), steps all active multi-room entities, resolves
    /// Wooden Sword vs enemy hits (with death drops + poof), resolves enemy/projectile contact
    /// damage on Link, and collects pickups.
    pub fn step_with_world(
        &mut self,
        link: &mut LinkState,
        input: PlayerInput,
        region: WorldRegion,
        world: &impl TileWorld,
        data: &dyn SimDataProvider,
    ) -> Vec<SimEvent> {
        self.tick = self.tick.wrapping_add(1);

        // 1. Step Link physics & timers (with full tile/water/pit/ROM cliff-ledge awareness).
        link.step_with_sim_data(input, world, data);
        if link.sword_timer == 0 {
            self.cut_tiles_this_swing.clear();
        }

        let mut emitted: Vec<SimEvent> = Vec::new();
        let active_game = region.game();

        // 2. Wooden Sword breakable-tile cutting (bushes, grass, flowers) via ROM probe & action tables.
        if let Some(swing_phase) = link.sword_swing_phase() {
            let (weapon_mask, probes) = data.sword_tile_probes(link.facing, swing_phase);
            let col_group = world.collision_group();
            let (rw, rh) = region.room_pixel_size();

            for probe in probes {
                let px = link.pos.pixel_x() + i32::from(probe.offset_x);
                let py = link.pos.pixel_y() + i32::from(probe.offset_y);
                let Some((room, col, row, tile_id)) = world.tile_at_world_px(px, py) else {
                    continue;
                };
                if self.cut_tiles_this_swing.contains(&(room, col, row)) {
                    continue;
                }
                let Some(rule) = data.breakable_tile(col_group, tile_id) else {
                    continue;
                };
                if (rule.weapon_mask & weapon_mask) == 0 {
                    continue;
                }

                self.cut_tiles_this_swing.insert((room, col, row));
                emitted.push(SimEvent::ReplaceTile {
                    room,
                    col,
                    row,
                    new_tile_id: rule.replacement_tile_id,
                });
                if let Some(sfx) = rule.sfx_id {
                    emitted.push(SimEvent::PlaySfx(sfx));
                }

                let tile_pos = WorldPos::from_pixels(
                    i32::from(room.col) * rw + i32::from(col) * 16 + 8,
                    i32::from(room.row) * rh + i32::from(row) * 16 + 8,
                );

                // Spawn cut-bush leaf burst particle (`Interaction 0x00` or rule's particle ID).
                if let Some(particle_id) = rule.particle_interaction_id {
                    emitted.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                        kind: EntityKind::Particle,
                        game: active_game,
                        rom_id: particle_id,
                        subid: rule.particle_subid,
                        var03: 0,
                        home_room: room,
                        pos: tile_pos,
                        facing: Facing::Down,
                        flags: Default::default(),
                    }));
                }

                // Roll authentic ROM tile drop (Heart / Rupee / Seeds).
                if let Some(spec) = data.tile_drop_spec(rule.drop_category) {
                    let r0 = (next_u32(&mut self.drop_rng) & 0x3F) as u8;
                    let r1 = (next_u32(&mut self.drop_rng) & 0x1F) as u8;
                    if let Some(pickup_subid) = spec.resolve_roll(r0, r1) {
                        emitted.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                            kind: EntityKind::Pickup,
                            game: active_game,
                            rom_id: PART_PICKUP,
                            subid: pickup_subid,
                            var03: 0,
                            home_room: room,
                            pos: tile_pos,
                            facing: Facing::Down,
                            flags: Default::default(),
                        }));
                    }
                }
            }
        }

        // 3. Step all live entities across the active widescreen window.
        {
            let ctx = SimContext {
                tick: self.tick,
                region,
                link,
                world,
                data,
            };
            for entity in &mut self.entities {
                if !entity.alive {
                    continue;
                }
                entity.prev_pos = entity.pos;
                if entity.invuln_timer > 0 {
                    entity.invuln_timer -= 1;
                }
                let behavior = self.registry.resolve(entity);
                behavior.step(entity, &ctx, &mut emitted);
            }
        }

        // 4. Resolve Link's active Wooden Sword hitbox against damageable enemies.
        if let Some((sword_pos, sword_box)) = link.sword_hitbox() {
            let (kb_vx, kb_vy) = match link.facing {
                Facing::Up => (0, -384),
                Facing::Down => (0, 384),
                Facing::Left => (-384, 0),
                Facing::Right => (384, 0),
            };
            let dmg = DamageEvent {
                amount: 1,
                knockback_vx: kb_vx,
                knockback_vy: kb_vy,
                source: DamageSource::PlayerSword,
            };
            let mut killed_enemies: Vec<(GameId, u8, RoomCoord, WorldPos)> = Vec::new();
            for entity in &mut self.entities {
                if !entity.alive || !entity.is_damageable_enemy() || entity.invuln_timer > 0 {
                    continue;
                }
                if sword_box.overlaps(sword_pos, entity.hitbox, entity.pos) {
                    let behavior = self.registry.resolve(entity);
                    behavior.on_damaged(entity, dmg, &mut emitted);
                    if !entity.alive {
                        killed_enemies.push((
                            entity.game,
                            entity.rom_id,
                            entity.home_room,
                            entity.pos,
                        ));
                    }
                }
            }

            // Spawn authentic enemy death poof (`Interaction 0x02` INTERAC_KILLENEMYPUFF) + roll ROM drop.
            for (game, enemy_id, home_room, pos) in killed_enemies {
                emitted.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                    kind: EntityKind::Particle,
                    game,
                    rom_id: INTERACTION_KILL_ENEMY_PUFF,
                    subid: 0,
                    var03: 0,
                    home_room,
                    pos,
                    facing: Facing::Down,
                    flags: Default::default(),
                }));
                if let Some(spec) = data.enemy_drop_spec(enemy_id) {
                    let r0 = (next_u32(&mut self.drop_rng) & 0x3F) as u8;
                    let r1 = (next_u32(&mut self.drop_rng) & 0x1F) as u8;
                    if let Some(pickup_subid) = spec.resolve_roll(r0, r1) {
                        emitted.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                            kind: EntityKind::Pickup,
                            game,
                            rom_id: PART_PICKUP,
                            subid: pickup_subid,
                            var03: 0,
                            home_room,
                            pos,
                            facing: Facing::Down,
                            flags: Default::default(),
                        }));
                    }
                }
            }
        }

        // 5. Resolve Enemy / Projectile contact & Wooden Shield blocking against Link.
        if link.invuln_timer == 0 && link.death_timer == 0 && link.pit_fall_timer == 0 {
            let link_box = link.body_hitbox();
            for entity in &mut self.entities {
                if !entity.deals_contact_damage() {
                    continue;
                }
                if entity.hitbox.overlaps(entity.pos, link_box, link.pos) {
                    if link.is_blocked_by_shield(entity.pos) {
                        emitted.push(SimEvent::PlaySfx(0x58));
                        if entity.kind == EntityKind::Projectile {
                            entity.alive = false;
                        } else {
                            // Bump enemy away from Link's raised Wooden Shield.
                            let push_x = (entity.pos.pixel_x() - link.pos.pixel_x()).signum() * 320;
                            let push_y = (entity.pos.pixel_y() - link.pos.pixel_y()).signum() * 320;
                            entity.knockback_timer = 6;
                            entity.vel_x = push_x;
                            entity.vel_y = push_y;
                        }
                        break;
                    }
                    let dx = link.pos.pixel_x() - entity.pos.pixel_x();
                    let dy = link.pos.pixel_y() - entity.pos.pixel_y();
                    let (kb_vx, kb_vy) = if dx.abs() >= dy.abs() {
                        (if dx < 0 { -384 } else { 384 }, 0)
                    } else {
                        (0, if dy < 0 { -384 } else { 384 })
                    };
                    link.apply_damage(entity.contact_damage, kb_vx, kb_vy);
                    if entity.kind == EntityKind::Projectile {
                        entity.alive = false;
                    }
                    break;
                }
            }
        }

        // 6. Process internal SimEvents and forward host-facing events (ReplaceTile, PlaySfx).
        let mut host_events = Vec::new();
        for ev in emitted {
            match ev {
                SimEvent::SpawnEntity(req) => {
                    self.spawn_entity_internal(req, true, region, link, world, data);
                }
                SimEvent::DamageLink {
                    quarter_hearts,
                    knockback_vx,
                    knockback_vy,
                } => {
                    link.apply_damage(quarter_hearts, knockback_vx, knockback_vy);
                }
                SimEvent::HealLinkQuarterHearts(amount) => {
                    link.hearts_quarter = link
                        .hearts_quarter
                        .saturating_add(amount)
                        .min(link.max_hearts_quarter);
                }
                SimEvent::GiveLinkRupees(amount) => {
                    link.rupees = link.rupees.saturating_add(amount).min(999);
                }
                SimEvent::GiveLinkKeys(amount) => {
                    link.keys = link.keys.saturating_add(amount).min(99);
                }
                other @ (SimEvent::ReplaceTile { .. } | SimEvent::PlaySfx(_)) => {
                    host_events.push(other);
                }
            }
        }

        // 7. Reap dead entities.
        self.entities.retain(|e| e.alive);

        host_events
    }
}

struct CollisionOnlyWorld<'a, W: CollisionWorld>(&'a W);

impl<W: CollisionWorld> CollisionWorld for CollisionOnlyWorld<'_, W> {
    fn collision_at_world_px(&self, wx: i32, wy: i32) -> u8 {
        self.0.collision_at_world_px(wx, wy)
    }
}

impl<W: CollisionWorld> TileWorld for CollisionOnlyWorld<'_, W> {
    fn tile_at_world_px(&self, _wx: i32, _wy: i32) -> Option<(RoomCoord, u8, u8, u8)> {
        None
    }
}

/// Deterministic 64-bit SplitMix step (zero external RNG dependencies).
#[inline]
fn splitmix_seed(seed: u64) -> u64 {
    seed ^ 0x9E37_79B9_7F4A_7C15
}

#[inline]
fn next_u32(state: &mut u64) -> u32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 32) as u32
}

/// Water-native enemy IDs that must spawn on water tiles (River Zora `0x08`, Water Tektite `0x2D`,
/// Cheep-Cheep `0x35`).
#[inline]
const fn is_water_enemy(rom_id: u8) -> bool {
    matches!(rom_id, 0x08 | 0x2D | 0x35)
}

/// Returns true if `tile_id` is an overworld/dungeon water tile (`0xFA..=0xFF`, e.g. `0xFD` deep water).
#[inline]
const fn is_water_tile(tile_id: u8) -> bool {
    tile_id >= 0xFA
}

/// Returns true if `tile_id` is in Capcom's `10:6127` forbidden random-spawn hazard list
/// (pits `0xF3..=0xF7`, water `0xFA..=0xFF`, spikes/lava/holes `0xD0`, `0x44..=0x45`, `0x59..=0x5F`).
#[inline]
const fn is_forbidden_land_spawn_tile(tile_id: u8, col_group: u8) -> bool {
    if tile_id >= 0xF3 {
        return true;
    }
    if col_group >= 2 {
        matches!(tile_id, 0xD0 | 0x44..=0x45 | 0x59..=0x5F)
    } else {
        false
    }
}

/// Picks a valid interior metatile `(tx, ty)` inside a room for `$F6` random-position enemies,
/// matching SM83 `10:6064` + `10:608A` (`col == 0x00` strictly + `10:6127` hazard-tile exclusion,
/// and water-tile placement for water-native enemies like River Zora `0x08`).
#[allow(clippy::too_many_arguments)]
fn pick_random_spawn_tile(
    origin_x: i32,
    origin_y: i32,
    tiles_w: i32,
    tiles_h: i32,
    water_only: bool,
    used: &[(i32, i32)],
    rng: &mut u64,
    world: &impl TileWorld,
) -> Option<(i32, i32)> {
    let min_x = 1;
    let max_x = (tiles_w - 2).max(1);
    let min_y = 1;
    let max_y = (tiles_h - 2).max(1);
    let span_x = (max_x - min_x + 1) as u32;
    let span_y = (max_y - min_y + 1) as u32;
    let col_group = world.collision_group();

    for _ in 0..64 {
        let tx = min_x + (next_u32(rng) % span_x) as i32;
        let ty = min_y + (next_u32(rng) % span_y) as i32;
        if used.contains(&(tx, ty)) {
            continue;
        }
        let wx = origin_x + tx * 16 + 8;
        let wy = origin_y + ty * 16 + 8;
        let col = world.collision_at_world_px(wx, wy);
        let tile_id = world.tile_at_world_px(wx, wy).map(|(_, _, _, t)| t);

        if water_only {
            if let Some(tid) = tile_id {
                if is_water_tile(tid) {
                    return Some((tx, ty));
                }
            }
            continue;
        }

        // Per SM83 `10:608c..6099`: `$DB00` collision byte MUST be strictly `0x00` (excludes all
        // walls, trees, bushes, AND cliff/ledge special collisions `>= 0x10`) and tile_id must not
        // be a pit/water/hazard tile.
        if col != 0x00 {
            continue;
        }
        if let Some(tid) = tile_id {
            if is_forbidden_land_spawn_tile(tid, col_group) {
                continue;
            }
        }
        return Some((tx, ty));
    }
    None
}
