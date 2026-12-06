//! Per-room isolated wgpu world renderer + real ROM-asset border expansion chunks +
//! Link walk/sword-swing/Wooden Sword blade sprite renderer + framed cave overlay renderer.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use oracle_rom::graphics::apply_animation_gfx;
use oracle_rom::sprites::{Facing, LinkSprites};
use oracle_rom::warps::{load_room_warps, ResolvedWarp};
use oracle_rom::world_data::{
    load_room_layout, load_room_tileset_id, load_tileset, render_room_rgba, LoadedTileset,
    RoomLayout,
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
    pub jump_frame: usize,
    pub sword_timer: u8,
    pub invuln_timer: u8,
    pub has_shield: bool,
    pub shield_active: bool,
    pub pit_fall_timer: u8,
    pub pit_fall_frame: Option<usize>,
    pub drown_splash_frame: Option<usize>,
    pub wading: bool,
    pub in_tall_grass: bool,
    pub death_timer: u8,
}

/// Summary of the currently visible chunk window for the F1 Dev Inspector.
#[derive(Debug, Clone, Default)]
pub struct FrameStats {
    pub active_rooms: usize,
    pub cached_chunks: usize,
    pub drawn_entities: usize,
    pub cached_entity_sprites: usize,
}

/// Link's GPU sprite textures (walk, passive/raised shield, jump, pit-fall, drown splash,
/// ground shadow, wading ripples, sword-swing body poses, and 8 Wooden Sword orientations).
struct LinkGpuSprites {
    _textures: Vec<wgpu::Texture>,
    walk_bgs: [[wgpu::BindGroup; 2]; 4],
    shield_passive_bgs: [[wgpu::BindGroup; 2]; 4],
    shield_walk_bgs: [[wgpu::BindGroup; 2]; 4],
    jump_bgs: [[wgpu::BindGroup; 3]; 4],
    pit_fall_bgs: [wgpu::BindGroup; 3],
    water_splash_bgs: [wgpu::BindGroup; 2],
    shadow_bg: wgpu::BindGroup,
    ripple_bgs: [wgpu::BindGroup; 2],
    grass_bgs: [wgpu::BindGroup; 2],
    swing_windup_bgs: [wgpu::BindGroup; 4],
    swing_bgs: [wgpu::BindGroup; 4],
    sword_bgs: [wgpu::BindGroup; 8],
    body_ubuf: wgpu::Buffer,
    body_ubg: wgpu::BindGroup,
    sword_ubuf: wgpu::Buffer,
    sword_ubg: wgpu::BindGroup,
    fx_ubuf: wgpu::Buffer,
    fx_ubg: wgpu::BindGroup,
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
        let decoded = LinkSprites::load_from_rom(rom, 0)?;
        let mut textures = Vec::with_capacity(24);

        let mut walk_vec = Vec::with_capacity(4);
        for dir_frames in &decoded.walk {
            let mut pair = Vec::with_capacity(2);
            for rgba in dir_frames {
                let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                textures.push(tex);
                pair.push(bg);
            }
            let arr: [wgpu::BindGroup; 2] = pair.try_into().ok().unwrap();
            walk_vec.push(arr);
        }
        let walk_bgs: [[wgpu::BindGroup; 2]; 4] = walk_vec.try_into().ok().unwrap();

        let mut passive_vec = Vec::with_capacity(4);
        for dir_frames in &decoded.shield_passive {
            let mut pair = Vec::with_capacity(2);
            for rgba in dir_frames {
                let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                textures.push(tex);
                pair.push(bg);
            }
            let arr: [wgpu::BindGroup; 2] = pair.try_into().ok().unwrap();
            passive_vec.push(arr);
        }
        let shield_passive_bgs: [[wgpu::BindGroup; 2]; 4] = passive_vec.try_into().ok().unwrap();

        let mut shield_vec = Vec::with_capacity(4);
        for dir_frames in &decoded.shield_walk {
            let mut pair = Vec::with_capacity(2);
            for rgba in dir_frames {
                let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                textures.push(tex);
                pair.push(bg);
            }
            let arr: [wgpu::BindGroup; 2] = pair.try_into().ok().unwrap();
            shield_vec.push(arr);
        }
        let shield_walk_bgs: [[wgpu::BindGroup; 2]; 4] = shield_vec.try_into().ok().unwrap();

        let mut jump_vec = Vec::with_capacity(4);
        for dir_frames in &decoded.jump {
            let mut triple = Vec::with_capacity(3);
            for rgba in dir_frames {
                let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
                textures.push(tex);
                triple.push(bg);
            }
            let arr: [wgpu::BindGroup; 3] = triple.try_into().ok().unwrap();
            jump_vec.push(arr);
        }
        let jump_bgs: [[wgpu::BindGroup; 3]; 4] = jump_vec.try_into().ok().unwrap();

        let mut pit_vec = Vec::with_capacity(3);
        for rgba in &decoded.pit_fall {
            let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
            textures.push(tex);
            pit_vec.push(bg);
        }
        let pit_fall_bgs: [wgpu::BindGroup; 3] = pit_vec.try_into().ok().unwrap();

        let mut splash_vec = Vec::with_capacity(2);
        for rgba in &decoded.water_splash {
            let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
            textures.push(tex);
            splash_vec.push(bg);
        }
        let water_splash_bgs: [wgpu::BindGroup; 2] = splash_vec.try_into().ok().unwrap();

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

        let mut sword_vec = Vec::with_capacity(8);
        for rgba in &decoded.sword_blades {
            let (tex, bg) = self.upload_sprite_tex(device, queue, rgba);
            textures.push(tex);
            sword_vec.push(bg);
        }
        let sword_bgs: [wgpu::BindGroup; 8] = sword_vec.try_into().ok().unwrap();

        let (body_ubuf, body_ubg) = self.make_quad_ubuf(device);
        let (sword_ubuf, sword_ubg) = self.make_quad_ubuf(device);
        let (fx_ubuf, fx_ubg) = self.make_quad_ubuf(device);
        let (cave_body_ubuf, cave_body_ubg) = self.make_quad_ubuf(device);
        let (cave_sword_ubuf, cave_sword_ubg) = self.make_quad_ubuf(device);
        let (cave_fx_ubuf, cave_fx_ubg) = self.make_quad_ubuf(device);

        self.link_sprites.insert(
            rom.game_id(),
            LinkGpuSprites {
                _textures: textures,
                walk_bgs,
                shield_passive_bgs,
                shield_walk_bgs,
                jump_bgs,
                pit_fall_bgs,
                water_splash_bgs,
                shadow_bg,
                ripple_bgs,
                grass_bgs,
                swing_windup_bgs,
                swing_bgs,
                sword_bgs,
                body_ubuf,
                body_ubg,
                sword_ubuf,
                sword_ubg,
                fx_ubuf,
                fx_ubg,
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

        let mut ready_entities: Vec<(oracle_rom::metasprites::SpriteLookupKey, usize)> = Vec::new();
        for ent in &draw_list {
            let Some(key) = ent.sprite_key(rom.game_id()) else {
                continue;
            };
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
            let quad_idx = ready_entities.len();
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
            ready_entities.push((key, quad_idx));
        }

        if let (Some(ld), Some(link_gpu)) = (link_draw, self.link_sprites.get(&rom.game_id())) {
            let (body_u, _) = compute_link_body_quad(
                ld,
                sword_vis.map(|v| (v.body_dx, v.body_dy)),
                [view_rect.min_x, view_rect.min_y],
                cam_size,
            );
            queue.write_buffer(&link_gpu.body_ubuf, 0, bytemuck::bytes_of(&body_u));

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

            // 3. Draw live streamed ROM entity metasprites (enemies, projectiles, pickups, leaves)
            if !ready_entities.is_empty() {
                pass.set_pipeline(&self.alpha_pipeline);
                for &(key, quad_idx) in &ready_entities {
                    if let Some(sprite) = self.entity_sprites.get_cached(&key) {
                        pass.set_bind_group(0, &self.entity_quad_pool[quad_idx].1, &[]);
                        pass.set_bind_group(1, &sprite.tex_bind_group, &[]);
                        pass.draw(0..6, 0..1);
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

        let mut ready_cave_entities: Vec<(oracle_rom::metasprites::SpriteLookupKey, usize)> =
            Vec::new();
        for ent in &draw_list {
            let Some(skey) = ent.sprite_key(rom.game_id()) else {
                continue;
            };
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
            ready_cave_entities.push((skey, quad_idx));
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
            for &(skey, quad_idx) in &ready_cave_entities {
                if let Some(sprite) = self.entity_sprites.get_cached(&skey) {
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
    let dir_idx = link_facing_index(ld);
    match sword_vis {
        Some(sv) if sv.use_windup_pose => &link_gpu.swing_windup_bgs[dir_idx],
        Some(_) => &link_gpu.swing_bgs[dir_idx],
        None if ld.z > 0.5 => &link_gpu.jump_bgs[dir_idx][ld.jump_frame.min(2)],
        None if ld.shield_active => &link_gpu.shield_walk_bgs[dir_idx][ld.walk_step & 1],
        None if ld.has_shield => &link_gpu.shield_passive_bgs[dir_idx][ld.walk_step & 1],
        None => &link_gpu.walk_bgs[dir_idx][ld.walk_step & 1],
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
    let tint = if ld.death_timer > 0 {
        if (ld.death_timer & 2) != 0 {
            [2.4, 0.45, 0.45, 0.95]
        } else {
            [1.6, 1.6, 1.6, 0.95]
        }
    } else if ld.invuln_timer > 0 && (ld.invuln_timer & 2) != 0 {
        [2.2, 0.65, 0.65, 0.9]
    } else {
        [1.0, 1.0, 1.0, 1.0]
    };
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
