//! True widescreen camera and renderer abstractions (wgpu backend wired in Phase 1).

use oracle_world::WorldRect;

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
        let zoom = self.zoom.max(0.1);
        let world_h = DEFAULT_VIEW_HEIGHT_PX / zoom;
        let world_w = world_h * aspect;
        WorldRect {
            min_x: self.center_x - world_w * 0.5,
            min_y: self.center_y - world_h * 0.5,
            max_x: self.center_x + world_w * 0.5,
            max_y: self.center_y + world_h * 0.5,
        }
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
}
