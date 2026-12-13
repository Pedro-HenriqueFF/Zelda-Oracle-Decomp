//! Multi-room widescreen world simulation (`WorldSim`): streams active ROM room objects across
//! the visible widescreen room window, applies Bank `3F` enemy stats, steps Link and all live
//! entities deterministically at 60 Hz, resolves Wooden Sword tile cutting & enemy/projectile
//! combat, rolls authentic ROM item drops, and processes `SimEvent` commands.

use std::cell::Cell;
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
use crate::rng::OracleRng;
use crate::script_vm::{
    resolve_shop_purchase, step_entity_script, PendingShopPurchase, ScriptHostContext, ScriptState,
};
use crate::tile_world::{DefaultSimProvider, SimDataProvider, TileWorld};
use crate::{CollisionWorld, EquipmentItem, Hitbox, LinkState, PlayerInput, WorldPos};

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

/// Single-room GBC parity mode (`160×128` overworld or `240×176` dungeon): disables widescreen
/// multi-room streaming and clamps Link inside the active room so differential tests match GBC 1:1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParityMode {
    pub room: RoomCoord,
    pub room_width_px: i32,
    pub room_height_px: i32,
}

/// Captured GBC Link WRAM (`$D000`) + equipment state for `WorldSim::load_from_wram_snapshot`.
#[derive(Debug, Clone)]
pub struct WramLinkSnapshot {
    pub x: u8,
    pub x_sub: u8,
    pub y: u8,
    pub y_sub: u8,
    pub z: i8,
    pub z_sub: u8,
    pub speed_z: i16,
    pub facing: u8,
    pub angle: u8,
    pub adjacent_walls: u8,
    pub in_air: u8,
    pub health: u8,
    pub max_health: u8,
    pub invincibility: u8,
    pub knockback: u8,
    pub inv_a: u8,
    pub inv_b: u8,
    pub num_bombs: u8,
}

/// Captured GBC object slot (`$Dx00..$DxFF`) for `WorldSim::load_from_wram_snapshot`.
#[derive(Debug, Clone)]
pub struct WramObjectSnapshot {
    pub kind: EntityKind,
    pub wram_addr: u16,
    pub rom_id: u8,
    pub subid: u8,
    pub var03: u8,
    pub state: u8,
    pub state2: u8,
    pub counter1: u8,
    pub counter2: u8,
    pub direction: u8,
    pub angle: u8,
    pub x: u8,
    pub x_sub: u8,
    pub y: u8,
    pub y_sub: u8,
    pub z: i8,
    pub z_sub: u8,
    pub speed: u8,
    pub speed_z: i16,
    pub oam_flags: u8,
    pub oam_tile_base: u8,
    pub invincibility: u8,
    pub knockback: u8,
    pub vars_30_3f: [u8; 16],
}

/// Complete initial WRAM snapshot captured from PyBoy for deterministic differential replay.
#[derive(Debug, Clone)]
pub struct WramSnapshot {
    pub game: GameId,
    pub group: u8,
    pub room_id: u8,
    pub room_width_px: i32,
    pub room_height_px: i32,
    pub frame_counter: u8,
    pub rng_lo: u8,
    pub rng_hi: u8,
    pub link: WramLinkSnapshot,
    pub objects: Vec<WramObjectSnapshot>,
}

impl ParityMode {
    pub const fn gbc_overworld(room: RoomCoord) -> Self {
        Self {
            room,
            room_width_px: 160,
            room_height_px: 128,
        }
    }

    pub const fn gbc_dungeon(room: RoomCoord) -> Self {
        Self {
            room,
            room_width_px: 240,
            room_height_px: 176,
        }
    }
}

/// Deterministic, multi-room entity & combat coordinator for a single active game world/region.
pub struct WorldSim {
    pub tick: u64,
    pub frame_counter: u8,
    next_entity_id: u32,
    rng: Cell<OracleRng>,
    pub parity_mode: Option<ParityMode>,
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
    /// World position of an active Scent Seed (`0x21`) attracting nearby enemies.
    pub scent_seed_pos: Option<WorldPos>,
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
            frame_counter: 0,
            next_entity_id: 1,
            rng: Cell::new(OracleRng::boot_default()),
            parity_mode: None,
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
            scent_seed_pos: None,
            registry,
        }
    }

    /// Creates a `WorldSim` locked to single-room GBC `ParityMode` for differential verification.
    pub fn new_parity(mode: ParityMode) -> Self {
        let mut sim = Self::new();
        sim.parity_mode = Some(mode);
        sim
    }

    /// Initializes a `ParityMode` `WorldSim` and `LinkState` directly from a captured GBC WRAM
    /// snapshot (`$D000` Link, `$D040..$DFFF` active objects, `$FF94/$FF95` RNG, and inventory),
    /// preserving exact subpixel positions, counters, and `vars_30_3f` without re-running `on_spawn`.
    pub fn load_from_wram_snapshot(
        snap: &WramSnapshot,
        data: &dyn SimDataProvider,
    ) -> (Self, LinkState) {
        let room = RoomCoord::from_room_index(snap.room_id);
        let mut sim = Self::new_parity(ParityMode {
            room,
            room_width_px: snap.room_width_px,
            room_height_px: snap.room_height_px,
        });
        sim.set_rng_hram(snap.rng_lo, snap.rng_hi);
        sim.frame_counter = snap.frame_counter;

        let origin_x = i32::from(room.col) * snap.room_width_px;
        let origin_y = i32::from(room.row) * snap.room_height_px;
        let l = &snap.link;
        let link_pos = WorldPos {
            x_subpx: ((origin_x + i32::from(l.x)) << 8) | i32::from(l.x_sub),
            y_subpx: ((origin_y + i32::from(l.y)) << 8) | i32::from(l.y_sub),
        };
        let mut link = LinkState::spawn_at(link_pos);
        link.facing = Facing::from_index(l.facing);
        link.angle = l.angle;
        link.adjacent_walls = l.adjacent_walls;
        link.warp_cooldown = 0;
        let signed_z_sub = (i32::from(l.z) << 8) | i32::from(l.z_sub);
        link.z_subpx = -signed_z_sub;
        link.z_vel_subpx = -i32::from(l.speed_z);
        link.rocs_feather_jump = l.in_air != 0 && link.z_subpx > 0;
        if l.max_health > 0 || l.health > 0 {
            link.hearts_quarter = l.health;
            link.max_hearts_quarter = l.max_health.max(l.health);
        }
        link.invuln_timer = l.invincibility;
        link.knockback_timer = l.knockback;

        link.inventory.slot_a = None;
        link.inventory.slot_b = None;
        if let Some(item) = EquipmentItem::from_treasure_id(l.inv_a) {
            link.inventory.grant_item(item, snap.game);
            link.inventory.assign_slot_a(item);
        }
        if let Some(item) = EquipmentItem::from_treasure_id(l.inv_b) {
            link.inventory.grant_item(item, snap.game);
            link.inventory.assign_slot_b(item);
        }
        link.inventory.bombs = l.num_bombs;

        for obj in &snap.objects {
            let id = EntityId(sim.next_entity_id);
            sim.next_entity_id = sim.next_entity_id.wrapping_add(1).max(1);
            let pos = WorldPos {
                x_subpx: ((origin_x + i32::from(obj.x)) << 8) | i32::from(obj.x_sub),
                y_subpx: ((origin_y + i32::from(obj.y)) << 8) | i32::from(obj.y_sub),
            };
            let req = EntitySpawnRequest {
                kind: obj.kind,
                game: snap.game,
                rom_id: obj.rom_id,
                subid: obj.subid,
                var03: obj.var03,
                home_room: room,
                pos,
                facing: Facing::from_index(obj.direction),
                flags: Default::default(),
            };
            let mut entity = Entity::new(id, req, true);
            if matches!(entity.kind, EntityKind::Enemy) && entity.rom_id != 0x59 {
                if let Some(stats) = data.enemy_stats(entity.rom_id, entity.subid) {
                    entity.apply_enemy_stats(stats);
                }
            } else if matches!(entity.kind, EntityKind::Part | EntityKind::Projectile)
                && !(0xE0..=0xE7).contains(&entity.rom_id)
            {
                if let Some(stats) = data.part_stats(entity.rom_id) {
                    entity.apply_part_stats(stats);
                }
            }
            entity.wram_addr = obj.wram_addr;
            entity.state = obj.state;
            entity.state2 = obj.state2;
            entity.counter1 = obj.counter1;
            entity.counter2 = obj.counter2;
            entity.direction = obj.direction;
            entity.angle = obj.angle;
            entity.z_subpx = -((i32::from(obj.z) << 8) | i32::from(obj.z_sub));
            entity.vel_z = -i32::from(obj.speed_z);
            entity.speed = obj.speed;
            entity.oam_flags = obj.oam_flags;
            entity.oam_tile_base = obj.oam_tile_base;
            entity.invuln_timer = obj.invincibility;
            entity.knockback_timer = obj.knockback;
            entity.vars_30_3f = obj.vars_30_3f;
            sim.entities.push(entity);
        }

        (sim, link)
    }

    /// Enables or disables single-room GBC `ParityMode`.
    pub fn set_parity_mode(&mut self, mode: Option<ParityMode>) {
        self.parity_mode = mode;
    }

    /// Returns the current Bank `00` HRAM RNG (`$FF94/$FF95`) state.
    pub fn rng_state(&self) -> OracleRng {
        self.rng.get()
    }

    /// Sets the Bank `00` RNG state directly.
    pub fn set_rng(&mut self, rng: OracleRng) {
        self.rng.set(rng);
    }

    /// Sets the Bank `00` RNG state from captured GBC HRAM bytes `($FF94, $FF95)`.
    pub fn set_rng_hram(&mut self, lo: u8, hi: u8) {
        self.rng.set(OracleRng::from_hram(lo, hi));
    }

    /// Advances the Bank `00` RNG once and returns the new `$FF94` byte.
    pub fn next_random_byte(&self) -> u8 {
        let mut r = self.rng.get();
        let out = r.next_byte();
        self.rng.set(r);
        out
    }

    /// Sets the deterministic RNG seed used for item drop rolls (useful in headless tests).
    pub fn set_drop_rng_seed(&mut self, seed: u64) {
        self.rng.set(OracleRng::from_seed_u64(seed));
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
        self.scent_seed_pos = None;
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
            rng_state: &self.rng,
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

    /// Looks up a live entity by `EntityId`.
    pub fn entity(&self, id: EntityId) -> Option<&Entity> {
        self.entities.iter().find(|e| e.id == id && e.alive)
    }

    /// Looks up a mutable live entity by `EntityId`.
    pub fn entity_mut(&mut self, id: EntityId) -> Option<&mut Entity> {
        self.entities.iter_mut().find(|e| e.id == id && e.alive)
    }

    /// Links `parent.related_obj2 = Some(child_id)` and `child.related_obj1 = Some(parent_id)`.
    pub fn link_parent_child(&mut self, parent_id: EntityId, child_id: EntityId) {
        if let Some(parent) = self.entity_mut(parent_id) {
            parent.related_obj2 = Some(child_id);
        }
        if let Some(child) = self.entity_mut(child_id) {
            child.related_obj1 = Some(parent_id);
        }
    }

    /// Clears `related_obj1` / `related_obj2` references to any entity in `dead_ids`.
    fn clear_links_to_dead(&mut self, dead_ids: &[EntityId]) {
        if dead_ids.is_empty() {
            return;
        }
        for ent in &mut self.entities {
            if let Some(id) = ent.related_obj1 {
                if dead_ids.contains(&id) {
                    ent.related_obj1 = None;
                }
            }
            if let Some(id) = ent.related_obj2 {
                if dead_ids.contains(&id) {
                    ent.related_obj2 = None;
                }
            }
        }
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
    fn active_room_size_px(&self, region: WorldRegion) -> (i32, i32) {
        self.parity_mode
            .map_or_else(|| region.room_pixel_size(), |p| (p.room_width_px, p.room_height_px))
    }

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
        let parity_rooms;
        let effective_desired = if let Some(pm) = self.parity_mode {
            parity_rooms = [pm.room];
            &parity_rooms[..]
        } else {
            desired_rooms
        };
        let desired_set: HashSet<RoomCoord> = effective_desired.iter().copied().collect();

        // Despawn entities whose home room AND current room have both left the streaming window.
        let scripts = &mut self.scripts;
        let mut despawned_ids: Vec<EntityId> = Vec::new();
        self.entities.retain(|e| {
            let keep = e.alive
                && (desired_set.contains(&e.home_room)
                    || desired_set.contains(&e.current_room(region)));
            if !keep {
                scripts.remove(&e.id);
                despawned_ids.push(e.id);
            }
            keep
        });
        self.clear_links_to_dead(&despawned_ids);

        // Remove rooms no longer in the window from `active_rooms`.
        self.active_rooms.retain(|r| desired_set.contains(r));

        // Spawn objects for newly entered rooms in deterministic sorted order.
        let mut newly_entered: Vec<RoomCoord> = effective_desired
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

            // Deterministic room-seeded Bank `00` RNG for `$F6` random-position enemies.
            let mut rng = OracleRng::from_hram(
                room.to_room_index() ^ list.group,
                room_state.wrapping_add(0x0D),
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
        rng: &mut OracleRng,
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
        self.spawn_entity_with_parent_internal(req, has_position, None, region, link, world, data)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_entity_with_parent_internal(
        &mut self,
        req: EntitySpawnRequest,
        has_position: bool,
        parent_id: Option<EntityId>,
        region: WorldRegion,
        link: &LinkState,
        world: &impl CollisionWorld,
        data: &dyn SimDataProvider,
    ) -> EntityId {
        let id = EntityId(self.next_entity_id);
        self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
        let mut entity = Entity::new(id, req, has_position);
        entity.related_obj1 = parent_id;
        if matches!(entity.kind, EntityKind::Enemy) && entity.rom_id != 0x59 {
            if let Some(stats) = data.enemy_stats(entity.rom_id, entity.subid) {
                entity.apply_enemy_stats(stats);
            }
        } else if matches!(entity.kind, EntityKind::Part | EntityKind::Projectile)
            && !(0xE0..=0xE7).contains(&entity.rom_id)
        {
            if let Some(stats) = data.part_stats(entity.rom_id) {
                entity.apply_part_stats(stats);
            }
        }
        let ctx = SimContext {
            tick: self.tick,
            frame_counter: self.frame_counter,
            room_size_px: self.active_room_size_px(region),
            region,
            link,
            world,
            data,
            rng: &self.rng,
            entities: crate::entity::EntityLookup::from_slice(&self.entities),
        };
        let behavior = self.registry.resolve(&entity);
        behavior.on_spawn(&mut entity, &ctx);
        if matches!(entity.kind, EntityKind::Interaction) {
            if let Some(binding) = data.resolve_npc_script(entity.rom_id, entity.subid) {
                self.scripts.insert(id, ScriptState::from_binding(binding));
            }
        }
        self.entities.push(entity);
        if let Some(pid) = parent_id {
            if let Some(parent) = self.entity_mut(pid) {
                parent.related_obj2 = Some(id);
            }
        }
        id
    }

    /// Spawns a child entity and links `parent.related_obj2 = Some(child_id)` and
    /// `child.related_obj1 = Some(parent_id)`.
    pub fn spawn_linked_child(
        &mut self,
        parent_id: EntityId,
        req: EntitySpawnRequest,
        region: WorldRegion,
        link: &LinkState,
        world: &impl CollisionWorld,
        data: &dyn SimDataProvider,
    ) -> EntityId {
        self.spawn_entity_with_parent_internal(
            req,
            true,
            Some(parent_id),
            region,
            link,
            world,
            data,
        )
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
        let prev_action_b = link.prev_action_b;
        let action_a_pressed = input.action_a && !prev_action_a;
        let action_b_pressed = input.action_b && !prev_action_b;
        let was_feather_jumping = link.rocs_feather_jump;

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
            && link.carrying.is_none()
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

        // Plant Link on throw tick (`07:53A3`): update facing if directional input held, but suppress
        // walking for this frame so Link stays planted while throwing.
        if !self.script_input_locked && link.carrying.is_some() && (action_a_pressed || action_b_pressed) {
            if step_input.left {
                link.facing = Facing::Left;
            } else if step_input.right {
                link.facing = Facing::Right;
            } else if step_input.up {
                link.facing = Facing::Up;
            } else if step_input.down {
                link.facing = Facing::Down;
            }
            step_input.up = false;
            step_input.down = false;
            step_input.left = false;
            step_input.right = false;
        }

        // 1. Step Link physics & timers (with full tile/water/pit/ROM cliff-ledge awareness).
        link.step_with_sim_data(step_input, world, data);
        if let Some(pm) = self.parity_mode {
            let min_x = i32::from(pm.room.col) * pm.room_width_px + 5;
            let max_x = i32::from(pm.room.col) * pm.room_width_px + pm.room_width_px - 5;
            let min_y = i32::from(pm.room.row) * pm.room_height_px + 6;
            let max_y = i32::from(pm.room.row) * pm.room_height_px + pm.room_height_px - 6;
            link.pos.x_subpx = link.pos.x_subpx.clamp(min_x << 8, max_x << 8);
            link.pos.y_subpx = link.pos.y_subpx.clamp(min_y << 8, max_y << 8);
        }
        self.push_link_out_of_solid_npcs(link);
        if link.sword_timer == 0 {
            self.cut_tiles_this_swing.clear();
        }

        let mut emitted: Vec<SimEvent> = Vec::new();
        let active_game = region.game();
        if !was_feather_jumping && link.rocs_feather_jump {
            emitted.push(SimEvent::PlaySfx(0x53));
        }

        // 1-pre. Trigger live NPC dialogue / script / shop interaction if A was pressed facing an NPC.
        if let Some(npc_id) = talk_target {
            link.sword_timer = 0;
            if let Some(ent) = self.entities.iter_mut().find(|e| e.id == npc_id && e.alive) {
                // Face the NPC toward Link (`turntofacelink`)
                let dx = link.pos.pixel_x() - ent.pos.pixel_x();
                let dy = link.pos.pixel_y() - ent.pos.pixel_y();
                ent.set_facing(if dx.abs() > dy.abs() {
                    if dx >= 0 { Facing::Right } else { Facing::Left }
                } else if dy >= 0 {
                    Facing::Down
                } else {
                    Facing::Up
                });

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
                    let r0 = self.next_random_byte() & 0x3F;
                    let r1 = self.next_random_byte() & 0x1F;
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

        // 2b. Track C1 Equipped Items: Bombs, Power Bracelet (grab/carry/throw), Seed Satchel (5 seeds).
        if !self.script_input_locked {
            self.step_equipped_items(
                link,
                input,
                action_a_pressed,
                action_b_pressed,
                region,
                world,
                data,
                &mut emitted,
            );
        }

        // 2c. Step Track C1 runtime item entities (Bombs, Explosions, Thrown tiles, Seed effects).
        self.step_item_entities(link, region, world, data, &mut emitted);

        // 3. Step all live entities in exact GBC `updateAllObjects` (`00:3382`) order:
        //    Enemies (`00:2E86`) run first; any Part/Projectile they spawn is materialized
        //    immediately so it executes its State 0 init in the same frame (`10:61DC`), followed
        //    by all remaining non-Enemy entities.
        {
            let room_size_px = self.active_room_size_px(region);
            let mut enemy_events: Vec<SimEvent> = Vec::new();
            for i in 0..self.entities.len() {
                let (before, rest) = self.entities.split_at_mut(i);
                let Some((entity, after)) = rest.split_first_mut() else {
                    break;
                };
                if !entity.alive || entity.kind != EntityKind::Enemy {
                    continue;
                }
                entity.prev_pos = entity.pos;
                if entity.invuln_timer > 0 {
                    entity.invuln_timer -= 1;
                }
                let ctx = SimContext {
                    tick: self.tick,
                    frame_counter: self.frame_counter,
                    room_size_px,
                    region,
                    link,
                    world,
                    data,
                    rng: &self.rng,
                    entities: crate::entity::EntityLookup { before, after },
                };
                let behavior = self.registry.resolve(entity);
                behavior.step(entity, &ctx, &mut enemy_events);
            }
            for ev in enemy_events {
                match ev {
                    SimEvent::SpawnEntity(req)
                        if matches!(req.kind, EntityKind::Part | EntityKind::Projectile) =>
                    {
                        self.spawn_entity_internal(req, true, region, link, world, data);
                    }
                    SimEvent::SpawnLinkedChild { parent_id, request }
                        if matches!(request.kind, EntityKind::Part | EntityKind::Projectile) =>
                    {
                        self.spawn_linked_child(parent_id, request, region, link, world, data);
                    }
                    other => emitted.push(other),
                }
            }
        }
        {
            let room_size_px = self.active_room_size_px(region);
            for i in 0..self.entities.len() {
                let (before, rest) = self.entities.split_at_mut(i);
                let Some((entity, after)) = rest.split_first_mut() else {
                    break;
                };
                if !entity.alive || entity.kind == EntityKind::Enemy {
                    continue;
                }
                if matches!(entity.kind, EntityKind::Projectile | EntityKind::Particle)
                    && (0xE0..=0xE7).contains(&entity.rom_id)
                {
                    continue;
                }
                entity.prev_pos = entity.pos;
                if entity.invuln_timer > 0 {
                    entity.invuln_timer -= 1;
                }
                let ctx = SimContext {
                    tick: self.tick,
                    frame_counter: self.frame_counter,
                    room_size_px,
                    region,
                    link,
                    world,
                    data,
                    rng: &self.rng,
                    entities: crate::entity::EntityLookup { before, after },
                };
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
                    let r0 = self.next_random_byte() & 0x3F;
                    let r1 = self.next_random_byte() & 0x1F;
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
                if !z_heights_overlap(link.z_subpx, entity.z_subpx) {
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
                SimEvent::SpawnLinkedChild { parent_id, request } => {
                    self.spawn_linked_child(parent_id, request, region, link, world, data);
                }
                SimEvent::SetRelatedObj1 { target_id, related } => {
                    if let Some(ent) = self.entity_mut(target_id) {
                        ent.related_obj1 = related;
                    }
                }
                SimEvent::SetRelatedObj2 { target_id, related } => {
                    if let Some(ent) = self.entity_mut(target_id) {
                        ent.related_obj2 = related;
                    }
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

        // 7. Reap dead entities and clear any `related_obj1`/`related_obj2` handles pointing to them.
        if self.entities.iter().any(|e| !e.alive) {
            let dead_ids: Vec<EntityId> = self
                .entities
                .iter()
                .filter(|e| !e.alive)
                .map(|e| e.id)
                .collect();
            self.entities.retain(|e| e.alive);
            self.clear_links_to_dead(&dead_ids);
        }
        self.frame_counter = self.frame_counter.wrapping_add(1);

        // Flush any SpawnEntity events from step 2b/2c/4 before exiting, and clean dead entities.
        // (Step 6 already drains `emitted` into `self.entities`!)
        host_events
    }

    #[allow(clippy::too_many_arguments)]
    fn step_equipped_items(
        &mut self,
        link: &mut LinkState,
        input: PlayerInput,
        action_a_pressed: bool,
        action_b_pressed: bool,
        region: WorldRegion,
        world: &impl TileWorld,
        data: &dyn SimDataProvider,
        emitted: &mut Vec<SimEvent>,
    ) {
        if link.death_timer > 0
            || link.pit_fall_timer > 0
            || link.drown_timer > 0
            || link.item_hold_timer > 0
        {
            link.grab_timer = 0;
            return;
        }

        let active_game = region.game();
        let (dx, dy) = match link.facing {
            Facing::Up => (0i32, -1i32),
            Facing::Right => (1, 0),
            Facing::Down => (0, 1),
            Facing::Left => (-1, 0),
        };

        // Pegasus Seed dust puffs (`06:4DA0`).
        if link.pegasus_timer > 0 && link.moving && self.tick.is_multiple_of(8) {
            self.spawn_item_entity(
                EntityKind::Particle,
                active_game,
                crate::entity::ITEM_ENT_PEGASUS_DUST,
                0,
                0,
                link.current_room(region),
                link.pos,
                link.facing,
                0,
                0,
                0,
                14,
            );
        }

        let slot_a = link.inventory.slot_a;
        let slot_b = link.inventory.slot_b;
        let is_slot_held = |item: EquipmentItem| -> bool {
            (slot_a == Some(item) && input.action_a) || (slot_b == Some(item) && input.action_b)
        };
        let is_slot_pressed = |item: EquipmentItem| -> bool {
            (slot_a == Some(item) && action_a_pressed) || (slot_b == Some(item) && action_b_pressed)
        };

        // Carrying state (Power Bracelet pot/bush/rock or lit Bomb).
        if let Some(mut carried) = link.carrying {
            let throwing = action_a_pressed || action_b_pressed;
            if carried.is_bomb {
                if carried.bomb_fuse_remaining <= 1 {
                    link.carrying = None;
                    self.spawn_item_entity(
                        EntityKind::Projectile,
                        active_game,
                        crate::entity::ITEM_ENT_EXPLOSION,
                        0,
                        0,
                        link.current_room(region),
                        link.pos,
                        link.facing,
                        0,
                        0,
                        0,
                        u16::from(crate::BOMB_EXPLOSION_TICKS),
                    );
                    emitted.push(SimEvent::PlaySfx(0x6F));
                    return;
                }
                if !throwing {
                    carried.bomb_fuse_remaining -= 1;
                }
                link.carrying = Some(carried);
            }

            if throwing {
                link.carrying = None;
                link.lift_timer = 0;
                link.throw_timer = 8; // Exact Bank 06 Anim 0x16 (`06:5CC8`: 8 ticks of 0xB0..0xB3)
                let (vx, vy) = (dx * 384, dy * 384);
                if carried.is_bomb {
                    // Exact `07:61A0` throw offset (`±1 px` along facing)
                    let spawn_pos =
                        WorldPos::from_pixels(link.pos.pixel_x() + dx, link.pos.pixel_y() + dy);
                    let id = self.spawn_item_entity(
                        EntityKind::Projectile,
                        active_game,
                        crate::entity::ITEM_ENT_BOMB,
                        0,
                        0,
                        link.current_room(region),
                        spawn_pos,
                        link.facing,
                        vx,
                        vy,
                        14 << 8,
                        u16::from(carried.bomb_fuse_remaining.max(1)),
                    );
                    if let Some(ent) = self.entities.iter_mut().find(|e| e.id == id) {
                        ent.vel_z = 240; // `07:6258` Row 0: `-0xFF10` subpx/t upward
                        ent.custom[0] = 1; // thrown
                        ent.state = 2;
                        ent.state2 = 3;
                        ent.speed = 0x3C;
                        ent.oam_flags = 0x0A;
                        ent.oam_tile_base = 0x00;
                        ent.counter1 = ent.timer.min(255) as u8;
                    }
                } else {
                    let spawn_pos =
                        WorldPos::from_pixels(link.pos.pixel_x() + dx * 6, link.pos.pixel_y() + dy * 6);
                    let id = self.spawn_item_entity(
                        EntityKind::Projectile,
                        active_game,
                        crate::entity::ITEM_ENT_THROWN_TILE,
                        0,
                        carried.tile_id,
                        link.current_room(region),
                        spawn_pos,
                        link.facing,
                        vx,
                        vy,
                        14 << 8,
                        120,
                    );
                    if let Some(ent) = self.entities.iter_mut().find(|e| e.id == id) {
                        ent.custom = [
                            i32::from(carried.drop_category),
                            carried.particle_interaction_id.map_or(-1, i32::from),
                            i32::from(carried.particle_subid),
                            0,
                        ];
                    }
                }
                emitted.push(SimEvent::PlaySfx(0x51)); // `06:50C7`
            }
            return;
        }

        // Power Bracelet (`0x16`): lift adjacent Bomb or liftable tile (`POWER_BRACELET_WEAPON_MASK`).
        if is_slot_held(EquipmentItem::PowerBracelet) && link.sword_timer == 0 && link.z_subpx == 0 {
            let probe_x = link.pos.pixel_x() + dx * 10;
            let probe_y = link.pos.pixel_y() + dy * 10;
            if let Some(bomb_idx) = self.entities.iter().position(|e| {
                e.alive
                    && e.kind == EntityKind::Projectile
                    && e.rom_id == crate::entity::ITEM_ENT_BOMB
                    && (e.pos.pixel_x() - probe_x).abs() <= 12
                    && (e.pos.pixel_y() - probe_y).abs() <= 12
            }) {
                let fuse = self.entities[bomb_idx].timer.min(255) as u8;
                self.entities[bomb_idx].alive = false;
                link.grab_timer = 0;
                link.lift_timer = 11;
                link.carrying = Some(crate::CarriedObject {
                    tile_id: 0,
                    replacement_tile_id: 0,
                    drop_category: 0,
                    particle_interaction_id: None,
                    particle_subid: 0,
                    is_bomb: true,
                    bomb_fuse_remaining: fuse,
                });
                emitted.push(SimEvent::PlaySfx(0x52));
                return;
            }

            if let Some((room, col, row, tid)) = world.tile_at_world_px(probe_x, probe_y) {
                if let Some(rule) = data.breakable_tile(world.collision_group(), tid) {
                    if (rule.weapon_mask & oracle_rom::tiles_breakable::POWER_BRACELET_WEAPON_MASK)
                        != 0
                    {
                        link.grab_timer = link.grab_timer.saturating_add(1);
                        if link.grab_timer >= crate::BRACELET_GRAB_TICKS {
                            link.grab_timer = 0;
                            link.lift_timer = 11;
                            emitted.push(SimEvent::ReplaceTile {
                                room,
                                col,
                                row,
                                new_tile_id: rule.replacement_tile_id,
                            });
                            link.carrying = Some(crate::CarriedObject {
                                tile_id: tid,
                                replacement_tile_id: rule.replacement_tile_id,
                                drop_category: rule.drop_category,
                                particle_interaction_id: rule.particle_interaction_id,
                                particle_subid: rule.particle_subid,
                                is_bomb: false,
                                bomb_fuse_remaining: 0,
                            });
                            emitted.push(SimEvent::PlaySfx(0x52));
                        }
                        return;
                    }
                }
            }
            link.grab_timer = 0;
        } else {
            link.grab_timer = 0;
        }

        // Bombs (`0x03`): lift adjacent bomb or place new bomb (max 1 active).
        if is_slot_pressed(EquipmentItem::Bombs) && link.sword_timer == 0 {
            let probe_x = link.pos.pixel_x() + dx * 10;
            let probe_y = link.pos.pixel_y() + dy * 10;
            if let Some(bomb_idx) = self.entities.iter().position(|e| {
                e.alive
                    && e.kind == EntityKind::Projectile
                    && e.rom_id == crate::entity::ITEM_ENT_BOMB
                    && (e.pos.pixel_x() - probe_x).abs() <= 12
                    && (e.pos.pixel_y() - probe_y).abs() <= 12
            }) {
                let fuse = self.entities[bomb_idx].timer.min(255) as u8;
                self.entities[bomb_idx].alive = false;
                link.lift_timer = 11;
                link.carrying = Some(crate::CarriedObject {
                    tile_id: 0,
                    replacement_tile_id: 0,
                    drop_category: 0,
                    particle_interaction_id: None,
                    particle_subid: 0,
                    is_bomb: true,
                    bomb_fuse_remaining: fuse,
                });
                emitted.push(SimEvent::PlaySfx(0x52));
                return;
            }
            let active_bombs = self
                .entities
                .iter()
                .filter(|e| {
                    e.alive
                        && e.kind == EntityKind::Projectile
                        && e.rom_id == crate::entity::ITEM_ENT_BOMB
                })
                .count();
            // Authentic GBC (`07:5386`): pressing Bombs pulls out & auto-lifts the bomb overhead.
            if active_bombs == 0 && link.carrying.is_none() && link.inventory.consume_bomb() {
                link.lift_timer = 9;
                link.carrying = Some(crate::CarriedObject {
                    tile_id: 0,
                    replacement_tile_id: 0,
                    drop_category: 0,
                    particle_interaction_id: None,
                    particle_subid: 0,
                    is_bomb: true,
                    bomb_fuse_remaining: crate::BOMB_FUSE_TICKS,
                });
                emitted.push(SimEvent::PlaySfx(0x52));
            }
        }

        // Seed Satchel (`0x19`): all 5 Mystical Seeds (`07:4CCF..07:4F35`).
        if is_slot_pressed(EquipmentItem::SeedSatchel) && link.sword_timer == 0 {
            let seed = link.inventory.selected_seed;
            if link.inventory.consume_seed(seed) {
                link.item_use_timer = 8;
                let drop_pos = WorldPos::from_pixels(
                    link.pos.pixel_x() + dx * 8,
                    link.pos.pixel_y() + dy * 8,
                );
                let room = link.current_room(region);
                match seed {
                    crate::SeedKind::Pegasus => {
                        link.pegasus_timer = crate::PEGASUS_DURATION_TICKS;
                        emitted.push(SimEvent::PlaySfx(0x72));
                        let id = self.spawn_item_entity(
                            EntityKind::Projectile,
                            active_game,
                            crate::entity::ITEM_ENT_MYSTERY_SEED,
                            1, // subid=1 -> Pegasus burst
                            0,
                            room,
                            link.pos,
                            link.facing,
                            0,
                            0,
                            0,
                            10,
                        );
                        if let Some(ent) = self.entities.iter_mut().find(|e| e.id == id) {
                            ent.state = 1;
                        }
                    }
                    crate::SeedKind::Gale => {
                        let id = self.spawn_item_entity(
                            EntityKind::Projectile,
                            active_game,
                            crate::entity::ITEM_ENT_GALE_WIND,
                            0,
                            0,
                            room,
                            link.pos,
                            link.facing,
                            0,
                            0,
                            8 << 8,
                            20,
                        );
                        if let Some(ent) = self.entities.iter_mut().find(|e| e.id == id) {
                            ent.vel_z = 32;
                        }
                        emitted.push(SimEvent::PlaySfx(0x52));
                    }
                    crate::SeedKind::Ember | crate::SeedKind::Scent | crate::SeedKind::Mystery => {
                        let rom_id = match seed {
                            crate::SeedKind::Ember => crate::entity::ITEM_ENT_EMBER_FIRE,
                            crate::SeedKind::Scent => crate::entity::ITEM_ENT_SCENT_SEED,
                            _ => crate::entity::ITEM_ENT_MYSTERY_SEED,
                        };
                        let id = self.spawn_item_entity(
                            EntityKind::Projectile,
                            active_game,
                            rom_id,
                            0,
                            0,
                            room,
                            drop_pos,
                            link.facing,
                            dx * 192,
                            dy * 192,
                            10 << 8,
                            20,
                        );
                        if let Some(ent) = self.entities.iter_mut().find(|e| e.id == id) {
                            ent.vel_z = 32;
                        }
                        emitted.push(SimEvent::PlaySfx(0x52));
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_item_entity(
        &mut self,
        kind: EntityKind,
        game: GameId,
        rom_id: u8,
        subid: u8,
        var03: u8,
        home_room: RoomCoord,
        pos: WorldPos,
        facing: Facing,
        vel_x: i32,
        vel_y: i32,
        z_subpx: i32,
        timer: u16,
    ) -> EntityId {
        let id = EntityId(self.next_entity_id);
        self.next_entity_id += 1;
        let mut ent = Entity::new(
            id,
            EntitySpawnRequest {
                kind,
                game,
                rom_id,
                subid,
                var03,
                home_room,
                pos,
                facing,
                flags: Default::default(),
            },
            true,
        );
        ent.contact_damage = 0;
        ent.vel_x = vel_x;
        ent.vel_y = vel_y;
        ent.z_subpx = z_subpx;
        ent.timer = timer;
        ent.counter1 = timer.min(255) as u8;
        ent.angle = match facing {
            Facing::Up => 0x00,
            Facing::Right => 0x08,
            Facing::Down => 0x10,
            Facing::Left => 0x18,
        };
        if rom_id == crate::entity::ITEM_ENT_EXPLOSION {
            ent.state = 2;
            ent.oam_tile_base = 0x0C; // `07:543C` S / `07:559F` A
            ent.oam_flags = 0x0A;
        }
        self.entities.push(ent);
        id
    }

    fn step_item_entities(
        &mut self,
        link: &mut LinkState,
        region: WorldRegion,
        world: &impl TileWorld,
        data: &dyn SimDataProvider,
        emitted: &mut Vec<SimEvent>,
    ) {
        let col_group = world.collision_group();
        let (rw, rh) = region.room_pixel_size();
        let active_game = region.game();
        let mut new_explosions: Vec<(RoomCoord, WorldPos)> = Vec::new();
        let mut break_requests: Vec<(RoomCoord, u8, u8, oracle_rom::tiles_breakable::BreakableTileRule)> =
            Vec::new();
        let mut drop_requests: Vec<(RoomCoord, WorldPos, u8, Option<u8>, u8)> = Vec::new();
        let mut damage_requests: Vec<(WorldPos, Hitbox, i16, DamageSource, i32)> = Vec::new();
        let mut new_scent_pos: Option<WorldPos> = None;

        let mut mystery_bonus: Vec<(RoomCoord, WorldPos, Facing)> = Vec::new();

        for idx in 0..self.entities.len() {
            if !self.entities[idx].alive {
                continue;
            }
            let kind = self.entities[idx].kind;
            let rom_id = self.entities[idx].rom_id;
            if !matches!(kind, EntityKind::Projectile | EntityKind::Particle) {
                continue;
            }
            match rom_id {
                crate::entity::ITEM_ENT_BOMB => {
                    let ent = &mut self.entities[idx];
                    ent.prev_pos = ent.pos;
                    if ent.custom[0] == 1 {
                        // Exact `07:53AD` -> `07:61A5` (`07:4C1B` wall probe + `applySpeed` BEFORE bounce)
                        if ent.vel_x != 0 || ent.vel_y != 0 {
                            let (pdx, pdy) = if ent.vel_y < 0 {
                                (0, -3)
                            } else if ent.vel_x > 0 {
                                (3, 0)
                            } else if ent.vel_y > 0 {
                                (0, 7)
                            } else {
                                (-3, 0)
                            };
                            let probe_x = ent.pos.pixel_x() + pdx;
                            let probe_y = ent.pos.pixel_y() + pdy;
                            if world.collision_at_world_px(probe_x, probe_y) != 0 {
                                ent.vel_x = 0;
                                ent.vel_y = 0;
                                ent.angle = 0xFF;
                            } else {
                                ent.pos.x_subpx += ent.vel_x;
                                ent.pos.y_subpx += ent.vel_y;
                            }
                        }
                        // Exact `00:215D` + `00:232F` + `07:6270`: bounce BEFORE gravity
                        ent.z_subpx += ent.vel_z;
                        if ent.z_subpx <= 0 {
                            ent.z_subpx = 0;
                            emitted.push(SimEvent::PlaySfx(0x52)); // `07:6220`
                            let rebound = (-ent.vel_z) >> 1; // `00:232F` objectBounce
                            if rebound < 128 {
                                ent.vel_z = 0;
                                ent.vel_x = 0;
                                ent.vel_y = 0;
                                ent.speed = 0;
                                ent.custom[0] = 0;
                                ent.state = 1;
                            } else {
                                ent.vel_z = rebound;
                                ent.speed = bounce_reduce_speed(ent.speed);
                                let sub = i32::from(ent.speed / 5) * 32;
                                ent.vel_x = ent.vel_x.signum() * sub;
                                ent.vel_y = ent.vel_y.signum() * sub;
                            }
                        } else {
                            ent.vel_z -= 28; // `07:6258` Row 0 gravity = 0x1C (28 subpx/t^2)
                        }
                    }
                    if ent.timer <= 1 {
                        ent.alive = false;
                        ent.counter1 = 0;
                        new_explosions.push((ent.home_room, ent.pos));
                    } else {
                        ent.timer -= 1;
                        ent.counter1 = ent.timer.min(255) as u8;
                    }
                }
                crate::entity::ITEM_ENT_EXPLOSION => {
                    let ent = &mut self.entities[idx];
                    ent.prev_pos = ent.pos;
                    ent.oam_tile_base = 0x0C;
                    ent.oam_flags = 0x0A;
                    if ent.subid == 0 {
                        ent.subid = 1;
                        let ex = ent.pos.pixel_x();
                        let ey = ent.pos.pixel_y();
                        for (pdx, pdy) in oracle_rom::tiles_breakable::BOMB_BLAST_TILE_PROBES {
                            if let Some((room, col, row, tid)) =
                                world.tile_at_world_px(ex + i32::from(pdx), ey + i32::from(pdy))
                            {
                                if let Some(rule) = data.breakable_tile(col_group, tid) {
                                    if (rule.weapon_mask
                                        & oracle_rom::tiles_breakable::BOMB_WEAPON_MASK)
                                        != 0
                                    {
                                        break_requests.push((room, col, row, rule));
                                    }
                                }
                            }
                        }
                        damage_requests.push((
                            ent.pos,
                            Hitbox::centered(20, 20),
                            4,
                            DamageSource::PlayerBomb,
                            512,
                        ));
                        // Bomb hurts Link (`07:5494`: ±20 px -> 2 quarter-hearts + knockback).
                        if (link.pos.pixel_x() - ex).abs() <= 20
                            && (link.pos.pixel_y() - ey).abs() <= 20
                        {
                            let kx = (link.pos.pixel_x() - ex).signum() * 384;
                            let ky = (link.pos.pixel_y() - ey).signum() * 384;
                            link.apply_damage(2, kx, ky);
                        }
                    }
                    if ent.timer <= 1 {
                        ent.alive = false;
                        ent.counter1 = 0;
                    } else {
                        ent.timer -= 1;
                        ent.counter1 = ent.timer.min(255) as u8;
                    }
                }
                crate::entity::ITEM_ENT_THROWN_TILE => {
                    let ent = &mut self.entities[idx];
                    ent.prev_pos = ent.pos;
                    let nx = ent.pos.x_subpx + ent.vel_x;
                    let ny = ent.pos.y_subpx + ent.vel_y;
                    let hit_wall = world.collision_at_world_px(nx >> 8, ny >> 8) != 0;
                    if !hit_wall {
                        ent.pos.x_subpx = nx;
                        ent.pos.y_subpx = ny;
                    }
                    ent.z_subpx += ent.vel_z;
                    ent.vel_z -= crate::CLIFF_JUMP_GRAVITY_SUBPX;
                    let epos = ent.pos;
                    let drop_cat = ent.custom[0].max(0) as u8;
                    let part_id = if ent.custom[1] >= 0 {
                        Some(ent.custom[1] as u8)
                    } else {
                        None
                    };
                    let part_sub = ent.custom[2].max(0) as u8;
                    let room = ent.home_room;
                    let hit_enemy = self.entities.iter().any(|other| {
                        other.alive
                            && other.is_damageable_enemy()
                            && other.invuln_timer == 0
                            && Hitbox::centered(6, 6).overlaps(epos, other.hitbox, other.pos)
                    });
                    if hit_wall || self.entities[idx].z_subpx <= 0 || hit_enemy {
                        self.entities[idx].alive = false;
                        emitted.push(SimEvent::PlaySfx(0x4D));
                        drop_requests.push((room, epos, drop_cat, part_id, part_sub));
                        if hit_enemy {
                            damage_requests.push((
                                epos,
                                Hitbox::centered(8, 8),
                                2,
                                DamageSource::PlayerThrown,
                                384,
                            ));
                        }
                    }
                }
                crate::entity::ITEM_ENT_EMBER_FIRE
                | crate::entity::ITEM_ENT_SCENT_SEED
                | crate::entity::ITEM_ENT_GALE_WIND
                | crate::entity::ITEM_ENT_MYSTERY_SEED => {
                    let ent = &mut self.entities[idx];
                    ent.prev_pos = ent.pos;
                    if ent.state == 0 {
                        let nx = ent.pos.x_subpx + ent.vel_x;
                        let ny = ent.pos.y_subpx + ent.vel_y;
                        let hit_wall = (ent.vel_x != 0 || ent.vel_y != 0)
                            && world.collision_at_world_px(nx >> 8, ny >> 8) != 0;
                        if !hit_wall {
                            ent.pos.x_subpx = nx;
                            ent.pos.y_subpx = ny;
                        }
                        ent.z_subpx += ent.vel_z;
                        ent.vel_z -= 28;
                        if hit_wall || ent.z_subpx <= 0 {
                            ent.z_subpx = 0;
                            ent.vel_x = 0;
                            ent.vel_y = 0;
                            ent.vel_z = 0;
                            ent.state = 1;
                            emitted.push(SimEvent::PlaySfx(0x52));
                            let (burst_timer, burst_sfx) = match rom_id {
                                crate::entity::ITEM_ENT_EMBER_FIRE => (58, 0x72),
                                crate::entity::ITEM_ENT_SCENT_SEED => (300, 0x85),
                                crate::entity::ITEM_ENT_GALE_WIND => (50, 0x90),
                                _ => (10, 0x7B),
                            };
                            ent.timer = burst_timer;
                            emitted.push(SimEvent::PlaySfx(burst_sfx));
                            if rom_id == crate::entity::ITEM_ENT_MYSTERY_SEED && ent.subid == 0 {
                                mystery_bonus.push((ent.home_room, ent.pos, ent.facing()));
                            }
                        } else if ent.timer > 1 {
                            ent.timer -= 1;
                        }
                    } else {
                        match rom_id {
                            crate::entity::ITEM_ENT_EMBER_FIRE => {
                                let ex = ent.pos.pixel_x();
                                let ey = ent.pos.pixel_y();
                                if let Some((room, col, row, tid)) =
                                    world.tile_at_world_px(ex, ey)
                                {
                                    if tid == 0x08 && !region.is_outdoor_overworld() {
                                        emitted.push(SimEvent::ReplaceTile {
                                            room,
                                            col,
                                            row,
                                            new_tile_id: 0x09,
                                        });
                                        emitted.push(SimEvent::PlaySfx(0x74));
                                    } else if let Some(rule) = data.breakable_tile(col_group, tid) {
                                        if (rule.weapon_mask
                                            & oracle_rom::tiles_breakable::EMBER_SEED_WEAPON_MASK)
                                            != 0
                                        {
                                            break_requests.push((room, col, row, rule));
                                        }
                                    }
                                }
                                damage_requests.push((
                                    ent.pos,
                                    Hitbox::centered(8, 8),
                                    2,
                                    DamageSource::PlayerFire,
                                    256,
                                ));
                            }
                            crate::entity::ITEM_ENT_SCENT_SEED => {
                                new_scent_pos = Some(ent.pos);
                            }
                            crate::entity::ITEM_ENT_GALE_WIND => {
                                damage_requests.push((
                                    ent.pos,
                                    Hitbox::centered(18, 18),
                                    2,
                                    DamageSource::PlayerGale,
                                    512,
                                ));
                            }
                            _ => {}
                        }
                        if ent.timer <= 1 {
                            ent.alive = false;
                        } else {
                            ent.timer -= 1;
                        }
                    }
                }
                crate::entity::ITEM_ENT_PEGASUS_DUST => {
                    let ent = &mut self.entities[idx];
                    ent.prev_pos = ent.pos;
                    if ent.timer <= 1 {
                        ent.alive = false;
                        ent.counter1 = 0;
                    } else {
                        ent.timer -= 1;
                        ent.counter1 = ent.timer.min(255) as u8;
                    }
                }
                _ => {}
            }
        }

        self.scent_seed_pos = new_scent_pos;
        if let Some(scent_pos) = new_scent_pos {
            for ent in &mut self.entities {
                if ent.alive && ent.is_damageable_enemy() {
                    let dx = scent_pos.pixel_x() - ent.pos.pixel_x();
                    let dy = scent_pos.pixel_y() - ent.pos.pixel_y();
                    if dx.abs() <= 64 && dy.abs() <= 64 && (dx.abs() > 4 || dy.abs() > 4) {
                        ent.pos.x_subpx += dx.signum() * 128;
                        ent.pos.y_subpx += dy.signum() * 128;
                    }
                }
            }
        }

        for (room, pos, facing) in mystery_bonus {
            match self.next_random_byte() & 3 {
                0 => {
                    let id = self.spawn_item_entity(
                        EntityKind::Projectile,
                        active_game,
                        crate::entity::ITEM_ENT_EMBER_FIRE,
                        0,
                        0,
                        room,
                        pos,
                        facing,
                        0,
                        0,
                        0,
                        58,
                    );
                    if let Some(ent) = self.entities.iter_mut().find(|e| e.id == id) {
                        ent.state = 1;
                    }
                }
                1 => {
                    let id = self.spawn_item_entity(
                        EntityKind::Projectile,
                        active_game,
                        crate::entity::ITEM_ENT_SCENT_SEED,
                        0,
                        0,
                        room,
                        pos,
                        facing,
                        0,
                        0,
                        0,
                        300,
                    );
                    if let Some(ent) = self.entities.iter_mut().find(|e| e.id == id) {
                        ent.state = 1;
                    }
                }
                2 => {
                    link.pegasus_timer = crate::PEGASUS_DURATION_TICKS;
                }
                _ => {
                    let id = self.spawn_item_entity(
                        EntityKind::Projectile,
                        active_game,
                        crate::entity::ITEM_ENT_GALE_WIND,
                        0,
                        0,
                        room,
                        pos,
                        facing,
                        0,
                        0,
                        0,
                        50,
                    );
                    if let Some(ent) = self.entities.iter_mut().find(|e| e.id == id) {
                        ent.state = 1;
                    }
                }
            }
        }

        for (room, pos) in new_explosions {
            self.spawn_item_entity(
                EntityKind::Projectile,
                active_game,
                crate::entity::ITEM_ENT_EXPLOSION,
                0,
                0,
                room,
                pos,
                Facing::Down,
                0,
                0,
                0,
                u16::from(crate::BOMB_EXPLOSION_TICKS),
            );
            emitted.push(SimEvent::PlaySfx(0x6F));
        }

        let mut seen_tiles = HashSet::new();
        for (room, col, row, rule) in break_requests {
            if !seen_tiles.insert((room, col, row)) {
                continue;
            }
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
            drop_requests.push((
                room,
                tile_pos,
                rule.drop_category,
                rule.particle_interaction_id,
                rule.particle_subid,
            ));
        }

        for (room, tile_pos, drop_cat, part_id, part_sub) in drop_requests {
            if let Some(pid) = part_id {
                emitted.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                    kind: EntityKind::Particle,
                    game: active_game,
                    rom_id: pid,
                    subid: part_sub,
                    var03: 0,
                    home_room: room,
                    pos: tile_pos,
                    facing: Facing::Down,
                    flags: Default::default(),
                }));
            }
            if let Some(spec) = data.tile_drop_spec(drop_cat) {
                let r0 = self.next_random_byte() & 0x3F;
                let r1 = self.next_random_byte() & 0x1F;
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

        for (dpos, dbox, amount, source, kb_speed) in damage_requests {
            for ent in &mut self.entities {
                if !ent.alive || !ent.is_damageable_enemy() || ent.invuln_timer > 0 {
                    continue;
                }
                if dbox.overlaps(dpos, ent.hitbox, ent.pos) {
                    let kx = (ent.pos.pixel_x() - dpos.pixel_x()).signum() * kb_speed;
                    let ky = (ent.pos.pixel_y() - dpos.pixel_y()).signum() * kb_speed;
                    let dmg = DamageEvent {
                        amount,
                        knockback_vx: kx,
                        knockback_vy: ky,
                        source,
                    };
                    let behavior = self.registry.resolve(ent);
                    behavior.on_damaged(ent, dmg, emitted);
                    if !ent.alive {
                        emitted.push(SimEvent::SpawnEntity(EntitySpawnRequest {
                            kind: EntityKind::Particle,
                            game: ent.game,
                            rom_id: INTERACTION_KILL_ENEMY_PUFF,
                            subid: 0,
                            var03: 0,
                            home_room: ent.home_room,
                            pos: ent.pos,
                            facing: Facing::Down,
                            flags: Default::default(),
                        }));
                    }
                }
            }
        }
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

/// Flying / airborne enemy IDs that ignore ground collision on spawn (Keese `0x32`, Ghini `0x23`,
/// Crow `0x27`, Wallmaster `0x39`). Note: `0x22` is Arrow Shrouded Stalfos (ground enemy).
#[inline]
const fn is_flying_enemy(rom_id: u8) -> bool {
    matches!(rom_id, 0x23 | 0x27 | 0x32 | 0x39)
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
    rng: &mut OracleRng,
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
        let tx = min_x + (u32::from(rng.next_byte()) % span_x) as i32;
        let ty = min_y + (u32::from(rng.next_byte()) % span_y) as i32;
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

/// Exact SM83 Bank `00` (`00:1CAE..00:1CCE` S / `00:1CE8..00:1D08` A) Z-height overlap check
/// between Link (`$D00F`) and an enemy/object (`$Dx8F`):
/// `((link_zh - 3) - obj_zh + 7) as u8 < 0x0E`, where `zh = (-z_subpx) >> 8`.
#[inline]
pub const fn z_heights_overlap(link_z_subpx: i32, obj_z_subpx: i32) -> bool {
    let link_zh = ((-link_z_subpx) >> 8) as u8;
    let obj_zh = ((-obj_z_subpx) >> 8) as u8;
    link_zh.wrapping_sub(3).wrapping_sub(obj_zh).wrapping_add(7) < 0x0E
}

/// Exact Bank `07` (`07:6270`) thrown-object bounce speed reduction table.
#[inline]
const fn bounce_reduce_speed(speed: u8) -> u8 {
    match speed {
        0x05 => 0x00,
        0x0A | 0x0F => 0x05,
        0x14 | 0x19 => 0x0A,
        0x1E | 0x23 => 0x0F,
        0x28 | 0x2D => 0x14,
        0x32 | 0x37 => 0x19,
        0x3C | 0x41 => 0x1E,
        0x46 | 0x4B => 0x23,
        0x50 | 0x55 => 0x28,
        0x5A | 0x5F => 0x2D,
        0x64 => 0x32,
        other => other / 2,
    }
}
