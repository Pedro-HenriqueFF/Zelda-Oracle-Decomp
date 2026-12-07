//! Unified Zelda Oracle Engine — Native PC Application.
//! Hosts both Oracle of Seasons (AZ7E) and Oracle of Ages (AZ8E) with separate authentic campaigns,
//! playable Link with authentic ROM walk/sword-swing/Wooden Sword sprites, exact SM83 `$DB00`
//! collision & corner-nudging, water/pit/cliff-ledge physics, Wooden Shield blocking, living
//! neighboring rooms & interior NPCs, true widescreen, real ROM-tile border expansion,
//! authentic ROM-asset 4-corner HUD & in-game minimap, framed cave/house & menu overlays,
//! deep Day/Night dynamic lighting, shoreline-mirrored water reflections, cumulus cloud shadows,
//! dark Fog-of-War, and an optional CRT TV filter.

use std::collections::{HashMap, HashSet};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use egui::{
    Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, Stroke, StrokeKind,
    TextureHandle, TextureOptions,
};
use oracle_render::{
    region_for_group, DebugSandboxKind, DialogueState, EntityDrawInfo, FrameStats, InventoryIcons,
    InventorySubscreen, LinkDrawInfo, PointLightGpu, SceneCompositor, SlidingBlockDrawInfo,
    VisualSettings, WidescreenCamera, WorldRenderer, DIALOGUE_BOX_H, DIALOGUE_BOX_W, INVENTORY_H,
    INVENTORY_W, MAX_POINT_LIGHTS,
};
use oracle_rom::objects::{load_room_objects, RoomObjectList};
use oracle_rom::sprites::Facing;
use oracle_rom::text::{decode_text, RomFont, TextSubstitutions};
use oracle_rom::ui_assets::{load_ingame_minimap, HudAssets};
use oracle_rom::warps::{WarpChoreography, WarpTrigger};
use oracle_rom::{GameId, OracleRom, RomSet};
use oracle_sim::{
    check_warp_trigger_with_world, CaveOverlayState, DayNightClock, EntityKind,
    EntitySpawnRequest, LinkState, PlayerInput, RoomObjectProvider, RomSimProvider, SimEvent,
    SimulationClock, WorldPos, WorldSim,
};
use oracle_world::{
    active_rooms_for_rect, FogOfWar, RoomCoord, RoomFlagsStore, SaveSlot, WorldRegion,
    ROOMFLAG_BIT_EVENT, ROOMFLAG_BIT_VISITED,
};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

struct Landmark {
    name: &'static str,
    game: GameId,
    group: u8,
    room: u8,
    tile_col: i32,
    tile_row: i32,
}

const LANDMARKS: &[Landmark] = &[
    Landmark { name: "Horon Village Square", game: GameId::Seasons, group: 0, room: 0xE8, tile_col: 5, tile_row: 5 },
    Landmark { name: "Horon Village (Maku Gate)", game: GameId::Seasons, group: 0, room: 0xD9, tile_col: 4, tile_row: 6 },
    Landmark { name: "Sunken City", game: GameId::Seasons, group: 0, room: 0x4E, tile_col: 4, tile_row: 4 },
    Landmark { name: "Temple Remains", game: GameId::Seasons, group: 0, room: 0x24, tile_col: 5, tile_row: 4 },
    Landmark { name: "Samasa Desert", game: GameId::Seasons, group: 0, room: 0xDF, tile_col: 4, tile_row: 4 },
    Landmark { name: "Subrosia Market", game: GameId::Seasons, group: 1, room: 0x35, tile_col: 5, tile_row: 5 },
    Landmark { name: "Gnarled Root (D1)", game: GameId::Seasons, group: 4, room: 0x09, tile_col: 7, tile_row: 5 },
    Landmark { name: "Lynna City (Maku Tree)", game: GameId::Ages, group: 0, room: 0x78, tile_col: 5, tile_row: 6 },
    Landmark { name: "Lynna Village Square", game: GameId::Ages, group: 0, room: 0x77, tile_col: 5, tile_row: 4 },
    Landmark { name: "Crescent Island", game: GameId::Ages, group: 0, room: 0xBA, tile_col: 5, tile_row: 4 },
    Landmark { name: "Queen Ambi's Palace (Past)", game: GameId::Ages, group: 1, room: 0x16, tile_col: 5, tile_row: 5 },
    Landmark { name: "Spirit's Grave (D1)", game: GameId::Ages, group: 4, room: 0x1E, tile_col: 7, tile_row: 5 },
];

/// Crisp nearest-neighbor ROM HUD & in-game Minimap textures cached per game for the 4-corner HUD.
struct HudGpuKit {
    hearts: [TextureHandle; 5],
    digits: [TextureHandle; 10],
    rupee: TextureHandle,
    key: TextureHandle,
    equip_icons: HashMap<oracle_sim::EquipmentItem, TextureHandle>,
    seed_icons: [TextureHandle; 5],
    minimap_main: TextureHandle,
    minimap_alt: TextureHandle,
    minimap_cols: u8,
    minimap_rows: u8,
}

impl HudGpuKit {
    fn load(ctx: &egui::Context, rom: &OracleRom) -> Option<Self> {
        let hud = HudAssets::load_from_rom(rom).ok()?;
        let map0 = load_ingame_minimap(rom, false).ok()?;
        let map1 = load_ingame_minimap(rom, true).ok()?;
        let tag = rom.game_id().short_name();

        let upload = |name: String, w: usize, h: usize, rgba: &[u8]| -> TextureHandle {
            let img = ColorImage::from_rgba_unmultiplied([w, h], rgba);
            ctx.load_texture(name, img, TextureOptions::NEAREST)
        };

        let hearts = std::array::from_fn(|i| upload(format!("{tag}_heart_{i}"), 8, 8, &hud.hearts[i]));
        let digits = std::array::from_fn(|i| upload(format!("{tag}_digit_{i}"), 8, 8, &hud.digits[i]));
        let rupee = upload(format!("{tag}_rupee"), 8, 8, &hud.rupee_icon);
        let key = upload(format!("{tag}_key"), 8, 8, &hud.key_icon);

        let mut equip_icons = HashMap::new();
        for item in oracle_sim::EquipmentItem::ALL {
            let tid = item.treasure_id(rom.game_id());
            let rgba = oracle_rom::ui_assets::decode_inventory_item_icon_16x16(rom, tid)
                .or_else(|| oracle_rom::ui_assets::decode_treasure_icon_16x16(rom, tid, 0x00))
                .unwrap_or(hud.item_icons[0]);
            equip_icons.insert(item, upload(format!("{tag}_equip_{tid:02x}"), 16, 16, &rgba));
        }
        let seed_icons = std::array::from_fn(|i| {
            let rgba = oracle_rom::ui_assets::decode_seed_hud_icon_16x16(rom, 0x20 + i as u8)
                .unwrap_or(hud.item_icons[3]);
            upload(format!("{tag}_seed_{i}"), 16, 16, &rgba)
        });

        let minimap_main = upload(
            format!("{tag}_minimap_0"),
            map0.width as usize,
            map0.height as usize,
            &map0.rgba,
        );
        let minimap_alt = upload(
            format!("{tag}_minimap_1"),
            map1.width as usize,
            map1.height as usize,
            &map1.rgba,
        );

        Some(Self {
            hearts,
            digits,
            rupee,
            key,
            equip_icons,
            seed_icons,
            minimap_main,
            minimap_alt,
            minimap_cols: map0.cols,
            minimap_rows: map0.rows,
        })
    }
}

struct GpuState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    world_renderer: WorldRenderer,
    compositor: SceneCompositor,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
    hud_kits: HashMap<GameId, HudGpuKit>,
}

struct RomObjectLookup<'a> {
    rom: &'a OracleRom,
    group: u8,
    room_flags: &'a RoomFlagsStore,
}

impl RoomObjectProvider for RomObjectLookup<'_> {
    fn game_id(&self) -> GameId {
        self.rom.game_id()
    }

    fn room_objects(&self, room: RoomCoord) -> Option<RoomObjectList> {
        load_room_objects(self.rom, self.group, room.to_room_index()).ok()
    }

    fn is_room_after_event(&self, room: RoomCoord) -> bool {
        self.room_flags.has_flag(
            self.rom.game_id(),
            self.group,
            room.to_room_index(),
            ROOMFLAG_BIT_EVENT,
        )
    }
}

/// Maps `RoomCoord::new(0, 0)` to a single cave/house interior room so its entities live in
/// room-local `(0..rw, 0..rh)` coordinates matching `CaveOverlayState::link`.
struct SingleRoomObjectLookup<'a> {
    rom: &'a OracleRom,
    group: u8,
    room_id: u8,
}

impl RoomObjectProvider for SingleRoomObjectLookup<'_> {
    fn game_id(&self) -> GameId {
        self.rom.game_id()
    }

    fn room_objects(&self, _room: RoomCoord) -> Option<RoomObjectList> {
        load_room_objects(self.rom, self.group, self.room_id).ok()
    }
}

struct OracleApp {
    roms: RomSet,
    gpu: Option<GpuState>,
    active_game: GameId,
    active_group: u8,
    active_season: u8,
    playable_mode: bool,
    link: LinkState,
    world_sim: WorldSim,
    sim_world_key: (GameId, u8, u8),
    cave_overlay: Option<CaveOverlayState>,
    rom_fonts: HashMap<GameId, RomFont>,
    inventory_icons: HashMap<GameId, InventoryIcons>,
    inventory_ui: InventorySubscreen,
    inventory_tex: Option<TextureHandle>,
    dialogue: DialogueState,
    dialogue_tex: Option<TextureHandle>,
    /// Suppresses `action_a` until released after closing/opening dialogue so Link never swings his sword.
    suppress_action_a: bool,
    menu_open: bool,
    sim_clock: SimulationClock,
    day_night: DayNightClock,
    fog: FogOfWar,
    save_slots: HashMap<GameId, SaveSlot>,
    save_status: String,
    sandbox_kind: Option<DebugSandboxKind>,
    sandbox_return: Option<(u8, u8, i32, i32)>,
    visuals: VisualSettings,
    camera: WidescreenCamera,
    show_hud: bool,
    show_inspector: bool,
    show_room_grid: bool,
    show_collisions: bool,
    show_gbc_guide: bool,
    show_entity_spawns: bool,
    animate_tiles: bool,
    held_keys: HashSet<KeyCode>,
    dragging: bool,
    last_cursor: Option<(f32, f32)>,
    start_instant: Instant,
    last_frame: Instant,
    anim_accum_secs: f64,
    last_stats: FrameStats,
}

impl OracleApp {
    fn new(roms: RomSet) -> Self {
        let active_game = if roms.seasons.is_some() {
            GameId::Seasons
        } else {
            GameId::Ages
        };
        let mut save_slots = HashMap::new();
        save_slots.insert(
            GameId::Seasons,
            SaveSlot::new_campaign(GameId::Seasons, 0, "Link"),
        );
        save_slots.insert(
            GameId::Ages,
            SaveSlot::new_campaign(GameId::Ages, 0, "Link"),
        );
        let mut rom_fonts = HashMap::new();
        let mut inventory_icons = HashMap::new();
        for rom in roms.iter() {
            if let Ok(font) = RomFont::load_from_rom(rom) {
                rom_fonts.insert(rom.game_id(), font);
            }
            if let Some(icons) = InventoryIcons::load_from_rom(rom) {
                inventory_icons.insert(rom.game_id(), icons);
            }
        }
        let mut app = Self {
            roms,
            gpu: None,
            active_game,
            active_group: 0,
            active_season: 0,
            playable_mode: true,
            link: LinkState::spawn_at(WorldPos::from_pixels(0, 0)),
            world_sim: WorldSim::new(),
            sim_world_key: (active_game, 0, 0),
            cave_overlay: None,
            rom_fonts,
            inventory_icons,
            inventory_ui: InventorySubscreen::default(),
            inventory_tex: None,
            dialogue: DialogueState::default(),
            dialogue_tex: None,
            suppress_action_a: false,
            menu_open: false,
            sim_clock: SimulationClock::new(),
            day_night: DayNightClock::default(),
            fog: FogOfWar::new(),
            save_slots,
            save_status: String::new(),
            sandbox_kind: None,
            sandbox_return: None,
            visuals: VisualSettings::default(),
            camera: WidescreenCamera {
                center_x: 0.0,
                center_y: 0.0,
                zoom: 0.90,
            },
            show_hud: true,
            show_inspector: false,
            show_room_grid: false,
            show_collisions: false,
            show_gbc_guide: false,
            show_entity_spawns: false,
            animate_tiles: true,
            held_keys: HashSet::new(),
            dragging: false,
            last_cursor: None,
            start_instant: Instant::now(),
            last_frame: Instant::now(),
            anim_accum_secs: 0.0,
            last_stats: FrameStats::default(),
        };
        if active_game == GameId::Seasons {
            app.spawn_link_in_room(0xE8, 5, 5);
        } else {
            app.spawn_link_in_room(0x78, 5, 6);
        }
        app
    }

    fn spawn_link_in_room(&mut self, room_id: u8, tile_col: i32, tile_row: i32) {
        let region = region_for_group(self.active_game, self.active_group, self.active_season);
        let (rw, rh) = region.room_pixel_size();
        let coord = RoomCoord::from_room_index(room_id);
        let wx = i32::from(coord.col) * rw + tile_col * 16 + 8;
        let wy = i32::from(coord.row) * rh + tile_row * 16 + 8;
        self.link = LinkState::spawn_at(WorldPos::from_pixels(wx, wy));
        self.camera.center_x = wx as f32;
        self.camera.center_y = wy as f32;
        self.cave_overlay = None;
        self.fog
            .reveal_instant(self.active_game, self.active_group, room_id);
        for (dc, dr) in [(-1i32, 0), (1, 0), (0, -1), (0, 1)] {
            let nc = i32::from(coord.col) + dc;
            let nr = i32::from(coord.row) + dr;
            if (0..16).contains(&nc) && (0..16).contains(&nr) {
                self.fog.discover_room(
                    self.active_game,
                    self.active_group,
                    RoomCoord::new(nc as u8, nr as u8).to_room_index(),
                );
            }
        }
    }

    fn sample_input(&self) -> PlayerInput {
        PlayerInput {
            up: self.held_keys.contains(&KeyCode::KeyW) || self.held_keys.contains(&KeyCode::ArrowUp),
            down: self.held_keys.contains(&KeyCode::KeyS) || self.held_keys.contains(&KeyCode::ArrowDown),
            left: self.held_keys.contains(&KeyCode::KeyA) || self.held_keys.contains(&KeyCode::ArrowLeft),
            right: self.held_keys.contains(&KeyCode::KeyD) || self.held_keys.contains(&KeyCode::ArrowRight),
            action_a: self.held_keys.contains(&KeyCode::Space)
                || self.held_keys.contains(&KeyCode::KeyZ)
                || self.held_keys.contains(&KeyCode::KeyJ),
            action_b: self.held_keys.contains(&KeyCode::KeyX)
                || self.held_keys.contains(&KeyCode::KeyK),
        }
    }

    fn group_label(game: GameId, group: u8) -> &'static str {
        match (game, group) {
            (GameId::Seasons, 0) => "0 — Holodrum Overworld",
            (GameId::Seasons, 1) => "1 — Subrosia & Indoors",
            (GameId::Seasons, 2) => "2 — Indoors (Group 2)",
            (GameId::Seasons, 3) => "3 — Indoors (Group 3)",
            (GameId::Seasons, 4) => "4 — Dungeons (Group 4)",
            (GameId::Seasons, 5) => "5 — Dungeons (Group 5)",
            (GameId::Ages, 0) => "0 — Labrynna Present",
            (GameId::Ages, 1) => "1 — Labrynna Past",
            (GameId::Ages, 2) => "2 — Underwater Present / Indoors",
            (GameId::Ages, 3) => "3 — Underwater Past / Indoors",
            (GameId::Ages, 4) => "4 — Dungeons (Group 4)",
            (GameId::Ages, 5) => "5 — Dungeons (Group 5)",
            _ => "Other Group",
        }
    }

    fn season_label(season: u8) -> &'static str {
        match season & 3 {
            0 => "Spring",
            1 => "Summer",
            2 => "Autumn",
            _ => "Winter",
        }
    }

    fn build_dynamic_lights(
        &self,
        gpu: &GpuState,
        region: WorldRegion,
        visible_rooms: &[RoomCoord],
        link_pos: (f32, f32),
        darkness: f32,
    ) -> Vec<PointLightGpu> {
        let mut lights = Vec::with_capacity(MAX_POINT_LIGHTS);

        // 1. Link's warm flickering lantern glow at night/dusk or indoors/dungeons
        let link_light_strength = if !region.is_outdoor_overworld() {
            0.75
        } else {
            (darkness * 1.35).clamp(0.0, 1.25)
        };
        if self.playable_mode && (link_light_strength > 0.05 || self.link.sword_timer > 0) {
            let sword_boost = if self.link.sword_timer > 0 { 0.35 } else { 0.0 };
            lights.push(PointLightGpu {
                pos_radius_intensity: [
                    link_pos.0,
                    link_pos.1,
                    84.0 + sword_boost * 18.0,
                    link_light_strength + sword_boost,
                ],
                color_phase: [1.30, 0.94, 0.50, 0.0],
            });
        }

        // 2. Warm cozy amber lights on house doorways / cave entrances at dusk & night
        let door_strength = if !region.is_outdoor_overworld() {
            0.85
        } else {
            (darkness * 1.45).clamp(0.0, 1.30)
        };
        if door_strength > 0.08 {
            let (rw, rh) = region.room_pixel_size();
            for coord in visible_rooms {
                if lights.len() >= MAX_POINT_LIGHTS {
                    break;
                }
                let rid = coord.to_room_index();
                let Some(chunk) = gpu.world_renderer.get_chunk(
                    self.active_game,
                    self.active_group,
                    self.active_season,
                    rid,
                ) else {
                    continue;
                };
                let ox = (i32::from(coord.col) * rw) as f32;
                let oy = (i32::from(coord.row) * rh) as f32;
                for (wi, warp) in chunk.warps.iter().enumerate() {
                    if lights.len() >= MAX_POINT_LIGHTS {
                        break;
                    }
                    if let WarpTrigger::Tile { col, row } = warp.trigger {
                        lights.push(PointLightGpu {
                            pos_radius_intensity: [
                                ox + f32::from(col) * 16.0 + 8.0,
                                oy + f32::from(row) * 16.0 + 8.0,
                                58.0,
                                door_strength,
                            ],
                            color_phase: [1.35, 0.80, 0.34, (rid as f32) * 0.7 + wi as f32],
                        });
                    }
                }
            }
        }

        // 3. Warm flickering point lights on lit dungeon torches (`0x09`)
        {
            let (rw, rh) = region.room_pixel_size();
            for coord in visible_rooms {
                if lights.len() >= MAX_POINT_LIGHTS {
                    break;
                }
                let rid = coord.to_room_index();
                let Some(chunk) = gpu.world_renderer.get_chunk(
                    self.active_game,
                    self.active_group,
                    self.active_season,
                    rid,
                ) else {
                    continue;
                };
                let ox = (i32::from(coord.col) * rw) as f32;
                let oy = (i32::from(coord.row) * rh) as f32;
                for r in 0..chunk.layout.height {
                    for c in 0..chunk.layout.width {
                        if lights.len() >= MAX_POINT_LIGHTS {
                            break;
                        }
                        if chunk.layout.get(c, r) == 0x09 {
                            lights.push(PointLightGpu {
                                pos_radius_intensity: [
                                    ox + (c as f32) * 16.0 + 8.0,
                                    oy + (r as f32) * 16.0 + 8.0,
                                    64.0,
                                    1.25,
                                ],
                                color_phase: [1.45, 0.78, 0.28, (r * 15 + c) as f32 * 0.9],
                            });
                        }
                    }
                }
            }
        }

        lights
    }

    fn save_slot_path(game: GameId) -> PathBuf {
        PathBuf::from("saves").join(format!("{}_slot0.zora", game.short_name()))
    }

    fn save_current_slot(&mut self) {
        let region = region_for_group(self.active_game, self.active_group, self.active_season);
        let room = self.link.current_room(region).to_room_index();
        let (tc, tr) = self.link.current_tile_in_room(region);
        let slot = self
            .save_slots
            .entry(self.active_game)
            .or_insert_with(|| SaveSlot::new_campaign(self.active_game, 0, "Link"));
        slot.active_group = self.active_group;
        slot.active_room = room;
        slot.active_season = self.active_season;
        slot.spawn_tile_col = tc;
        slot.spawn_tile_row = tr;
        slot.hearts_quarter = self.link.hearts_quarter;
        slot.max_hearts_quarter = self.link.max_hearts_quarter;
        slot.rupees = self.link.rupees;
        slot.keys = self.link.keys;
        slot.play_time_ticks = self.world_sim.tick;
        let path = Self::save_slot_path(self.active_game);
        self.save_status = match slot.save_to_file(&path) {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("Save failed: {e}"),
        };
    }

    fn load_current_slot(&mut self) {
        let path = Self::save_slot_path(self.active_game);
        match SaveSlot::load_from_file(&path) {
            Ok(slot) => {
                self.sandbox_kind = None;
                self.active_group = slot.active_group;
                self.active_season = slot.active_season;
                self.spawn_link_in_room(
                    slot.active_room,
                    i32::from(slot.spawn_tile_col),
                    i32::from(slot.spawn_tile_row),
                );
                self.link.hearts_quarter = slot.hearts_quarter.max(4);
                self.link.max_hearts_quarter = slot.max_hearts_quarter.max(12);
                self.link.rupees = slot.rupees;
                self.link.keys = slot.keys;
                self.save_slots.insert(self.active_game, slot);
                self.save_status = format!("Loaded {}", path.display());
            }
            Err(e) => {
                self.save_status = format!("Load failed: {e}");
            }
        }
    }

    fn enter_debug_sandbox(&mut self, kind: DebugSandboxKind) {
        let Some(rom) = self.roms.get(self.active_game).cloned() else {
            return;
        };
        if self.sandbox_kind.is_none() {
            let cur_region =
                region_for_group(self.active_game, self.active_group, self.active_season);
            let cur_room = self.link.current_room(cur_region).to_room_index();
            let (tc, tr) = self.link.current_tile_in_room(cur_region);
            self.sandbox_return = Some((
                self.active_group,
                cur_room,
                i32::from(tc),
                i32::from(tr),
            ));
        }
        let season = if kind == DebugSandboxKind::Overworld && self.active_game == GameId::Seasons {
            self.active_season
        } else {
            0
        };
        let (group, room_id) = {
            let Some(gpu) = self.gpu.as_mut() else {
                return;
            };
            let Ok(res) =
                gpu.world_renderer
                    .load_debug_sandbox_room(&gpu.device, &gpu.queue, &rom, season, kind)
            else {
                return;
            };
            res
        };
        self.active_group = group;
        self.active_season = season;
        self.sandbox_kind = Some(kind);
        let (spawn_c, spawn_r) = match kind {
            DebugSandboxKind::Overworld => (9, 3), // Seam between West (ledges/foliage) & East (pits/water/combat)
            DebugSandboxKind::Dungeon => (7, 6),
        };
        self.spawn_link_in_room(room_id, spawn_c, spawn_r);
        self.world_sim.reset();
        self.sim_world_key = (self.active_game, self.active_group, self.active_season);

        // Spawn live test enemies directly in the open arena for combat & GBC hit-flash testing.
        let region = region_for_group(self.active_game, group, season);
        let (rw, rh) = region.room_pixel_size();
        let enemy_room_id = match kind {
            DebugSandboxKind::Overworld => room_id.wrapping_add(1), // East sandbox room `0xCD`
            DebugSandboxKind::Dungeon => room_id,
        };
        let rc = RoomCoord::from_room_index(enemy_room_id);
        let ox = i32::from(rc.col) * rw;
        let oy = i32::from(rc.row) * rh;
        let sim_data = RomSimProvider::new(&rom);
        let Some(gpu) = self.gpu.as_ref() else {
            return;
        };
        let col_view = gpu
            .world_renderer
            .collision_view(self.active_game, group, season, None);
        let test_enemies: &[(u8, i32, i32)] = match kind {
            DebugSandboxKind::Overworld => &[(0x09, 6, 5), (0x0C, 8, 5)], // Octorok & Arrow Moblin
            DebugSandboxKind::Dungeon => &[(0x31, 11, 7), (0x32, 12, 5)], // Stalfos & Keese
        };
        for &(enemy_id, ec, er) in test_enemies {
            self.world_sim.spawn_entity_with_data(
                EntitySpawnRequest {
                    kind: EntityKind::Enemy,
                    game: self.active_game,
                    rom_id: enemy_id,
                    subid: 0,
                    var03: 0,
                    home_room: rc,
                    pos: WorldPos::from_pixels(ox + ec * 16 + 8, oy + er * 16 + 8),
                    facing: Facing::Down,
                    flags: Default::default(),
                },
                region,
                &self.link,
                &col_view,
                &sim_data,
            );
        }
    }

    fn exit_debug_sandbox(&mut self) {
        self.sandbox_kind = None;
        if let Some((group, room, tc, tr)) = self.sandbox_return.take() {
            self.active_group = group;
            self.spawn_link_in_room(room, tc, tr);
        } else if self.active_game == GameId::Seasons {
            self.active_group = 0;
            self.spawn_link_in_room(0xE8, 5, 5);
        } else {
            self.active_group = 0;
            self.spawn_link_in_room(0x78, 5, 6);
        }
        self.world_sim.reset();
    }

    fn update_and_render(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f64().clamp(0.0, 0.1);
        self.last_frame = now;
        let elapsed_secs = now.duration_since(self.start_instant).as_secs_f32();

        self.day_night.advance(dt as f32);
        self.fog.update(dt as f32);

        let region = region_for_group(self.active_game, self.active_group, self.active_season);
        let current_world_key = (self.active_game, self.active_group, self.active_season);
        if self.sim_world_key != current_world_key {
            self.world_sim.reset();
            self.sim_world_key = current_world_key;
        }
        let mut input = self.sample_input();
        let raw_action_a = input.action_a;
        if self.suppress_action_a {
            if !raw_action_a {
                self.suppress_action_a = false;
            } else {
                input.action_a = false;
            }
        }

        let Some(rom) = self.roms.get(self.active_game).cloned() else {
            return;
        };
        let sim_data = RomSimProvider::new(&rom);

        // Stream ROM room objects across the visible widescreen room window so neighboring rooms
        // stay live with authentic Bank 3F enemy stats before stepping the simulation.
        // Pre-load each non-placeholder chunk first so `$F6`/`$F7` spawn collision checks always
        // read real `$DB00` room collisions instead of fallback `0x0F`.
        if self.sandbox_kind.is_none() {
            if let Some(gpu) = self.gpu.as_mut() {
                let vis_rect = self
                    .camera
                    .visible_world_rect(gpu.config.width, gpu.config.height);
                let stream_rooms = active_rooms_for_rect(region, vis_rect, 1);
                for &rc in &stream_rooms {
                    if !region.is_placeholder_room(i32::from(rc.col), i32::from(rc.row)) {
                        let _ = gpu.world_renderer.ensure_chunk(
                            &gpu.device,
                            &gpu.queue,
                            &rom,
                            self.active_group,
                            self.active_season,
                            rc.to_room_index(),
                        );
                    }
                }
                let col_view = gpu.world_renderer.collision_view(
                    self.active_game,
                    self.active_group,
                    self.active_season,
                    None,
                );
                let default_flags = RoomFlagsStore::new();
                let room_flags = self
                    .save_slots
                    .get(&self.active_game)
                    .map_or(&default_flags, |s| &s.room_flags);
                let provider = RomObjectLookup {
                    rom: &rom,
                    group: self.active_group,
                    room_flags,
                };
                let room_state = if self.active_game == GameId::Seasons && self.active_group == 0 {
                    self.active_season
                } else {
                    0
                };
                self.world_sim.sync_active_rooms_with_data(
                    region,
                    &stream_rooms,
                    room_state,
                    &self.link,
                    &provider,
                    &col_view,
                    &sim_data,
                );
            }
        }

        // If a framed cave/house interior is open, ensure its GPU chunk is loaded and stream its
        // authentic ROM interior NPCs/objects (shopkeepers, counters, enemies, props) in local space.
        if let (Some(gpu), Some(cave)) = (self.gpu.as_mut(), self.cave_overlay.as_mut()) {
            let _ = gpu.world_renderer.ensure_chunk(
                &gpu.device,
                &gpu.queue,
                &rom,
                cave.group,
                0,
                cave.room_id,
            );
            let cave_region = region_for_group(self.active_game, cave.group, 0);
            let col_view = gpu.world_renderer.collision_view(
                self.active_game,
                cave.group,
                0,
                Some(cave.room_id),
            );
            let cave_provider = SingleRoomObjectLookup {
                rom: &rom,
                group: cave.group,
                room_id: cave.room_id,
            };
            cave.world_sim.sync_active_rooms_with_data(
                cave_region,
                &[RoomCoord::new(0, 0)],
                0,
                &cave.link,
                &cave_provider,
                &col_view,
                &sim_data,
            );
        }

        let mut render_alpha = 1.0f32;
        let mut pending_tile_replacements: Vec<(RoomCoord, u8, u8, u8)> = Vec::new();
        let mut pending_cave_tile_replacements: Vec<(u8, RoomCoord, u8, u8, u8)> = Vec::new();
        if !self.playable_mode {
            let pan_speed = (220.0 / self.camera.zoom.max(0.1)) * dt as f32;
            if input.up {
                self.camera.center_y -= pan_speed;
            }
            if input.down {
                self.camera.center_y += pan_speed;
            }
            if input.left {
                self.camera.center_x -= pan_speed;
            }
            if input.right {
                self.camera.center_x += pan_speed;
            }
        } else if !self.menu_open {
            let active_game = self.active_game;
            let active_group = self.active_group;
            let active_season = self.active_season;

            if let Some(gpu) = self.gpu.as_ref() {
                let mut entered_cave: Option<CaveOverlayState> = None;
                let mut exit_cave_pos: Option<WorldPos> = None;
                let mut full_warp_target: Option<(u8, u8, i32, i32, WarpChoreography)> = None;

                let mut pending_dialogue: Option<(u8, u8, bool)> = None;

                render_alpha = self.sim_clock.advance(dt, |_| {
                    if self.dialogue.active {
                        self.dialogue.tick(raw_action_a);
                        return;
                    }
                    if let Some(cave) = self.cave_overlay.as_mut() {
                        let cave_region = region_for_group(active_game, cave.group, 0);
                        let (_, cave_rh) = cave_region.room_pixel_size();
                        let col_view = gpu.world_renderer.collision_view(
                            active_game,
                            cave.group,
                            0,
                            Some(cave.room_id),
                        );
                        let was_dying = cave.link.death_timer > 0;
                        let mut cave_events = cave.world_sim.step_with_world(
                            &mut cave.link,
                            input,
                            cave_region,
                            &col_view,
                            &sim_data,
                        );
                        if let Some(slot) = self.save_slots.get_mut(&active_game) {
                            let script_events = cave.world_sim.step_scripts(
                                cave_region,
                                &cave.link,
                                &mut slot.room_flags,
                                &mut slot.global_flags,
                                &cave.link.inventory.obtained_treasures,
                                &sim_data,
                            );
                            cave_events.extend(script_events);
                        }
                        for ev in cave_events {
                            match ev {
                                SimEvent::ReplaceTile {
                                    room,
                                    col,
                                    row,
                                    new_tile_id,
                                } => {
                                    pending_cave_tile_replacements
                                        .push((cave.group, room, col, row, new_tile_id));
                                }
                                SimEvent::ShowText {
                                    group,
                                    index,
                                    item_get,
                                } => {
                                    pending_dialogue = Some((group, index, item_get));
                                }
                                SimEvent::GiveTreasure { treasure_id, .. } => {
                                    cave.link.inventory.grant_treasure(treasure_id, active_game);
                                    self.link.inventory.grant_treasure(treasure_id, active_game);
                                }
                                _ => {}
                            }
                        }
                        if was_dying && cave.link.death_timer == 0 {
                            exit_cave_pos = Some(cave.return_pos);
                        }
                        if let Some(chunk) =
                            gpu.world_renderer
                                .get_chunk(active_game, cave.group, 0, cave.room_id)
                        {
                            if let Some(exit_warp) = check_warp_trigger_with_world(
                                &cave.link,
                                cave_region,
                                &chunk.warps,
                                &col_view,
                                &sim_data,
                            ) {
                                let origin_room = self.link.current_room(region).to_room_index();
                                if exit_warp.dest_group == active_group
                                    && exit_warp.dest_room == origin_room
                                {
                                    exit_cave_pos = Some(cave.return_pos);
                                } else {
                                    let dest_region =
                                        region_for_group(active_game, exit_warp.dest_group, 0);
                                    let (dest_rw, dest_rh) = dest_region.room_pixel_size();
                                    let (sx, sy) = exit_warp.spawn_pixels(dest_rw, dest_rh);
                                    full_warp_target = Some((
                                        exit_warp.dest_group,
                                        exit_warp.dest_room,
                                        sx,
                                        sy,
                                        exit_warp.choreography(),
                                    ));
                                }
                            }
                        }
                        if cave.link.warp_cooldown == 0
                            && input.down
                            && cave.link.pos.pixel_y() >= cave_rh - 14
                        {
                            exit_cave_pos = Some(cave.return_pos);
                        }
                    } else {
                        let col_view = gpu.world_renderer.collision_view(
                            active_game,
                            active_group,
                            active_season,
                            None,
                        );
                        let mut host_events = self.world_sim.step_with_world(
                            &mut self.link,
                            input,
                            region,
                            &col_view,
                            &sim_data,
                        );
                        if let Some(slot) = self.save_slots.get_mut(&active_game) {
                            let script_events = self.world_sim.step_scripts(
                                region,
                                &self.link,
                                &mut slot.room_flags,
                                &mut slot.global_flags,
                                &self.link.inventory.obtained_treasures,
                                &sim_data,
                            );
                            host_events.extend(script_events);
                        }
                        for ev in host_events {
                            match ev {
                                SimEvent::ReplaceTile {
                                    room,
                                    col,
                                    row,
                                    new_tile_id,
                                } => {
                                    pending_tile_replacements.push((room, col, row, new_tile_id));
                                }
                                SimEvent::SetRoomFlag { room, flag_mask } => {
                                    if let Some(slot) = self.save_slots.get_mut(&active_game) {
                                        slot.room_flags.set_flag(
                                            active_game,
                                            active_group,
                                            room.to_room_index(),
                                            flag_mask,
                                        );
                                    }
                                }
                                SimEvent::SetGlobalFlag(flag_id) => {
                                    if let Some(slot) = self.save_slots.get_mut(&active_game) {
                                        slot.global_flags.set(flag_id);
                                    }
                                }
                                SimEvent::ShowText {
                                    group,
                                    index,
                                    item_get,
                                } => {
                                    pending_dialogue = Some((group, index, item_get));
                                }
                                SimEvent::GiveTreasure { treasure_id, .. } => {
                                    self.link.inventory.grant_treasure(treasure_id, active_game);
                                }
                                _ => {}
                            }
                        }

                        let room = self.link.current_room(region);
                        let rid = room.to_room_index();
                        self.fog.discover_room(active_game, active_group, rid);
                        if let Some(slot) = self.save_slots.get_mut(&active_game) {
                            slot.room_flags.set_flag(
                                active_game,
                                active_group,
                                rid,
                                ROOMFLAG_BIT_VISITED,
                            );
                        }

                        if let Some(chunk) = gpu.world_renderer.get_chunk(
                            active_game,
                            active_group,
                            active_season,
                            rid,
                        ) {
                            if let Some(warp) = check_warp_trigger_with_world(
                                &self.link,
                                region,
                                &chunk.warps,
                                &col_view,
                                &sim_data,
                            ) {
                                let dest_region = region_for_group(active_game, warp.dest_group, 0);
                                let (dest_rw, dest_rh) = dest_region.room_pixel_size();
                                let (spawn_x, spawn_y) = warp.spawn_pixels(dest_rw, dest_rh);
                                if region.is_outdoor_overworld() && warp.is_indoor_cave() {
                                    // Place return anchor right outside the doorway threshold (+4 px),
                                    // matching GBC `05:4AC3` exit spawn instead of pushing Link far away.
                                    let ret_x = self.link.pos.pixel_x();
                                    let ret_y = self.link.pos.pixel_y() + 4;
                                    let mut cave_link =
                                        LinkState::spawn_at(WorldPos::from_pixels(spawn_x, spawn_y));
                                    cave_link.apply_warp_choreography(warp.choreography());
                                    cave_link.hearts_quarter = self.link.hearts_quarter;
                                    cave_link.max_hearts_quarter = self.link.max_hearts_quarter;
                                    cave_link.rupees = self.link.rupees;
                                    cave_link.keys = self.link.keys;
                                    entered_cave = Some(CaveOverlayState {
                                        group: warp.dest_group,
                                        room_id: warp.dest_room,
                                        link: cave_link,
                                        world_sim: WorldSim::new(),
                                        return_pos: WorldPos::from_pixels(ret_x, ret_y),
                                    });
                                } else {
                                    full_warp_target = Some((
                                        warp.dest_group,
                                        warp.dest_room,
                                        spawn_x,
                                        spawn_y,
                                        warp.choreography(),
                                    ));
                                }
                            }
                        }
                    }
                });

                if let Some(ret) = exit_cave_pos {
                    if let Some(cave) = self.cave_overlay.take() {
                        self.link.hearts_quarter = cave.link.hearts_quarter;
                        self.link.max_hearts_quarter = cave.link.max_hearts_quarter;
                        self.link.rupees = cave.link.rupees;
                        self.link.keys = cave.link.keys;
                        self.link.invuln_timer = self.link.invuln_timer.max(cave.link.invuln_timer);
                    }
                    self.link.pos = ret;
                    self.link.prev_pos = ret;
                    self.link.last_safe_pos = ret;
                    self.link.warp_cooldown = 28;
                    self.link.facing = Facing::Down;
                } else if let Some(cave) = entered_cave {
                    self.cave_overlay = Some(cave);
                } else if let Some((dg, dr, sx, sy, choreo)) = full_warp_target {
                    let prev_hearts = self
                        .cave_overlay
                        .as_ref()
                        .map_or(self.link.hearts_quarter, |c| c.link.hearts_quarter);
                    let prev_max_hearts = self
                        .cave_overlay
                        .as_ref()
                        .map_or(self.link.max_hearts_quarter, |c| c.link.max_hearts_quarter);
                    let prev_rupees = self
                        .cave_overlay
                        .as_ref()
                        .map_or(self.link.rupees, |c| c.link.rupees);
                    let prev_keys = self
                        .cave_overlay
                        .as_ref()
                        .map_or(self.link.keys, |c| c.link.keys);
                    let leaving_cave_to_overworld =
                        dg == 0 && (self.active_group >= 2 || self.cave_overlay.is_some());
                    self.active_group = dg;
                    let dest_region = region_for_group(self.active_game, dg, self.active_season);
                    let (drw, drh) = dest_region.room_pixel_size();
                    self.spawn_link_in_room(dr, 0, 0);
                    let coord = RoomCoord::from_room_index(dr);
                    let dest_pos = WorldPos::from_pixels(
                        i32::from(coord.col) * drw + sx,
                        i32::from(coord.row) * drh + sy,
                    );
                    self.link.pos = dest_pos;
                    self.link.prev_pos = dest_pos;
                    self.link.last_safe_pos = dest_pos;
                    self.link.respawn_pos = dest_pos;
                    self.link.hearts_quarter = prev_hearts;
                    self.link.max_hearts_quarter = prev_max_hearts;
                    self.link.rupees = prev_rupees;
                    self.link.keys = prev_keys;
                    self.link.apply_warp_choreography(choreo);
                    if leaving_cave_to_overworld {
                        self.link.facing = Facing::Down;
                    }
                    self.camera.center_x = dest_pos.pixel_x() as f32;
                    self.camera.center_y = dest_pos.pixel_y() as f32;
                }
                if let Some((tg, ti, item_get)) = pending_dialogue {
                    let player_name = self
                        .save_slots
                        .get(&active_game)
                        .map(|s| s.hero_name.clone())
                        .unwrap_or_else(|| "Link".to_string());
                    let subs = TextSubstitutions {
                        player_name,
                        ..Default::default()
                    };
                    if let Ok(decoded) = decode_text(&rom, tg, ti, &subs) {
                        self.dialogue.open(&decoded, item_get);
                        self.suppress_action_a = true;
                        self.link.sword_timer = 0;
                        if let Some(cave) = self.cave_overlay.as_mut() {
                            cave.link.sword_timer = 0;
                        }
                    }
                }
            }

            let (lx, ly) = self.link.interpolated_pos(render_alpha);
            let follow = (1.0 - (-10.0 * dt as f32).exp()).clamp(0.0, 1.0);
            self.camera.center_x += (lx - self.camera.center_x) * follow;
            self.camera.center_y += (ly - self.camera.center_y) * follow;
        }

        // Apply any live `SimEvent::ReplaceTile` updates (cut bushes/grass/flowers) directly into
        // the GPU room chunks and `$DB00` collision cache before rendering this frame.
        if !pending_tile_replacements.is_empty() || !pending_cave_tile_replacements.is_empty() {
            if let Some(gpu) = self.gpu.as_mut() {
                for (room, col, row, new_tile_id) in pending_tile_replacements {
                    gpu.world_renderer.replace_tile(
                        &gpu.queue,
                        self.active_game,
                        self.active_group,
                        self.active_season,
                        room,
                        col,
                        row,
                        new_tile_id,
                    );
                }
                for (cave_group, room, col, row, new_tile_id) in pending_cave_tile_replacements {
                    gpu.world_renderer.replace_tile(
                        &gpu.queue,
                        self.active_game,
                        cave_group,
                        0,
                        room,
                        col,
                        row,
                        new_tile_id,
                    );
                }
            }
        }

        let animate_ticks = if self.animate_tiles {
            self.anim_accum_secs += dt;
            let step = 1.0 / 60.0;
            let mut ticks = 0u32;
            while self.anim_accum_secs >= step {
                self.anim_accum_secs -= step;
                ticks += 1;
            }
            ticks.min(4)
        } else {
            0
        };

        let (ambient_rgb, darkness) = if region.is_outdoor_overworld() {
            self.day_night.lighting_params()
        } else {
            match region {
                WorldRegion::Subrosia => ([0.92, 0.64, 0.52], 0.45),
                _ => ([0.52, 0.56, 0.72], 0.65),
            }
        };
        let (play_c, play_r) = region.playable_grid_bounds();
        let (room_w, room_h) = region.room_pixel_size();
        self.visuals.ambient_rgb = ambient_rgb;
        self.visuals.darkness = darkness;
        self.visuals.time_secs = elapsed_secs;
        self.visuals.is_outdoor = region.is_outdoor_overworld();
        self.visuals.season = self.active_season;
        self.visuals.game_kind = u8::from(self.active_game == GameId::Ages);
        self.visuals.playable_cols = play_c as f32;
        self.visuals.playable_rows = play_r as f32;
        self.visuals.room_w = room_w as f32;
        self.visuals.room_h = room_h as f32;
        self.visuals.overworld_dim = if self.cave_overlay.is_some() || self.menu_open {
            1.0
        } else {
            0.0
        };

        let mut fog_rooms = [0.0f32; 256];
        for r in 0..16u8 {
            for c in 0..16u8 {
                let rid = RoomCoord::new(c, r).to_room_index();
                fog_rooms[usize::from(r) * 16 + usize::from(c)] =
                    self.fog.fog_opacity(self.active_game, self.active_group, rid);
            }
        }

        let link_interp = self.link.interpolated_pos(render_alpha);
        let link_holding_item = self.link.item_hold_timer > 0
            || (self.dialogue.active && self.dialogue.item_get_mode && self.cave_overlay.is_none());
        let link_draw = if self.playable_mode {
            Some(LinkDrawInfo {
                x: link_interp.0,
                y: link_interp.1,
                z: self.link.z_pixels(),
                facing: self.link.facing,
                walk_step: self.link.walk_frame(),
                jump_frame: self.link.jump_anim_frame(),
                sword_timer: self.link.sword_timer,
                invuln_timer: self.link.invuln_timer,
                has_shield: self.link.has_shield,
                shield_active: self.link.shield_active,
                pit_fall_timer: self.link.pit_fall_timer,
                pit_fall_frame: self.link.pit_fall_frame(),
                drown_splash_frame: self.link.drown_splash_frame(),
                wading: self.link.wading,
                in_tall_grass: self.link.in_tall_grass,
                pushing: self.link.pushing,
                death_timer: self.link.death_timer,
                item_hold_pose: if link_holding_item {
                    self.link.item_hold_pose
                } else {
                    None
                },
                grab_timer: self.link.grab_timer,
                lift_timer: self.link.lift_timer,
                throw_timer: self.link.throw_timer,
                item_use_timer: self.link.item_use_timer,
                carrying_tile: self.link.carrying.filter(|c| !c.is_bomb).map(|c| c.tile_id),
                carrying_bomb: self.link.carrying.is_some_and(|c| c.is_bomb),
                carrying_bomb_flash: self.link.carrying.is_some_and(|c| {
                    c.is_bomb && c.bomb_fuse_remaining <= 40 && (c.bomb_fuse_remaining & 4) != 0
                }),
                pegasus_active: self.link.pegasus_timer > 0,
            })
        } else {
            None
        };
        let mut entity_draws: Vec<EntityDrawInfo> = self
            .world_sim
            .entities()
            .iter()
            .filter_map(|e| EntityDrawInfo::from_entity(e, render_alpha))
            .collect();
        if link_holding_item {
            if let Some(gfx_id) = self.link.item_hold_gfx_id {
                let (ix, iy) = match (self.link.item_hold_world_pos, self.link.item_hold_pose) {
                    (Some((wx, wy)), None) => (wx, wy),
                    (_, Some(false)) => (link_interp.0 - 4.0, link_interp.1 - 14.0),
                    _ => (link_interp.0, link_interp.1 - 14.0),
                };
                entity_draws.push(EntityDrawInfo {
                    kind: EntityKind::Interaction,
                    rom_id: 0x60,
                    subid: gfx_id,
                    var03: 0,
                    state: 0,
                    anim_frame: 0,
                    timer: 0,
                    facing: Facing::Down,
                    x: ix,
                    y: iy,
                    z: 0.0,
                    invuln_timer: 0,
                    blink_hidden: false,
                });
            }
        }

        let visible_rooms_for_lights = if let Some(gpu) = self.gpu.as_ref() {
            let rect = self
                .camera
                .visible_world_rect(gpu.config.width, gpu.config.height);
            active_rooms_for_rect(region, rect, 0)
        } else {
            Vec::new()
        };
        let lights = if let Some(gpu) = self.gpu.as_ref() {
            self.build_dynamic_lights(gpu, region, &visible_rooms_for_lights, link_interp, darkness)
        } else {
            Vec::new()
        };

        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };

        // Ensure ROM-extracted HUD & real in-game Minimap textures are uploaded for the active game.
        if !gpu.hud_kits.contains_key(&self.active_game) {
            if let Some(kit) = HudGpuKit::load(&gpu.egui_ctx, &rom) {
                gpu.hud_kits.insert(self.active_game, kit);
            }
        }

        let frame = match gpu.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                gpu.surface.configure(&gpu.device, &gpu.config);
                return;
            }
            Err(err) => {
                eprintln!("surface error: {err}");
                return;
            }
        };

        let swap_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("oracle-frame-encoder"),
            });

        let sliding_draws: Vec<SlidingBlockDrawInfo> = self
            .world_sim
            .sliding_blocks()
            .iter()
            .map(|blk| {
                let (x, y) = blk.interpolated_top_left(region, render_alpha);
                SlidingBlockDrawInfo {
                    room_id: blk.room.to_room_index(),
                    tile_id: blk.tile_id,
                    x,
                    y,
                }
            })
            .collect();

        // PASS 1: Real ROM Playable Rooms + Real ROM Border-Extension Chunks + Live ROM Entities + Link & Wooden Sword
        self.last_stats = gpu.world_renderer.render_world_scene(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            gpu.compositor.scene_view(),
            &rom,
            self.active_group,
            self.active_season,
            &self.camera,
            gpu.config.width,
            gpu.config.height,
            animate_ticks,
            self.visuals.expand_world_borders,
            link_draw,
            &entity_draws,
            &sliding_draws,
        );

        // PASS 2: Shoreline-Mirrored Water Reflections, Cumulus Cloud Shadows, Deep Day/Night Lighting,
        //         Dark Feathered Fog-of-War, Overworld Dimming, & Optional CRT TV Filter -> Swapchain
        gpu.compositor.composite_to_target(
            &gpu.queue,
            &mut encoder,
            &swap_view,
            &self.camera,
            &self.visuals,
            &lights,
            &fog_rooms,
        );

        // PASS 3A: Framed Cave / House Picture-in-Picture Overlay directly over the live dimmed overworld
        let ppp = gpu.window.scale_factor() as f32;
        let screen_w = gpu.config.width as f32 / ppp;
        let screen_h = gpu.config.height as f32 / ppp;
        let mut cave_frame_logical: Option<Rect> = None;
        if let Some(cave) = self.cave_overlay.as_ref() {
            let scale = ((screen_h * 0.62) / 128.0)
                .min((screen_w * 0.68) / 160.0)
                .max(1.5);
            let box_w = 160.0 * scale;
            let box_h = 128.0 * scale;
            let bx = (screen_w - box_w) * 0.5;
            let by = (screen_h - box_h) * 0.5;
            cave_frame_logical = Some(Rect::from_min_size(
                Pos2::new(bx, by),
                egui::vec2(box_w, box_h),
            ));

            let (clx, cly) = cave.link.interpolated_pos(render_alpha);
            let cave_entity_draws: Vec<EntityDrawInfo> = cave
                .world_sim
                .entities()
                .iter()
                .filter_map(|e| EntityDrawInfo::from_entity(e, render_alpha))
                .collect();
            let mut cave_entity_draws = cave_entity_draws;
            let cave_holding_item = cave.link.item_hold_timer > 0
                || (self.dialogue.active && self.dialogue.item_get_mode);
            if cave_holding_item {
                if let Some(gfx_id) = cave.link.item_hold_gfx_id {
                    let (ix, iy) = match (cave.link.item_hold_world_pos, cave.link.item_hold_pose) {
                        (Some((wx, wy)), None) => (wx, wy),
                        (_, Some(false)) => (clx - 4.0, cly - 14.0),
                        _ => (clx, cly - 14.0),
                    };
                    cave_entity_draws.push(EntityDrawInfo {
                        kind: EntityKind::Interaction,
                        rom_id: 0x60,
                        subid: gfx_id,
                        var03: 0,
                        state: 0,
                        anim_frame: 0,
                        timer: 0,
                        facing: Facing::Down,
                        x: ix,
                        y: iy,
                        z: 0.0,
                        invuln_timer: 0,
                        blink_hidden: false,
                    });
                }
            }
            gpu.world_renderer.render_framed_cave_overlay(
                &gpu.device,
                &gpu.queue,
                &mut encoder,
                &swap_view,
                &rom,
                cave.group,
                cave.room_id,
                [bx * ppp, by * ppp, box_w * ppp, box_h * ppp],
                LinkDrawInfo {
                    x: clx,
                    y: cly,
                    z: cave.link.z_pixels(),
                    facing: cave.link.facing,
                    walk_step: cave.link.walk_frame(),
                    jump_frame: cave.link.jump_anim_frame(),
                    sword_timer: cave.link.sword_timer,
                    invuln_timer: cave.link.invuln_timer,
                    has_shield: cave.link.has_shield,
                    shield_active: cave.link.shield_active,
                    pit_fall_timer: cave.link.pit_fall_timer,
                    pit_fall_frame: cave.link.pit_fall_frame(),
                    drown_splash_frame: cave.link.drown_splash_frame(),
                    wading: cave.link.wading,
                    in_tall_grass: cave.link.in_tall_grass,
                    pushing: cave.link.pushing,
                    death_timer: cave.link.death_timer,
                    item_hold_pose: if cave_holding_item {
                        cave.link.item_hold_pose
                    } else {
                        None
                    },
                    grab_timer: cave.link.grab_timer,
                    lift_timer: cave.link.lift_timer,
                    throw_timer: cave.link.throw_timer,
                    item_use_timer: cave.link.item_use_timer,
                    carrying_tile: cave.link.carrying.filter(|c| !c.is_bomb).map(|c| c.tile_id),
                    carrying_bomb: cave.link.carrying.is_some_and(|c| c.is_bomb),
                    carrying_bomb_flash: cave.link.carrying.is_some_and(|c| {
                        c.is_bomb && c.bomb_fuse_remaining <= 40 && (c.bomb_fuse_remaining & 4) != 0
                    }),
                    pegasus_active: cave.link.pegasus_timer > 0,
                },
                &cave_entity_draws,
                animate_ticks,
            );
        }

        // PASS 3B: Authentic ROM-Asset 4-Corner HUD, Framed Cave Border, Framed Pause Menu, & F1 Inspector
        let raw_input = gpu.egui_state.take_egui_input(&gpu.window);
        let hovered_room: Option<RoomCoord> = self.last_cursor.and_then(|(cx, cy)| {
            let (wx, wy) = self.camera.screen_to_world(cx, cy, screen_w, screen_h);
            let col = (wx.floor() as i32).div_euclid(room_w);
            let row = (wy.floor() as i32).div_euclid(room_h);
            if (0..16).contains(&col) && (0..16).contains(&row) {
                Some(RoomCoord::new(col as u8, row as u8))
            } else {
                None
            }
        });

        let mut pending_warp: Option<(GameId, u8, u8, i32, i32)> = None;
        let mut pending_sandbox: Option<Option<DebugSandboxKind>> = None;
        let mut pending_save_action: Option<bool> = None;
        let mut clear_cache = false;
        let mut reveal_all_fog = false;
        let mut reset_fog = false;
        let mut close_cave = false;

        let hud_kit_ref = gpu.hud_kits.get(&self.active_game);
        let blink_on = ((elapsed_secs * 4.0) as u32).is_multiple_of(2);

        let full_output = gpu.egui_ctx.run(raw_input, |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let view_rect = self
                .camera
                .visible_world_rect(gpu.config.width, gpu.config.height);
            let visible = active_rooms_for_rect(region, view_rect, 0);

            if self.show_collisions {
                for coord in &visible {
                    if let Some(chunk) = gpu.world_renderer.get_chunk(
                        self.active_game,
                        self.active_group,
                        self.active_season,
                        coord.to_room_index(),
                    ) {
                        let ox = (i32::from(coord.col) * room_w) as f32;
                        let oy = (i32::from(coord.row) * room_h) as f32;
                        for r in 0..chunk.layout.height {
                            for c in 0..chunk.layout.width {
                                let mt = chunk.layout.get(c, r);
                                let col_byte = chunk.tileset.metatiles[usize::from(mt)].collision;
                                if col_byte != 0 {
                                    let (x0, y0) = self.camera.world_to_screen(
                                        ox + (c * 16) as f32,
                                        oy + (r * 16) as f32,
                                        screen_w,
                                        screen_h,
                                    );
                                    let (x1, y1) = self.camera.world_to_screen(
                                        ox + ((c + 1) * 16) as f32,
                                        oy + ((r + 1) * 16) as f32,
                                        screen_w,
                                        screen_h,
                                    );
                                    let tint = if col_byte == 0x0F {
                                        Color32::from_rgba_unmultiplied(235, 60, 60, 105)
                                    } else {
                                        Color32::from_rgba_unmultiplied(245, 190, 40, 85)
                                    };
                                    painter.rect_filled(
                                        Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1)),
                                        0.0,
                                        tint,
                                    );
                                }
                            }
                        }
                    }
                }
            }

            if self.show_room_grid {
                for coord in &visible {
                    let ox = (i32::from(coord.col) * room_w) as f32;
                    let oy = (i32::from(coord.row) * room_h) as f32;
                    let (x0, y0) = self.camera.world_to_screen(ox, oy, screen_w, screen_h);
                    let (x1, y1) = self.camera.world_to_screen(
                        ox + room_w as f32,
                        oy + room_h as f32,
                        screen_w,
                        screen_h,
                    );
                    let rect = Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1));
                    painter.rect_stroke(
                        rect,
                        0.0,
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 110)),
                        StrokeKind::Inside,
                    );
                    if rect.width() > 36.0 {
                        painter.text(
                            Pos2::new(x0 + 4.0, y0 + 3.0),
                            Align2::LEFT_TOP,
                            format!("{:02X}", coord.to_room_index()),
                            FontId::monospace(11.0),
                            Color32::from_rgba_unmultiplied(255, 255, 180, 210),
                        );
                    }
                }
            }

            if self.show_gbc_guide {
                let (x0, y0) = self.camera.world_to_screen(
                    self.camera.center_x - 80.0,
                    self.camera.center_y - 72.0,
                    screen_w,
                    screen_h,
                );
                let (x1, y1) = self.camera.world_to_screen(
                    self.camera.center_x + 80.0,
                    self.camera.center_y + 72.0,
                    screen_w,
                    screen_h,
                );
                painter.rect_stroke(
                    Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1)),
                    0.0,
                    Stroke::new(2.0_f32, Color32::from_rgb(80, 220, 255)),
                    StrokeKind::Outside,
                );
            }

            if self.show_entity_spawns && self.cave_overlay.is_none() {
                for entity in self.world_sim.entities() {
                    if !entity.has_position {
                        continue;
                    }
                    let (ex, ey) = entity.interpolated_pos(render_alpha);
                    let (sx, sy) = self.camera.world_to_screen(ex, ey, screen_w, screen_h);
                    if sx < -24.0 || sy < -24.0 || sx > screen_w + 24.0 || sy > screen_h + 24.0 {
                        continue;
                    }
                    let (tag, color) = match entity.kind {
                        EntityKind::Enemy if entity.rom_id == 0x59 => {
                            ("D", Color32::from_rgb(160, 230, 110))
                        }
                        EntityKind::Enemy => ("E", Color32::from_rgb(255, 92, 92)),
                        EntityKind::Interaction => ("I", Color32::from_rgb(92, 220, 255)),
                        EntityKind::Part => ("P", Color32::from_rgb(255, 200, 72)),
                        EntityKind::Pickup => ("+", Color32::from_rgb(110, 255, 160)),
                        EntityKind::Projectile => ("*", Color32::from_rgb(255, 140, 255)),
                        EntityKind::Particle => (".", Color32::from_rgb(220, 220, 220)),
                    };
                    let center = Pos2::new(sx, sy);
                    painter.circle_filled(center, 5.0, color.gamma_multiply(0.85));
                    painter.circle_stroke(center, 5.0, Stroke::new(1.0_f32, Color32::BLACK));
                    painter.text(
                        Pos2::new(sx + 7.0, sy - 6.0),
                        Align2::LEFT_TOP,
                        format!("{tag}:{:02X}", entity.rom_id),
                        FontId::monospace(10.0),
                        color,
                    );
                }
            }

            // Gilded frame around Framed Cave / House Overlay
            if let Some(cave_rect) = cave_frame_logical {
                let outer = cave_rect.expand(5.0);
                painter.rect_stroke(
                    outer,
                    CornerRadius::same(4),
                    Stroke::new(4.0_f32, Color32::from_rgb(232, 196, 92)),
                    StrokeKind::Outside,
                );
                painter.rect_stroke(
                    cave_rect.expand(1.5),
                    CornerRadius::same(2),
                    Stroke::new(2.0_f32, Color32::from_rgb(24, 18, 12)),
                    StrokeKind::Outside,
                );
            }

            // Authentic GBC Framed Widescreen Dialogue & Item-Get Box (Bank 1C ROM font only)
            if self.dialogue.active {
                if let Some(font) = self.rom_fonts.get(&self.active_game) {
                    let (dw, dh, rgba) = self.dialogue.render_rgba(font);
                    let img = ColorImage::from_rgba_unmultiplied([dw as usize, dh as usize], &rgba);
                    if let Some(tex) = self.dialogue_tex.as_mut() {
                        tex.set(img, TextureOptions::NEAREST);
                    } else {
                        self.dialogue_tex = Some(ctx.load_texture(
                            "oracle_dialogue_box",
                            img,
                            TextureOptions::NEAREST,
                        ));
                    }
                    if let Some(tex) = self.dialogue_tex.as_ref() {
                        let scale = ((screen_w * 0.56) / DIALOGUE_BOX_W as f32)
                            .floor()
                            .clamp(2.0, 4.0);
                        let box_w = DIALOGUE_BOX_W as f32 * scale;
                        let box_h = DIALOGUE_BOX_H as f32 * scale;
                        let bx = ((screen_w - box_w) * 0.5).round();
                        let by = match self.dialogue.box_position {
                            0 => (screen_h * 0.14).round(),
                            1 => ((screen_h - box_h) * 0.5).round(),
                            _ => (screen_h - box_h - 24.0).round(),
                        };
                        let rect = Rect::from_min_size(Pos2::new(bx, by), egui::vec2(box_w, box_h));
                        painter.image(
                            tex.id(),
                            rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                }
            }

            // =========================================================================
            // AUTHENTIC ROM-ASSET 4-CORNER HUD
            // - Top-Left:     ROM Heart Sprites ONLY (no time-of-day)
            // - Top-Right:    4 Equippable Item Slots with actual ROM item sprites
            // - Bottom-Left:  Actual in-game ROM Overworld/Subrosia/Past Minimap
            // - Bottom-Right: Actual ROM Rupee & Small Key icons + ROM HUD digits ONLY
            // =========================================================================
            if self.show_hud {
                if let Some(kit) = hud_kit_ref {
                    let active_link = self
                        .cave_overlay
                        .as_ref()
                        .map_or(&self.link, |c| &c.link);
                    let uv_full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    let panel_bg = Color32::from_rgba_unmultiplied(16, 14, 12, 200);
                    let panel_border = Stroke::new(2.0_f32, Color32::from_rgb(228, 196, 104));

                    // --- TOP-LEFT: Authentic ROM Heart Sprites (no time of day) ---
                    let total_hearts = usize::from((active_link.max_hearts_quarter / 4).max(3));
                    let heart_px = 24.0f32; // crisp 3x scale of 8x8 ROM heart tile
                    let hearts_w = total_hearts as f32 * (heart_px + 2.0) + 12.0;
                    let tl_rect =
                        Rect::from_min_size(Pos2::new(14.0, 14.0), egui::vec2(hearts_w, heart_px + 12.0));
                    painter.rect_filled(tl_rect, CornerRadius::same(4), panel_bg);
                    painter.rect_stroke(tl_rect, CornerRadius::same(4), panel_border, StrokeKind::Inside);
                    for h in 0..total_hearts {
                        let q_start = (h as u8) * 4;
                        let quarters = active_link.hearts_quarter.saturating_sub(q_start).min(4) as usize;
                        let hr = Rect::from_min_size(
                            Pos2::new(tl_rect.left() + 7.0 + h as f32 * (heart_px + 2.0), tl_rect.top() + 6.0),
                            egui::vec2(heart_px, heart_px),
                        );
                        painter.image(kit.hearts[quarters].id(), hr, uv_full, Color32::WHITE);
                    }

                    // --- TOP-RIGHT: 4 Equippable Item Slots (actual ROM item sprites!) ---
                    let slot_w = 48.0f32;
                    let slot_h = 48.0f32;
                    let slot_gap = 6.0f32;
                    let tr_w = 4.0 * slot_w + 3.0 * slot_gap + 14.0;
                    let tr_rect = Rect::from_min_size(
                        Pos2::new(screen_w - tr_w - 14.0, 14.0),
                        egui::vec2(tr_w, slot_h + 14.0),
                    );
                    painter.rect_filled(tr_rect, CornerRadius::same(4), panel_bg);
                    painter.rect_stroke(tr_rect, CornerRadius::same(4), panel_border, StrokeKind::Inside);
                    let slot_keys = ["Z", "X", "C", "V"];
                    for (i, key_lbl) in slot_keys.iter().enumerate() {
                        let sr = Rect::from_min_size(
                            Pos2::new(
                                tr_rect.left() + 7.0 + i as f32 * (slot_w + slot_gap),
                                tr_rect.top() + 7.0,
                            ),
                            egui::vec2(slot_w, slot_h),
                        );
                        let is_active_slot = (i == 0 && active_link.sword_timer > 0)
                            || (i == 1 && active_link.shield_active);
                        let slot_fill = if is_active_slot {
                            Color32::from_rgb(60, 52, 28)
                        } else {
                            Color32::from_rgb(28, 26, 24)
                        };
                        let slot_stroke = if is_active_slot {
                            Stroke::new(2.0_f32, Color32::from_rgb(255, 226, 108))
                        } else {
                            Stroke::new(1.5_f32, Color32::from_rgb(176, 148, 78))
                        };
                        painter.rect_filled(sr, CornerRadius::same(3), slot_fill);
                        painter.rect_stroke(
                            sr,
                            CornerRadius::same(3),
                            slot_stroke,
                            StrokeKind::Inside,
                        );
                        let equipped_item = if i == 0 {
                            active_link.inventory.slot_a
                        } else {
                            active_link.inventory.slot_b
                        };
                        let icon_r = Rect::from_center_size(sr.center(), egui::vec2(36.0, 36.0));
                        if let Some(eq_item) = equipped_item {
                            let tex_opt = if eq_item == oracle_sim::EquipmentItem::SeedSatchel {
                                Some(&kit.seed_icons[active_link.inventory.selected_seed.index()])
                            } else {
                                kit.equip_icons.get(&eq_item)
                            };
                            if let Some(tex) = tex_opt {
                                painter.image(tex.id(), icon_r, uv_full, Color32::WHITE);
                            }
                            let ammo_opt = match eq_item {
                                oracle_sim::EquipmentItem::Bombs => Some(active_link.inventory.bombs),
                                oracle_sim::EquipmentItem::SeedSatchel => {
                                    Some(active_link.inventory.selected_seed_count())
                                }
                                _ => None,
                            };
                            if let Some(ammo) = ammo_opt {
                                let c = ammo.min(99) as usize;
                                let d0 = c / 10;
                                let d1 = c % 10;
                                let d_sz = egui::vec2(12.0, 12.0);
                                let d0_r = Rect::from_min_size(
                                    Pos2::new(sr.right() - 25.0, sr.bottom() - 14.0),
                                    d_sz,
                                );
                                let d1_r = Rect::from_min_size(
                                    Pos2::new(sr.right() - 13.0, sr.bottom() - 14.0),
                                    d_sz,
                                );
                                painter.image(kit.digits[d0].id(), d0_r, uv_full, Color32::WHITE);
                                painter.image(kit.digits[d1].id(), d1_r, uv_full, Color32::WHITE);
                            }
                        }
                        painter.text(
                            Pos2::new(sr.left() + 3.0, sr.top() + 2.0),
                            Align2::LEFT_TOP,
                            *key_lbl,
                            FontId::monospace(10.0),
                            Color32::from_rgb(248, 224, 128),
                        );
                    }

                    // --- BOTTOM-LEFT: Actual In-Game ROM Minimap ---
                    let map_tex = if self.active_group == 1 {
                        &kit.minimap_alt
                    } else {
                        &kit.minimap_main
                    };
                    let map_scale = 1.5f32;
                    let map_w = f32::from(kit.minimap_cols) * 8.0 * map_scale;
                    let map_h = f32::from(kit.minimap_rows) * 8.0 * map_scale;
                    let bl_rect = Rect::from_min_size(
                        Pos2::new(14.0, screen_h - map_h - 24.0),
                        egui::vec2(map_w + 10.0, map_h + 10.0),
                    );
                    painter.rect_filled(bl_rect, CornerRadius::same(4), panel_bg);
                    painter.rect_stroke(bl_rect, CornerRadius::same(4), panel_border, StrokeKind::Inside);

                    let img_rect = Rect::from_min_size(
                        Pos2::new(bl_rect.left() + 5.0, bl_rect.top() + 5.0),
                        egui::vec2(map_w, map_h),
                    );
                    painter.image(map_tex.id(), img_rect, uv_full, Color32::WHITE);

                    // Overlay dark Fog-of-War squares on unexplored minimap cells + Link's live marker
                    let cell_px = 8.0 * map_scale;
                    if self.visuals.fog_of_war {
                        for r in 0..kit.minimap_rows {
                            for c in 0..kit.minimap_cols {
                                let rid = RoomCoord::new(c, r).to_room_index();
                                let opacity = self.fog.fog_opacity(self.active_game, self.active_group, rid);
                                if opacity > 0.05 {
                                    let cr = Rect::from_min_size(
                                        Pos2::new(
                                            img_rect.left() + f32::from(c) * cell_px,
                                            img_rect.top() + f32::from(r) * cell_px,
                                        ),
                                        egui::vec2(cell_px, cell_px),
                                    );
                                    let a = (opacity * 238.0).clamp(0.0, 245.0) as u8;
                                    painter.rect_filled(cr, 0.0, Color32::from_rgba_unmultiplied(8, 10, 16, a));
                                }
                            }
                        }
                    }
                    if self.playable_mode {
                        let lr = self.link.current_room(region);
                        if lr.col < kit.minimap_cols && lr.row < kit.minimap_rows {
                            let mr = Rect::from_min_size(
                                Pos2::new(
                                    img_rect.left() + f32::from(lr.col) * cell_px + 1.0,
                                    img_rect.top() + f32::from(lr.row) * cell_px + 1.0,
                                ),
                                egui::vec2(cell_px - 2.0, cell_px - 2.0),
                            );
                            let marker_col = if blink_on {
                                Color32::from_rgb(248, 56, 56)
                            } else {
                                Color32::from_rgb(252, 232, 88)
                            };
                            painter.rect_stroke(mr, 0.0, Stroke::new(2.0_f32, marker_col), StrokeKind::Inside);
                        }
                    }

                    // --- BOTTOM-RIGHT: Authentic ROM Rupee & Small Key Icons + ROM Digits ONLY ---
                    let px = 20.0f32; // crisp 2.5x scale of 8x8 ROM icons & digits
                    let br_w = 196.0f32;
                    let br_h = px + 14.0;
                    let br_rect = Rect::from_min_size(
                        Pos2::new(screen_w - br_w - 14.0, screen_h - br_h - 14.0),
                        egui::vec2(br_w, br_h),
                    );
                    painter.rect_filled(br_rect, CornerRadius::same(4), panel_bg);
                    painter.rect_stroke(br_rect, CornerRadius::same(4), panel_border, StrokeKind::Inside);

                    let mut cur_x = br_rect.left() + 10.0;
                    let cur_y = br_rect.top() + 7.0;
                    // Rupee icon + 3 authentic ROM digits
                    painter.image(
                        kit.rupee.id(),
                        Rect::from_min_size(Pos2::new(cur_x, cur_y), egui::vec2(px, px)),
                        uv_full,
                        Color32::WHITE,
                    );
                    cur_x += px + 4.0;
                    let r_val = active_link.rupees.min(999);
                    let r_digs = [(r_val / 100) as usize, ((r_val / 10) % 10) as usize, (r_val % 10) as usize];
                    for d in r_digs {
                        painter.image(
                            kit.digits[d].id(),
                            Rect::from_min_size(Pos2::new(cur_x, cur_y), egui::vec2(px * 0.85, px)),
                            uv_full,
                            Color32::WHITE,
                        );
                        cur_x += px * 0.85;
                    }

                    cur_x += 14.0;
                    // Small Key icon + 2 authentic ROM digits
                    painter.image(
                        kit.key.id(),
                        Rect::from_min_size(Pos2::new(cur_x, cur_y), egui::vec2(px, px)),
                        uv_full,
                        Color32::WHITE,
                    );
                    cur_x += px + 4.0;
                    let k_val = active_link.keys.min(99);
                    let k_digs = [(k_val / 10) as usize, (k_val % 10) as usize];
                    for d in k_digs {
                        painter.image(
                            kit.digits[d].id(),
                            Rect::from_min_size(Pos2::new(cur_x, cur_y), egui::vec2(px * 0.85, px)),
                            uv_full,
                            Color32::WHITE,
                        );
                        cur_x += px * 0.85;
                    }
                }
            }

            // AUTHENTIC GBC INTERACTIVE EQUIPMENT / INVENTORY SUBSCREEN (Bank 1C ROM font + ROM icons ONLY!)
            if self.menu_open {
                self.inventory_ui.tick();
                if let (Some(font), Some(icons)) = (
                    self.rom_fonts.get(&self.active_game),
                    self.inventory_icons.get(&self.active_game),
                ) {
                    let active_link = self
                        .cave_overlay
                        .as_ref()
                        .map(|c| &c.link)
                        .unwrap_or(&self.link);
                    let essences_mask = self
                        .save_slots
                        .get(&self.active_game)
                        .map_or(0, |s| s.essences_mask);
                    let (iw, ih, rgba) = self.inventory_ui.render_rgba(
                        self.active_game,
                        &active_link.inventory,
                        essences_mask,
                        active_link.rupees,
                        active_link.keys,
                        font,
                        icons,
                    );
                    let img = ColorImage::from_rgba_unmultiplied([iw as usize, ih as usize], &rgba);
                    if let Some(tex) = self.inventory_tex.as_mut() {
                        tex.set(img, TextureOptions::NEAREST);
                    } else {
                        self.inventory_tex = Some(ctx.load_texture(
                            "oracle_inventory_subscreen",
                            img,
                            TextureOptions::NEAREST,
                        ));
                    }
                    if let Some(tex) = self.inventory_tex.as_ref() {
                        let scale = ((screen_h * 0.72) / INVENTORY_H as f32)
                            .min((screen_w * 0.78) / INVENTORY_W as f32)
                            .floor()
                            .max(2.0);
                        let box_w = INVENTORY_W as f32 * scale;
                        let box_h = INVENTORY_H as f32 * scale;
                        let bx = ((screen_w - box_w) * 0.5).round();
                        let by = ((screen_h - box_h) * 0.5).round();
                        let rect = Rect::from_min_size(Pos2::new(bx, by), egui::vec2(box_w, box_h));
                        painter.image(
                            tex.id(),
                            rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                }
            }

            // F1 DEV INSPECTOR
            if self.show_inspector {
                egui::Window::new("Oracle Engine Inspector (F1)")
                    .default_pos(Pos2::new(14.0, 66.0))
                    .default_width(320.0)
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Mode:");
                            ui.selectable_value(&mut self.playable_mode, true, "Playable Link");
                            ui.selectable_value(&mut self.playable_mode, false, "Free-Cam Explorer");
                        });

                        ui.horizontal(|ui| {
                            ui.label("Game:");
                            if self.roms.seasons.is_some()
                                && ui
                                    .selectable_label(
                                        self.active_game == GameId::Seasons,
                                        "Seasons (AZ7E)",
                                    )
                                    .clicked()
                            {
                                pending_warp = Some((GameId::Seasons, 0, 0xE8, 5, 5));
                            }
                            if self.roms.ages.is_some()
                                && ui
                                    .selectable_label(
                                        self.active_game == GameId::Ages,
                                        "Ages (AZ8E)",
                                    )
                                    .clicked()
                            {
                                pending_warp = Some((GameId::Ages, 0, 0x78, 5, 6));
                            }
                        });

                        egui::ComboBox::from_label("Map Group")
                            .selected_text(Self::group_label(self.active_game, self.active_group))
                            .show_ui(ui, |ui| {
                                for g in 0..=5u8 {
                                    ui.selectable_value(
                                        &mut self.active_group,
                                        g,
                                        Self::group_label(self.active_game, g),
                                    );
                                }
                            });

                        if self.active_game == GameId::Seasons {
                            ui.horizontal(|ui| {
                                ui.label("Season:");
                                for s in 0..4u8 {
                                    ui.selectable_value(
                                        &mut self.active_season,
                                        s,
                                        Self::season_label(s),
                                    );
                                }
                            });
                        }

                        ui.add(
                            egui::Slider::new(&mut self.camera.zoom, 0.14..=3.0)
                                .logarithmic(true)
                                .text("Zoom"),
                        );

                        ui.separator();
                        ui.collapsing("Visual Effects", |ui| {
                            ui.checkbox(&mut self.visuals.dynamic_lighting, "Dynamic Day/Night Lighting");
                            ui.add(
                                egui::Slider::new(&mut self.day_night.time_hours, 0.0..=23.99)
                                    .text("Hour"),
                            );
                            ui.horizontal(|ui| {
                                if ui.small_button("Dawn").clicked() { self.day_night.time_hours = 6.4; }
                                if ui.small_button("Noon").clicked() { self.day_night.time_hours = 12.0; }
                                if ui.small_button("Sunset").clicked() { self.day_night.time_hours = 18.5; }
                                if ui.small_button("Night").clicked() { self.day_night.time_hours = 23.5; }
                                ui.checkbox(&mut self.day_night.auto_cycle, "Auto");
                            });
                            ui.checkbox(&mut self.visuals.water_reflections, "Water Reflections");
                            ui.checkbox(&mut self.visuals.cloud_shadows, "Drifting Cloud Shadows");
                            ui.checkbox(&mut self.visuals.fog_of_war, "Fog-of-War");
                            ui.horizontal(|ui| {
                                if ui.small_button("Reveal All").clicked() {
                                    reveal_all_fog = true;
                                }
                                if ui.small_button("Reset Fog").clicked() {
                                    reset_fog = true;
                                }
                            });
                            ui.checkbox(&mut self.visuals.expand_world_borders, "Expand World Past Borders (ROM Tiles)");
                            ui.checkbox(&mut self.visuals.crt_filter, "CRT TV Filter");
                            ui.checkbox(&mut self.show_hud, "Corner HUD");
                            ui.checkbox(&mut self.animate_tiles, "Live 60 Hz Tile Animations");
                        });

                        ui.separator();
                        ui.checkbox(&mut self.show_room_grid, "Room Grid & 0xRC IDs");
                        ui.checkbox(&mut self.show_collisions, "Collision Mask Overlay ($DB00)");
                        ui.checkbox(&mut self.show_gbc_guide, "Original 160x144 GBC Frame Guide");
                        ui.checkbox(&mut self.show_entity_spawns, "Entity Spawns Overlay (ROM Objects)");

                        if self.cave_overlay.is_some() && ui.button("Exit Framed Cave Overlay").clicked() {
                            close_cave = true;
                        }

                        ui.separator();
                        ui.label("Interactive Mechanics Sandbox (Real ROM Tiles):");
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    self.sandbox_kind == Some(DebugSandboxKind::Overworld),
                                    "Overworld Sandbox",
                                )
                                .clicked()
                            {
                                pending_sandbox = Some(Some(DebugSandboxKind::Overworld));
                            }
                            if ui
                                .selectable_label(
                                    self.sandbox_kind == Some(DebugSandboxKind::Dungeon),
                                    "Dungeon Sandbox",
                                )
                                .clicked()
                            {
                                pending_sandbox = Some(Some(DebugSandboxKind::Dungeon));
                            }
                            if self.sandbox_kind.is_some() && ui.button("Exit").clicked() {
                                pending_sandbox = Some(None);
                            }
                        });
                        if ui.button("Grant Track C1 Items & Ammo").clicked() {
                            use oracle_sim::EquipmentItem;
                            for item in [
                                EquipmentItem::Bombs,
                                EquipmentItem::PowerBracelet,
                                EquipmentItem::SeedSatchel,
                                EquipmentItem::RocsFeather,
                            ] {
                                self.link.inventory.grant_item(item, self.active_game);
                            }
                            self.link.inventory.bombs = 20;
                            self.link.inventory.seeds = [20; 5];
                        }

                        ui.separator();
                        let cur_room_idx = self.link.current_room(region).to_room_index();
                        let cur_rflags = self
                            .save_slots
                            .get(&self.active_game)
                            .map_or(0, |s| {
                                s.room_flags
                                    .get(self.active_game, self.active_group, cur_room_idx)
                            });
                        ui.label(format!(
                            "Room 0x{cur_room_idx:02X} wRoomFlags: 0x{cur_rflags:02X} | Keys: {}",
                            self.link.keys
                        ));
                        ui.horizontal(|ui| {
                            if ui.small_button("Save Slot").clicked() {
                                pending_save_action = Some(true);
                            }
                            if ui.small_button("Load Slot").clicked() {
                                pending_save_action = Some(false);
                            }
                            if ui.small_button("+1 Key").clicked() {
                                self.link.keys = self.link.keys.saturating_add(1).min(99);
                            }
                        });
                        if !self.save_status.is_empty() {
                            ui.small(&self.save_status);
                        }

                        ui.separator();
                        ui.collapsing("Quick Landmarks", |ui| {
                            for lm in LANDMARKS {
                                if self.roms.get(lm.game).is_some()
                                    && ui.button(lm.name).clicked()
                                {
                                    pending_warp =
                                        Some((lm.game, lm.group, lm.room, lm.tile_col, lm.tile_row));
                                }
                            }
                        });

                        ui.separator();
                        let (mut n_enemy, mut n_inter, mut n_part) = (0usize, 0usize, 0usize);
                        for e in self.world_sim.entities() {
                            match e.kind {
                                EntityKind::Enemy => n_enemy += 1,
                                EntityKind::Interaction => n_inter += 1,
                                EntityKind::Part => n_part += 1,
                                _ => {}
                            }
                        }
                        ui.label(format!(
                            "Active Chunks: {} | Cached: {} | Lights: {}",
                            self.last_stats.active_rooms,
                            self.last_stats.cached_chunks,
                            lights.len()
                        ));
                        ui.label(format!(
                            "Sim Rooms: {} | Entities: {} (E:{n_enemy} I:{n_inter} P:{n_part}) | Sprites: {} ({} cached)",
                            self.world_sim.active_room_count(),
                            self.world_sim.entities().len(),
                            self.last_stats.drawn_entities,
                            self.last_stats.cached_entity_sprites
                        ));

                        if let Some(coord) = hovered_room {
                            let rid = coord.to_room_index();
                            if let Some(chunk) = gpu.world_renderer.get_chunk(
                                self.active_game,
                                self.active_group,
                                self.active_season,
                                rid,
                            ) {
                                let h = chunk.tileset.header;
                                ui.label(format!(
                                    "Hover Room 0x{rid:02X} ({}, {}) | TS=0x{:02X} | Warps={}",
                                    coord.col,
                                    coord.row,
                                    h.raw_id,
                                    chunk.warps.len()
                                ));
                            }
                        }

                        if ui.small_button("Clear GPU Chunk Cache").clicked() {
                            clear_cache = true;
                        }
                    });
            }
        });

        if clear_cache {
            gpu.world_renderer.clear_cache();
        }

        gpu.egui_state
            .handle_platform_output(&gpu.window, full_output.platform_output);

        let tris = gpu
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        for (id, delta) in &full_output.textures_delta.set {
            gpu.egui_renderer
                .update_texture(&gpu.device, &gpu.queue, *id, delta);
        }

        let screen_desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [gpu.config.width, gpu.config.height],
            pixels_per_point: full_output.pixels_per_point,
        };
        gpu.egui_renderer
            .update_buffers(&gpu.device, &gpu.queue, &mut encoder, &tris, &screen_desc);

        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("oracle-egui-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &swap_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            let mut pass = pass.forget_lifetime();
            gpu.egui_renderer.render(&mut pass, &tris, &screen_desc);
        }

        for id in &full_output.textures_delta.free {
            gpu.egui_renderer.free_texture(id);
        }

        gpu.queue.submit(Some(encoder.finish()));
        frame.present();

        if let Some((game, group, room, tc, tr)) = pending_warp {
            self.sandbox_kind = None;
            self.active_game = game;
            self.active_group = group;
            self.menu_open = false;
            self.spawn_link_in_room(room, tc, tr);
        }
        if let Some(sb) = pending_sandbox {
            match sb {
                Some(kind) => self.enter_debug_sandbox(kind),
                None => self.exit_debug_sandbox(),
            }
        }
        if let Some(is_save) = pending_save_action {
            if is_save {
                self.save_current_slot();
            } else {
                self.load_current_slot();
            }
        }
        if close_cave {
            if let Some(cave) = self.cave_overlay.take() {
                self.link.hearts_quarter = cave.link.hearts_quarter;
                self.link.max_hearts_quarter = cave.link.max_hearts_quarter;
                self.link.rupees = cave.link.rupees;
                self.link.keys = cave.link.keys;
                self.link.pos = cave.return_pos;
                self.link.prev_pos = cave.return_pos;
                self.link.last_safe_pos = cave.return_pos;
                self.link.warp_cooldown = 28;
            }
        }
        if reveal_all_fog {
            for r in 0..=255u8 {
                self.fog.reveal_instant(self.active_game, self.active_group, r);
            }
        }
        if reset_fog {
            self.fog.reset();
            let cur_room = self.link.current_room(region).to_room_index();
            self.fog
                .reveal_instant(self.active_game, self.active_group, cur_room);
        }
    }
}

impl ApplicationHandler for OracleApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Unified Zelda Oracle Engine — Native PC Port")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create native window"),
        );

        let instance = wgpu::Instance::default();
        let surface = instance
            .create_surface(window.clone())
            .expect("failed to create wgpu surface");
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .expect("no compatible GPU adapter found");

        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default(), None))
                .expect("failed to request wgpu device");

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .unwrap_or(caps.formats[0]);

        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let world_renderer = WorldRenderer::new(&device, format);
        let compositor = SceneCompositor::new(&device, config.width, config.height, format);
        let egui_ctx = egui::Context::default();
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        let egui_renderer = egui_wgpu::Renderer::new(&device, format, None, 1, false);

        self.gpu = Some(GpuState {
            window,
            surface,
            device,
            queue,
            config,
            world_renderer,
            compositor,
            egui_ctx,
            egui_state,
            egui_renderer,
            hud_kits: HashMap::new(),
        });
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let mut consumed_by_egui = false;
        if let Some(gpu) = self.gpu.as_mut() {
            let resp = gpu.egui_state.on_window_event(&gpu.window, &event);
            consumed_by_egui = resp.consumed;
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(new_size) => {
                if let Some(gpu) = self.gpu.as_mut() {
                    if new_size.width > 0 && new_size.height > 0 {
                        gpu.config.width = new_size.width;
                        gpu.config.height = new_size.height;
                        gpu.surface.configure(&gpu.device, &gpu.config);
                        gpu.compositor
                            .resize(&gpu.device, new_size.width, new_size.height);
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    match event.state {
                        ElementState::Pressed => {
                            if code == KeyCode::F1 && !event.repeat {
                                self.show_inspector = !self.show_inspector;
                            } else if code == KeyCode::F2 && !event.repeat {
                                self.playable_mode = !self.playable_mode;
                            } else if (code == KeyCode::Escape || code == KeyCode::KeyM)
                                && !event.repeat
                            {
                                if let Some(cave) = self.cave_overlay.take() {
                                    self.link.pos = cave.return_pos;
                                    self.link.prev_pos = cave.return_pos;
                                    self.link.warp_cooldown = 28;
                                } else {
                                    self.menu_open = !self.menu_open;
                                }
                            } else if !consumed_by_egui {
                                if self.menu_open {
                                    if !event.repeat {
                                        let active_link = self
                                            .cave_overlay
                                            .as_mut()
                                            .map(|c| &mut c.link)
                                            .unwrap_or(&mut self.link);
                                        match code {
                                            KeyCode::ArrowLeft | KeyCode::KeyA => {
                                                self.inventory_ui.move_cursor(-1, 0);
                                            }
                                            KeyCode::ArrowRight | KeyCode::KeyD => {
                                                self.inventory_ui.move_cursor(1, 0);
                                            }
                                            KeyCode::ArrowUp | KeyCode::KeyW => {
                                                self.inventory_ui.move_cursor(0, -1);
                                            }
                                            KeyCode::ArrowDown | KeyCode::KeyS => {
                                                self.inventory_ui.move_cursor(0, 1);
                                            }
                                            KeyCode::KeyZ | KeyCode::KeyJ | KeyCode::Space => {
                                                self.inventory_ui
                                                    .equip_selected_a(&mut active_link.inventory);
                                            }
                                            KeyCode::KeyX | KeyCode::KeyK => {
                                                self.inventory_ui
                                                    .equip_selected_b(&mut active_link.inventory);
                                            }
                                            KeyCode::KeyC => {
                                                active_link.inventory.cycle_selected_seed();
                                            }
                                            KeyCode::Tab
                                            | KeyCode::KeyQ
                                            | KeyCode::KeyE
                                            | KeyCode::ShiftLeft
                                            | KeyCode::ShiftRight => {
                                                self.inventory_ui.toggle_submenu();
                                            }
                                            KeyCode::Enter => {
                                                self.menu_open = false;
                                            }
                                            _ => {}
                                        }
                                    }
                                    return;
                                }
                                if self.dialogue.active {
                                    self.held_keys.insert(code);
                                    if !event.repeat {
                                        match code {
                                            KeyCode::Space
                                            | KeyCode::KeyZ
                                            | KeyCode::KeyJ
                                            | KeyCode::Enter => {
                                                if let Some(chosen) = self.dialogue.confirm() {
                                                    self.suppress_action_a = true;
                                                    self.link.sword_timer = 0;
                                                    self.link.prev_action_a = true;
                                                    self.link.item_hold_timer = 0;
                                                    self.link.item_hold_pose = None;
                                                    self.link.item_hold_gfx_id = None;
                                                    self.link.item_hold_world_pos = None;
                                                    if let Some(cave) = self.cave_overlay.as_mut() {
                                                        cave.link.sword_timer = 0;
                                                        cave.link.prev_action_a = true;
                                                        cave.link.item_hold_timer = 0;
                                                        cave.link.item_hold_pose = None;
                                                        cave.link.item_hold_gfx_id = None;
                                                        cave.link.item_hold_world_pos = None;
                                                    }
                                                    if let Some(rom) = self.roms.get(self.active_game) {
                                                        let sim_data = RomSimProvider::new(rom);
                                                        let follow_ups = if let Some(cave) =
                                                            self.cave_overlay.as_mut()
                                                        {
                                                            cave.world_sim.on_dialogue_closed(
                                                                chosen as u8,
                                                                &mut cave.link,
                                                                &sim_data,
                                                            )
                                                        } else {
                                                            self.world_sim.on_dialogue_closed(
                                                                chosen as u8,
                                                                &mut self.link,
                                                                &sim_data,
                                                            )
                                                        };
                                                        for ev in follow_ups {
                                                            match ev {
                                                                SimEvent::GiveTreasure {
                                                                    treasure_id,
                                                                    ..
                                                                } => {
                                                                    self.link
                                                                        .inventory
                                                                        .grant_treasure(
                                                                            treasure_id,
                                                                            self.active_game,
                                                                        );
                                                                    if let Some(cave) =
                                                                        self.cave_overlay.as_mut()
                                                                    {
                                                                        cave.link
                                                                            .inventory
                                                                            .grant_treasure(
                                                                                treasure_id,
                                                                                self.active_game,
                                                                            );
                                                                    }
                                                                }
                                                                SimEvent::ShowText {
                                                                    group,
                                                                    index,
                                                                    item_get,
                                                                } => {
                                                                    let subs =
                                                                        TextSubstitutions::default();
                                                                    if let Ok(decoded) = decode_text(
                                                                        rom, group, index, &subs,
                                                                    ) {
                                                                        self.dialogue
                                                                            .open(&decoded, item_get);
                                                                    }
                                                                }
                                                                _ => {}
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            KeyCode::ArrowLeft
                                            | KeyCode::KeyA
                                            | KeyCode::ArrowUp
                                            | KeyCode::KeyW => {
                                                self.dialogue.move_choice(-1);
                                            }
                                            KeyCode::ArrowRight
                                            | KeyCode::KeyD
                                            | KeyCode::ArrowDown
                                            | KeyCode::KeyS => {
                                                self.dialogue.move_choice(1);
                                            }
                                            _ => {}
                                        }
                                    }
                                    return;
                                }
                                self.held_keys.insert(code);
                                if !event.repeat {
                                    match code {
                                        KeyCode::Digit1 => self.active_season = 0,
                                        KeyCode::Digit2 => self.active_season = 1,
                                        KeyCode::Digit3 => self.active_season = 2,
                                        KeyCode::Digit4 => self.active_season = 3,
                                        KeyCode::Tab if self.roms.has_both() => {
                                            if self.active_game == GameId::Seasons {
                                                self.active_game = GameId::Ages;
                                                self.active_group = 0;
                                                self.spawn_link_in_room(0x78, 5, 6);
                                            } else {
                                                self.active_game = GameId::Seasons;
                                                self.active_group = 0;
                                                self.spawn_link_in_room(0xE8, 5, 5);
                                            }
                                        }
                                        KeyCode::Equal | KeyCode::NumpadAdd => {
                                            self.camera.zoom =
                                                (self.camera.zoom * 1.25).clamp(0.14, 3.0);
                                        }
                                        KeyCode::Minus | KeyCode::NumpadSubtract => {
                                            self.camera.zoom =
                                                (self.camera.zoom / 1.25).clamp(0.14, 3.0);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                        ElementState::Released => {
                            self.held_keys.remove(&code);
                        }
                    }
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if !consumed_by_egui && !self.playable_mode {
                    self.dragging = state == ElementState::Pressed;
                } else if state == ElementState::Released {
                    self.dragging = false;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let ppp = self
                    .gpu
                    .as_ref()
                    .map_or(1.0, |g| g.window.scale_factor() as f32);
                let cur = (position.x as f32 / ppp, position.y as f32 / ppp);
                if self.dragging && !consumed_by_egui && !self.playable_mode {
                    if let (Some(prev), Some(gpu)) = (self.last_cursor, self.gpu.as_ref()) {
                        let screen_w = gpu.config.width as f32 / ppp;
                        let screen_h = gpu.config.height as f32 / ppp;
                        let (wx0, wy0) =
                            self.camera.screen_to_world(prev.0, prev.1, screen_w, screen_h);
                        let (wx1, wy1) =
                            self.camera.screen_to_world(cur.0, cur.1, screen_w, screen_h);
                        self.camera.center_x -= wx1 - wx0;
                        self.camera.center_y -= wy1 - wy0;
                    }
                }
                self.last_cursor = Some(cur);
            }
            WindowEvent::MouseWheel { delta, .. } if !consumed_by_egui => {
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y as f32) / 40.0,
                };
                let factor = 1.12f32.powf(scroll);
                self.camera.zoom = (self.camera.zoom * factor).clamp(0.14, 3.0);
            }
            WindowEvent::RedrawRequested => {
                self.update_and_render();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(gpu) = self.gpu.as_ref() {
            gpu.window.request_redraw();
        }
    }
}

fn main() -> ExitCode {
    let search_dir = env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let roms = match RomSet::discover(&search_dir) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("Failed to locate Oracle ROMs in {}: {err}", search_dir.display());
            return ExitCode::FAILURE;
        }
    };

    let event_loop = EventLoop::new().expect("failed to create event loop");
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = OracleApp::new(roms);
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("Window loop error: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
