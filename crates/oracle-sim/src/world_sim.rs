//! Multi-room widescreen world simulation (`WorldSim`): streams active ROM room objects across
//! the visible widescreen room window, applies Bank `3F` enemy stats, steps Link and all live
//! entities deterministically at 60 Hz, resolves Wooden Sword tile cutting & enemy/projectile
//! combat, rolls authentic ROM item drops, and processes `SimEvent` commands.

use std::collections::{HashMap, HashSet};

use oracle_rom::objects::{ObjectPosition, RoomObjectList, RoomObjectSpawn};
use oracle_rom::sprites::Facing;
use oracle_rom::GameId;
use oracle_world::{
    GlobalFlags, RoomCoord, RoomFlagsStore, WorldRegion, ROOMFLAG_BIT_DOOR_DOWN,
    ROOMFLAG_BIT_DOOR_LEFT, ROOMFLAG_BIT_DOOR_RIGHT, ROOMFLAG_BIT_DOOR_UP, ROOMFLAG_BIT_ITEM,
    ROOMFLAG_BIT_KEYBLOCK,
};

use crate::behaviors::{
    register_core_behaviors, INTERACTION_KILL_ENEMY_PUFF, PART_PICKUP,
};
use crate::entity::{
    BehaviorRegistry, DamageEvent, DamageSource, Entity, EntityId, EntityKind, EntitySpawnRequest,
    SimContext, SimEvent,
};
use crate::script_vm::{
    resolve_shop_purchase, step_entity_script, PendingShopPurchase, ScriptHostContext, ScriptState,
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

/// Active 16-tick smooth-sliding pushable block (`1 px/tick` glide from source to destination tile).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlidingBlock {
    pub room: RoomCoord,
    pub from_col: u8,
    pub from_row: u8,
    pub to_col: u8,
    pub to_row: u8,
    pub tile_id: u8,
    pub dest_was_switch: bool,
    pub ticks_remaining: u8,
}

impl SlidingBlock {
    /// Returns the interpolated world-space top-left `(x, y)` pixel coordinate of this sliding
    /// 16×16 block for smooth high-refresh-rate rendering.
    pub fn interpolated_top_left(&self, region: WorldRegion, alpha: f32) -> (f32, f32) {
        let (rw, rh) = region.room_pixel_size();
        let ox = (i32::from(self.room.col) * rw) as f32;
        let oy = (i32::from(self.room.row) * rh) as f32;
        let x0 = ox + f32::from(self.from_col) * 16.0;
        let y0 = oy + f32::from(self.from_row) * 16.0;
        let x1 = ox + f32::from(self.to_col) * 16.0;
        let y1 = oy + f32::from(self.to_row) * 16.0;
        let done = 16.0 - f32::from(self.ticks_remaining);
        let t = ((done + alpha) / 16.0).clamp(0.0, 1.0);
        (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t)
    }
}

/// Deterministic, multi-room entity & combat coordinator for a single active game world/region.
pub struct WorldSim {
    pub tick: u64,
    next_entity_id: u32,
    drop_rng: u64,
    active_rooms: HashSet<RoomCoord>,
    cut_tiles_this_swing: HashSet<(RoomCoord, u8, u8)>,
    sliding_blocks: Vec<SlidingBlock>,
    entities: Vec<Entity>,
    scripts: HashMap<EntityId, ScriptState>,
    pending_shop: Option<PendingShopPurchase>,
    pub script_tmp_cfc0: u8,
    pub script_input_locked: bool,
    pub script_text_active: bool,
    pub script_selected_option: u8,
    script_rng: u64,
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
            sliding_blocks: Vec::new(),
            entities: Vec::new(),
            scripts: HashMap::new(),
            pending_shop: None,
            script_tmp_cfc0: 0,
            script_input_locked: false,
            script_text_active: false,
            script_selected_option: 0,
            script_rng: splitmix_seed(0x5C81_B202),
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
        self.sliding_blocks.clear();
        self.entities.clear();
        self.scripts.clear();
        self.pending_shop = None;
        self.script_tmp_cfc0 = 0;
        self.script_input_locked = false;
        self.script_text_active = false;
        self.script_selected_option = 0;
    }

    /// Returns the number of live entities currently running an Oracle Script.
    pub fn active_script_count(&self) -> usize {
        self.scripts.values().filter(|s| s.active && !s.ended).count()
    }

    /// Finds the closest talkable NPC (`Interaction` with an attached script, Shopkeeper `0x46`,
    /// Shop Item `0x47`, or Vasu `0x89`) strictly in front of Link's facing direction.
    fn find_talkable_npc_in_front(&self, link: &LinkState) -> Option<EntityId> {
        let lx = link.pos.pixel_x();
        let ly = link.pos.pixel_y();
        let mut best: Option<(EntityId, i32)> = None;
        for ent in &self.entities {
            if !ent.alive || !ent.has_position || ent.kind != EntityKind::Interaction {
                continue;
            }
            let is_talkable = self.scripts.contains_key(&ent.id)
                || matches!(ent.rom_id, 0x46 | 0x47 | 0x89);
            if !is_talkable {
                continue;
            }
            let dx = ent.pos.pixel_x() - lx;
            let dy = ent.pos.pixel_y() - ly;
            // Project onto Link's facing axis (`forward`) and perpendicular axis (`side`):
            // Link must be facing the NPC directly (`forward` in 4..=20 px, `|side| <= 9` px).
            let (forward, side) = match link.facing {
                Facing::Up => (-dy, dx.abs()),
                Facing::Down => (dy, dx.abs()),
                Facing::Left => (-dx, dy.abs()),
                Facing::Right => (dx, dy.abs()),
            };
            if (4..=20).contains(&forward) && side <= 9 {
                let score = forward * forward + side * side;
                if best.is_none_or(|(_, b)| score < b) {
                    best = Some((ent.id, score));
                }
            }
        }
        best.map(|(id, _)| id)
    }

    /// Authentic solid NPC collision (`00:248D` `objectPreventLinkFromPassing`): pushes Link out
    /// of solid NPCs/Shopkeepers/Shop Items so Link cannot walk straight through them.
    fn push_link_out_of_solid_npcs(&self, link: &mut LinkState) {
        // Link's 8×8 feet box is `[x-4..x+4, y-2..y+6]` (center `(x, y+2)`, half-size `4×4`).
        for ent in &self.entities {
            if !ent.alive || !ent.has_position || ent.kind != EntityKind::Interaction {
                continue;
            }
            let is_solid_npc = self.scripts.contains_key(&ent.id)
                || matches!(ent.rom_id, 0x46 | 0x47 | 0x89);
            if !is_solid_npc {
                continue;
            }
            let nx = ent.pos.pixel_x();
            let ny = ent.pos.pixel_y();
            let lx = link.pos.pixel_x();
            let ly = link.pos.pixel_y() + 2;
            let dx = lx - nx;
            let dy = ly - ny;
            let min_x = 10; // Link half-w (4) + NPC half-w (6)
            let min_y = 10; // Link half-h (4) + NPC half-h (6)
            if dx.abs() < min_x && dy.abs() < min_y {
                let pen_x = min_x - dx.abs();
                let pen_y = min_y - dy.abs();
                if pen_x < pen_y {
                    let push = if dx >= 0 { pen_x } else { -pen_x };
                    link.pos.x_subpx += push << 8;
                } else {
                    let push = if dy >= 0 { pen_y } else { -pen_y };
                    link.pos.y_subpx += push << 8;
                }
            }
        }
    }

    /// Updates dialogue state visibility for active scripts (`checktext` / `jumpiftextopt`).
    pub fn set_dialogue_state(&mut self, active: bool, selected_option: u8) {
        self.script_text_active = active;
        self.script_selected_option = selected_option;
    }

    /// Notifies `WorldSim` that a dialogue box just closed with `selected_option` (`0` = OK/Yes, `1` = No),
    /// resolving any pending shop purchase (`Interaction 0x47`) and returning emitted `SimEvent`s.
    pub fn on_dialogue_closed(
        &mut self,
        selected_option: u8,
        link: &mut LinkState,
        data: &dyn SimDataProvider,
    ) -> Vec<SimEvent> {
        self.script_text_active = false;
        self.script_selected_option = selected_option;
        let mut events = Vec::new();
        if let Some(purchase) = self.pending_shop.take() {
            if resolve_shop_purchase(purchase, selected_option, link.rupees, &mut events) {
                link.rupees = link.rupees.saturating_sub(purchase.item.price);
                // Apply immediate reward effects & hold-up pose from ROM `treasureObjectData`.
                if purchase.item.treasure_id == 0x29 {
                    // `TREASURE_HEART_REFILL` (`0x29`, subid `0x0C` = 3 Hearts = 12 quarter-hearts)
                    link.hearts_quarter = (link.hearts_quarter + 12).min(link.max_hearts_quarter);
                } else if purchase.item.treasure_id == 0x01 {
                    link.has_shield = true;
                }
                if let Some(reward) =
                    data.treasure_reward(purchase.item.treasure_id, purchase.item.treasure_subid)
                {
                    link.item_hold_timer = if reward.text_index.is_some() { 1 } else { 30 };
                    link.item_hold_pose = reward.hold_up_pose.or(Some(false));
                    link.item_hold_gfx_id = Some(reward.gfx_index);
                    link.item_hold_world_pos = None;
                    if let Some(ti) = reward.text_index {
                        events.push(SimEvent::ShowText {
                            group: oracle_rom::chests::TREASURE_TEXT_GROUP,
                            index: ti,
                            item_get: true,
                        });
                    }
                }
            }
        }
        events
    }

    /// Steps all attached NPC Oracle Scripts for one 60 Hz tick.
    pub fn step_scripts(
        &mut self,
        region: WorldRegion,
        link: &LinkState,
        room_flags: &mut RoomFlagsStore,
        global_flags: &mut GlobalFlags,
        obtained_treasures: &[u8],
        data: &dyn SimDataProvider,
    ) -> Vec<SimEvent> {
        let mut events = Vec::new();
        let num_enemies = self
            .entities
            .iter()
            .filter(|e| e.alive && e.is_damageable_enemy())
            .count();
        let mut host = ScriptHostContext {
            game: region.game(),
            group: region.group(),
            region,
            link_pos: link.pos,
            link_rupees: link.rupees,
            text_active: self.script_text_active,
            selected_text_option: self.script_selected_option,
            is_linked_game: false,
            num_enemies,
            obtained_treasures,
            room_flags,
            global_flags,
            tmp_cfc0: &mut self.script_tmp_cfc0,
            input_locked: &mut self.script_input_locked,
            rng_state: &mut self.script_rng,
        };
        for entity in &mut self.entities {
            if !entity.alive {
                continue;
            }
            if let Some(script) = self.scripts.get_mut(&entity.id) {
                step_entity_script(entity, script, &mut host, data, &mut events);
            }
        }
        events
    }

    pub fn sliding_blocks(&self) -> &[SlidingBlock] {
        &self.sliding_blocks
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
        let scripts = &mut self.scripts;
        self.entities.retain(|e| {
            let keep = e.alive
                && (desired_set.contains(&e.home_room)
                    || desired_set.contains(&e.current_room(region)));
            if !keep {
                scripts.remove(&e.id);
            }
            keep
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
                let mut spawn_wx = origin_x + i32::from(x);
                let mut spawn_wy = origin_y + i32::from(y);
                // Audit `$F7` exact-position ground enemies (`flags.raw & 0x04 == 0`, non-flying,
                // non-water, non-spawner): if a seasonal variant or coastal cliff makes the target
                // tile solid/cliff, nudge to the nearest valid walkable tile inside the room so
                // monsters never spawn stuck inside walls or cliff ledges.
                let is_ground_enemy = matches!(kind, EntityKind::Enemy)
                    && in_room
                    && (spawn.flags.raw & 0x04) == 0
                    && !matches!(spawn.id, 0x59 | 0x5A)
                    && !is_water_enemy(spawn.id)
                    && !is_flying_enemy(spawn.id);
                if is_ground_enemy
                    && !is_valid_land_spawn_px(spawn_wx, spawn_wy, world, data)
                {
                    if let Some((nx, ny)) = find_nearest_valid_land_px(
                        origin_x,
                        origin_y,
                        rw,
                        rh,
                        spawn_wx,
                        spawn_wy,
                        world,
                        data,
                    ) {
                        spawn_wx = nx;
                        spawn_wy = ny;
                    }
                }
                let req = EntitySpawnRequest {
                    kind,
                    game,
                    rom_id: spawn.id,
                    subid: spawn.subid,
                    var03: spawn.var03.unwrap_or(0),
                    home_room: room,
                    pos: WorldPos::from_pixels(spawn_wx, spawn_wy),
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
                let ignore_collision = (spawn.flags.raw & 0x04) != 0
                    || (matches!(kind, EntityKind::Enemy) && is_flying_enemy(spawn.id));

                for _ in 0..count {
                    let pos = pick_random_spawn_tile(
                        origin_x,
                        origin_y,
                        tiles_w,
                        tiles_h,
                        water_only,
                        ignore_collision,
                        &used_tiles,
                        rng,
                        world,
                        data,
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
        if matches!(entity.kind, EntityKind::Interaction) {
            if let Some(binding) = data.resolve_npc_script(entity.rom_id, entity.subid) {
                self.scripts.insert(id, ScriptState::from_binding(binding));
            }
        }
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

        let prev_action_a = link.prev_action_a;
        let action_a_pressed = input.action_a && !prev_action_a;
        link.prev_action_a = input.action_a;

        // Check if rising A-press is interacting with a Chest (`0xF1`), Signpost (`0xF2`),
        // scripted NPC, Shopkeeper (`0x46`), or Shop Item (`0x47`) BEFORE stepping Link so he
        // never starts a sword swing on the interaction frame.
        let mut step_input = if self.script_input_locked {
            PlayerInput::default()
        } else {
            input
        };
        let mut talk_target: Option<EntityId> = None;
        if action_a_pressed
            && !self.script_input_locked
            && link.death_timer == 0
            && link.pit_fall_timer == 0
            && link.drown_timer == 0
            && link.item_hold_timer == 0
        {
            let (pdx, pdy) = facing_tile_probe(link.facing);
            if let Some(npc_id) = self.find_talkable_npc_in_front(link) {
                talk_target = Some(npc_id);
                step_input.action_a = false;
            } else if let Some((_, _, _, tid)) =
                world.tile_at_world_px(link.pos.pixel_x() + pdx, link.pos.pixel_y() + pdy)
            {
                if tid == 0xF1 || tid == 0xF2 {
                    step_input.action_a = false;
                }
            }
        }

        // 1. Step Link physics & timers (with full tile/water/pit/ROM cliff-ledge awareness).
        link.step_with_sim_data(step_input, world, data);
        self.push_link_out_of_solid_npcs(link);
        if link.sword_timer == 0 {
            self.cut_tiles_this_swing.clear();
        }

        let mut emitted: Vec<SimEvent> = Vec::new();
        let active_game = region.game();

        // 1-pre. Trigger live NPC dialogue / script / shop interaction if A was pressed facing an NPC.
        if let Some(npc_id) = talk_target {
            link.sword_timer = 0;
            if let Some(ent) = self.entities.iter_mut().find(|e| e.id == npc_id && e.alive) {
                // Face the NPC toward Link (`turntofacelink`)
                let dx = link.pos.pixel_x() - ent.pos.pixel_x();
                let dy = link.pos.pixel_y() - ent.pos.pixel_y();
                ent.facing = if dx.abs() > dy.abs() {
                    if dx >= 0 { Facing::Right } else { Facing::Left }
                } else if dy >= 0 {
                    Facing::Down
                } else {
                    Facing::Up
                };

                if let Some(script) = self.scripts.get_mut(&npc_id) {
                    script.a_pressed = true;
                } else if ent.rom_id == 0x46 {
                    // Shopkeeper (`Interaction 0x46`, Horon Village `g3 rA6` & Lynna Shop `g2 r5E`)
                    emitted.push(SimEvent::ShowText {
                        group: 0x0E,
                        index: 0x00,
                        item_get: false,
                    });
                } else if ent.rom_id == 0x47 {
                    // Shop Item (`Interaction 0x47`): authentic ROM price & Yes/No purchase prompt!
                    if let Some(item) = data.shop_item(ent.subid) {
                        self.pending_shop = Some(PendingShopPurchase {
                            item,
                            entity_room: ent.home_room,
                        });
                        emitted.push(SimEvent::ShowText {
                            group: item.text_group,
                            index: item.text_index,
                            item_get: false,
                        });
                    }
                } else if ent.rom_id == 0x89 {
                    // Vasu & Snakes (`g3 r91` Seasons)
                    emitted.push(SimEvent::ShowText {
                        group: 0x30,
                        index: 0x00,
                        item_get: false,
                    });
                }
            }
        }

        // 1a. Advance any active 16-tick smooth-sliding pushable blocks and settle completed ones.
        let mut finished_blocks = Vec::new();
        self.sliding_blocks.retain_mut(|blk| {
            if blk.ticks_remaining > 1 {
                blk.ticks_remaining -= 1;
                true
            } else {
                blk.ticks_remaining = 0;
                finished_blocks.push(*blk);
                false
            }
        });
        for blk in finished_blocks {
            emitted.push(SimEvent::ReplaceTile {
                room: blk.room,
                col: blk.to_col,
                row: blk.to_row,
                new_tile_id: blk.tile_id,
            });
            if blk.dest_was_switch {
                emitted.push(SimEvent::SetRoomFlag {
                    room: blk.room,
                    flag_mask: ROOMFLAG_BIT_KEYBLOCK,
                });
                emitted.push(SimEvent::PlaySfx(0x57));
            }
        }

        // 1b. Interactive tiles: Treasure Chests (`0xF1` -> `0xF0`), Pushable Blocks (`0x18..=0x1D`),
        // Locked Doors (`0x70..=0x73`) & Key Blocks (`0x1E`), and Floor Switches (`0x0C` -> `0x0B`).
        if link.death_timer == 0 && link.pit_fall_timer == 0 && link.drown_timer == 0 {
            let (pdx, pdy) = facing_tile_probe(link.facing);
            let probe_x = link.pos.pixel_x() + pdx;
            let probe_y = link.pos.pixel_y() + pdy;
            let foot_x = link.pos.pixel_x();
            let foot_y = link.pos.pixel_y() + 2;
            let (rw, rh) = region.room_pixel_size();
            let tiles_w = (rw / 16) as u8;
            let tiles_h = (rh / 16) as u8;

            // Dungeon/indoor-only tiles (`0x0C` floor switch, `0x18..=0x1D` pushable blocks,
            // `0x70..=0x73` locked doors, `0x1E` keyblocks, `0x08` torches) must NEVER fire on
            // Overworld, where e.g. Ages `0x0C` is the Lynna City brick path and `0x0B` is a
            // right-facing cliff ledge!
            let is_dungeon_or_indoor = !region.is_outdoor_overworld();

            // Floor switch under Link's feet (`0x0C` unpressed -> `0x0B` pressed, dungeons/indoors only).
            if is_dungeon_or_indoor {
                if let Some((room, col, row, tid)) = world.tile_at_world_px(foot_x, foot_y) {
                    if tid == 0x0C {
                        emitted.push(SimEvent::ReplaceTile {
                            room,
                            col,
                            row,
                            new_tile_id: 0x0B,
                        });
                        emitted.push(SimEvent::SetRoomFlag {
                            room,
                            flag_mask: ROOMFLAG_BIT_KEYBLOCK,
                        });
                        emitted.push(SimEvent::PlaySfx(0x57));
                    }
                }
            }

            // Treasure chest (`0xF1` -> `0xF0`, `06:402D..06:40B3`) & Signpost (`0xF2`, `06:40B4..06:40EE`)
            // on rising A-press facing the tile.
            if action_a_pressed {
                if let Some((room, col, row, tid)) = world.tile_at_world_px(probe_x, probe_y) {
                    if tid == 0xF2 {
                        link.sword_timer = 0;
                        if link.facing == Facing::Up {
                            let tile_pos = (row << 4) | (col & 0x0F);
                            let (tg, ti) =
                                data.signpost_text(region.group(), room.to_room_index(), tile_pos);
                            emitted.push(SimEvent::ShowText {
                                group: tg,
                                index: ti,
                                item_get: false,
                            });
                        } else {
                            emitted.push(SimEvent::ShowText {
                                group: oracle_rom::chests::SIGNPOST_WRONG_SIDE_TEXT.0,
                                index: oracle_rom::chests::SIGNPOST_WRONG_SIDE_TEXT.1,
                                item_get: false,
                            });
                        }
                    } else if tid == 0xF1 {
                        link.sword_timer = 0;
                        if link.facing != Facing::Up {
                            emitted.push(SimEvent::ShowText {
                                group: oracle_rom::chests::CHEST_WRONG_SIDE_TEXT.0,
                                index: oracle_rom::chests::CHEST_WRONG_SIDE_TEXT.1,
                                item_get: false,
                            });
                        } else {
                            emitted.push(SimEvent::ReplaceTile {
                                room,
                                col,
                                row,
                                new_tile_id: 0xF0,
                            });
                            emitted.push(SimEvent::SetRoomFlag {
                                room,
                                flag_mask: ROOMFLAG_BIT_ITEM,
                            });
                            emitted.push(SimEvent::PlaySfx(oracle_rom::chests::OPEN_CHEST_SFX_ID));
                            let chest_wx = (i32::from(room.col) * rw + i32::from(col) * 16 + 8) as f32;
                            let chest_wy = (i32::from(room.row) * rh + i32::from(row) * 16 + 4) as f32;
                            if let Some(reward) =
                                data.chest_reward(region.group(), room.to_room_index())
                            {
                                if reward.rupees > 0 {
                                    emitted.push(SimEvent::GiveLinkRupees(reward.rupees));
                                }
                                if reward.keys > 0 {
                                    emitted.push(SimEvent::GiveLinkKeys(reward.keys));
                                }
                                link.item_hold_timer = if reward.text_index.is_some() { 1 } else { 30 };
                                link.item_hold_pose = reward.hold_up_pose;
                                link.item_hold_gfx_id = Some(reward.gfx_index);
                                link.item_hold_world_pos = if reward.hold_up_pose.is_none() {
                                    Some((chest_wx, chest_wy - 8.0))
                                } else {
                                    None
                                };
                                if let Some(ti) = reward.text_index {
                                    emitted.push(SimEvent::ShowText {
                                        group: oracle_rom::chests::TREASURE_TEXT_GROUP,
                                        index: ti,
                                        item_get: true,
                                    });
                                }
                            } else {
                                // Synthetic test fallback when no ROM is attached.
                                emitted.push(SimEvent::GiveLinkKeys(1));
                                emitted.push(SimEvent::GiveLinkRupees(20));
                                link.item_hold_timer = 30;
                                link.item_hold_pose = None;
                                link.item_hold_gfx_id = Some(0x2B);
                                link.item_hold_world_pos = Some((chest_wx, chest_wy - 8.0));
                            }
                        }
                    }
                }
            }

            // Pushable blocks (`0x18..=0x1D`, 16-tick delay) and Locked Doors (`0x70..=0x73`) /
            // Key Blocks (`0x1E`, 8-tick delay with Small Key consumption) — dungeons/indoors only.
            if link.pushing && is_dungeon_or_indoor {
                if let Some((room, col, row, tid)) = world.tile_at_world_px(probe_x, probe_y) {
                    if is_pushable_block_for_dir(tid, link.facing) {
                        link.push_block_timer = link.push_block_timer.saturating_add(1);
                        if link.push_block_timer >= crate::PUSH_BLOCK_DELAY_TICKS {
                            link.push_block_timer = 0;
                            let (step_c, step_r) = facing_tile_step(link.facing);
                            let dest_c = i32::from(col) + step_c;
                            let dest_r = i32::from(row) + step_r;
                            if dest_c >= 0
                                && dest_r >= 0
                                && dest_c < i32::from(tiles_w)
                                && dest_r < i32::from(tiles_h)
                            {
                                let dest_wx = i32::from(room.col) * rw + dest_c * 16 + 8;
                                let dest_wy = i32::from(room.row) * rh + dest_r * 16 + 8;
                                let dest_col_byte = world.collision_at_world_px(dest_wx, dest_wy);
                                let dest_tid = world
                                    .tile_at_world_px(dest_wx, dest_wy)
                                    .map(|(_, _, _, t)| t)
                                    .unwrap_or(0xFF);
                                let dest_col_type =
                                    world.collision_type_at_world_px(dest_wx, dest_wy);
                                if dest_col_byte == 0x00
                                    && !is_forbidden_land_spawn_tile(dest_tid, dest_col_type)
                                {
                                    let floor_tid = world
                                        .tile_at_world_px(foot_x, foot_y)
                                        .map(|(_, _, _, t)| {
                                            if t == 0x0B || t == 0x0C {
                                                0xA0
                                            } else {
                                                t
                                            }
                                        })
                                        .unwrap_or(0xA0);
                                    emitted.push(SimEvent::ReplaceTile {
                                        room,
                                        col,
                                        row,
                                        new_tile_id: floor_tid,
                                    });
                                    self.sliding_blocks.push(SlidingBlock {
                                        room,
                                        from_col: col,
                                        from_row: row,
                                        to_col: dest_c as u8,
                                        to_row: dest_r as u8,
                                        tile_id: tid,
                                        dest_was_switch: dest_tid == 0x0C,
                                        ticks_remaining: 16,
                                    });
                                    emitted.push(SimEvent::PlaySfx(0x52));
                                }
                            }
                        }
                    } else if let Some(door_flag) = locked_door_flag_mask(tid) {
                        if link.keys > 0 {
                            link.push_block_timer = link.push_block_timer.saturating_add(1);
                            if link.push_block_timer >= crate::UNLOCK_DOOR_DELAY_TICKS {
                                link.push_block_timer = 0;
                                link.keys -= 1;
                                let floor_tid = world
                                    .tile_at_world_px(foot_x, foot_y)
                                    .map(|(_, _, _, t)| if t == 0x0B || t == 0x0C { 0xA0 } else { t })
                                    .unwrap_or(0xA0);
                                emitted.push(SimEvent::ReplaceTile {
                                    room,
                                    col,
                                    row,
                                    new_tile_id: floor_tid,
                                });
                                emitted.push(SimEvent::SetRoomFlag {
                                    room,
                                    flag_mask: door_flag,
                                });
                                emitted.push(SimEvent::PlaySfx(0x56));
                            }
                        } else {
                            link.push_block_timer = 0;
                        }
                    } else {
                        link.push_block_timer = 0;
                    }
                } else {
                    link.push_block_timer = 0;
                }
            } else {
                link.push_block_timer = 0;
            }
        }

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
                // Unlit torch/brazier (`0x08` -> `0x09` lit) ignites on strike/interaction (dungeons/indoors only).
                if tile_id == 0x08 && !region.is_outdoor_overworld() {
                    self.cut_tiles_this_swing.insert((room, col, row));
                    emitted.push(SimEvent::ReplaceTile {
                        room,
                        col,
                        row,
                        new_tile_id: 0x09,
                    });
                    emitted.push(SimEvent::PlaySfx(0x74));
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
                SimEvent::SpendRupees(amount) => {
                    link.rupees = link.rupees.saturating_sub(amount);
                }
                SimEvent::GiveTreasure { treasure_id, .. } => {
                    link.inventory.grant_treasure(treasure_id, region.game());
                    host_events.push(ev);
                }
                SimEvent::SetInputLock(locked) => {
                    self.script_input_locked = locked;
                    host_events.push(ev);
                }
                other @ (SimEvent::ReplaceTile { .. }
                | SimEvent::SetRoomFlag { .. }
                | SimEvent::SetGlobalFlag(_)
                | SimEvent::PlaySfx(_)
                | SimEvent::ShowText { .. }) => {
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

/// Returns the pixel offset `(dx, dy)` ahead of Link's center used to probe interactive tiles
/// (chests `0xF1`, pushable blocks `0x18..=0x1D`, locked doors `0x70..=0x73`, keyblocks `0x1E`).
#[inline]
const fn facing_tile_probe(facing: Facing) -> (i32, i32) {
    match facing {
        Facing::Up => (0, -9),
        Facing::Right => (9, 0),
        Facing::Down => (0, 11),
        Facing::Left => (-9, 0),
    }
}

#[inline]
const fn facing_tile_step(facing: Facing) -> (i32, i32) {
    match facing {
        Facing::Up => (0, -1),
        Facing::Right => (1, 0),
        Facing::Down => (0, 1),
        Facing::Left => (-1, 0),
    }
}

/// Returns true if `tile_id` is a pushable dungeon/overworld block (`0x18..=0x1D`) pushable in `dir`:
/// `0x18`=Up, `0x19`=Right, `0x1A`=Down, `0x1B`=Left, `0x1C`/`0x1D`=omni-directional.
#[inline]
const fn is_pushable_block_for_dir(tile_id: u8, dir: Facing) -> bool {
    match tile_id {
        0x18 => matches!(dir, Facing::Up),
        0x19 => matches!(dir, Facing::Right),
        0x1A => matches!(dir, Facing::Down),
        0x1B => matches!(dir, Facing::Left),
        0x1C | 0x1D => true,
        _ => false,
    }
}

/// Maps locked door (`0x70..=0x73`) and keyblock (`0x1E`) metatile IDs to their `wRoomFlags` bit.
#[inline]
const fn locked_door_flag_mask(tile_id: u8) -> Option<u8> {
    match tile_id {
        0x70 => Some(ROOMFLAG_BIT_DOOR_UP),
        0x71 => Some(ROOMFLAG_BIT_DOOR_RIGHT),
        0x72 => Some(ROOMFLAG_BIT_DOOR_DOWN),
        0x73 => Some(ROOMFLAG_BIT_DOOR_LEFT),
        0x1E => Some(ROOMFLAG_BIT_KEYBLOCK),
        _ => None,
    }
}

/// Water-native enemy IDs that must spawn on water tiles (River Zora `0x08`, Water Tektite `0x2D`,
/// Cheep-Cheep `0x35`).
#[inline]
const fn is_water_enemy(rom_id: u8) -> bool {
    matches!(rom_id, 0x08 | 0x2D | 0x35)
}

/// Flying / airborne enemy IDs that ignore ground collision on spawn (Keese `0x32`, Peahat `0x22`,
/// Ghini `0x23`, Crow `0x27`, Wallmaster `0x39`).
#[inline]
const fn is_flying_enemy(rom_id: u8) -> bool {
    matches!(rom_id, 0x22 | 0x23 | 0x27 | 0x32 | 0x39)
}

/// Returns true if `tile_id` is an overworld/dungeon water tile (`0xFA..=0xFF`, e.g. `0xFD` deep water).
#[inline]
const fn is_water_tile(tile_id: u8) -> bool {
    tile_id >= 0xFA
}

/// Returns true if `tile_id` is in Capcom's `10:6127` forbidden random-spawn hazard list
/// (pits `0xF3..=0xF7`, water/surf `0xFA..=0xFF`, spikes/lava/holes `0xD0`, `0x44..=0x45`, `0x59..=0x5F`).
#[inline]
const fn is_forbidden_land_spawn_tile(tile_id: u8, col_type: u8) -> bool {
    if tile_id >= 0xF3 {
        return true;
    }
    if col_type >= 2 {
        matches!(tile_id, 0xD0 | 0x44..=0x45 | 0x59..=0x5F)
    } else {
        false
    }
}

/// Validates that `(wx, wy)` is a strictly walkable, non-hazard, non-cliff metatile for a ground
/// enemy (`10:608a`: `$CE00 == 0x00` + `10:6127` exclusion + Bank `05` cliff-ledge check).
fn is_valid_land_spawn_px(
    wx: i32,
    wy: i32,
    world: &impl TileWorld,
    data: &dyn SimDataProvider,
) -> bool {
    if world.collision_at_world_px(wx, wy) != 0x00 {
        return false;
    }
    let col_type = world.collision_type_at_world_px(wx, wy);
    if let Some((_, _, _, tid)) = world.tile_at_world_px(wx, wy) {
        if is_forbidden_land_spawn_tile(tid, col_type) {
            return false;
        }
        if data.cliff_ledge_direction(col_type, tid).is_some() {
            return false;
        }
    }
    true
}

/// Searches expanding 1-tile and 2-tile rings inside the room for the nearest valid walkable tile
/// when a `$F7` exact-position ground enemy would otherwise spawn inside a wall or cliff tile.
#[allow(clippy::too_many_arguments)]
fn find_nearest_valid_land_px(
    origin_x: i32,
    origin_y: i32,
    rw: i32,
    rh: i32,
    wx: i32,
    wy: i32,
    world: &impl TileWorld,
    data: &dyn SimDataProvider,
) -> Option<(i32, i32)> {
    let tiles_w = (rw / 16).max(1);
    let tiles_h = (rh / 16).max(1);
    let base_tx = ((wx - origin_x) / 16).clamp(0, tiles_w - 1);
    let base_ty = ((wy - origin_y) / 16).clamp(0, tiles_h - 1);
    for radius in 1..=2i32 {
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx.abs() != radius && dy.abs() != radius {
                    continue;
                }
                let tx = base_tx + dx;
                let ty = base_ty + dy;
                if tx < 0 || ty < 0 || tx >= tiles_w || ty >= tiles_h {
                    continue;
                }
                let cx = origin_x + tx * 16 + 8;
                let cy = origin_y + ty * 16 + 8;
                if is_valid_land_spawn_px(cx, cy, world, data) {
                    return Some((cx, cy));
                }
            }
        }
    }
    None
}

/// Picks a valid interior metatile `(tx, ty)` inside a room for `$F6` random-position enemies,
/// matching SM83 `10:6064` + `10:607B` (`flags & 0x04` ignore-collision bit) + `10:608A`
/// (`col == 0x00` strictly + `10:6127` hazard-tile exclusion + cliff-ledge exclusion, and
/// water-tile placement for water-native enemies like River Zora `0x08`).
#[allow(clippy::too_many_arguments)]
fn pick_random_spawn_tile(
    origin_x: i32,
    origin_y: i32,
    tiles_w: i32,
    tiles_h: i32,
    water_only: bool,
    ignore_collision: bool,
    used: &[(i32, i32)],
    rng: &mut u64,
    world: &impl TileWorld,
    data: &dyn SimDataProvider,
) -> Option<(i32, i32)> {
    let min_x = 1;
    let max_x = (tiles_w - 2).max(1);
    let min_y = 1;
    let max_y = (tiles_h - 2).max(1);
    let span_x = (max_x - min_x + 1) as u32;
    let span_y = (max_y - min_y + 1) as u32;

    for _ in 0..64 {
        let tx = min_x + (next_u32(rng) % span_x) as i32;
        let ty = min_y + (next_u32(rng) % span_y) as i32;
        if used.contains(&(tx, ty)) {
            continue;
        }
        if ignore_collision {
            return Some((tx, ty));
        }
        let wx = origin_x + tx * 16 + 8;
        let wy = origin_y + ty * 16 + 8;

        if water_only {
            if let Some((_, _, _, tid)) = world.tile_at_world_px(wx, wy) {
                if is_water_tile(tid) {
                    return Some((tx, ty));
                }
            }
            continue;
        }

        if !is_valid_land_spawn_px(wx, wy, world, data) {
            continue;
        }
        return Some((tx, ty));
    }
    None
}
