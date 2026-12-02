//! Deterministic 60 Hz fixed-timestep gameplay simulation (headless-testable, zero GPU deps).

use oracle_world::WorldRegion;

/// Fixed simulation step matching original 60 Hz feel (with interpolated rendering at any refresh rate).
pub const FIXED_DT_SECS: f64 = 1.0 / 60.0;

/// Fixed-point world position in 24.8 subpixels (256 subpixels per world pixel, matching GBC subpixel feel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorldPos {
    pub x_subpx: i32,
    pub y_subpx: i32,
}

impl WorldPos {
    pub const fn from_pixels(x: i32, y: i32) -> Self {
        Self {
            x_subpx: x << 8,
            y_subpx: y << 8,
        }
    }

    pub fn to_pixels_f32(self) -> (f32, f32) {
        (self.x_subpx as f32 / 256.0, self.y_subpx as f32 / 256.0)
    }
}

/// Fixed-timestep accumulator supporting arbitrary high-refresh display frame deltas.
#[derive(Debug, Clone)]
pub struct SimulationClock {
    accumulator: f64,
    pub tick: u64,
}

impl Default for SimulationClock {
    fn default() -> Self {
        Self::new()
    }
}

impl SimulationClock {
    pub fn new() -> Self {
        Self {
            accumulator: 0.0,
            tick: 0,
        }
    }

    /// Advances the accumulator by `frame_dt_secs` (clamped to avoid spiral of death)
    /// and invokes `step_fn` once per deterministic 60 Hz tick. Returns render interpolation alpha `[0, 1)`.
    pub fn advance(&mut self, frame_dt_secs: f64, mut step_fn: impl FnMut(u64)) -> f32 {
        let clamped_dt = frame_dt_secs.clamp(0.0, 0.25);
        self.accumulator += clamped_dt;
        while self.accumulator >= FIXED_DT_SECS {
            self.accumulator -= FIXED_DT_SECS;
            self.tick += 1;
            step_fn(self.tick);
        }
        (self.accumulator / FIXED_DT_SECS) as f32
    }
}

/// High-level runtime simulation state for an active game session.
#[derive(Debug, Clone)]
pub struct SimSession {
    pub region: WorldRegion,
    pub player_pos: WorldPos,
    pub clock: SimulationClock,
}

impl SimSession {
    pub fn new(region: WorldRegion, start_pos: WorldPos) -> Self {
        Self {
            region,
            player_pos: start_pos,
            clock: SimulationClock::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_timestep_accumulator_steps_deterministically() {
        let mut clock = SimulationClock::new();
        let mut steps = 0;
        let alpha = clock.advance(2.5 * FIXED_DT_SECS, |_| steps += 1);
        assert_eq!(steps, 2);
        assert_eq!(clock.tick, 2);
        assert!((alpha - 0.5).abs() < 1e-4);
    }
}
