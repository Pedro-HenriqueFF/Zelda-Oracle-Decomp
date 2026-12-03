//! Native PC True-Widescreen World Explorer for The Legend of Zelda: Oracle of Seasons & Ages.
//! Phase 1 Milestone: renders Holodrum (all 4 seasons), Subrosia, Labrynna (Present & Past),
//! indoors, and dungeons live from your two .gbc ROMs with per-room palette/tileset isolation,
//! live 60 Hz GBC tile animations, and a toggleable F1 egui Dev Inspector.

use std::collections::HashSet;
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use egui::{Color32, FontId, Pos2, Rect, Stroke, StrokeKind};
use oracle_render::{region_for_group, FrameStats, WidescreenCamera, WorldRenderer};
use oracle_rom::{GameId, RomSet};
use oracle_world::{active_rooms_for_rect, RoomCoord};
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
}

const LANDMARKS: &[Landmark] = &[
    Landmark { name: "Horon Village (Maku Gate)", game: GameId::Seasons, group: 0, room: 0xD9 },
    Landmark { name: "Horon Village Square", game: GameId::Seasons, group: 0, room: 0xE8 },
    Landmark { name: "Sunken City", game: GameId::Seasons, group: 0, room: 0x4E },
    Landmark { name: "Temple Remains", game: GameId::Seasons, group: 0, room: 0x24 },
    Landmark { name: "Samasa Desert", game: GameId::Seasons, group: 0, room: 0xDF },
    Landmark { name: "Subrosia Market", game: GameId::Seasons, group: 1, room: 0x35 },
    Landmark { name: "Gnarled Root (D1)", game: GameId::Seasons, group: 4, room: 0x09 },
    Landmark { name: "Lynna City (Maku Tree)", game: GameId::Ages, group: 0, room: 0x78 },
    Landmark { name: "Crescent Island", game: GameId::Ages, group: 0, room: 0xBA },
    Landmark { name: "Symmetry City (Present)", game: GameId::Ages, group: 0, room: 0x13 },
    Landmark { name: "Queen Ambi's Palace (Past)", game: GameId::Ages, group: 1, room: 0x16 },
    Landmark { name: "Spirit's Grave (D1)", game: GameId::Ages, group: 4, room: 0x1E },
];

struct GpuState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    world_renderer: WorldRenderer,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
}

struct ExplorerApp {
    roms: RomSet,
    gpu: Option<GpuState>,
    active_game: GameId,
    active_group: u8,
    active_season: u8,
    camera: WidescreenCamera,
    show_inspector: bool,
    show_room_grid: bool,
    show_collisions: bool,
    show_gbc_guide: bool,
    animate_tiles: bool,
    held_keys: HashSet<KeyCode>,
    dragging: bool,
    last_cursor: Option<(f32, f32)>,
    last_frame: Instant,
    anim_accum_secs: f64,
    last_stats: FrameStats,
}

impl ExplorerApp {
    fn new(roms: RomSet) -> Self {
        let active_game = if roms.seasons.is_some() {
            GameId::Seasons
        } else {
            GameId::Ages
        };
        let mut app = Self {
            roms,
            gpu: None,
            active_game,
            active_group: 0,
            active_season: 0,
            camera: WidescreenCamera {
                center_x: 0.0,
                center_y: 0.0,
                zoom: 0.65,
            },
            show_inspector: true,
            show_room_grid: false,
            show_collisions: false,
            show_gbc_guide: false,
            animate_tiles: true,
            held_keys: HashSet::new(),
            dragging: false,
            last_cursor: None,
            last_frame: Instant::now(),
            anim_accum_secs: 0.0,
            last_stats: FrameStats::default(),
        };
        if active_game == GameId::Seasons {
            app.focus_room(0xD9);
        } else {
            app.focus_room(0x78);
        }
        app
    }

    fn focus_room(&mut self, room_id: u8) {
        let region = region_for_group(self.active_game, self.active_group, self.active_season);
        let (rw, rh) = region.room_pixel_size();
        let coord = RoomCoord::from_room_index(room_id);
        self.camera.center_x = (i32::from(coord.col) * rw) as f32 + rw as f32 * 0.5;
        self.camera.center_y = (i32::from(coord.row) * rh) as f32 + rh as f32 * 0.5;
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

    fn update_and_render(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f64().clamp(0.0, 0.1);
        self.last_frame = now;

        // Smooth keyboard panning (scaled by inverse zoom so screen-space speed feels constant).
        let pan_speed = (220.0 / self.camera.zoom.max(0.1)) * dt as f32;
        if self.held_keys.contains(&KeyCode::KeyW) || self.held_keys.contains(&KeyCode::ArrowUp) {
            self.camera.center_y -= pan_speed;
        }
        if self.held_keys.contains(&KeyCode::KeyS) || self.held_keys.contains(&KeyCode::ArrowDown) {
            self.camera.center_y += pan_speed;
        }
        if self.held_keys.contains(&KeyCode::KeyA) || self.held_keys.contains(&KeyCode::ArrowLeft) {
            self.camera.center_x -= pan_speed;
        }
        if self.held_keys.contains(&KeyCode::KeyD) || self.held_keys.contains(&KeyCode::ArrowRight)
        {
            self.camera.center_x += pan_speed;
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

        let Some(rom) = self.roms.get(self.active_game).cloned() else {
            return;
        };
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };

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

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("oracle-frame-encoder"),
            });

        self.last_stats = gpu.world_renderer.render_world(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            &view,
            &rom,
            self.active_group,
            self.active_season,
            &self.camera,
            gpu.config.width,
            gpu.config.height,
            animate_ticks,
        );

        // Run egui overlays (world-space debug guides + F1 Dev Inspector).
        let raw_input = gpu.egui_state.take_egui_input(&gpu.window);
        let ppp = gpu.window.scale_factor() as f32;
        let screen_w = gpu.config.width as f32 / ppp;
        let screen_h = gpu.config.height as f32 / ppp;

        let region = region_for_group(self.active_game, self.active_group, self.active_season);
        let (room_w, room_h) = region.room_pixel_size();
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

        let mut pending_warp: Option<(GameId, u8, u8)> = None;
        let mut clear_cache = false;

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
                            egui::Align2::LEFT_TOP,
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
                painter.text(
                    Pos2::new(x0 + 4.0, y0 - 15.0),
                    egui::Align2::LEFT_TOP,
                    "Original GBC 160x144 Viewport",
                    FontId::monospace(11.0),
                    Color32::from_rgb(80, 220, 255),
                );
            }

            if self.show_inspector {
                egui::Window::new("Oracle Engine Inspector (F1)")
                    .default_pos(Pos2::new(12.0, 12.0))
                    .default_width(305.0)
                    .show(ctx, |ui| {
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
                                self.active_game = GameId::Seasons;
                            }
                            if self.roms.ages.is_some()
                                && ui
                                    .selectable_label(
                                        self.active_game == GameId::Ages,
                                        "Ages (AZ8E)",
                                    )
                                    .clicked()
                            {
                                self.active_game = GameId::Ages;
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
                            egui::Slider::new(&mut self.camera.zoom, 0.12..=3.0)
                                .logarithmic(true)
                                .text("Zoom"),
                        );

                        ui.separator();
                        ui.checkbox(&mut self.animate_tiles, "Live GBC Tile Animations (60 Hz)");
                        ui.checkbox(&mut self.show_room_grid, "Room Grid & 0xRC IDs");
                        ui.checkbox(&mut self.show_collisions, "Collision Mask Overlay ($DB00)");
                        ui.checkbox(&mut self.show_gbc_guide, "Original 160x144 GBC Frame Guide");

                        ui.separator();
                        ui.collapsing("Quick Landmarks", |ui| {
                            for lm in LANDMARKS {
                                if self.roms.get(lm.game).is_some()
                                    && ui.button(lm.name).clicked()
                                {
                                    pending_warp = Some((lm.game, lm.group, lm.room));
                                }
                            }
                        });

                        ui.separator();
                        ui.label(format!(
                            "Active Chunks: {} | Cached: {}",
                            self.last_stats.active_rooms, self.last_stats.cached_chunks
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
                                    "Hover Room 0x{rid:02X} ({}, {}) | TS=0x{:02X}",
                                    coord.col, coord.row, h.raw_id
                                ));
                                ui.label(format!(
                                    "  GFX=0x{:02X} Uniq=0x{:02X} Pal=0x{:02X} Lay=0x{:02X} LG={}",
                                    h.main_gfx,
                                    h.unique_gfx,
                                    h.palette_header,
                                    h.layout_index,
                                    h.layout_group
                                ));
                                ui.horizontal_wrapped(|ui| {
                                    for pal in &chunk.tileset.palettes.bg {
                                        for c in pal {
                                            let (r, _) = ui.allocate_exact_size(
                                                egui::vec2(7.0, 10.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                r,
                                                0.0,
                                                Color32::from_rgb(c[0], c[1], c[2]),
                                            );
                                        }
                                        ui.add_space(2.0);
                                    }
                                });
                            }
                        }

                        ui.separator();
                        ui.small("Controls: WASD/Arrows or Drag to pan | Scroll to zoom | 1-4 Season | Tab Switch Game | F1 Inspector");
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
                    view: &view,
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

        if let Some((game, group, room)) = pending_warp {
            self.active_game = game;
            self.active_group = group;
            self.focus_room(room);
        }
    }
}

impl ApplicationHandler for ExplorerApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Unified Zelda Oracle Engine — Widescreen World Explorer (Phase 1)")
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
            egui_ctx,
            egui_state,
            egui_renderer,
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
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    match event.state {
                        ElementState::Pressed => {
                            if code == KeyCode::F1 && !event.repeat {
                                self.show_inspector = !self.show_inspector;
                            } else if !consumed_by_egui {
                                self.held_keys.insert(code);
                                if !event.repeat {
                                    match code {
                                        KeyCode::Digit1 => self.active_season = 0,
                                        KeyCode::Digit2 => self.active_season = 1,
                                        KeyCode::Digit3 => self.active_season = 2,
                                        KeyCode::Digit4 => self.active_season = 3,
                                        KeyCode::Tab if self.roms.has_both() => {
                                            self.active_game = match self.active_game {
                                                GameId::Seasons => GameId::Ages,
                                                GameId::Ages => GameId::Seasons,
                                            };
                                        }
                                        KeyCode::Equal | KeyCode::NumpadAdd => {
                                            self.camera.zoom = (self.camera.zoom * 1.25).clamp(0.12, 3.0);
                                        }
                                        KeyCode::Minus | KeyCode::NumpadSubtract => {
                                            self.camera.zoom = (self.camera.zoom / 1.25).clamp(0.12, 3.0);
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
                if !consumed_by_egui {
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
                if self.dragging && !consumed_by_egui {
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
                self.camera.zoom = (self.camera.zoom * factor).clamp(0.12, 3.0);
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
    let mut app = ExplorerApp::new(roms);
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("Window loop error: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
