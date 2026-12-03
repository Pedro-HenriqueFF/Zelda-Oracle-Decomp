//! Per-room isolated wgpu world renderer supporting true widescreen (arbitrary aspect ratio),
//! live 60 Hz GBC tile animations, and zero GBC VRAM palette clashing across adjacent rooms.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use oracle_rom::graphics::apply_animation_gfx;
use oracle_rom::world_data::{
    load_room_layout, load_room_tileset_id, load_tileset, render_room_rgba, LoadedTileset,
    RoomLayout,
};
use oracle_rom::{GameId, OracleRom, RomError};
use oracle_world::{active_rooms_for_rect, RoomCoord, Season, WorldRegion};

use crate::WidescreenCamera;

const SHADER_SRC: &str = r#"
struct Uniforms {
    cam_min: vec2<f32>,
    cam_size: vec2<f32>,
    room_origin: vec2<f32>,
    room_size: vec2<f32>,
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
    return textureSample(room_tex, room_sampler, in.uv);
}
"#;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct RoomUniforms {
    cam_min: [f32; 2],
    cam_size: [f32; 2],
    room_origin: [f32; 2],
    room_size: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ChunkKey {
    game: GameId,
    group: u8,
    season: u8,
    room_id: u8,
}

#[derive(Debug, Clone)]
struct ChannelPlayback {
    frame_idx: usize,
    countdown: u8,
}

/// GPU-resident room chunk with its own isolated tileset, palettes, animation state, and texture.
pub struct GpuRoomChunk {
    pub tileset: LoadedTileset,
    pub layout: RoomLayout,
    pub width_px: u32,
    pub height_px: u32,
    texture: wgpu::Texture,
    tex_bind_group: wgpu::BindGroup,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
    anim_state: Vec<ChannelPlayback>,
}

/// Summary of the currently visible chunk window for the F1 Dev Inspector.
#[derive(Debug, Clone, Default)]
pub struct FrameStats {
    pub active_rooms: usize,
    pub cached_chunks: usize,
}

/// Manages per-room GPU textures and draws all rooms intersecting a widescreen camera frustum.
pub struct WorldRenderer {
    pipeline: wgpu::RenderPipeline,
    uniform_bgl: wgpu::BindGroupLayout,
    texture_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    chunks: HashMap<ChunkKey, GpuRoomChunk>,
    tileset_cache: HashMap<(GameId, u8, u8), LoadedTileset>,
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
                visibility: wgpu::ShaderStages::VERTEX,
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

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oracle-world-pipeline"),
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

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("oracle-pixel-nearest-sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        Self {
            pipeline,
            uniform_bgl,
            texture_bgl,
            sampler,
            chunks: HashMap::new(),
            tileset_cache: HashMap::new(),
        }
    }

    pub fn clear_cache(&mut self) {
        self.chunks.clear();
        self.tileset_cache.clear();
    }

    /// Returns metadata for an already-loaded room chunk (used by the F1 inspector).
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

    fn ensure_chunk(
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

        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oracle-room-uniform-buf"),
            size: std::mem::size_of::<RoomUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oracle-room-uniform-bg"),
            layout: &self.uniform_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });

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

    /// Advances GBC tile animations by `ticks` (at 60 Hz) for all visible rooms, re-uploading
    /// only chunks whose animation frame changed.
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
            if chunk.tileset.animations.is_empty() {
                continue;
            }

            let mut dirty = false;
            for _ in 0..ticks {
                for (ch_idx, ch) in chunk.tileset.animations.iter().enumerate() {
                    if ch.frames.len() <= 1 {
                        continue;
                    }
                    let pb = &mut chunk.anim_state[ch_idx];
                    if pb.countdown > 1 {
                        pb.countdown -= 1;
                    } else {
                        pb.frame_idx = (pb.frame_idx + 1) % ch.frames.len();
                        let frame = ch.frames[pb.frame_idx];
                        pb.countdown = frame.duration.max(1);
                        let _ = apply_animation_gfx(rom, frame.gfx_index, &mut chunk.tileset.vram);
                        dirty = true;
                    }
                }
            }

            if dirty {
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
            }
        }
    }

    /// Streams visible rooms for the active widescreen frustum, updates per-room uniforms,
    /// and renders them in a single `wgpu::RenderPass`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_world(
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
    ) -> FrameStats {
        let region = region_for_group(rom.game_id(), group, season);
        let (room_w, room_h) = region.room_pixel_size();
        let view_rect = camera.visible_world_rect(viewport_w, viewport_h);
        let visible_rooms = active_rooms_for_rect(region, view_rect, 0);

        for coord in &visible_rooms {
            let _ = self.ensure_chunk(device, queue, rom, group, season, coord.to_room_index());
        }

        if animate_ticks > 0 {
            self.tick_visible_animations(queue, rom, group, season, &visible_rooms, animate_ticks);
        }

        let cam_size = [
            (view_rect.max_x - view_rect.min_x).max(1.0),
            (view_rect.max_y - view_rect.min_y).max(1.0),
        ];

        for coord in &visible_rooms {
            let key = ChunkKey {
                game: rom.game_id(),
                group,
                season,
                room_id: coord.to_room_index(),
            };
            if let Some(chunk) = self.chunks.get(&key) {
                let uniforms = RoomUniforms {
                    cam_min: [view_rect.min_x, view_rect.min_y],
                    cam_size,
                    room_origin: [
                        (i32::from(coord.col) * room_w) as f32,
                        (i32::from(coord.row) * room_h) as f32,
                    ],
                    room_size: [chunk.width_px as f32, chunk.height_px as f32],
                };
                queue.write_buffer(&chunk.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
            }
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("oracle-world-render-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.03,
                            g: 0.04,
                            b: 0.06,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });

            pass.set_pipeline(&self.pipeline);
            for coord in &visible_rooms {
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
        }

        FrameStats {
            active_rooms: visible_rooms.len(),
            cached_chunks: self.chunks.len(),
        }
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
