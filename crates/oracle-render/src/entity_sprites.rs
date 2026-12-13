//! Pure-CPU & GPU authentic ROM OAM metasprite lookup, knockback flash tinting, and live
//! room tile replacement helpers for `oracle-render`.

use std::collections::HashMap;

use oracle_rom::metasprites::{
    decode_object_sprite_frame, decode_object_sprite_frame_hit_flash, DecodedSpriteFrame,
    SpriteLookupKey,
};
use oracle_rom::objects::ObjectKind;
use oracle_rom::sprites::Facing;
use oracle_rom::world_data::RoomLayout;
use oracle_rom::{GameId, OracleRom};
use oracle_sim::{Entity, EntityKind};

/// Render-ready snapshot of a live simulated entity (interpolated world position + animation &
/// damage flash state).
#[derive(Debug, Clone, Copy)]
pub struct EntityDrawInfo {
    pub kind: EntityKind,
    pub rom_id: u8,
    pub subid: u8,
    pub var03: u8,
    pub state: u8,
    pub anim_frame: u8,
    pub timer: u16,
    pub facing: Facing,
    pub x: f32,
    pub y: f32,
    /// Vertical height above ground in world pixels (`z_subpx / 256.0`).
    pub z: f32,
    pub invuln_timer: u8,
    pub blink_hidden: bool,
}

impl EntityDrawInfo {
    /// Extracts a render-ready `EntityDrawInfo` from a live `oracle_sim::Entity` using render
    /// interpolation `alpha`.
    pub fn from_entity(entity: &Entity, alpha: f32) -> Option<Self> {
        if !entity.alive || !entity.has_position {
            return None;
        }
        // Enemy `0x59` is Capcom's invisible room item-drop watcher; Interaction `0xB6` is an
        // unplanted Gasha Soil Spot (invisible until a Gasha Seed is planted); skip drawing both.
        if (entity.kind == EntityKind::Enemy && entity.rom_id == 0x59)
            || (entity.kind == EntityKind::Interaction && entity.rom_id == 0xB6)
        {
            return None;
        }
        let (x, y) = entity.interpolated_pos(alpha);
        let z = (entity.z_subpx as f32 / 256.0).max(0.0);
        // Pickups blink during their final 90 ticks before despawning (timer >= 270).
        let blink_hidden = entity.kind == EntityKind::Pickup
            && entity.timer >= 270
            && (entity.timer & 2) != 0;

        Some(Self {
            kind: entity.kind,
            rom_id: entity.rom_id,
            subid: entity.subid,
            var03: entity.var03,
            state: entity.state,
            anim_frame: entity.anim_frame,
            timer: entity.timer,
            facing: entity.facing(),
            x,
            y,
            z,
            invuln_timer: entity.invuln_timer,
            blink_hidden,
        })
    }

    /// Maps this entity into the canonical M1 `oracle_rom::metasprites::SpriteLookupKey`.
    pub const fn sprite_key(&self, game: GameId) -> Option<SpriteLookupKey> {
        let obj_kind = match self.kind {
            EntityKind::Enemy if self.rom_id == 0x59 => return None,
            EntityKind::Enemy => ObjectKind::Enemy,
            EntityKind::Interaction | EntityKind::Particle => ObjectKind::Interaction,
            EntityKind::Part | EntityKind::Projectile | EntityKind::Pickup => ObjectKind::Part,
        };
        Some(SpriteLookupKey {
            game,
            kind: obj_kind,
            rom_id: self.rom_id,
            subid: self.subid,
            state: self.state,
            anim_frame: self.anim_frame,
            facing: self.facing,
        })
    }

    /// Returns true on the authentic 4-tick GBC hit-flash palette-swap half-cycle
    /// (`00:2EC5` S / `00:2EE4` A: `bit 2, wFrameCounter == 0` while `invincibilityCounter > 0`).
    pub const fn is_hit_flashing(&self) -> bool {
        self.invuln_timer > 0 && (self.invuln_timer & 4) != 0
    }

    /// Neutral RGBA multiplier — authentic hit-flash uses GBC `OBJ[5]`/`OBJ[2]` palette cycling
    /// (`00:2EC9..00:2ED9` S / `00:2EE8..00:2EF8` A) rather than a multiplicative red tint.
    pub const fn flash_tint(&self) -> [f32; 4] {
        [1.0, 1.0, 1.0, 1.0]
    }
}

/// Decodes an authentic ROM RGBA8 metasprite frame for `info` directly from `rom`, applying
/// Capcom's exact GBC `OBJ[5]`/`OBJ[2]` hit-flash palette swap when `info.is_hit_flashing()`.
pub fn resolve_entity_sprite_frame(
    rom: &OracleRom,
    info: &EntityDrawInfo,
) -> Option<DecodedSpriteFrame> {
    let key = info.sprite_key(rom.game_id())?;
    let hit_flash = info.is_hit_flashing();
    let res = if hit_flash {
        decode_object_sprite_frame_hit_flash(rom, key)
    } else {
        decode_object_sprite_frame(rom, key)
    };
    if let Ok(frame) = res {
        return Some(frame);
    }
    if info.kind == EntityKind::Particle && info.rom_id != 0x00 {
        let fallback_key = SpriteLookupKey {
            game: rom.game_id(),
            kind: ObjectKind::Interaction,
            rom_id: 0x00,
            subid: info.subid.min(1),
            state: 0,
            anim_frame: info.anim_frame,
            facing: Facing::Down,
        };
        if let Ok(frame) = decode_object_sprite_frame(rom, fallback_key) {
            return Some(frame);
        }
    }
    None
}

/// Mutates a single metatile inside a `RoomLayout` (used by live `ReplaceTile` updates and
/// unit-tested independently of GPU buffers). Returns `true` if coordinates were in bounds and
/// the tile changed.
pub fn apply_tile_replacement(
    layout: &mut RoomLayout,
    col: u8,
    row: u8,
    new_tile_id: u8,
) -> bool {
    let c = usize::from(col);
    let r = usize::from(row);
    if c >= layout.width || r >= layout.height {
        return false;
    }
    let idx = r * layout.width + c;
    if layout.tiles[idx] == new_tile_id {
        return false;
    }
    layout.tiles[idx] = new_tile_id;
    true
}

/// GPU-uploaded sprite frame cached per `SpriteLookupKey`.
pub struct GpuEntitySprite {
    _texture: wgpu::Texture,
    pub tex_bind_group: wgpu::BindGroup,
    pub width: u32,
    pub height: u32,
    pub origin_x: i32,
    pub origin_y: i32,
}

/// Lazy GPU texture cache for decoded ROM entity metasprites (enemies, projectiles, pickups,
/// particles, interactions), keyed by `(SpriteLookupKey, hit_flash)` for authentic GBC OBJ
/// palette cycling. Caches misses (`None`) so non-visual triggers never retry ROM decoding.
pub struct EntitySpriteCache {
    cache: HashMap<(SpriteLookupKey, bool), Option<GpuEntitySprite>>,
}

impl Default for EntitySpriteCache {
    fn default() -> Self {
        Self::new()
    }
}

impl EntitySpriteCache {
    pub fn new() -> Self {
        Self {
            cache: HashMap::new(),
        }
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    pub fn get_cached(&self, key: &SpriteLookupKey) -> Option<&GpuEntitySprite> {
        self.cache.get(&(*key, false)).and_then(|opt| opt.as_ref())
    }

    pub fn get_cached_flash(
        &self,
        key: &SpriteLookupKey,
        hit_flash: bool,
    ) -> Option<&GpuEntitySprite> {
        self.cache.get(&(*key, hit_flash)).and_then(|opt| opt.as_ref())
    }

    /// Ensures the GPU sprite texture for `info` is decoded and cached, returning a borrow of the
    /// ready `GpuEntitySprite` (or `None` if the ROM entry has no visible OAM metasprite).
    pub fn get_or_load(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture_bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        rom: &OracleRom,
        info: &EntityDrawInfo,
    ) -> Option<&GpuEntitySprite> {
        let key = info.sprite_key(rom.game_id())?;
        let flash = info.is_hit_flashing();
        self.cache
            .entry((key, flash))
            .or_insert_with(|| {
                resolve_entity_sprite_frame(rom, info).map(|frame| {
                    let texture = device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("oracle-entity-sprite-tex"),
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
                            texture: &texture,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        &frame.rgba,
                        wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(frame.width * 4),
                            rows_per_image: Some(frame.height),
                        },
                        wgpu::Extent3d {
                            width: frame.width,
                            height: frame.height,
                            depth_or_array_layers: 1,
                        },
                    );
                    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                    let tex_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("oracle-entity-sprite-bg"),
                        layout: texture_bgl,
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
                    GpuEntitySprite {
                        _texture: texture,
                        tex_bind_group,
                        width: frame.width,
                        height: frame.height,
                        origin_x: frame.origin_x,
                        origin_y: frame.origin_y,
                    }
                })
            })
            .as_ref()
    }
}
