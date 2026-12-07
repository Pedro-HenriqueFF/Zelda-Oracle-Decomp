//! True widescreen camera, per-room isolated wgpu world & sprite renderer,
//! and multi-pass atmospheric compositor (day/night dynamic lighting, water reflections,
//! moving cloud shadows, Fog-of-War, seamless world border expansion, and CRT TV filter).

pub mod compositor;
pub mod dialogue;
pub mod entity_sprites;
pub mod inventory;
pub mod world_renderer;

use oracle_world::WorldRect;
pub use compositor::{PointLightGpu, SceneCompositor, VisualSettings, MAX_POINT_LIGHTS};
pub use dialogue::{DialoguePage, DialogueState, DIALOGUE_BOX_H, DIALOGUE_BOX_W};
pub use inventory::{InventoryIcons, InventorySubscreen, INVENTORY_H, INVENTORY_W};
pub use entity_sprites::{
    apply_tile_replacement, resolve_entity_sprite_frame, EntityDrawInfo, EntitySpriteCache,
    GpuEntitySprite,
};
pub use world_renderer::{
    build_debug_sandbox_layout, region_for_group, DebugSandboxKind, FrameStats, GpuRoomChunk,
    LinkDrawInfo, LoadedCollisionView, SlidingBlockDrawInfo, WorldRenderer, DEBUG_SANDBOX_ROOM_ID,
};

/// Virtual vertical resolution in world pixels (matches classic GBC playfield height while expanding
/// width dynamically for 16:9, 21:9, or arbitrary widescreen aspect ratios).
pub const DEFAULT_VIEW_HEIGHT_PX: f32 = 144.0;

#[derive(Debug, Clone, Copy)]
pub struct WidescreenCamera {
    /// Camera center in continuous world pixels.
    pub center_x: f32,
    pub center_y: f32,
    /// Zoom factor (1.0 = classic vertical scale; < 1.0 zooms out to inspect larger map areas).
    pub zoom: f32,
}

impl Default for WidescreenCamera {
    fn default() -> Self {
        Self {
            center_x: 0.0,
            center_y: 0.0,
            zoom: 1.0,
        }
    }
}

impl WidescreenCamera {
    /// Computes the visible world-space rectangle for a physical window of `viewport_w x viewport_h`.
    pub fn visible_world_rect(&self, viewport_w: u32, viewport_h: u32) -> WorldRect {
        let aspect = if viewport_h == 0 {
            16.0 / 9.0
        } else {
            viewport_w as f32 / viewport_h as f32
        };
        let zoom = self.zoom.max(0.08);
        let world_h = DEFAULT_VIEW_HEIGHT_PX / zoom;
        let world_w = world_h * aspect;
        WorldRect {
            min_x: self.center_x - world_w * 0.5,
            min_y: self.center_y - world_h * 0.5,
            max_x: self.center_x + world_w * 0.5,
            max_y: self.center_y + world_h * 0.5,
        }
    }

    /// Converts a world-space point into logical screen coordinates `(0..screen_w, 0..screen_h)`.
    pub fn world_to_screen(
        &self,
        wx: f32,
        wy: f32,
        screen_w: f32,
        screen_h: f32,
    ) -> (f32, f32) {
        let rect = self.visible_world_rect(screen_w.max(1.0) as u32, screen_h.max(1.0) as u32);
        let sx = (wx - rect.min_x) / (rect.max_x - rect.min_x) * screen_w;
        let sy = (wy - rect.min_y) / (rect.max_y - rect.min_y) * screen_h;
        (sx, sy)
    }

    /// Converts logical screen coordinates `(sx, sy)` into continuous world pixels.
    pub fn screen_to_world(
        &self,
        sx: f32,
        sy: f32,
        screen_w: f32,
        screen_h: f32,
    ) -> (f32, f32) {
        let rect = self.visible_world_rect(screen_w.max(1.0) as u32, screen_h.max(1.0) as u32);
        let wx = rect.min_x + (sx / screen_w.max(1.0)) * (rect.max_x - rect.min_x);
        let wy = rect.min_y + (sy / screen_h.max(1.0)) * (rect.max_y - rect.min_y);
        (wx, wy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widescreen_16_9_expands_horizontal_view() {
        let cam = WidescreenCamera {
            center_x: 1000.0,
            center_y: 500.0,
            zoom: 1.0,
        };
        let rect = cam.visible_world_rect(1920, 1080);
        let width = rect.max_x - rect.min_x;
        let height = rect.max_y - rect.min_y;
        assert!((height - 144.0).abs() < 1e-3);
        assert!((width - 256.0).abs() < 1e-3);
    }

    #[test]
    fn screen_world_roundtrip() {
        let cam = WidescreenCamera {
            center_x: 1520.0,
            center_y: 1728.0,
            zoom: 0.75,
        };
        let (sx, sy) = cam.world_to_screen(1540.0, 1700.0, 1280.0, 720.0);
        let (wx, wy) = cam.screen_to_world(sx, sy, 1280.0, 720.0);
        assert!((wx - 1540.0).abs() < 1e-3);
        assert!((wy - 1700.0).abs() < 1e-3);
    }
}
