//! Per-room isolated wgpu world renderer + real ROM-asset border expansion chunks +
//! Link walk/sword-swing/Wooden Sword blade sprite renderer + framed cave overlay renderer.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use oracle_rom::graphics::apply_animation_gfx;
use oracle_rom::sprites::{Facing, LinkSprites};
use oracle_rom::warps::{load_room_warps, ResolvedWarp};
use oracle_rom::world_data::{
    load_room_layout, load_room_tileset_id, load_tileset, render_metatile_obj_rgba,
    render_room_rgba, LoadedTileset, RoomLayout,
};
use oracle_rom::{GameId, OracleRom, RomError};
use oracle_sim::{CollisionWorld, TileWorld};
use oracle_world::{border_biome_for, BorderBiome, RoomCoord, Season, WorldRegion};

use crate::entity_sprites::{apply_tile_replacement, EntityDrawInfo, EntitySpriteCache};
use crate::WidescreenCamera;

const SHADER_SRC: &str = r#"
struct Uniforms {
    cam_min: vec2<f32>,
    cam_size: vec2<f32>,
    room_origin: vec2<f32>,
    room_size: vec2<f32>,
    tint: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: Uniforms;

@group(1) @binding(0)
var room_tex: texture_2d<f32>;

@group(1) @binding(1)
var room_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let uv = corners[idx];
    let world_pos = u.room_origin + uv * u.room_size;
    let norm = (world_pos - u.cam_min) / u.cam_size;
    let ndc = vec2<f32>(norm.x * 2.0 - 1.0, 1.0 - norm.y * 2.0);
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let c = textureSample(room_tex, room_sampler, in.uv);
    return vec4<f32>(c.rgb * u.tint.rgb, c.a * u.tint.a);
}
"#;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct QuadUniforms {
    cam_min: [f32; 2],
    cam_size: [f32; 2],
    room_origin: [f32; 2],
    room_size: [f32; 2],
    tint: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ChunkKey {
    game: GameId,
    group: u8,
    season: u8,
    room_id: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct BorderKey {
    game: GameId,
    group: u8,
    season: u8,
    biome: u8,
}

#[derive(Debug, Clone)]
struct ChannelPlayback {
    frame_idx: usize,
    countdown: u8,
}

/// GPU-resident room chunk with its own isolated tileset, palettes, warps, animation state, and texture.
pub struct GpuRoomChunk {
    pub tileset: LoadedTileset,
    pub layout: RoomLayout,
    pub warps: Vec<ResolvedWarp>,
    pub width_px: u32,
    pub height_px: u32,
    texture: wgpu::Texture,
    tex_bind_group: wgpu::BindGroup,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
    anim_state: Vec<ChannelPlayback>,
}

/// Reusable animated border-tile chunk built directly from real ROM tilesets & metatiles!
struct BorderTileChunk {
    tileset: LoadedTileset,
    layout: RoomLayout,
    texture: wgpu::Texture,
    tex_bind_group: wgpu::BindGroup,
    anim_state: Vec<ChannelPlayback>,
}

/// Draw descriptor for Link (body + active Wooden Sword swing sprite + airborne/shield/hazard state).
#[derive(Debug, Clone, Copy)]
pub struct LinkDrawInfo {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub facing: Facing,
    pub walk_step: usize,
    pub jump_frame: Option<usize>,
    pub sword_timer: u8,
    pub invuln_timer: u8,
    pub has_shield: bool,
    pub shield_active: bool,
    pub pit_fall_timer: u8,
    pub pit_fall_frame: Option<usize>,
    pub drown_splash_frame: Option<usize>,
    pub wading: bool,
    pub in_tall_grass: bool,
    pub pushing: bool,
    pub death_timer: u8,
    /// `Some(false)` = 1-hand item hold-up (`1A:4DA0`), `Some(true)` = 2-hand (`1A:4DE0`).
    pub item_hold_pose: Option<bool>,
    /// Power Bracelet grab hold ticks (`0..=12`).
    pub grab_timer: u8,
    /// Power Bracelet lift-up transition ticks (`0..=11`).
    pub lift_timer: u8,
    /// Power Bracelet throw follow-through ticks (`0..=10`).
    pub throw_timer: u8,
    /// Seed Satchel / Bomb drop arm-swing ticks (`0..=8`).
    pub item_use_timer: u8,
    /// Metatile ID currently carried overhead via Power Bracelet.
    pub carrying_tile: Option<u8>,
    /// True if currently carrying a lit Bomb overhead.
    pub carrying_bomb: bool,
    /// True during the 4-tick red flash half-cycle of a carried Bomb.
    pub carrying_bomb_flash: bool,
    /// True while Pegasus Seed speed boost is active.
    pub pegasus_active: bool,
}

/// Link directional sprite textures for a single GBC OBJ palette slot (`OBJ[0]` normal green tunic
/// or `OBJ[5]` authentic hit-flash palette per `05:424d` S / `05:428f` A).
struct LinkPaletteSetBgs {
    walk_bgs: [[wgpu::BindGroup; 2]; 4],
    push_bgs: [[wgpu::BindGroup; 2]; 4],
    shield_passive_bgs: [[wgpu::BindGroup; 2]; 4],
    shield_walk_bgs: [[wgpu::BindGroup; 2]; 4],
    jump_bgs: [[wgpu::BindGroup; 3]; 4],
    swing_windup_bgs: [wgpu::BindGroup; 4],
    swing_bgs: [wgpu::BindGroup; 4],
    grab_bgs: [wgpu::BindGroup; 4],
    pull_a_bgs: [wgpu::BindGroup; 4],
    pull_b_bgs: [wgpu::BindGroup; 4],
    carry_bgs: [[wgpu::BindGroup; 2]; 4],
}

/// Preset for the F1 Dev Inspector Interactive Mechanics Debug Sandbox room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DebugSandboxKind {
    /// `10x8` real ROM overworld tileset (`g0`): 4-dir cliff ledges, single & multi-tile pits,
    /// tall grass, shallow water (`0xD0`), deep water (`0xFD`), cuttable bushes/grass/flowers.
    Overworld,
    /// `15x11` real ROM D1 dungeon tileset (`g4`): 4-dir cliff ledges, single & multi-tile pits,
    /// shallow/deep water, pushable blocks (`0x1D`), floor switches (`0x0C`), treasure chest
    /// (`0xF1`), locked door (`0x70`) & keyblock (`0x1E`), unlit/lit torches (`0x08`/`0x09`).
    Dungeon,
}

/// Reserved room index for the primary F1 Mechanics Debug Sandbox room (`0xCC` = col 12, row 12,
/// safely inside playable bounds `14×14` for Ages and `16×16` for Seasons).
pub const DEBUG_SANDBOX_ROOM_ID: u8 = 0xCC;
/// Adjacent east room (`0xCD` = col 13, row 12) used for the 2-room Overworld Mechanics Sandbox.
pub const DEBUG_SANDBOX_ROOM_ID_EAST: u8 = 0xCD;

/// Builds the east room (`0xCD`) of the 2-room Overworld Mechanics Sandbox: single pit, 2-tile
/// pit gap, and shallow/deep water — all surrounded on all 4 sides by walkable grass!
pub fn build_overworld_sandbox_east_layout(game: GameId) -> RoomLayout {
    // Textured walkable grass: `0x04` in Seasons (`rE8`), `0x3A` in Ages (`r77`).
    let grass = match game {
        GameId::Seasons => 0x04,
        GameId::Ages => 0x3A,
    };
    let mut tiles = vec![grass; 10 * 8];
    let mut set = |c: usize, r: usize, tid: u8| {
        if c < 10 && r < 8 {
            tiles[r * 10 + c] = tid;
        }
    };
    // Single pit (`0xF3`) surrounded on all 4 sides by walkable grass.
    set(2, 2, 0xF3);
    // 2-tile pit gap (`0xF3, 0xF3`) surrounded on all 4 sides by walkable grass.
    set(2, 5, 0xF3);
    set(3, 5, 0xF3);

    // Shallow wading water (`0xFA` S / `0xF9` A, `hazard = 0x11`) & walkable deep water
    // (`0xFD` S / `0xFA` A, `col = 0x10`, `hazard = 0x07` — triggers drowning splash!).
    let (shallow_water, deep_water) = match game {
        GameId::Seasons => (0xFA, 0xFD),
        GameId::Ages => (0xF9, 0xFA),
    };
    set(6, 1, shallow_water);
    set(7, 1, shallow_water);
    set(6, 2, deep_water);
    set(7, 2, deep_water);

    RoomLayout {
        width: 10,
        height: 8,
        tiles,
    }
}

/// Render descriptor for an actively sliding 16×16 pushable block (`1 px/tick` glide).
#[derive(Debug, Clone, Copy)]
pub struct SlidingBlockDrawInfo {
    pub room_id: u8,
    pub tile_id: u8,
    pub x: f32,
    pub y: f32,
}

/// Builds a deterministic real-ROM-metatile layout for the F1 Interactive Mechanics Debug Sandbox.
pub fn build_debug_sandbox_layout(game: GameId, kind: DebugSandboxKind) -> RoomLayout {
    match kind {
        DebugSandboxKind::Overworld => {
            // West room (`0xCC`): cuttable bushes, flowers, tall grass, and 4-direction cliff
            // ledges spaced cleanly with open walkable grass on all 4 sides.
            // (Pits, water, and combat arena live in the adjacent east room `0xCD`!)
            let grass = match game {
                GameId::Seasons => 0x04,
                GameId::Ages => 0x3A,
            };
            let mut tiles = vec![grass; 10 * 8];
            let mut set = |c: usize, r: usize, tid: u8| {
                if c < 10 && r < 8 {
                    tiles[r * 10 + c] = tid;
                }
            };
            // Cuttable bushes, flower bushes, and tall grass — visually verified directly from
            // `seasons_ow` (`ts=0x00`) & `ages_ow` (`ts=0x04`) and Bank `06` `WOODEN_SWORD_WEAPON_MASK`:
            // - Seasons: `0xC4` (green bush -> `0x04`), `0xC3` (pink cuttable flower bush -> `0x04`),
            //   `0xC8` (berry bush -> `0x04`), `0xF8` (tall grass -> `0x04`).
            // - Ages: `0xC5` (green bush -> `0x3A`), `0xF8` (tall grass -> `0x3A`).
            match game {
                GameId::Seasons => {
                    set(1, 1, 0xC4);
                    set(2, 1, 0xC4);
                    set(3, 1, 0xC3); // Pink cuttable flower bush (`wmask=0xB1B6`, `repl=0x04`)
                    set(4, 1, 0xC8); // Berry/flower bush (`wmask=0x30F6`, `repl=0x04`)
                    set(1, 2, 0xCA); // Burnable sapling (`EMBER_SEED_WEAPON_MASK`)
                    set(2, 2, 0xC0); // Liftable rock (`POWER_BRACELET_WEAPON_MASK`)
                }
                GameId::Ages => {
                    set(1, 1, 0xC5);
                    set(2, 1, 0xC5);
                    set(3, 1, 0xC5);
                    set(4, 1, 0xC5);
                    set(1, 2, 0xC4); // Liftable/cuttable bush
                }
            }
            set(5, 1, 0xF8);
            set(6, 1, 0xF8);
            set(7, 1, 0xF8);
            set(5, 2, 0xF8);
            set(6, 2, 0xF8);
            set(7, 2, 0xF8);

            // Bank `05` cliff ledges (`05:7C9A` S / `05:7D09` A) with wide-open approach & landing
            // tiles on all 4 sides. (Ages `col_type 0` has Down `0x64`, Left `0x0A`, Right `0x0B`.)
            match game {
                GameId::Seasons => {
                    set(2, 4, 0x2A); // Up ledge
                    set(4, 4, 0x54); // Down ledge
                    set(6, 4, 0x25); // Left ledge
                    set(8, 4, 0x26); // Right ledge
                }
                GameId::Ages => {
                    set(4, 4, 0x64); // Down ledge
                    set(6, 4, 0x0A); // Left ledge
                    set(8, 4, 0x0B); // Right ledge
                }
            }

            RoomLayout {
                width: 10,
                height: 8,
                tiles,
            }
        }
        DebugSandboxKind::Dungeon => {
            let mut tiles = vec![0xA0u8; 15 * 11];
            let mut set = |c: usize, r: usize, tid: u8| {
                if c < 15 && r < 11 {
                    tiles[r * 15 + c] = tid;
                }
            };
            // Perimeter dungeon walls with Locked Door Up (`0x70`) at top center `(7, 0)`.
            for c in 0..15 {
                set(c, 0, 0xB0);
                set(c, 10, 0xB2);
            }
            for r in 0..11 {
                set(0, r, 0xB3);
                set(14, r, 0xB1);
            }
            set(0, 0, 0xB8);
            set(14, 0, 0xB9);
            set(0, 10, 0xBA);
            set(14, 10, 0xBB);
            set(7, 0, 0x70); // Locked Door Up

            // Left zone: 4-direction cliff ledges (`0xB2` Up, `0xB0` Down, `0xB1` Left, `0xB3` Right)
            // spaced with open walkable floor behind AND ahead of each ledge!
            set(2, 2, 0xB2); // Approach from (2, 3), jump Up -> (2, 1)
            set(4, 2, 0xB0); // Approach from (4, 1), jump Down -> (4, 3)
            set(2, 4, 0xB1); // Approach from (3, 4), jump Left -> (1, 4)
            set(4, 4, 0xB3); // Approach from (3, 4), jump Right -> (5, 4)

            // Single pit (`0xF4`) & 3-tile multi-pit (`0xF4`).
            set(2, 6, 0xF4);
            set(2, 8, 0xF4);
            set(3, 8, 0xF4);
            set(4, 8, 0xF4);

            // Authentic dungeon shallow water (`0xFA` S / `0xF9` A, `hazard = 0x11`) and walkable
            // deep water (`0xFD` S / `0xFA` A, `col = 0x10`, `hazard = 0x07`).
            let (shallow_water, deep_water) = match game {
                GameId::Seasons => (0xFA, 0xFD),
                GameId::Ages => (0xF9, 0xFA),
            };
            set(5, 2, shallow_water);
            set(5, 3, shallow_water);
            set(6, 2, deep_water);
            set(6, 3, deep_water);

            // Center zone: Treasure Chest (`0xF1`), Keyblock (`0x1E`), Pushable Blocks (`0x1D`),
            // and Floor Switches (`0x0C`).
            set(7, 2, 0xF1); // Closed Treasure Chest (grants Key + 20 Rupees)
            set(8, 2, 0x1E); // Keyblock (unlocks with Small Key)
            set(7, 5, 0x1D); // Omni-pushable block next to Floor Switch
            set(8, 5, 0x0C); // Floor Switch (press by walking or pushing block onto it)
            set(6, 7, 0x1D); // Second pushable block
            set(8, 7, 0x0C); // Second Floor Switch

            // Right zone: Unlit Torches (`0x08`, ignite with Ember Seed), Lit Torch (`0x09`),
            // Cracked Wall (`0x30`), Cracked Block (`0x1F`), and Liftable Pot (`0x10`).
            set(9, 0, 0x30); // Cracked bombable north wall
            set(9, 5, 0x1F); // Cracked bombable block
            set(10, 5, 0x10); // Liftable pot (Power Bracelet)
            set(11, 2, 0x08);
            set(12, 2, 0x08);
            set(11, 4, 0x09);

            RoomLayout {
                width: 15,
                height: 11,
                tiles,
            }
        }
    }
}

/// Summary of the currently visible chunk window for the F1 Dev Inspector.
#[derive(Debug, Clone, Default)]
pub struct FrameStats {
    pub active_rooms: usize,
    pub cached_chunks: usize,
    pub drawn_entities: usize,
    pub cached_entity_sprites: usize,
}

struct ItemEffectGpuFrame {
    bg: wgpu::BindGroup,
    width: f32,
    height: f32,
    origin_x: f32,
    origin_y: f32,
}

struct ItemEffectGpuSprites {
    bomb: Vec<ItemEffectGpuFrame>,
    explosion: Vec<ItemEffectGpuFrame>,
    seed_pods: [ItemEffectGpuFrame; 5],
    ember_flame: Vec<ItemEffectGpuFrame>,
    scent_seed: Vec<ItemEffectGpuFrame>,
    gale_wind_palettes: [Vec<ItemEffectGpuFrame>; 4],
    mystery_seed: Vec<ItemEffectGpuFrame>,
    pegasus_burst: Vec<ItemEffectGpuFrame>,
    pegasus_dust: Vec<ItemEffectGpuFrame>,
}

/// Link's GPU sprite textures (normal `OBJ[0]` & hit-flash `OBJ[5]` directional sets, pit-fall,
/// drown splash, ground shadow, wading ripples, grass rustle, and 8 Wooden Sword orientations).
struct LinkGpuSprites {
    _textures: Vec<wgpu::Texture>,
    pal_sets: [LinkPaletteSetBgs; 2],
    pit_fall_bgs: [wgpu::BindGroup; 3],
    water_splash_bgs: [wgpu::BindGroup; 2],
    get_item_bgs: [wgpu::BindGroup; 2],
    shadow_bg: wgpu::BindGroup,
    ripple_bgs: [wgpu::BindGroup; 2],
    grass_bgs: [wgpu::BindGroup; 2],
    sword_bgs: [wgpu::BindGroup; 8],
    item_fx: ItemEffectGpuSprites,
    body_ubuf: wgpu::Buffer,
    body_ubg: wgpu::BindGroup,
    sword_ubuf: wgpu::Buffer,
    sword_ubg: wgpu::BindGroup,
    fx_ubuf: wgpu::Buffer,
    fx_ubg: wgpu::BindGroup,
    carry_ubuf: wgpu::Buffer,
    carry_ubg: wgpu::BindGroup,
    cave_body_ubuf: wgpu::Buffer,
    cave_body_ubg: wgpu::BindGroup,
    cave_sword_ubuf: wgpu::Buffer,
    cave_sword_ubg: wgpu::BindGroup,
    cave_fx_ubuf: wgpu::Buffer,
    cave_fx_ubg: wgpu::BindGroup,
}

/// Manages per-room GPU textures, real ROM border chunks, Link/sword sprites, warps, and collisions.
pub struct WorldRenderer {
    opaque_pipeline: wgpu::RenderPipeline,
    alpha_pipeline: wgpu::RenderPipeline,
    uniform_bgl: wgpu::BindGroupLayout,
    texture_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    chunks: HashMap<ChunkKey, GpuRoomChunk>,
    border_chunks: HashMap<BorderKey, BorderTileChunk>,
    border_quad_pool: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    tileset_cache: HashMap<(GameId, u8, u8), LoadedTileset>,
    link_sprites: HashMap<GameId, LinkGpuSprites>,
    entity_sprites: EntitySpriteCache,
    entity_quad_pool: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    cave_entity_quad_pool: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    sliding_tile_cache: HashMap<(GameId, u8, u8), (wgpu::Texture, wgpu::BindGroup)>,
    carried_tile_cache: HashMap<(GameId, u8, u8), (wgpu::Texture, wgpu::BindGroup)>,
    sliding_quad_pool: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
}

impl WorldRenderer {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("oracle-world-room-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER_SRC.into()),
        });

        let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("oracle-room-uniform-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let texture_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("oracle-room-texture-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        multisampled: false,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oracle-world-pipeline-layout"),
            bind_group_layouts: &[&uniform_bgl, &texture_bgl],
            push_constant_ranges: &[],
        });

        let opaque_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oracle-world-opaque-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let alpha_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oracle-world-alpha-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("oracle-pixel-nearest-sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        Self {
            opaque_pipeline,
            alpha_pipeline,
            uniform_bgl,
            texture_bgl,
            sampler,
            chunks: HashMap::new(),
            border_chunks: HashMap::new(),
            border_quad_pool: Vec::new(),
            tileset_cache: HashMap::new(),
            link_sprites: HashMap::new(),
            entity_sprites: EntitySpriteCache::new(),
            entity_quad_pool: Vec::new(),
            cave_entity_quad_pool: Vec::new(),
            sliding_tile_cache: HashMap::new(),
            carried_tile_cache: HashMap::new(),
            sliding_quad_pool: Vec::new(),
        }
    }

    pub fn clear_cache(&mut self) {
        self.chunks.clear();
        self.border_chunks.clear();
        self.tileset_cache.clear();
        self.entity_sprites.clear();
    }

    /// Replaces a single metatile inside a cached room chunk (e.g., from `SimEvent::ReplaceTile`
    /// when cutting bushes, grass, or flowers), immediately updating both the room's `$DB00`
    /// collision view and its GPU texture.
    #[allow(clippy::too_many_arguments)]
    pub fn replace_tile(
        &mut self,
        queue: &wgpu::Queue,
        game: GameId,
        group: u8,
        season: u8,
        room: RoomCoord,
        col: u8,
        row: u8,
        new_tile_id: u8,
    ) -> bool {
        let key = ChunkKey {
            game,
            group,
            season,
            room_id: room.to_room_index(),
        };
        let Some(chunk) = self.chunks.get_mut(&key) else {
            return false;
        };
        if !apply_tile_replacement(&mut chunk.layout, col, row, new_tile_id) {
            return false;
        }
        let (w, h, rgba) = render_room_rgba(&chunk.tileset, &chunk.layout);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &chunk.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn get_chunk(
        &self,
        game: GameId,
        group: u8,
        season: u8,
        room_id: u8,
    ) -> Option<&GpuRoomChunk> {
        self.chunks.get(&ChunkKey {
            game,
            group,
            season,
            room_id,
        })
    }

    pub fn collision_view(
        &self,
        game: GameId,
        group: u8,
        season: u8,
        single_room_clamp: Option<u8>,
    ) -> LoadedCollisionView<'_> {
        LoadedCollisionView {
            renderer: self,
            game,
            group,
            season,
            region: region_for_group(game, group, season),
            single_room_clamp,
        }
    }

    fn upload_sprite_tex(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8; 16 * 16 * 4],
    ) -> (wgpu::Texture, wgpu::BindGroup) {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("oracle-sprite-16x16-tex"),
            size: wgpu::Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(16 * 4),
                rows_per_image: Some(16),
            },
            wgpu::Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oracle-sprite-16x16-bg"),
            layout: &self.texture_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        (tex, bg)
    }

    fn make_quad_ubuf(&self, device: &wgpu::Device) -> (wgpu::Buffer, wgpu::BindGroup) {
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oracle-quad-uniform-buf"),
            size: std::mem::size_of::<QuadUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oracle-quad-uniform-bg"),
            layout: &self.uniform_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buf.as_entire_binding(),
            }],
        });
        (buf, bg)
    }

    fn ensure_link_sprites(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rom: &OracleRom,
    ) -> Result<(), RomError> {
        if self.link_sprites.contains_key(&rom.game_id()) {
            return Ok(());
        }
        let decoded_normal = LinkSprites::load_from_rom(rom, 0)?;
        let decoded_flash = LinkSprites::load_from_rom(
            rom,
            oracle_rom::sprites::LINK_HIT_FLASH_PALETTE_SLOT,
        )?;
        let mut textures = Vec::with_capacity(96);

        let mut upload_pal_set = |decoded: &LinkSprites| -> LinkPaletteSetBgs {
            let mut upload_dir2 = |src: &[[[u8; 16 * 16 * 4]; 2]; 4]| -> [[wgpu::BindGroup; 2]; 4] {
                let mut outer = Vec::with_capacity(4);
                for dir_frames in src {
                    let mut pair = Vec::with_capacity(2);
                    for rgba in dir_frames {
                        let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                        textures.push(tex);
                        pair.push(bg);
                    }
                    outer.push(pair.try_into().ok().unwrap());
                }
                outer.try_into().ok().unwrap()
            };
            let walk_bgs = upload_dir2(&decoded.walk);
            let push_bgs = upload_dir2(&decoded.push);
            let shield_passive_bgs = upload_dir2(&decoded.shield_passive);
            let shield_walk_bgs = upload_dir2(&decoded.shield_walk);
            let carry_bgs = upload_dir2(&decoded.carry);

            let mut jump_vec = Vec::with_capacity(4);
            for dir_frames in &decoded.jump {
                let mut triple = Vec::with_capacity(3);
                for rgba in dir_frames {
                    let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                    textures.push(tex);
                    triple.push(bg);
                }
                jump_vec.push(triple.try_into().ok().unwrap());
            }
            let jump_bgs: [[wgpu::BindGroup; 3]; 4] = jump_vec.try_into().ok().unwrap();

            let mut windup_vec = Vec::with_capacity(4);
            for rgba in &decoded.swing_windup {
                let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                textures.push(tex);
                windup_vec.push(bg);
            }
            let swing_windup_bgs: [wgpu::BindGroup; 4] = windup_vec.try_into().ok().unwrap();

            let mut swing_vec = Vec::with_capacity(4);
            for rgba in &decoded.swing_pose {
                let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                textures.push(tex);
                swing_vec.push(bg);
            }
            let swing_bgs: [wgpu::BindGroup; 4] = swing_vec.try_into().ok().unwrap();

            let mut grab_vec = Vec::with_capacity(4);
            for rgba in &decoded.grab {
                let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                textures.push(tex);
                grab_vec.push(bg);
            }
            let grab_bgs: [wgpu::BindGroup; 4] = grab_vec.try_into().ok().unwrap();

            let mut pull_a_vec = Vec::with_capacity(4);
            for rgba in &decoded.pull_a {
                let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                textures.push(tex);
                pull_a_vec.push(bg);
            }
            let pull_a_bgs: [wgpu::BindGroup; 4] = pull_a_vec.try_into().ok().unwrap();

            let mut pull_b_vec = Vec::with_capacity(4);
            for rgba in &decoded.pull_b {
                let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                textures.push(tex);
                pull_b_vec.push(bg);
            }
            let pull_b_bgs: [wgpu::BindGroup; 4] = pull_b_vec.try_into().ok().unwrap();

            LinkPaletteSetBgs {
                walk_bgs,
                push_bgs,
                shield_passive_bgs,
                shield_walk_bgs,
                jump_bgs,
                swing_windup_bgs,
                swing_bgs,
                grab_bgs,
                pull_a_bgs,
                pull_b_bgs,
                carry_bgs,
            }
        };

        let pal_normal = upload_pal_set(&decoded_normal);
        let pal_flash = upload_pal_set(&decoded_flash);
        let pal_sets = [pal_normal, pal_flash];

        let mut pit_vec = Vec::with_capacity(3);
        for rgba in &decoded_normal.pit_fall {
            let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
            textures.push(tex);
            pit_vec.push(bg);
        }
        let pit_fall_bgs: [wgpu::BindGroup; 3] = pit_vec.try_into().ok().unwrap();

        let mut splash_vec = Vec::with_capacity(2);
        for rgba in &decoded_normal.water_splash {
            let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
            textures.push(tex);
            splash_vec.push(bg);
        }
        let water_splash_bgs: [wgpu::BindGroup; 2] = splash_vec.try_into().ok().unwrap();

        let (gi1_tex, gi1_bg) = self.upload_sprite_tex(device, queue, &decoded_normal.get_item_1hand);
        textures.push(gi1_tex);
        let (gi2_tex, gi2_bg) = self.upload_sprite_tex(device, queue, &decoded_normal.get_item_2hand);
        textures.push(gi2_tex);
        let get_item_bgs = [gi1_bg, gi2_bg];

        let shadow_rgba = build_ground_shadow_16x16();
        let (shadow_tex, shadow_bg) = self.upload_sprite_tex(device, queue, &shadow_rgba);
        textures.push(shadow_tex);

        let mut ripple_vec = Vec::with_capacity(2);
        for frame in 0..2 {
            let rgba = build_wading_ripple_16x16(frame);
            let (tex, bg) = self.upload_sprite_tex(device, queue, &rgba);
            textures.push(tex);
            ripple_vec.push(bg);
        }
        let ripple_bgs: [wgpu::BindGroup; 2] = ripple_vec.try_into().ok().unwrap();

        let mut grass_vec = Vec::with_capacity(2);
        for frame in 0..2 {
            let rgba = build_tall_grass_rustle_16x16(frame);
            let (tex, bg) = self.upload_sprite_tex(device, queue, &rgba);
            textures.push(tex);
            grass_vec.push(bg);
        }
        let grass_bgs: [wgpu::BindGroup; 2] = grass_vec.try_into().ok().unwrap();

        let mut sword_vec = Vec::with_capacity(8);
        for rgba in &decoded_normal.sword_blades {
            let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
            textures.push(tex);
            sword_vec.push(bg);
        }
        let sword_bgs: [wgpu::BindGroup; 8] = sword_vec.try_into().ok().unwrap();

        let fx_decoded = oracle_rom::sprites::ItemEffectSprites::load_from_rom(rom)?;
        let mut upload_fx_seq = |seq: &[oracle_rom::metasprites::DecodedSpriteFrame]| -> Vec<ItemEffectGpuFrame> {
            seq.iter()
                .map(|frame| {
                    let tex = device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("oracle-item-fx-sprite"),
                        size: wgpu::Extent3d {
                            width: frame.width,
                            height: frame.height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba8UnormSrgb,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    });
                    queue.write_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &tex,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        &frame.rgba,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(4 * frame.width),
                            rows_per_image: Some(frame.height),
                        },
                        wgpu::Extent3d {
                            width: frame.width,
                            height: frame.height,
                            depth_or_array_layers: 1,
                        },
                    );
                    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
                    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("oracle-item-fx-bg"),
                        layout: &self.texture_bgl,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.sampler),
                            },
                        ],
                    });
                    textures.push(tex);
                    ItemEffectGpuFrame {
                        bg,
                        width: frame.width as f32,
                        height: frame.height as f32,
                        origin_x: frame.origin_x as f32,
                        origin_y: frame.origin_y as f32,
                    }
                })
                .collect()
        };
        let item_fx = ItemEffectGpuSprites {
            bomb: upload_fx_seq(&fx_decoded.bomb),
            explosion: upload_fx_seq(&fx_decoded.explosion),
            seed_pods: std::array::from_fn(|i| {
                upload_fx_seq(std::slice::from_ref(&fx_decoded.seed_pods[i]))
                    .into_iter()
                    .next()
                    .unwrap()
            }),
            ember_flame: upload_fx_seq(&fx_decoded.ember_flame),
            scent_seed: upload_fx_seq(&fx_decoded.scent_seed),
            gale_wind_palettes: std::array::from_fn(|i| {
                upload_fx_seq(&fx_decoded.gale_wind_palettes[i])
            }),
            mystery_seed: upload_fx_seq(&fx_decoded.mystery_seed),
            pegasus_burst: upload_fx_seq(&fx_decoded.pegasus_burst),
            pegasus_dust: upload_fx_seq(&fx_decoded.pegasus_dust),
        };

        let (body_ubuf, body_ubg) = self.make_quad_ubuf(device);
        let (sword_ubuf, sword_ubg) = self.make_quad_ubuf(device);
        let (fx_ubuf, fx_ubg) = self.make_quad_ubuf(device);
        let (carry_ubuf, carry_ubg) = self.make_quad_ubuf(device);
        let (cave_body_ubuf, cave_body_ubg) = self.make_quad_ubuf(device);
        let (cave_sword_ubuf, cave_sword_ubg) = self.make_quad_ubuf(device);
        let (cave_fx_ubuf, cave_fx_ubg) = self.make_quad_ubuf(device);

        self.link_sprites.insert(
            rom.game_id(),
            LinkGpuSprites {
                _textures: textures,
                pal_sets,
                pit_fall_bgs,
                water_splash_bgs,
                get_item_bgs,
                shadow_bg,
                ripple_bgs,
                grass_bgs,
                sword_bgs,
                item_fx,
                body_ubuf,
                body_ubg,
                sword_ubuf,
                sword_ubg,
                fx_ubuf,
                fx_ubg,
                carry_ubuf,
                carry_ubg,
                cave_body_ubuf,
                cave_body_ubg,
                cave_sword_ubuf,
                cave_sword_ubg,
                cave_fx_ubuf,
                cave_fx_ubg,
            },
        );
        Ok(())
    }

    fn biome_id(biome: BorderBiome) -> u8 {
        match biome {
            BorderBiome::Ocean => 0,
            BorderBiome::Desert => 1,
            BorderBiome::Forest => 2,
            BorderBiome::Mountains | BorderBiome::SkyClouds => 3,
        }
    }

    /// Synthesizes a 160x128 seamless border chunk using **actual ROM tilesets & metatiles**
    /// (including live animated ocean waves and seasonal snow/autumn trees & mountains!).
    fn ensure_border_chunk(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rom: &OracleRom,
        group: u8,
        season: u8,
        biome: BorderBiome,
    ) -> Result<(), RomError> {
        let key = BorderKey {
            game: rom.game_id(),
            group,
            season,
            biome: Self::biome_id(biome),
        };
        if self.border_chunks.contains_key(&key) {
            return Ok(());
        }

        // Sample an actual authentic ROM room + metatile coordinate for each biome!
        let (sample_room, sample_col, sample_row) = match (rom.game_id(), group, biome) {
            (GameId::Seasons, 0, BorderBiome::Ocean) => (0xF0u8, 0usize, 7usize),
            (GameId::Seasons, 0, BorderBiome::Desert) => (0xEFu8, 5usize, 4usize),
            (GameId::Seasons, 0, BorderBiome::Forest) => (0xD0u8, 0usize, 0usize),
            (GameId::Seasons, 0, _) => (0x04u8, 5usize, 0usize),
            (GameId::Ages, 0, BorderBiome::Ocean) => (0xD7u8, 5usize, 7usize),
            (GameId::Ages, 1, BorderBiome::Ocean) => (0xD7u8, 5usize, 7usize),
            (GameId::Ages, _, BorderBiome::Forest) => (0x70u8, 0usize, 0usize),
            (GameId::Ages, _, _) => (0x08u8, 5usize, 0usize),
            (_, _, _) => (0x00u8, 0usize, 0usize),
        };

        let raw_ts = load_room_tileset_id(rom, group, sample_room)?;
        let ts_key = (rom.game_id(), raw_ts, season);
        let base_ts = if let Some(cached) = self.tileset_cache.get(&ts_key) {
            cached.clone()
        } else {
            let loaded = load_tileset(rom, raw_ts, season)?;
            self.tileset_cache.insert(ts_key, loaded.clone());
            loaded
        };
        let src_layout = load_room_layout(rom, base_ts.header.layout_group, sample_room)?;
        let fill_mt = src_layout.get(
            sample_col.min(src_layout.width.saturating_sub(1)),
            sample_row.min(src_layout.height.saturating_sub(1)),
        );

        let layout = RoomLayout {
            width: 10,
            height: 8,
            tiles: vec![fill_mt; 80],
        };
        let (width_px, height_px, rgba) = render_room_rgba(&base_ts, &layout);

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("oracle-rom-border-chunk-tex"),
            size: wgpu::Extent3d {
                width: width_px,
                height: height_px,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width_px * 4),
                rows_per_image: Some(height_px),
            },
            wgpu::Extent3d {
                width: width_px,
                height: height_px,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let tex_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oracle-rom-border-tex-bg"),
            layout: &self.texture_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let anim_state = base_ts
            .animations
            .iter()
            .map(|ch| ChannelPlayback {
                frame_idx: 0,
                countdown: ch.frames.first().map_or(1, |f| f.duration.max(1)),
            })
            .collect();

        self.border_chunks.insert(
            key,
            BorderTileChunk {
                tileset: base_ts,
                layout,
                texture,
                tex_bind_group,
                anim_state,
            },
        );
        Ok(())
    }

    pub fn ensure_chunk(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rom: &OracleRom,
        group: u8,
        season: u8,
        room_id: u8,
    ) -> Result<(), RomError> {
        let key = ChunkKey {
            game: rom.game_id(),
            group,
            season,
            room_id,
        };
        if self.chunks.contains_key(&key) {
            return Ok(());
        }

        let raw_ts = load_room_tileset_id(rom, group, room_id)?;
        let ts_key = (rom.game_id(), raw_ts, season);
        let base_ts = if let Some(cached) = self.tileset_cache.get(&ts_key) {
            cached.clone()
        } else {
            let loaded = load_tileset(rom, raw_ts, season)?;
            self.tileset_cache.insert(ts_key, loaded.clone());
            loaded
        };

        let layout = load_room_layout(rom, base_ts.header.layout_group, room_id)?;
        let warps = load_room_warps(rom, group, room_id).unwrap_or_default();
        let (width_px, height_px, rgba) = render_room_rgba(&base_ts, &layout);

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("oracle-room-chunk-tex"),
            size: wgpu::Extent3d {
                width: width_px,
                height: height_px,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width_px * 4),
                rows_per_image: Some(height_px),
            },
            wgpu::Extent3d {
                width: width_px,
                height: height_px,
                depth_or_array_layers: 1,
            },
        );

        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let tex_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oracle-room-tex-bg"),
            layout: &self.texture_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        let (uniform_buffer, uniform_bind_group) = self.make_quad_ubuf(device);

        let anim_state = base_ts
            .animations
            .iter()
            .map(|ch| ChannelPlayback {
                frame_idx: 0,
                countdown: ch.frames.first().map_or(1, |f| f.duration.max(1)),
            })
            .collect();

        self.chunks.insert(
            key,
            GpuRoomChunk {
                tileset: base_ts,
                layout,
                warps,
                width_px,
                height_px,
                texture,
                tex_bind_group,
                uniform_buffer,
                uniform_bind_group,
                anim_state,
            },
        );

        Ok(())
    }

    /// Synthesizes and uploads the toggleable F1 Interactive Mechanics Debug Sandbox room using
    /// real ROM tilesets and metatiles for `rom` (`Seasons` or `Ages`), returning `(group, room_id)`.
    pub fn load_debug_sandbox_room(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rom: &OracleRom,
        season: u8,
        kind: DebugSandboxKind,
    ) -> Result<(u8, u8), RomError> {
        let (group, sample_room, use_season) = match (rom.game_id(), kind) {
            (GameId::Seasons, DebugSandboxKind::Overworld) => (0u8, 0xE8u8, season),
            (GameId::Ages, DebugSandboxKind::Overworld) => (0u8, 0x77u8, 0u8),
            (GameId::Seasons, DebugSandboxKind::Dungeon) => (4u8, 0x0Eu8, 0u8),
            (GameId::Ages, DebugSandboxKind::Dungeon) => (4u8, 0x1Au8, 0u8),
        };
        let raw_ts = load_room_tileset_id(rom, group, sample_room)?;
        let ts_key = (rom.game_id(), raw_ts, use_season);
        let base_ts = if let Some(cached) = self.tileset_cache.get(&ts_key) {
            cached.clone()
        } else {
            let loaded = load_tileset(rom, raw_ts, use_season)?;
            self.tileset_cache.insert(ts_key, loaded.clone());
            loaded
        };
        let mut upload_sandbox_chunk = |room_id: u8, layout: RoomLayout| {
            let (width_px, height_px, rgba) = render_room_rgba(&base_ts, &layout);
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("oracle-debug-sandbox-tex"),
                size: wgpu::Extent3d {
                    width: width_px,
                    height: height_px,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width_px * 4),
                    rows_per_image: Some(height_px),
                },
                wgpu::Extent3d {
                    width: width_px,
                    height: height_px,
                    depth_or_array_layers: 1,
                },
            );
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let tex_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("oracle-debug-sandbox-tex-bg"),
                layout: &self.texture_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            let (uniform_buffer, uniform_bind_group) = self.make_quad_ubuf(device);
            let anim_state = base_ts
                .animations
                .iter()
                .map(|ch| ChannelPlayback {
                    frame_idx: 0,
                    countdown: ch.frames.first().map_or(1, |f| f.duration.max(1)),
                })
                .collect();

            let key = ChunkKey {
                game: rom.game_id(),
                group,
                season: use_season,
                room_id,
            };
            self.chunks.insert(
                key,
                GpuRoomChunk {
                    tileset: base_ts.clone(),
                    layout,
                    warps: Vec::new(),
                    width_px,
                    height_px,
                    texture,
                    tex_bind_group,
                    uniform_buffer,
                    uniform_bind_group,
                    anim_state,
                },
            );
        };

        let layout = build_debug_sandbox_layout(rom.game_id(), kind);
        upload_sandbox_chunk(DEBUG_SANDBOX_ROOM_ID, layout);
        if kind == DebugSandboxKind::Overworld {
            let east_layout = build_overworld_sandbox_east_layout(rom.game_id());
            upload_sandbox_chunk(DEBUG_SANDBOX_ROOM_ID_EAST, east_layout);
        }
        Ok((group, DEBUG_SANDBOX_ROOM_ID))
    }

    pub fn tick_visible_animations(
        &mut self,
        queue: &wgpu::Queue,
        rom: &OracleRom,
        group: u8,
        season: u8,
        visible_rooms: &[RoomCoord],
        ticks: u32,
    ) {
        if ticks == 0 {
            return;
        }
        for coord in visible_rooms {
            let key = ChunkKey {
                game: rom.game_id(),
                group,
                season,
                room_id: coord.to_room_index(),
            };
            let Some(chunk) = self.chunks.get_mut(&key) else {
                continue;
            };
            tick_chunk_anim(queue, rom, &mut chunk.tileset, &chunk.layout, &chunk.texture, &mut chunk.anim_state, ticks);
        }

        // Also animate real ROM border ocean wave chunks!
        for biome in [
            BorderBiome::Ocean,
            BorderBiome::Desert,
            BorderBiome::Forest,
            BorderBiome::Mountains,
        ] {
            let bkey = BorderKey {
                game: rom.game_id(),
                group,
                season,
                biome: Self::biome_id(biome),
            };
            if let Some(bc) = self.border_chunks.get_mut(&bkey) {
                tick_chunk_anim(queue, rom, &mut bc.tileset, &bc.layout, &bc.texture, &mut bc.anim_state, ticks);
            }
        }
    }

    /// Streams visible playable rooms + real ROM border-extension chunks + live ROM entity
    /// metasprites (enemies, projectiles, pickups, leaves, interactions) + Link & Wooden Sword
    /// directly into `target_view`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_world_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        rom: &OracleRom,
        group: u8,
        season: u8,
        camera: &WidescreenCamera,
        viewport_w: u32,
        viewport_h: u32,
        animate_ticks: u32,
        expand_borders: bool,
        link_draw: Option<LinkDrawInfo>,
        entities: &[EntityDrawInfo],
        sliding_blocks: &[SlidingBlockDrawInfo],
    ) -> FrameStats {
        let region = region_for_group(rom.game_id(), group, season);
        let (room_w, room_h) = region.room_pixel_size();
        let view_rect = camera.visible_world_rect(viewport_w, viewport_h);

        let min_col = (view_rect.min_x.floor() as i32).div_euclid(room_w);
        let max_col = (view_rect.max_x.ceil() as i32 - 1).div_euclid(room_w);
        let min_row = (view_rect.min_y.floor() as i32).div_euclid(room_h);
        let max_row = (view_rect.max_y.ceil() as i32 - 1).div_euclid(room_h);

        let mut playable_visible = Vec::new();
        let mut border_slots: Vec<(i32, i32, BorderBiome)> = Vec::new();

        for row in min_row..=max_row {
            for col in min_col..=max_col {
                let is_placeholder = region.is_placeholder_room(col, row);
                if (0..16).contains(&col) && (0..16).contains(&row) && (!is_placeholder || !expand_borders || !region.is_outdoor_overworld()) {
                    playable_visible.push(RoomCoord::new(col as u8, row as u8));
                } else if expand_borders && region.is_outdoor_overworld() {
                    let biome = border_biome_for(region, col, row);
                    border_slots.push((col, row, biome));
                }
            }
        }

        for coord in &playable_visible {
            let _ = self.ensure_chunk(device, queue, rom, group, season, coord.to_room_index());
        }
        for &(_, _, biome) in &border_slots {
            let _ = self.ensure_border_chunk(device, queue, rom, group, season, biome);
        }
        while self.border_quad_pool.len() < border_slots.len() {
            let pair = self.make_quad_ubuf(device);
            self.border_quad_pool.push(pair);
        }
        if link_draw.is_some() {
            let _ = self.ensure_link_sprites(device, queue, rom);
        }

        if animate_ticks > 0 {
            self.tick_visible_animations(queue, rom, group, season, &playable_visible, animate_ticks);
        }

        let cam_size = [
            (view_rect.max_x - view_rect.min_x).max(1.0),
            (view_rect.max_y - view_rect.min_y).max(1.0),
        ];

        for (idx, &(col, row, _)) in border_slots.iter().enumerate() {
            let uniforms = QuadUniforms {
                cam_min: [view_rect.min_x, view_rect.min_y],
                cam_size,
                room_origin: [(col * room_w) as f32, (row * room_h) as f32],
                room_size: [room_w as f32, room_h as f32],
                tint: [1.0, 1.0, 1.0, 1.0],
            };
            queue.write_buffer(&self.border_quad_pool[idx].0, 0, bytemuck::bytes_of(&uniforms));
        }

        for coord in &playable_visible {
            let key = ChunkKey {
                game: rom.game_id(),
                group,
                season,
                room_id: coord.to_room_index(),
            };
            if let Some(chunk) = self.chunks.get(&key) {
                let uniforms = QuadUniforms {
                    cam_min: [view_rect.min_x, view_rect.min_y],
                    cam_size,
                    room_origin: [
                        (i32::from(coord.col) * room_w) as f32,
                        (i32::from(coord.row) * room_h) as f32,
                    ],
                    room_size: [chunk.width_px as f32, chunk.height_px as f32],
                    tint: [1.0, 1.0, 1.0, 1.0],
                };
                queue.write_buffer(&chunk.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
            }
        }

        let sword_vis = link_draw
            .and_then(|ld| LinkSprites::sword_swing_visual(ld.facing, ld.sword_timer));

        // Pre-resolve and Y-sort visible ROM entity metasprites so overlapping enemies, pickups,
        // projectiles, and cut-bush leaves render cleanly in true widescreen.
        let mut draw_list: Vec<EntityDrawInfo> = entities
            .iter()
            .copied()
            .filter(|e| {
                !e.blink_hidden
                    && e.x >= view_rect.min_x - 24.0
                    && e.x <= view_rect.max_x + 24.0
                    && e.y >= view_rect.min_y - 24.0
                    && e.y <= view_rect.max_y + 24.0
            })
            .collect();
        draw_list.sort_by(|a, b| a.y.total_cmp(&b.y));

        let mut ready_entities: Vec<(oracle_rom::metasprites::SpriteLookupKey, bool, usize)> =
            Vec::new();
        struct ReadyItemFx {
            quad_idx: usize,
            rom_id: u8,
            subid: u8,
            state: u8,
            timer: u16,
            tile_key: Option<(GameId, u8, u8)>,
        }
        let mut ready_item_fx: Vec<ReadyItemFx> = Vec::new();
        let mut item_shadow_quads: Vec<usize> = Vec::new();
        let active_ts_raw = self
            .chunks
            .values()
            .find(|c| c.tileset.header.raw_id != 0 || !self.chunks.is_empty())
            .map(|c| (c.tileset.header.raw_id, &c.tileset));
        for ent in &draw_list {
            if matches!(
                ent.kind,
                oracle_sim::EntityKind::Projectile | oracle_sim::EntityKind::Particle
            ) && (0xE0..=0xE7).contains(&ent.rom_id)
            {
                if matches!(ent.rom_id, 0xE0 | 0xE2) && ent.z > 0.5 {
                    let s_quad_idx =
                        ready_entities.len() + ready_item_fx.len() + item_shadow_quads.len();
                    if s_quad_idx >= self.entity_quad_pool.len() {
                        let pair = self.make_quad_ubuf(device);
                        self.entity_quad_pool.push(pair);
                    }
                    let shadow_u = QuadUniforms {
                        cam_min: [view_rect.min_x, view_rect.min_y],
                        cam_size,
                        room_origin: [ent.x - 8.0, ent.y - 8.0],
                        room_size: [16.0, 16.0],
                        tint: [1.0, 1.0, 1.0, 1.0],
                    };
                    queue.write_buffer(
                        &self.entity_quad_pool[s_quad_idx].0,
                        0,
                        bytemuck::bytes_of(&shadow_u),
                    );
                    item_shadow_quads.push(s_quad_idx);
                }

                let (sw, sh, ox, oy) = if ent.rom_id == 0xE2 {
                    (16.0f32, 16.0f32, 8.0f32, 8.0f32)
                } else if let Some(link_gpu) = self.link_sprites.get(&rom.game_id()) {
                    if let Some(f) = select_item_fx_frame(
                        &link_gpu.item_fx,
                        ent.rom_id,
                        ent.subid,
                        ent.state,
                        ent.timer,
                    ) {
                        (f.width, f.height, f.origin_x, f.origin_y)
                    } else {
                        (16.0, 16.0, 8.0, 8.0)
                    }
                } else {
                    (16.0, 16.0, 8.0, 8.0)
                };
                let tile_key = if ent.rom_id == 0xE2 {
                    if let Some((ts_raw, ts)) = active_ts_raw {
                        let skey = (rom.game_id(), ts_raw, ent.var03);
                        if !self.carried_tile_cache.contains_key(&skey) {
                            let rgba = render_metatile_obj_rgba(ts, ent.var03);
                            let pair = self.upload_sprite_tex(device, queue, &rgba);
                            self.carried_tile_cache.insert(skey, pair);
                        }
                        Some(skey)
                    } else {
                        None
                    }
                } else {
                    None
                };
                let quad_idx =
                    ready_entities.len() + ready_item_fx.len() + item_shadow_quads.len();
                if quad_idx >= self.entity_quad_pool.len() {
                    let pair = self.make_quad_ubuf(device);
                    self.entity_quad_pool.push(pair);
                }
                let uniforms = QuadUniforms {
                    cam_min: [view_rect.min_x, view_rect.min_y],
                    cam_size,
                    room_origin: [ent.x - ox, ent.y - ent.z - oy],
                    room_size: [sw, sh],
                    tint: [1.0, 1.0, 1.0, 1.0],
                };
                queue.write_buffer(
                    &self.entity_quad_pool[quad_idx].0,
                    0,
                    bytemuck::bytes_of(&uniforms),
                );
                ready_item_fx.push(ReadyItemFx {
                    quad_idx,
                    rom_id: ent.rom_id,
                    subid: ent.subid,
                    state: ent.state,
                    timer: ent.timer,
                    tile_key,
                });
                continue;
            }
            let Some(key) = ent.sprite_key(rom.game_id()) else {
                continue;
            };
            let is_flash = ent.is_hit_flashing();
            let Some((ox, oy, sw, sh)) = self
                .entity_sprites
                .get_or_load(
                    device,
                    queue,
                    &self.texture_bgl,
                    &self.sampler,
                    rom,
                    ent,
                )
                .map(|s| (s.origin_x, s.origin_y, s.width, s.height))
            else {
                continue;
            };
            let quad_idx = ready_entities.len() + ready_item_fx.len() + item_shadow_quads.len();
            if quad_idx >= self.entity_quad_pool.len() {
                let pair = self.make_quad_ubuf(device);
                self.entity_quad_pool.push(pair);
            }
            let uniforms = QuadUniforms {
                cam_min: [view_rect.min_x, view_rect.min_y],
                cam_size,
                room_origin: [ent.x - ox as f32, ent.y - ent.z - oy as f32],
                room_size: [sw as f32, sh as f32],
                tint: ent.flash_tint(),
            };
            queue.write_buffer(
                &self.entity_quad_pool[quad_idx].0,
                0,
                bytemuck::bytes_of(&uniforms),
            );
            ready_entities.push((key, is_flash, quad_idx));
        }

        // Prepare any actively sliding 16x16 pushable blocks using the exact room tileset's metatile.
        let mut ready_sliding: Vec<((GameId, u8, u8), usize)> = Vec::new();
        for blk in sliding_blocks {
            let ckey = ChunkKey {
                game: rom.game_id(),
                group,
                season,
                room_id: blk.room_id,
            };
            let Some(chunk) = self.chunks.get(&ckey) else {
                continue;
            };
            let ts_raw = chunk.tileset.header.raw_id;
            let skey = (rom.game_id(), ts_raw, blk.tile_id);
            if !self.sliding_tile_cache.contains_key(&skey) {
                let single = RoomLayout {
                    width: 1,
                    height: 1,
                    tiles: vec![blk.tile_id],
                };
                let (_, _, rgba) = render_room_rgba(&chunk.tileset, &single);
                if let Ok(arr) = <[u8; 16 * 16 * 4]>::try_from(rgba.as_slice()) {
                    let pair = self.upload_sprite_tex(device, queue, &arr);
                    self.sliding_tile_cache.insert(skey, pair);
                }
            }
            let qidx = ready_sliding.len();
            if qidx >= self.sliding_quad_pool.len() {
                let pair = self.make_quad_ubuf(device);
                self.sliding_quad_pool.push(pair);
            }
            let uniforms = QuadUniforms {
                cam_min: [view_rect.min_x, view_rect.min_y],
                cam_size,
                room_origin: [blk.x, blk.y],
                room_size: [16.0, 16.0],
                tint: [1.0, 1.0, 1.0, 1.0],
            };
            queue.write_buffer(
                &self.sliding_quad_pool[qidx].0,
                0,
                bytemuck::bytes_of(&uniforms),
            );
            ready_sliding.push((skey, qidx));
        }

        let mut carried_tile_skey: Option<(GameId, u8, u8)> = None;
        if let Some(ld) = link_draw {
            if let Some(tid) = ld.carrying_tile {
                if let Some(chunk) = self.chunks.values().next() {
                    let ts_raw = chunk.tileset.header.raw_id;
                    let skey = (rom.game_id(), ts_raw, tid);
                    if !self.carried_tile_cache.contains_key(&skey) {
                        let rgba = render_metatile_obj_rgba(&chunk.tileset, tid);
                        let pair = self.upload_sprite_tex(device, queue, &rgba);
                        self.carried_tile_cache.insert(skey, pair);
                    }
                    carried_tile_skey = Some(skey);
                }
            }
        }

        if let (Some(ld), Some(link_gpu)) = (link_draw, self.link_sprites.get(&rom.game_id())) {
            let (body_u, _) = compute_link_body_quad(
                ld,
                sword_vis.map(|v| (v.body_dx, v.body_dy)),
                [view_rect.min_x, view_rect.min_y],
                cam_size,
            );
            queue.write_buffer(&link_gpu.body_ubuf, 0, bytemuck::bytes_of(&body_u));

            if ld.carrying_bomb || ld.carrying_tile.is_some() {
                let (fdx, fdy) = match ld.facing {
                    Facing::Up => (0.0f32, -10.0f32),
                    Facing::Right => (10.0, 0.0),
                    Facing::Down => (0.0, 10.0),
                    Facing::Left => (-10.0, 0.0),
                };
                let t = if ld.lift_timer > 0 {
                    (11.0 - f32::from(ld.lift_timer.min(11))) / 11.0
                } else {
                    1.0
                };
                let ox = fdx * (1.0 - t);
                let oy = fdy * (1.0 - t) - 14.0 * t;
                let (cw, ch) = if ld.carrying_bomb {
                    let bidx = usize::from(ld.carrying_bomb_flash)
                        .min(link_gpu.item_fx.bomb.len().saturating_sub(1));
                    link_gpu
                        .item_fx
                        .bomb
                        .get(bidx)
                        .map_or((8.0, 16.0), |f| (f.width, f.height))
                } else {
                    (16.0, 16.0)
                };
                let carry_u = QuadUniforms {
                    cam_min: [view_rect.min_x, view_rect.min_y],
                    cam_size,
                    room_origin: [ld.x + ox - cw * 0.5, ld.y - ld.z + oy - ch * 0.5],
                    room_size: [cw, ch],
                    tint: [1.0, 1.0, 1.0, 1.0],
                };
                queue.write_buffer(&link_gpu.carry_ubuf, 0, bytemuck::bytes_of(&carry_u));
            }

            if let Some(sv) = sword_vis {
                let sword_u = QuadUniforms {
                    cam_min: [view_rect.min_x, view_rect.min_y],
                    cam_size,
                    room_origin: [ld.x + sv.sword_dx - 8.0, ld.y - ld.z + sv.sword_dy - 8.0],
                    room_size: [16.0, 16.0],
                    tint: [1.0, 1.0, 1.0, 1.0],
                };
                queue.write_buffer(&link_gpu.sword_ubuf, 0, bytemuck::bytes_of(&sword_u));
            }
            if ld.z > 0.5 || ld.wading || ld.in_tall_grass {
                let fx_u = QuadUniforms {
                    cam_min: [view_rect.min_x, view_rect.min_y],
                    cam_size,
                    room_origin: [ld.x - 8.0, ld.y - 8.0],
                    room_size: [16.0, 16.0],
                    tint: [1.0, 1.0, 1.0, 1.0],
                };
                queue.write_buffer(&link_gpu.fx_ubuf, 0, bytemuck::bytes_of(&fx_u));
            }
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("oracle-world-rooms-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.02,
                            g: 0.03,
                            b: 0.05,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });

            pass.set_pipeline(&self.opaque_pipeline);

            // 1. Draw real ROM border-extension chunks first
            for (idx, &(_, _, biome)) in border_slots.iter().enumerate() {
                let bkey = BorderKey {
                    game: rom.game_id(),
                    group,
                    season,
                    biome: Self::biome_id(biome),
                };
                if let Some(bc) = self.border_chunks.get(&bkey) {
                    pass.set_bind_group(0, &self.border_quad_pool[idx].1, &[]);
                    pass.set_bind_group(1, &bc.tex_bind_group, &[]);
                    pass.draw(0..6, 0..1);
                }
            }

            // 2. Draw playable ROM room chunks
            for coord in &playable_visible {
                let key = ChunkKey {
                    game: rom.game_id(),
                    group,
                    season,
                    room_id: coord.to_room_index(),
                };
                if let Some(chunk) = self.chunks.get(&key) {
                    pass.set_bind_group(0, &chunk.uniform_bind_group, &[]);
                    pass.set_bind_group(1, &chunk.tex_bind_group, &[]);
                    pass.draw(0..6, 0..1);
                }
            }

            // 2b. Draw smoothly sliding 16x16 pushable blocks above room floor
            for &(skey, qidx) in &ready_sliding {
                if let Some((_, bg)) = self.sliding_tile_cache.get(&skey) {
                    pass.set_bind_group(0, &self.sliding_quad_pool[qidx].1, &[]);
                    pass.set_bind_group(1, bg, &[]);
                    pass.draw(0..6, 0..1);
                }
            }

            // 3. Draw live streamed ROM entity metasprites (enemies, projectiles, pickups, leaves)
            if !ready_entities.is_empty() {
                pass.set_pipeline(&self.alpha_pipeline);
                for &(key, is_flash, quad_idx) in &ready_entities {
                    if let Some(sprite) = self.entity_sprites.get_cached_flash(&key, is_flash) {
                        pass.set_bind_group(0, &self.entity_quad_pool[quad_idx].1, &[]);
                        pass.set_bind_group(1, &sprite.tex_bind_group, &[]);
                        pass.draw(0..6, 0..1);
                    }
                }
            }

            // 3b. Draw Track C1 item entities (Bombs, Explosions, Thrown tiles, Seed effects) & shadows
            if !ready_item_fx.is_empty() || !item_shadow_quads.is_empty() {
                if let Some(link_gpu) = self.link_sprites.get(&rom.game_id()) {
                    pass.set_pipeline(&self.alpha_pipeline);
                    for &s_quad_idx in &item_shadow_quads {
                        pass.set_bind_group(0, &self.entity_quad_pool[s_quad_idx].1, &[]);
                        pass.set_bind_group(1, &link_gpu.shadow_bg, &[]);
                        pass.draw(0..6, 0..1);
                    }
                    for fx in &ready_item_fx {
                        let quad_idx = fx.quad_idx;
                        let rom_id = fx.rom_id;
                        let subid = fx.subid;
                        let state = fx.state;
                        let timer = fx.timer;
                        let tile_key = fx.tile_key;
                        let bg_opt = if rom_id == 0xE2 {
                            tile_key.and_then(|sk| self.carried_tile_cache.get(&sk).map(|(_, b)| b))
                        } else if rom_id == 0xE4 && state == 1 && timer <= 60 && (timer & 2) != 0 {
                            None
                        } else {
                            select_item_fx_frame(&link_gpu.item_fx, rom_id, subid, state, timer)
                                .map(|f| &f.bg)
                        };
                        if let Some(bg) = bg_opt {
                            pass.set_bind_group(0, &self.entity_quad_pool[quad_idx].1, &[]);
                            pass.set_bind_group(1, bg, &[]);
                            pass.draw(0..6, 0..1);
                        }
                    }
                }
            }

            // 4. Draw Link + Ground Shadow / Wading Ripples + Wooden Sword sprite
            if let (Some(ld), Some(link_gpu)) = (link_draw, self.link_sprites.get(&rom.game_id())) {
                pass.set_pipeline(&self.alpha_pipeline);
                let body_tex_bg = select_link_body_bg(ld, sword_vis, link_gpu);

                if ld.z > 0.5 {
                    pass.set_bind_group(0, &link_gpu.fx_ubg, &[]);
                    pass.set_bind_group(1, &link_gpu.shadow_bg, &[]);
                    pass.draw(0..6, 0..1);
                }

                let sword_behind = sword_vis.is_some_and(|sv| sv.sword_behind);
                if sword_behind {
                    if let Some(sv) = sword_vis {
                        pass.set_bind_group(0, &link_gpu.sword_ubg, &[]);
                        pass.set_bind_group(1, &link_gpu.sword_bgs[sv.blade_idx], &[]);
                        pass.draw(0..6, 0..1);
                    }
                }

                pass.set_bind_group(0, &link_gpu.body_ubg, &[]);
                pass.set_bind_group(1, body_tex_bg, &[]);
                pass.draw(0..6, 0..1);

                if ld.carrying_bomb {
                    let bidx = usize::from(ld.carrying_bomb_flash)
                        .min(link_gpu.item_fx.bomb.len().saturating_sub(1));
                    if let Some(frame) = link_gpu.item_fx.bomb.get(bidx) {
                        pass.set_bind_group(0, &link_gpu.carry_ubg, &[]);
                        pass.set_bind_group(1, &frame.bg, &[]);
                        pass.draw(0..6, 0..1);
                    }
                } else if let Some(skey) = carried_tile_skey {
                    if let Some((_, bg)) = self.carried_tile_cache.get(&skey) {
                        pass.set_bind_group(0, &link_gpu.carry_ubg, &[]);
                        pass.set_bind_group(1, bg, &[]);
                        pass.draw(0..6, 0..1);
                    }
                }

                if (ld.wading || ld.in_tall_grass)
                    && ld.z <= 0.5
                    && ld.pit_fall_frame.is_none()
                    && ld.drown_splash_frame.is_none()
                {
                    let fx_tex = if ld.wading {
                        &link_gpu.ripple_bgs[ld.walk_step & 1]
                    } else {
                        &link_gpu.grass_bgs[ld.walk_step & 1]
                    };
                    pass.set_bind_group(0, &link_gpu.fx_ubg, &[]);
                    pass.set_bind_group(1, fx_tex, &[]);
                    pass.draw(0..6, 0..1);
                }

                if !sword_behind {
                    if let Some(sv) = sword_vis {
                        pass.set_bind_group(0, &link_gpu.sword_ubg, &[]);
                        pass.set_bind_group(1, &link_gpu.sword_bgs[sv.blade_idx], &[]);
                        pass.draw(0..6, 0..1);
                    }
                }
            }
        }

        FrameStats {
            active_rooms: playable_visible.len(),
            cached_chunks: self.chunks.len(),
            drawn_entities: ready_entities.len(),
            cached_entity_sprites: self.entity_sprites.len(),
        }
    }

    /// Renders a single cave/house interior room + live interior ROM NPCs/objects + Link +
    /// Wooden Sword inside a framed picture-in-picture sub-viewport (`box_px = [x, y, w, h]` in
    /// physical pixels).
    #[allow(clippy::too_many_arguments)]
    pub fn render_framed_cave_overlay(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        rom: &OracleRom,
        group: u8,
        room_id: u8,
        box_px: [f32; 4],
        link_local: LinkDrawInfo,
        entities: &[EntityDrawInfo],
        animate_ticks: u32,
    ) {
        let _ = self.ensure_chunk(device, queue, rom, group, 0, room_id);
        let _ = self.ensure_link_sprites(device, queue, rom);
        let coord = RoomCoord::from_room_index(room_id);
        if animate_ticks > 0 {
            self.tick_visible_animations(queue, rom, group, 0, &[coord], animate_ticks);
        }

        let key = ChunkKey {
            game: rom.game_id(),
            group,
            season: 0,
            room_id,
        };
        let (rw, rh) = match self.chunks.get(&key) {
            Some(chunk) => {
                let rw = chunk.width_px as f32;
                let rh = chunk.height_px as f32;
                let room_u = QuadUniforms {
                    cam_min: [0.0, 0.0],
                    cam_size: [rw, rh],
                    room_origin: [0.0, 0.0],
                    room_size: [rw, rh],
                    tint: [1.0, 1.0, 1.0, 1.0],
                };
                queue.write_buffer(&chunk.uniform_buffer, 0, bytemuck::bytes_of(&room_u));
                (rw, rh)
            }
            None => return,
        };

        // Pre-resolve & Y-sort interior ROM entities (shopkeepers, NPCs, props, enemies, pickups)
        // using dedicated `cave_entity_quad_pool` buffers so we never overwrite Pass 1 uniforms.
        let mut draw_list: Vec<EntityDrawInfo> = entities
            .iter()
            .copied()
            .filter(|e| {
                !e.blink_hidden
                    && e.x >= -24.0
                    && e.x <= rw + 24.0
                    && e.y >= -24.0
                    && e.y <= rh + 24.0
            })
            .collect();
        draw_list.sort_by(|a, b| a.y.total_cmp(&b.y));

        let mut ready_cave_entities: Vec<(oracle_rom::metasprites::SpriteLookupKey, bool, usize)> =
            Vec::new();
        for ent in &draw_list {
            let Some(skey) = ent.sprite_key(rom.game_id()) else {
                continue;
            };
            let is_flash = ent.is_hit_flashing();
            let Some((ox, oy, sw, sh)) = self
                .entity_sprites
                .get_or_load(
                    device,
                    queue,
                    &self.texture_bgl,
                    &self.sampler,
                    rom,
                    ent,
                )
                .map(|s| (s.origin_x, s.origin_y, s.width, s.height))
            else {
                continue;
            };
            let quad_idx = ready_cave_entities.len();
            if quad_idx >= self.cave_entity_quad_pool.len() {
                let pair = self.make_quad_ubuf(device);
                self.cave_entity_quad_pool.push(pair);
            }
            let uniforms = QuadUniforms {
                cam_min: [0.0, 0.0],
                cam_size: [rw, rh],
                room_origin: [ent.x - ox as f32, ent.y - ent.z - oy as f32],
                room_size: [sw as f32, sh as f32],
                tint: ent.flash_tint(),
            };
            queue.write_buffer(
                &self.cave_entity_quad_pool[quad_idx].0,
                0,
                bytemuck::bytes_of(&uniforms),
            );
            ready_cave_entities.push((skey, is_flash, quad_idx));
        }

        let sword_vis = LinkSprites::sword_swing_visual(link_local.facing, link_local.sword_timer);

        if let Some(link_gpu) = self.link_sprites.get(&rom.game_id()) {
            let (body_u, _) = compute_link_body_quad(
                link_local,
                sword_vis.map(|v| (v.body_dx, v.body_dy)),
                [0.0, 0.0],
                [rw, rh],
            );
            queue.write_buffer(&link_gpu.cave_body_ubuf, 0, bytemuck::bytes_of(&body_u));
            if let Some(sv) = sword_vis {
                let sword_u = QuadUniforms {
                    cam_min: [0.0, 0.0],
                    cam_size: [rw, rh],
                    room_origin: [
                        link_local.x + sv.sword_dx - 8.0,
                        link_local.y - link_local.z + sv.sword_dy - 8.0,
                    ],
                    room_size: [16.0, 16.0],
                    tint: [1.0, 1.0, 1.0, 1.0],
                };
                queue.write_buffer(&link_gpu.cave_sword_ubuf, 0, bytemuck::bytes_of(&sword_u));
            }
            if link_local.z > 0.5 || link_local.wading || link_local.in_tall_grass {
                let fx_u = QuadUniforms {
                    cam_min: [0.0, 0.0],
                    cam_size: [rw, rh],
                    room_origin: [link_local.x - 8.0, link_local.y - 8.0],
                    room_size: [16.0, 16.0],
                    tint: [1.0, 1.0, 1.0, 1.0],
                };
                queue.write_buffer(&link_gpu.cave_fx_ubuf, 0, bytemuck::bytes_of(&fx_u));
            }
        }

        let Some(chunk) = self.chunks.get(&key) else {
            return;
        };

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oracle-framed-cave-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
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
        pass.set_viewport(
            box_px[0],
            box_px[1],
            box_px[2].max(1.0),
            box_px[3].max(1.0),
            0.0,
            1.0,
        );
        pass.set_pipeline(&self.opaque_pipeline);
        pass.set_bind_group(0, &chunk.uniform_bind_group, &[]);
        pass.set_bind_group(1, &chunk.tex_bind_group, &[]);
        pass.draw(0..6, 0..1);

        if !ready_cave_entities.is_empty() {
            pass.set_pipeline(&self.alpha_pipeline);
            for &(skey, is_flash, quad_idx) in &ready_cave_entities {
                if let Some(sprite) = self.entity_sprites.get_cached_flash(&skey, is_flash) {
                    pass.set_bind_group(0, &self.cave_entity_quad_pool[quad_idx].1, &[]);
                    pass.set_bind_group(1, &sprite.tex_bind_group, &[]);
                    pass.draw(0..6, 0..1);
                }
            }
        }

        if let Some(link_gpu) = self.link_sprites.get(&rom.game_id()) {
            pass.set_pipeline(&self.alpha_pipeline);
            let body_bg = select_link_body_bg(link_local, sword_vis, link_gpu);
            if link_local.z > 0.5 {
                pass.set_bind_group(0, &link_gpu.cave_fx_ubg, &[]);
                pass.set_bind_group(1, &link_gpu.shadow_bg, &[]);
                pass.draw(0..6, 0..1);
            }
            let sword_behind = sword_vis.is_some_and(|sv| sv.sword_behind);
            if sword_behind {
                if let Some(sv) = sword_vis {
                    pass.set_bind_group(0, &link_gpu.cave_sword_ubg, &[]);
                    pass.set_bind_group(1, &link_gpu.sword_bgs[sv.blade_idx], &[]);
                    pass.draw(0..6, 0..1);
                }
            }
            pass.set_bind_group(0, &link_gpu.cave_body_ubg, &[]);
            pass.set_bind_group(1, body_bg, &[]);
            pass.draw(0..6, 0..1);

            if (link_local.wading || link_local.in_tall_grass)
                && link_local.z <= 0.5
                && link_local.pit_fall_frame.is_none()
                && link_local.drown_splash_frame.is_none()
            {
                let fx_tex = if link_local.wading {
                    &link_gpu.ripple_bgs[link_local.walk_step & 1]
                } else {
                    &link_gpu.grass_bgs[link_local.walk_step & 1]
                };
                pass.set_bind_group(0, &link_gpu.cave_fx_ubg, &[]);
                pass.set_bind_group(1, fx_tex, &[]);
                pass.draw(0..6, 0..1);
            }

            if !sword_behind {
                if let Some(sv) = sword_vis {
                    pass.set_bind_group(0, &link_gpu.cave_sword_ubg, &[]);
                    pass.set_bind_group(1, &link_gpu.sword_bgs[sv.blade_idx], &[]);
                    pass.draw(0..6, 0..1);
                }
            }
        }
    }
}

fn select_link_body_bg(
    ld: LinkDrawInfo,
    sword_vis: Option<oracle_rom::sprites::SwordSwingVisual>,
    link_gpu: &LinkGpuSprites,
) -> &wgpu::BindGroup {
    if let Some(pf) = ld.pit_fall_frame {
        return &link_gpu.pit_fall_bgs[pf.min(2)];
    }
    if let Some(sf) = ld.drown_splash_frame {
        return &link_gpu.water_splash_bgs[sf & 1];
    }
    if let Some(two_hand) = ld.item_hold_pose {
        return &link_gpu.get_item_bgs[usize::from(two_hand)];
    }
    // Exact SM83 `05:4244..05:424d` S / `05:4286..05:428f` A hit-flash: swap to `OBJ[5]` every 4 ticks.
    let flash_active = (ld.invuln_timer > 0 && (ld.invuln_timer & 4) != 0)
        || (ld.death_timer > 0 && (ld.death_timer & 4) != 0);
    let pal = &link_gpu.pal_sets[usize::from(flash_active)];
    let dir_idx = link_facing_index(ld);
    match sword_vis {
        Some(sv) if sv.use_windup_pose => &pal.swing_windup_bgs[dir_idx],
        Some(_) => &pal.swing_bgs[dir_idx],
        None if ld.lift_timer > 4 => &pal.pull_b_bgs[dir_idx],
        None if ld.lift_timer > 0 => &pal.pull_a_bgs[dir_idx],
        None if ld.throw_timer > 0 => &pal.swing_bgs[dir_idx], // `06:5CC8` Anim 0x16 (`0xB0..0xB3`)
        None if ld.item_use_timer > 0 => &pal.swing_bgs[dir_idx],
        None if ld.carrying_tile.is_some() || ld.carrying_bomb => {
            &pal.carry_bgs[dir_idx][ld.walk_step & 1]
        }
        None if ld.grab_timer > 2 => &pal.pull_b_bgs[dir_idx],
        None if ld.grab_timer > 0 => &pal.grab_bgs[dir_idx],
        None if ld.jump_frame.is_some() && ld.z > 0.5 => {
            &pal.jump_bgs[dir_idx][ld.jump_frame.unwrap_or(0).min(2)]
        }
        None if ld.pushing => &pal.push_bgs[dir_idx][ld.walk_step & 1],
        None if ld.shield_active => &pal.shield_walk_bgs[dir_idx][ld.walk_step & 1],
        None if ld.has_shield => &pal.shield_passive_bgs[dir_idx][ld.walk_step & 1],
        None => &pal.walk_bgs[dir_idx][ld.walk_step & 1],
    }
}

fn select_item_fx_frame(
    fx: &ItemEffectGpuSprites,
    rom_id: u8,
    subid: u8,
    state: u8,
    timer: u16,
) -> Option<&ItemEffectGpuFrame> {
    match rom_id {
        0xE0 => {
            // Bomb fuse (`07:6515`): 80 ticks steady frame 0, then 40 ticks alternating 4-tick flash.
            let idx = if timer > 40 {
                0
            } else {
                ((timer / 4) as usize) % fx.bomb.len().max(1)
            };
            fx.bomb.get(idx)
        }
        0xE1 => {
            // Bomb explosion (`07:6536`): 34 ticks across 6 stages (4+4+3+7+8+8).
            let elapsed = 34u16.saturating_sub(timer);
            let idx = match elapsed {
                0..=3 => 0,
                4..=7 => 1,
                8..=10 => 2,
                11..=17 => 3,
                18..=25 => 4,
                _ => 5,
            };
            fx.explosion.get(idx.min(fx.explosion.len().saturating_sub(1)))
        }
        0xE3 => {
            if state == 0 {
                return fx.seed_pods.first();
            }
            // Ember Seed burst (`07:65B6`): spark (2t) -> medium (2t) -> 2-tick flickering flame loop.
            let elapsed = 58u16.saturating_sub(timer);
            let idx = match elapsed {
                0..=1 => 0,
                2..=3 => 2.min(fx.ember_flame.len().saturating_sub(1)),
                _ => {
                    let base = 3.min(fx.ember_flame.len().saturating_sub(1));
                    let loop_len = fx.ember_flame.len().saturating_sub(base).max(1);
                    base + (((elapsed / 2) as usize) % loop_len)
                }
            };
            fx.ember_flame.get(idx)
        }
        0xE4 => {
            if state == 0 {
                return fx.seed_pods.get(1);
            }
            fx.scent_seed
                .get(((timer / 8) as usize) % fx.scent_seed.len().max(1))
        }
        0xE5 => {
            if state == 0 {
                return fx.seed_pods.get(3);
            }
            // Gale Seed tornado (`07:65DE` + `07:4F23` palette cycle every 4 ticks).
            let elapsed = 50u16.saturating_sub(timer);
            let pal_idx = ((elapsed / 4) as usize) & 3;
            let seq = &fx.gale_wind_palettes[pal_idx];
            let idx = 1 + (((elapsed / 3) as usize) % seq.len().saturating_sub(1).max(1));
            seq.get(idx.min(seq.len().saturating_sub(1)))
        }
        0xE6 => {
            let elapsed = 14u16.saturating_sub(timer) as usize;
            fx.pegasus_dust
                .get((elapsed / 2).min(fx.pegasus_dust.len().saturating_sub(1)))
        }
        0xE7 => {
            if state == 0 {
                return fx.seed_pods.get(4);
            }
            let seq = if subid == 1 {
                &fx.pegasus_burst
            } else {
                &fx.mystery_seed
            };
            let elapsed = 10u16.saturating_sub(timer) as usize;
            let idx = (1 + (elapsed / 3)).min(seq.len().saturating_sub(1));
            seq.get(idx)
        }
        _ => None,
    }
}

/// Builds a crisp 16x16 GBC elliptical ground shadow sprite positioned at Link's feet (`y = 11..15`).
fn build_ground_shadow_16x16() -> [u8; 16 * 16 * 4] {
    let mut rgba = [0u8; 16 * 16 * 4];
    for y in 11..=14 {
        let (x0, x1) = if y == 11 || y == 14 { (5, 10) } else { (3, 12) };
        for x in x0..=x1 {
            let dst = (y * 16 + x) * 4;
            rgba[dst..dst + 4].copy_from_slice(&[10, 12, 18, 175]);
        }
    }
    rgba
}

/// Builds a 2-frame crisp GBC shallow-water wading ripple overlay at Link's feet (`y = 10..15`).
fn build_wading_ripple_16x16(frame: usize) -> [u8; 16 * 16 * 4] {
    let mut rgba = [0u8; 16 * 16 * 4];
    let foam = [224u8, 248, 255, 235];
    let rim = [64u8, 152, 232, 215];
    let shift = if frame == 0 { 0usize } else { 1usize };
    // Left & right water ripple arcs around Link's boots.
    let pts_foam: &[(usize, usize)] = &[
        (2 + shift, 12),
        (3 + shift, 13),
        (4 + shift, 13),
        (13 - shift, 12),
        (12 - shift, 13),
        (11 - shift, 13),
        (6, 14),
        (7, 14),
        (8, 14),
        (9, 14),
    ];
    let pts_rim: &[(usize, usize)] = &[
        (2 + shift, 13),
        (3 + shift, 14),
        (4 + shift, 14),
        (5, 14),
        (13 - shift, 13),
        (12 - shift, 14),
        (11 - shift, 14),
        (10, 14),
    ];
    for &(x, y) in pts_rim {
        let dst = (y * 16 + x) * 4;
        rgba[dst..dst + 4].copy_from_slice(&rim);
    }
    for &(x, y) in pts_foam {
        let dst = (y * 16 + x) * 4;
        rgba[dst..dst + 4].copy_from_slice(&foam);
    }
    rgba
}

/// Builds a 2-frame crisp GBC tall-grass foot rustle overlay (`hazard == 0x05`, `0xF8`/`0xF9`).
fn build_tall_grass_rustle_16x16(frame: usize) -> [u8; 16 * 16 * 4] {
    let mut rgba = [0u8; 16 * 16 * 4];
    let light = [132u8, 224, 68, 235];
    let dark = [36u8, 128, 36, 235];
    let s = if frame == 0 { 0usize } else { 1usize };
    let blades_dark: &[(usize, usize)] = &[
        (3 + s, 13),
        (4 + s, 14),
        (7, 14),
        (8, 14),
        (12 - s, 13),
        (11 - s, 14),
    ];
    let blades_light: &[(usize, usize)] = &[
        (3 + s, 12),
        (5 + s, 13),
        (7, 13),
        (8, 13),
        (12 - s, 12),
        (10 - s, 13),
    ];
    for &(x, y) in blades_dark {
        let dst = (y * 16 + x) * 4;
        rgba[dst..dst + 4].copy_from_slice(&dark);
    }
    for &(x, y) in blades_light {
        let dst = (y * 16 + x) * 4;
        rgba[dst..dst + 4].copy_from_slice(&light);
    }
    rgba
}

fn link_facing_index(ld: LinkDrawInfo) -> usize {
    if ld.death_timer > 0 {
        (ld.facing.index() + usize::from(ld.death_timer / 4)) & 3
    } else {
        ld.facing.index()
    }
}

fn compute_link_body_quad(
    ld: LinkDrawInfo,
    body_offset: Option<(f32, f32)>,
    cam_min: [f32; 2],
    cam_size: [f32; 2],
) -> (QuadUniforms, f32) {
    // Use full 16x16 authentic Bank 1A sprites for the 3-frame pit-fall animation (`1A:4100/4140/4160`)
    // instead of artificially shrinking the quad.
    let scale = 1.0f32;
    let size = 16.0;
    let half = 8.0;
    let (bdx, bdy) = body_offset.unwrap_or((0.0, 0.0));
    // Authentic GBC hit-flash cycles Link's OAM palette to `OBJ[5]` (`05:424d`) rather than using
    // a multiplicative red tint overlay.
    let tint = [1.0, 1.0, 1.0, 1.0];
    (
        QuadUniforms {
            cam_min,
            cam_size,
            room_origin: [ld.x + bdx - half, ld.y - ld.z + bdy - half],
            room_size: [size, size],
            tint,
        },
        scale,
    )
}

fn tick_chunk_anim(
    queue: &wgpu::Queue,
    rom: &OracleRom,
    tileset: &mut LoadedTileset,
    layout: &RoomLayout,
    texture: &wgpu::Texture,
    anim_state: &mut [ChannelPlayback],
    ticks: u32,
) {
    if tileset.animations.is_empty() {
        return;
    }
    let mut dirty = false;
    for _ in 0..ticks {
        for (ch_idx, ch) in tileset.animations.iter().enumerate() {
            if ch.frames.len() <= 1 {
                continue;
            }
            let pb = &mut anim_state[ch_idx];
            if pb.countdown > 1 {
                pb.countdown -= 1;
            } else {
                pb.frame_idx = (pb.frame_idx + 1) % ch.frames.len();
                let frame = ch.frames[pb.frame_idx];
                pb.countdown = frame.duration.max(1);
                let _ = apply_animation_gfx(rom, frame.gfx_index, &mut tileset.vram);
                dirty = true;
            }
        }
    }
    if dirty {
        let (w, h, rgba) = render_room_rgba(tileset, layout);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    }
}

/// Zero-copy `CollisionWorld` adapter querying `$DB00` tile collisions across loaded room chunks.
pub struct LoadedCollisionView<'a> {
    renderer: &'a WorldRenderer,
    game: GameId,
    group: u8,
    season: u8,
    region: WorldRegion,
    single_room_clamp: Option<u8>,
}

impl CollisionWorld for LoadedCollisionView<'_> {
    fn collision_at_world_px(&self, wx: i32, wy: i32) -> u8 {
        let (rw, rh) = self.region.room_pixel_size();
        if let Some(fixed_room) = self.single_room_clamp {
            if wx < 0 || wy < 0 || wx >= rw || wy >= rh {
                return 0x0F;
            }
            let Some(chunk) = self
                .renderer
                .get_chunk(self.game, self.group, self.season, fixed_room)
            else {
                return 0x00;
            };
            let tc = (wx / 16) as usize;
            let tr = (wy / 16) as usize;
            if tc >= chunk.layout.width || tr >= chunk.layout.height {
                return 0x0F;
            }
            let mt = chunk.layout.get(tc, tr);
            return chunk.tileset.metatiles[usize::from(mt)].collision;
        }

        let col = wx.div_euclid(rw);
        let row = wy.div_euclid(rh);
        if self.region.is_placeholder_room(col, row) {
            return 0x0F;
        }
        let room_id = RoomCoord::new(col as u8, row as u8).to_room_index();
        let Some(chunk) = self
            .renderer
            .get_chunk(self.game, self.group, self.season, room_id)
        else {
            return 0x00;
        };
        let lx = wx.rem_euclid(rw);
        let ly = wy.rem_euclid(rh);
        let tc = (lx / 16) as usize;
        let tr = (ly / 16) as usize;
        if tc >= chunk.layout.width || tr >= chunk.layout.height {
            return 0x0F;
        }
        let mt = chunk.layout.get(tc, tr);
        chunk.tileset.metatiles[usize::from(mt)].collision
    }
}

impl TileWorld for LoadedCollisionView<'_> {
    fn tile_at_world_px(&self, wx: i32, wy: i32) -> Option<(RoomCoord, u8, u8, u8)> {
        let (rw, rh) = self.region.room_pixel_size();
        if let Some(fixed_room) = self.single_room_clamp {
            if wx < 0 || wy < 0 || wx >= rw || wy >= rh {
                return None;
            }
            let chunk = self
                .renderer
                .get_chunk(self.game, self.group, self.season, fixed_room)?;
            let tc = (wx / 16) as usize;
            let tr = (wy / 16) as usize;
            if tc >= chunk.layout.width || tr >= chunk.layout.height {
                return None;
            }
            return Some((
                RoomCoord::from_room_index(fixed_room),
                tc as u8,
                tr as u8,
                chunk.layout.get(tc, tr),
            ));
        }

        let col = wx.div_euclid(rw);
        let row = wy.div_euclid(rh);
        if self.region.is_placeholder_room(col, row) {
            return None;
        }
        let room = RoomCoord::new(col as u8, row as u8);
        let chunk = self
            .renderer
            .get_chunk(self.game, self.group, self.season, room.to_room_index())?;
        let lx = wx.rem_euclid(rw);
        let ly = wy.rem_euclid(rh);
        let tc = (lx / 16) as usize;
        let tr = (ly / 16) as usize;
        if tc >= chunk.layout.width || tr >= chunk.layout.height {
            return None;
        }
        Some((room, tc as u8, tr as u8, chunk.layout.get(tc, tr)))
    }

    fn collision_group(&self) -> u8 {
        match self.region {
            WorldRegion::Holodrum(_)
            | WorldRegion::LabrynnaPresent
            | WorldRegion::LabrynnaPast => 0,
            WorldRegion::Subrosia => 1,
            WorldRegion::Indoors { .. } => 2,
            WorldRegion::Dungeon { .. } => 4,
        }
    }

    fn collision_type_at_world_px(&self, wx: i32, wy: i32) -> u8 {
        let (rw, rh) = self.region.room_pixel_size();
        if let Some(fixed_room) = self.single_room_clamp {
            if let Some(chunk) =
                self.renderer
                    .get_chunk(self.game, self.group, self.season, fixed_room)
            {
                return chunk.tileset.header.collision_type;
            }
            return self.collision_group();
        }
        let col = wx.div_euclid(rw);
        let row = wy.div_euclid(rh);
        if self.region.is_placeholder_room(col, row) {
            return self.collision_group();
        }
        let room_id = RoomCoord::new(col as u8, row as u8).to_room_index();
        self.renderer
            .get_chunk(self.game, self.group, self.season, room_id)
            .map_or_else(|| self.collision_group(), |c| c.tileset.header.collision_type)
    }
}

/// Maps `(GameId, group, season_idx)` into a canonical `WorldRegion`.
pub fn region_for_group(game: GameId, group: u8, season_idx: u8) -> WorldRegion {
    let season = match season_idx & 3 {
        0 => Season::Spring,
        1 => Season::Summer,
        2 => Season::Autumn,
        _ => Season::Winter,
    };
    match (game, group) {
        (GameId::Seasons, 0) => WorldRegion::Holodrum(season),
        (GameId::Seasons, 1) => WorldRegion::Subrosia,
        (GameId::Ages, 0) => WorldRegion::LabrynnaPresent,
        (GameId::Ages, 1) => WorldRegion::LabrynnaPast,
        (_, g) if g >= 4 => WorldRegion::Dungeon { game, group: g },
        (_, g) => WorldRegion::Indoors { game, group: g },
    }
}
