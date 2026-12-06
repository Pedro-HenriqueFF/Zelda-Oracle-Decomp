//! Link walk sprites, Link sword-swing poses, and Wooden Sword blade sprites decoded directly
//! from Bank 1A of Oracle of Seasons (AZ7E) and Oracle of Ages (AZ8E) using authentic GBC palettes.

use crate::graphics::{apply_palette_header, Palette, PaletteSet, Tile2bpp};
use crate::rom::{BankAddr, GameId, OracleRom, RomError};
use crate::tables::tables_for;

/// Cardinal facing direction for Link and entities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Facing {
    Up,
    Right,
    Down,
    Left,
}

impl Facing {
    pub const fn index(self) -> usize {
        match self {
            Self::Up => 0,
            Self::Right => 1,
            Self::Down => 2,
            Self::Left => 3,
        }
    }
}

/// Decoded 16x16 RGBA8 Link directional walk frames, 2-pose sword-swing frames, and hand-drawn
/// Wooden Sword blade sprites (4 cardinal + 4 diagonal with slash arc) straight from ROM Bank 1A.
#[derive(Debug, Clone)]
pub struct LinkSprites {
    /// Walk frames: `[dir_idx][walk_frame]` (0=Up, 1=Right, 2=Down, 3=Left; step 0..2).
    pub walk: [[[u8; 16 * 16 * 4]; 2]; 4],
    /// Raised Wooden Shield walk/idle frames directly from Bank `1A` (`1A:4500..1A:46FF`,
    /// byte-for-byte identical in both Seasons & Ages): `[dir_idx][walk_frame]`.
    pub shield_walk: [[[u8; 16 * 16 * 4]; 2]; 4],
    /// Sword-swing windup body poses (`0xAC..0xAF` in `06:593D`): `[dir_idx]`.
    pub swing_windup: [[u8; 16 * 16 * 4]; 4],
    /// Sword-swing mid/thrust/retract body poses (`0xB0..0xB7` in `06:5949`): `[dir_idx]`.
    pub swing_pose: [[u8; 16 * 16 * 4]; 4],
    /// Hand-drawn Wooden Sword sprites decoded directly from `uncomp[0x1A]` (`1A:6DC0` S / `1A:6DE0` A)
    /// and Bank 12 OAM piece lists (`12:4F69..12:5015`):
    /// `0=Up, 1=UpRight, 2=Right, 3=DownRight, 4=Down, 5=DownLeft, 6=Left, 7=UpLeft`.
    pub sword_blades: [[u8; 16 * 16 * 4]; 8],
}

/// Complete per-frame visual state for Link's authentic 17-tick Wooden Sword swing
/// (`06:5D1E` S / `06:5FEF` A + `07:5D92` / `07:600E` + `07:5E79` / `07:60FA`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwordSwingVisual {
    /// Swing phase: `0` = windup (3 ticks), `1` = diagonal slash (3 ticks),
    /// `2` = full thrust (8 ticks), `3` = retract (3 ticks).
    pub phase: u8,
    /// Blade orientation index `0..=7` (`0=Up, 1=UpRight, 2=Right, ..., 7=UpLeft`).
    pub blade_idx: usize,
    /// Sword sprite center offset relative to Link's world center (`07:5E79`).
    pub sword_dx: f32,
    pub sword_dy: f32,
    /// Link body forward lunge offset in pixels (`12:4040..12:4061`, 3 px during phase 2).
    pub body_dx: f32,
    pub body_dy: f32,
    /// True during phase 0 (uses `swing_windup` body sprite instead of `swing_pose`).
    pub use_windup_pose: bool,
    /// True when the sword should draw behind Link's body (Up / UpRight / UpLeft orientations).
    pub sword_behind: bool,
}

/// Authentic Wooden Sword swing total duration in 60 Hz ticks (`06:5D1E`: `3 + 3 + 8 + 3 = 17`).
pub const WOODEN_SWORD_SWING_TICKS: u8 = 17;

impl LinkSprites {
    /// Extracts Link's authentic walk frames, 2-pose sword-swing sprites, and hand-drawn Wooden
    /// Sword blade sprites directly from Bank `0x1A` using `OBJ[tunic_palette_slot]` (`0` = Green).
    pub fn load_from_rom(rom: &OracleRom, tunic_palette_slot: usize) -> Result<Self, RomError> {
        let spec = tables_for(rom.game_id());
        let mut palettes = PaletteSet::default();
        apply_palette_header(rom, spec.base_palette_header, &mut palettes)?;
        let link_pal = palettes.obj[tunic_palette_slot.min(7)];
        let sword_pal = palettes.obj[0]; // Authentic Wooden Sword L1 uses OBJ[0] (`07:5BB4`)

        // Verified directly from Bank 06 table `06:5739` (identical in Seasons & Ages):
        //   [0] Up:    1A:4000 (step A), H-flip (step B)
        //   [1] Right: 1A:4080 H-flipped (oam=01) & 1A:40C0 H-flipped
        //   [2] Down:  1A:4200 (step A), H-flip (step B)
        //   [3] Left:  1A:4080 unflipped (oam=00) & 1A:40C0 unflipped
        let up_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4000), &link_pal, false)?;
        let up_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4000), &link_pal, true)?;
        let left_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4080), &link_pal, false)?;
        let left_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x40C0), &link_pal, false)?;
        let right_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4080), &link_pal, true)?;
        let right_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x40C0), &link_pal, true)?;
        let down_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4200), &link_pal, false)?;
        let down_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4200), &link_pal, true)?;

        // Verified Link Wooden Shield raised walk/idle poses in Bank 1A (identical in both ROMs):
        //   Up:    1A:4600, 1A:4640
        //   Right: 1A:4500 H-flipped, 1A:4540 H-flipped
        //   Down:  1A:4680, 1A:46C0
        //   Left:  1A:4500, 1A:4540
        let shield_up_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4600), &link_pal, false)?;
        let shield_up_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4640), &link_pal, false)?;
        let shield_left_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4500), &link_pal, false)?;
        let shield_left_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4540), &link_pal, false)?;
        let shield_right_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4500), &link_pal, true)?;
        let shield_right_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4540), &link_pal, true)?;
        let shield_down_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4680), &link_pal, false)?;
        let shield_down_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x46C0), &link_pal, false)?;

        // Verified Link sword windup body poses (`06:593D`, `0xAC..0xAF`, identical in both ROMs):
        //   Up: 1A:5000, Down: 1A:5080, Left: 1A:5100, Right: H-flip of 1A:5100
        let windup_up = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x5000), &link_pal, false)?;
        let windup_down = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x5080), &link_pal, false)?;
        let windup_left = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x5100), &link_pal, false)?;
        let windup_right = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x5100), &link_pal, true)?;

        // Verified Link sword mid/thrust/retract poses (`06:5949`, `0xB0..0xB7`, identical in both ROMs):
        //   Up: 1A:5040, Down: 1A:50C0, Left: 1A:42C0, Right: H-flip of 1A:42C0
        let swing_up = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x5040), &link_pal, false)?;
        let swing_down = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x50C0), &link_pal, false)?;
        let swing_left = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x42C0), &link_pal, false)?;
        let swing_right = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x42C0), &link_pal, true)?;

        // Authentic 10-tile hand-drawn Wooden Sword sheet (`uncomp[0x1A]`):
        //   Seasons: 1A:6DC0..6E5F, Ages: 1A:6DE0..6E7F (byte-for-byte identical!)
        //   tiles[0..4] (+0,+2): Horizontal Left blade (`12:4FAB`), H-flip = Right (`12:4FB4`)
        //   tiles[4..6] (+4):    Vertical Up blade (`12:4F69`), V-flip = Down (`12:4F6E`)
        //   tiles[6..10] (+6,+8): Diagonal UpLeft + slash arc (`12:4FF3`), H/V/HV-flips = UR/DL/DR
        let sword_base = match rom.game_id() {
            GameId::Seasons => BankAddr::new(0x1A, 0x6DC0),
            GameId::Ages => BankAddr::new(0x1A, 0x6DE0),
        };
        let sword_left = decode_16x16_obj_hv(rom, sword_base, &sword_pal, false, false)?;
        let sword_right = decode_16x16_obj_hv(rom, sword_base, &sword_pal, true, false)?;
        let sword_up = decode_8x16_centered_v(rom, sword_base.offset(0x40), &sword_pal, false)?;
        let sword_down = decode_8x16_centered_v(rom, sword_base.offset(0x40), &sword_pal, true)?;
        let sword_up_left =
            decode_16x16_obj_hv(rom, sword_base.offset(0x60), &sword_pal, false, false)?;
        let sword_up_right =
            decode_16x16_obj_hv(rom, sword_base.offset(0x60), &sword_pal, true, false)?;
        let sword_down_left =
            decode_16x16_obj_hv(rom, sword_base.offset(0x60), &sword_pal, false, true)?;
        let sword_down_right =
            decode_16x16_obj_hv(rom, sword_base.offset(0x60), &sword_pal, true, true)?;

        Ok(Self {
            walk: [
                [up_a, up_b],
                [right_a, right_b],
                [down_a, down_b],
                [left_a, left_b],
            ],
            shield_walk: [
                [shield_up_a, shield_up_b],
                [shield_right_a, shield_right_b],
                [shield_down_a, shield_down_b],
                [shield_left_a, shield_left_b],
            ],
            swing_windup: [windup_up, windup_right, windup_down, windup_left],
            swing_pose: [swing_up, swing_right, swing_down, swing_left],
            sword_blades: [
                sword_up,
                sword_up_right,
                sword_right,
                sword_down_right,
                sword_down,
                sword_down_left,
                sword_left,
                sword_up_left,
            ],
        })
    }

    pub fn frame_rgba(&self, facing: Facing, step: usize) -> &[u8; 16 * 16 * 4] {
        &self.walk[facing.index()][step & 1]
    }

    pub fn swing_windup_rgba(&self, facing: Facing) -> &[u8; 16 * 16 * 4] {
        &self.swing_windup[facing.index()]
    }

    pub fn swing_pose_rgba(&self, facing: Facing) -> &[u8; 16 * 16 * 4] {
        &self.swing_pose[facing.index()]
    }

    /// Computes Link's authentic 17-tick 4-phase Wooden Sword swing visual state from ROM tables
    /// `06:5D1E` (3 + 3 + 8 + 3 ticks), `07:5D92` (swing angles), `07:5E79` (exact `(dx, dy)`
    /// offsets), and `12:4040..12:4061` (3 px forward body lunge during full thrust).
    pub fn sword_swing_visual(facing: Facing, sword_timer: u8) -> Option<SwordSwingVisual> {
        if sword_timer == 0 {
            return None;
        }
        // `06:5D1E` S / `06:5FEF` A: 3 ticks windup, 3 ticks diagonal, 8 ticks thrust, 3 ticks retract.
        let phase: u8 = match sword_timer {
            15..=255 => 0,
            12..=14 => 1,
            4..=11 => 2,
            1..=3 => 3,
            0 => return None,
        };

        // Exact angles from `07:5D92` S / `07:600E` A, exact `(dx, dy)` offsets from `07:5E79` S /
        // `07:60FA` A, plus `07:5E75` (`sword.z = Link.z - 2`, shifting visual Y up by 2 px):
        let (blade_idx, sword_dx, sword_dy) = match (facing, phase) {
            // Facing Up (`07:5D92`: 02, 41, 80, C0 -> Right -> UpRight -> Up -> Up retract)
            (Facing::Up, 0) => (2, 16.0, -4.0),
            (Facing::Up, 1) => (1, 13.0, -13.0),
            (Facing::Up, 2) => (0, -4.0, -19.0),
            (Facing::Up, _) => (0, -4.0, -12.0),
            // Facing Right (`07:5D96`: 10, 51, 92, D2 -> Up -> UpRight -> Right -> Right retract)
            (Facing::Right, 0) => (0, 0.0, -16.0),
            (Facing::Right, 1) => (1, 13.0, -13.0),
            (Facing::Right, 2) => (2, 19.0, 0.0),
            (Facing::Right, _) => (2, 12.0, 0.0),
            // Facing Down (`07:5D9A`: 26, 65, A4, E4 -> Left -> DownLeft -> Down -> Down retract)
            (Facing::Down, 0) => (6, -15.0, -2.0),
            (Facing::Down, 1) => (5, -13.0, 15.0),
            (Facing::Down, 2) => (4, 3.0, 19.0),
            (Facing::Down, _) => (4, 3.0, 14.0),
            // Facing Left (`07:5D9E`: 30, 77, B6, F6 -> Up -> UpLeft -> Left -> Left retract)
            (Facing::Left, 0) => (0, 0.0, -16.0),
            (Facing::Left, 1) => (7, -13.0, -13.0),
            (Facing::Left, 2) => (6, -19.0, 0.0),
            (Facing::Left, _) => (6, -12.0, 0.0),
        };

        // Authentic 3-pixel forward lunge (`12:4040..12:4061`) during full thrust (phase 2).
        let (body_dx, body_dy) = if phase == 2 {
            match facing {
                Facing::Up => (0.0, -3.0),
                Facing::Right => (3.0, 0.0),
                Facing::Down => (0.0, 3.0),
                Facing::Left => (-3.0, 0.0),
            }
        } else {
            (0.0, 0.0)
        };

        // Draw sword behind Link when pointing upward (`Up`, `UpRight`, `UpLeft`).
        let sword_behind = matches!(blade_idx, 0 | 1 | 7);

        Some(SwordSwingVisual {
            phase,
            blade_idx,
            sword_dx,
            sword_dy,
            body_dx,
            body_dy,
            use_windup_pose: phase == 0,
            sword_behind,
        })
    }

    /// Convenience wrapper returning `(blade_idx, offset_x_px, offset_y_px)` for callers that only
    /// need the sword blade index and position offset.
    pub fn sword_swing_frame(facing: Facing, sword_timer: u8) -> Option<(usize, f32, f32)> {
        Self::sword_swing_visual(facing, sword_timer).map(|v| (v.blade_idx, v.sword_dx, v.sword_dy))
    }
}

/// Decodes a 4-tile (64-byte) GBC 8x16 paired OBJ sprite (`[TL, BL, TR, BR]`) into a 16x16 RGBA8
/// buffer with color index `0` rendered transparent (`alpha = 0`).
pub fn decode_16x16_obj(
    rom: &OracleRom,
    addr: BankAddr,
    pal: &Palette,
    flip_x: bool,
) -> Result<[u8; 16 * 16 * 4], RomError> {
    decode_16x16_obj_hv(rom, addr, pal, flip_x, false)
}

/// Decodes a 4-tile (64-byte) GBC 8x16 paired OBJ sprite with independent H and V flips.
pub fn decode_16x16_obj_hv(
    rom: &OracleRom,
    addr: BankAddr,
    pal: &Palette,
    flip_x: bool,
    flip_y: bool,
) -> Result<[u8; 16 * 16 * 4], RomError> {
    let raw = rom.slice(addr, 64)?;
    let mut tiles = [Tile2bpp::default(); 4];
    for (i, slot) in tiles.iter_mut().enumerate() {
        slot.bytes.copy_from_slice(&raw[i * 16..(i + 1) * 16]);
    }

    let mut rgba = [0u8; 16 * 16 * 4];
    for y in 0..16 {
        let sy = if flip_y { 15 - y } else { y };
        let ty = sy / 8;
        let py = sy % 8;
        for x in 0..16 {
            let sx = if flip_x { 15 - x } else { x };
            let side = sx / 8;
            let px = sx % 8;
            let tile = tiles[side * 2 + ty];
            let color_idx = tile.pixel(px, py, false, false);
            let dst = (y * 16 + x) * 4;
            if color_idx == 0 {
                rgba[dst..dst + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else {
                rgba[dst..dst + 4].copy_from_slice(&pal[color_idx]);
            }
        }
    }
    Ok(rgba)
}

/// Decodes a 2-tile (32-byte) 8x16 GBC OBJ sprite centered horizontally inside a 16x16 RGBA8 buffer.
pub fn decode_8x16_centered(
    rom: &OracleRom,
    addr: BankAddr,
    pal: &Palette,
) -> Result<[u8; 16 * 16 * 4], RomError> {
    decode_8x16_centered_v(rom, addr, pal, false)
}

fn decode_8x16_centered_v(
    rom: &OracleRom,
    addr: BankAddr,
    pal: &Palette,
    flip_y: bool,
) -> Result<[u8; 16 * 16 * 4], RomError> {
    let raw = rom.slice(addr, 32)?;
    let mut top = Tile2bpp::default();
    let mut bot = Tile2bpp::default();
    top.bytes.copy_from_slice(&raw[0..16]);
    bot.bytes.copy_from_slice(&raw[16..32]);

    let mut rgba = [0u8; 16 * 16 * 4];
    for y in 0..16 {
        let sy = if flip_y { 15 - y } else { y };
        let tile = if sy < 8 { top } else { bot };
        let py = sy % 8;
        for x in 0..8 {
            let color_idx = tile.pixel(x, py, false, false);
            if color_idx != 0 {
                let dst = (y * 16 + (x + 4)) * 4;
                rgba[dst..dst + 4].copy_from_slice(&pal[color_idx]);
            }
        }
    }
    Ok(rgba)
}
