//! Native 4-channel Game Boy Color APU synthesizer & Capcom sound sequencer (wired to cpal in Phase 5).

/// Standard GBC APU sample rate for native PC audio output.
pub const DEFAULT_SAMPLE_RATE_HZ: u32 = 48_000;

/// Logical state of the 4 GBC hardware sound channels.
#[derive(Debug, Clone, Default)]
pub struct ApuState {
    pub pulse1_enabled: bool,
    pub pulse2_enabled: bool,
    pub wave_enabled: bool,
    pub noise_enabled: bool,
    pub master_volume: f32,
}

impl ApuState {
    pub fn new() -> Self {
        Self {
            master_volume: 0.75,
            ..Self::default()
        }
    }
}
