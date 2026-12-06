//! Multi-pass wgpu visual effects compositor:
//! - Offscreen scene render target (real ROM rooms + real ROM border chunks + Link & sword sprites)
//! - Atmospheric post-process shader:
//!   * True shoreline-mirrored Water Reflections with horizontal wave ripples
//!   * Realistic cumulus-shaped Drifting Overworld Cloud Shadows
//!   * Deep Day/Night Dynamic Lighting + up to 16 warm flickering Point Lights
//!   * Deep Dark Feathered Fog-of-War over unexplored rooms
//!   * Optional CRT TV Filter (curvature, scanlines, RGB phosphor aperture grille, vignette)

use bytemuck::{Pod, Zeroable};

use crate::WidescreenCamera;

/// Maximum dynamic point lights evaluated simultaneously in the post-process shader.
pub const MAX_POINT_LIGHTS: usize = 16;

/// A single world-space dynamic point light (torches, Link's lantern, lit doors/windows, lava).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Default)]
pub struct PointLightGpu {
    /// `[world_x, world_y, radius_px, intensity]`
    pub pos_radius_intensity: [f32; 4],
    /// `[r, g, b, flicker_phase]`
    pub color_phase: [f32; 4],
}

/// Visual toggles & atmospheric parameters passed each frame to the multi-pass compositor.
#[derive(Debug, Clone)]
pub struct VisualSettings {
    pub dynamic_lighting: bool,
    pub water_reflections: bool,
    pub cloud_shadows: bool,
    pub fog_of_war: bool,
    pub expand_world_borders: bool,
    pub crt_filter: bool,
    pub ambient_rgb: [f32; 3],
    pub darkness: f32,
    pub time_secs: f32,
    pub is_outdoor: bool,
    pub season: u8,
    pub game_kind: u8,
    pub playable_cols: f32,
    pub playable_rows: f32,
    pub room_w: f32,
    pub room_h: f32,
    /// Dim factor when a framed cave or menu overlay is open over the overworld (`0.0..=1.0`).
    pub overworld_dim: f32,
}

impl Default for VisualSettings {
    fn default() -> Self {
        Self {
            dynamic_lighting: false,
            water_reflections: false,
            cloud_shadows: false,
            fog_of_war: false,
            expand_world_borders: false,
            crt_filter: false,
            ambient_rgb: [1.0, 1.0, 1.0],
            darkness: 0.0,
            time_secs: 0.0,
            is_outdoor: true,
            season: 0,
            game_kind: 0,
            playable_cols: 16.0,
            playable_rows: 16.0,
            room_w: 160.0,
            room_h: 128.0,
            overworld_dim: 0.0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct PostUniforms {
    cam_min: [f32; 2],
    cam_size: [f32; 2],
    room_size: [f32; 2],
    viewport_px: [f32; 2],
    ambient_and_darkness: [f32; 4],
    /// `[time_secs, cloud_enable, fog_enable, crt_enable]`
    fx_flags: [f32; 4],
    /// `[water_refl_enable, light_count_f, overworld_dim, is_outdoor_f]`
    extra_flags: [f32; 4],
    lights: [PointLightGpu; MAX_POINT_LIGHTS],
    /// 16x16 room fog opacities packed as 64 x vec4<f32> (index `row * 16 + col`).
    fog_grid: [[f32; 4]; 64],
}

const POST_SHADER_SRC: &str = r#"
struct PointLight {
    pos_radius_intensity: vec4<f32>,
    color_phase: vec4<f32>,
};

struct PostUniforms {
    cam_min: vec2<f32>,
    cam_size: vec2<f32>,
    room_size: vec2<f32>,
    viewport_px: vec2<f32>,
    ambient_and_darkness: vec4<f32>,
    fx_flags: vec4<f32>,
    extra_flags: vec4<f32>,
    lights: array<PointLight, 16>,
    fog_grid: array<vec4<f32>, 64>,
};

@group(0) @binding(0)
var<uniform> u: PostUniforms;

@group(1) @binding(0)
var scene_tex: texture_2d<f32>;

@group(1) @binding(1)
var scene_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var verts = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let p = verts[idx];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}

fn hash21(p: vec2<f32>) -> f32 {
    let h = dot(p, vec2<f32>(127.1, 311.7));
    return fract(sin(h) * 43758.5453123);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let s = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}

fn fbm4(p: vec2<f32>) -> f32 {
    var v = 0.0;
    var amp = 0.5;
    var freq = p;
    for (var i = 0; i < 4; i = i + 1) {
        v = v + amp * value_noise(freq);
        freq = freq * 2.04 + vec2<f32>(19.7, 11.3);
        amp = amp * 0.5;
    }
    return v;
}

// Realistic multi-lobed cumulus cloud mask in world coordinates (returns 0.0 = clear sky, 1.0 = solid cloud shadow)
fn cumulus_cloud_mask(world_pos: vec2<f32>, time: f32) -> f32 {
    let drift = world_pos + vec2<f32>(-time * 15.0, -time * 5.5);
    // Large macro cloud islands + domain-warped billowy cumulus puffs
    let base_p = drift * 0.0052;
    let warp = vec2<f32>(
        fbm4(base_p * 1.45 + vec2<f32>(3.1, 7.4)),
        fbm4(base_p * 1.45 + vec2<f32>(12.8, 2.6))
    ) - vec2<f32>(0.5, 0.5);
    let warped = base_p + warp * 0.65;
    let body = fbm4(warped);
    let puffs = fbm4(warped * 2.35 + vec2<f32>(4.2, -3.7));
    // Combine macro cloud body with crisp puff lobes to get distinct drifting cumulus silhouettes
    let density = body * 0.68 + puffs * 0.32;
    return smoothstep(0.51, 0.63, density);
}

fn is_water_color(c: vec3<f32>) -> bool {
    // Matches GBC blue/cyan water tones across Spring/Summer/Autumn/Winter/Present/Past
    // while excluding bright white foam highlights or green grass
    let blue_dom = (c.b > c.r + 0.13) && (c.b > 0.30);
    let water_cyan = (c.b > 0.55) && (c.g > 0.40) && (c.r < 0.45);
    return blue_dom || water_cyan;
}

fn fog_cell(col: i32, row: i32) -> f32 {
    if (col < 0 || col > 15 || row < 0 || row > 15) {
        return 0.0;
    }
    let idx = row * 16 + col;
    let vec_i = idx / 4;
    let comp = idx % 4;
    let v = u.fog_grid[vec_i];
    if (comp == 0) { return v.x; }
    if (comp == 1) { return v.y; }
    if (comp == 2) { return v.z; }
    return v.w;
}

fn sample_fog_smooth(world_pos: vec2<f32>) -> f32 {
    let rc = world_pos / u.room_size - vec2<f32>(0.5, 0.5);
    let i = vec2<i32>(floor(rc));
    let f = fract(rc);
    let s = f * f * (3.0 - 2.0 * f);
    let f00 = fog_cell(i.x, i.y);
    let f10 = fog_cell(i.x + 1, i.y);
    let f01 = fog_cell(i.x, i.y + 1);
    let f11 = fog_cell(i.x + 1, i.y + 1);
    return mix(mix(f00, f10, s.x), mix(f01, f11, s.x), s.y);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let time = u.fx_flags.x;
    let cloud_en = u.fx_flags.y;
    let fog_en = u.fx_flags.z;
    let crt_en = u.fx_flags.w;
    let water_refl_en = u.extra_flags.x;
    let light_count = i32(u.extra_flags.y + 0.5);
    let overworld_dim = u.extra_flags.z;
    let is_outdoor = u.extra_flags.w;

    // Optional CRT TV curvature
    var uv = in.uv;
    var crt_vignette = 1.0;
    if (crt_en > 0.5) {
        let centered = uv * 2.0 - vec2<f32>(1.0, 1.0);
        let r2 = dot(centered, centered);
        let curved = centered * (1.0 + 0.055 * r2);
        uv = curved * 0.5 + vec2<f32>(0.5, 0.5);
        if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
            return vec4<f32>(0.01, 0.01, 0.015, 1.0);
        }
        crt_vignette = clamp(1.0 - 0.18 * r2, 0.65, 1.0);
    }

    var color = textureSample(scene_tex, scene_sampler, uv).rgb;
    let world_pos = u.cam_min + uv * u.cam_size;
    let uv_per_world_px = vec2<f32>(1.0 / max(u.cam_size.x, 1.0), 1.0 / max(u.cam_size.y, 1.0));

    // 1. Authentic Shoreline-Mirrored Water Reflections
    if (water_refl_en > 0.5 && is_water_color(color)) {
        // March upward from this water pixel to find the exact shoreline/cliff/tree/Link edge above
        var shore_dist = -1.0;
        for (var step_px = 1; step_px <= 22; step_px = step_px + 1) {
            let probe_uv = clamp(
                uv - vec2<f32>(0.0, f32(step_px) * uv_per_world_px.y),
                vec2<f32>(0.001),
                vec2<f32>(0.999)
            );
            let probe_col = textureSample(scene_tex, scene_sampler, probe_uv).rgb;
            if (!is_water_color(probe_col)) {
                shore_dist = f32(step_px);
                break;
            }
        }

        // Animated horizontal wave ripple per scan-row in world pixels
        let ripple_px = sin(floor(world_pos.y) * 0.85 + time * 4.6) * 1.15;
        if (shore_dist > 0.0) {
            // Reflect vertically across the shoreline: pixel at distance `d` below shore mirrors `d` above shore!
            let mirror_offset_px = shore_dist * 2.0 - 1.0;
            let refl_uv = clamp(
                uv + vec2<f32>(ripple_px * uv_per_world_px.x, -mirror_offset_px * uv_per_world_px.y),
                vec2<f32>(0.001),
                vec2<f32>(0.999)
            );
            let reflected = textureSample(scene_tex, scene_sampler, refl_uv).rgb;
            if (!is_water_color(reflected)) {
                let fade = smoothstep(22.0, 1.5, shore_dist);
                // Cool subtle water-tinted mirror reflection
                let tinted_refl = mix(reflected, color * 1.05, 0.25);
                color = mix(color, tinted_refl, fade * 0.52);
            }
        }

        // Subtle sky cloud reflection & sparkling water glint across open water
        if (is_outdoor > 0.5) {
            let cloud_sky = cumulus_cloud_mask(world_pos * 1.15 + vec2<f32>(ripple_px * 3.0, 0.0), time * 0.8);
            let sky_color = mix(vec3<f32>(0.42, 0.72, 0.98), vec3<f32>(0.95, 0.97, 1.0), cloud_sky);
            color = mix(color, sky_color, 0.14 * (0.4 + 0.6 * cloud_sky));
        }
    }

    // 2. Realistic Cumulus Drifting Cloud Shadows (outdoor overworld)
    if (cloud_en > 0.5 && is_outdoor > 0.5) {
        let cloud = cumulus_cloud_mask(world_pos, time);
        let darkness = u.ambient_and_darkness.w;
        // Crisp, clearly visible cumulus cloud shadows in daylight (0.44 depth), gentler under moonlight
        let shadow_depth = mix(0.44, 0.16, darkness);
        // Subtle cool blue shift inside cloud shadow, warm sunlit pop outside
        let lit_tint = mix(vec3<f32>(1.03, 1.02, 0.98), vec3<f32>(0.78, 0.84, 0.96), cloud);
        color = color * lit_tint * (1.0 - cloud * shadow_depth);
    }

    // 3. Dynamic Lighting & Deep Day/Night Cycle
    let ambient = u.ambient_and_darkness.rgb;
    var light_accum = ambient;
    for (var i = 0; i < 16; i = i + 1) {
        if (i >= light_count) {
            break;
        }
        let l = u.lights[i];
        let d = distance(world_pos, l.pos_radius_intensity.xy);
        let radius = max(l.pos_radius_intensity.z, 1.0);
        if (d < radius) {
            let norm = 1.0 - (d / radius);
            let falloff = norm * norm;
            let flicker = 0.92 + 0.08 * sin(time * 7.8 + l.color_phase.w);
            light_accum = light_accum + l.color_phase.rgb * (falloff * l.pos_radius_intensity.w * flicker);
        }
    }
    color = color * min(light_accum, vec3<f32>(1.45, 1.38, 1.28));

    // 4. Deep Dark Feathered Fog-of-War over unexplored rooms
    if (fog_en > 0.5) {
        let raw_fog = sample_fog_smooth(world_pos);
        if (raw_fog > 0.005) {
            let mist = fbm4(world_pos * 0.018 + vec2<f32>(time * 0.04, -time * 0.025));
            // Steep smooth curve so unexplored rooms are shrouded in deep, dark mystery
            let fog_alpha = clamp(pow(raw_fog, 0.72) * (0.94 + 0.10 * mist), 0.0, 0.985);
            let dark_mist = vec3<f32>(0.008, 0.011, 0.020) * (0.65 + 0.55 * mist);
            color = mix(color, dark_mist, fog_alpha);
        }
    }

    // Dim live overworld gracefully when a framed cave/house or menu overlay is open
    if (overworld_dim > 0.001) {
        color = color * (1.0 - overworld_dim * 0.65);
    }

    // 5. Optional CRT TV Filter
    if (crt_en > 0.5) {
        let py = uv.y * u.viewport_px.y;
        let px = uv.x * u.viewport_px.x;
        let scanline = 0.88 + 0.12 * sin(py * 3.14159265);
        let triad = i32(floor(px)) % 3;
        var mask = vec3<f32>(0.96, 0.96, 0.96);
        if (triad == 0) { mask = vec3<f32>(1.04, 0.95, 0.95); }
        else if (triad == 1) { mask = vec3<f32>(0.95, 1.04, 0.95); }
        else { mask = vec3<f32>(0.95, 0.95, 1.04); }
        color = color * scanline * mask * crt_vignette * 1.08;
    }

    return vec4<f32>(color, 1.0);
}
"#;

/// Offscreen scene buffer + atmospheric post-processing pipeline.
pub struct SceneCompositor {
    scene_tex: wgpu::Texture,
    scene_view: wgpu::TextureView,
    scene_bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    sampler: wgpu::Sampler,
    post_pipeline: wgpu::RenderPipeline,
    post_uniform_buf: wgpu::Buffer,
    post_uniform_bg: wgpu::BindGroup,
    post_tex_bgl: wgpu::BindGroupLayout,
}

impl SceneCompositor {
    pub fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Self {
        let width = width.max(1);
        let height = height.max(1);

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("oracle-compositor-linear-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });

        let post_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("oracle-post-shader"),
            source: wgpu::ShaderSource::Wgsl(POST_SHADER_SRC.into()),
        });
        let post_u_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("oracle-post-uniform-bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let post_tex_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("oracle-post-tex-bgl"),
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
        let post_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("oracle-post-pl"),
            bind_group_layouts: &[&post_u_bgl, &post_tex_bgl],
            push_constant_ranges: &[],
        });
        let post_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("oracle-post-pipeline"),
            layout: Some(&post_layout),
            vertex: wgpu::VertexState {
                module: &post_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &post_shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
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
        let post_uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("oracle-post-uniform-buf"),
            size: std::mem::size_of::<PostUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let post_uniform_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oracle-post-uniform-bg"),
            layout: &post_u_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: post_uniform_buf.as_entire_binding(),
            }],
        });

        let (scene_tex, scene_view, scene_bind_group) =
            Self::create_scene_target(device, &post_tex_bgl, &sampler, width, height, format);

        Self {
            scene_tex,
            scene_view,
            scene_bind_group,
            width,
            height,
            format,
            sampler,
            post_pipeline,
            post_uniform_buf,
            post_uniform_bg,
            post_tex_bgl,
        }
    }

    fn create_scene_target(
        device: &wgpu::Device,
        bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> (wgpu::Texture, wgpu::TextureView, wgpu::BindGroup) {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("oracle-offscreen-scene-tex"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oracle-offscreen-scene-bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        (tex, view, bg)
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if w == self.width && h == self.height {
            return;
        }
        self.width = w;
        self.height = h;
        let (tex, view, bg) =
            Self::create_scene_target(device, &self.post_tex_bgl, &self.sampler, w, h, self.format);
        self.scene_tex = tex;
        self.scene_view = view;
        self.scene_bind_group = bg;
    }

    pub fn scene_view(&self) -> &wgpu::TextureView {
        &self.scene_view
    }

    /// Composites the offscreen scene texture onto `target_view` with shoreline-mirrored water
    /// reflections, realistic cumulus cloud shadows, deep day/night dynamic lighting, dark
    /// feathered Fog-of-War, and optional CRT TV filter.
    #[allow(clippy::too_many_arguments)]
    pub fn composite_to_target(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        camera: &WidescreenCamera,
        settings: &VisualSettings,
        lights: &[PointLightGpu],
        fog_rooms: &[f32; 256],
    ) {
        let rect = camera.visible_world_rect(self.width, self.height);
        let mut light_arr = [PointLightGpu::default(); MAX_POINT_LIGHTS];
        let count = lights.len().min(MAX_POINT_LIGHTS);
        light_arr[..count].copy_from_slice(&lights[..count]);

        let mut fog_grid = [[0.0f32; 4]; 64];
        for (i, chunk) in fog_rooms.as_chunks::<4>().0.iter().enumerate() {
            fog_grid[i] = *chunk;
        }

        let ambient = if settings.dynamic_lighting {
            settings.ambient_rgb
        } else {
            [1.0, 1.0, 1.0]
        };
        let darkness = if settings.dynamic_lighting {
            settings.darkness
        } else {
            0.0
        };

        let uniforms = PostUniforms {
            cam_min: [rect.min_x, rect.min_y],
            cam_size: [
                (rect.max_x - rect.min_x).max(1.0),
                (rect.max_y - rect.min_y).max(1.0),
            ],
            room_size: [settings.room_w, settings.room_h],
            viewport_px: [self.width as f32, self.height as f32],
            ambient_and_darkness: [ambient[0], ambient[1], ambient[2], darkness],
            fx_flags: [
                settings.time_secs,
                if settings.cloud_shadows { 1.0 } else { 0.0 },
                if settings.fog_of_war { 1.0 } else { 0.0 },
                if settings.crt_filter { 1.0 } else { 0.0 },
            ],
            extra_flags: [
                if settings.water_reflections { 1.0 } else { 0.0 },
                if settings.dynamic_lighting {
                    count as f32
                } else {
                    0.0
                },
                settings.overworld_dim,
                if settings.is_outdoor { 1.0 } else { 0.0 },
            ],
            lights: light_arr,
            fog_grid,
        };
        queue.write_buffer(&self.post_uniform_buf, 0, bytemuck::bytes_of(&uniforms));

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("oracle-post-composite-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.post_pipeline);
        pass.set_bind_group(0, &self.post_uniform_bg, &[]);
        pass.set_bind_group(1, &self.scene_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
