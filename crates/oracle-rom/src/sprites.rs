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

/// Decoded 16x16 RGBA8 Link directional walk frames, sword-swing poses, and Wooden Sword sprites
/// (4 cardinal + 4 diagonal blade orientations) straight from ROM Bank 1A.
#[derive(Debug, Clone)]
pub struct LinkSprites {
    /// Walk frames: `[dir_idx][walk_frame]` (0=Up, 1=Right, 2=Down, 3=Left; step 0..2).
    pub walk: [[[u8; 16 * 16 * 4]; 2]; 4],
    /// Sword-swing Link body poses: `[dir_idx]` (0=Up, 1=Right, 2=Down, 3=Left).
    pub swing_pose: [[u8; 16 * 16 * 4]; 4],
    /// Wooden Sword blade sprites:
    /// `0=Up, 1=UpRight, 2=Right, 3=DownRight, 4=Down, 5=DownLeft, 6=Left, 7=UpLeft`.
    pub sword_blades: [[u8; 16 * 16 * 4]; 8],
}

impl LinkSprites {
    /// Extracts Link's authentic walk frames, sword-swing poses, and Wooden Sword blade sprites
    /// directly from Bank `0x1A` using `OBJ[tunic_palette_slot]` (`0` = Green Tunic).
    pub fn load_from_rom(rom: &OracleRom, tunic_palette_slot: usize) -> Result<Self, RomError> {
        let spec = tables_for(rom.game_id());
        let mut palettes = PaletteSet::default();
        apply_palette_header(rom, spec.base_palette_header, &mut palettes)?;
        let link_pal = palettes.obj[tunic_palette_slot.min(7)];
        let sword_pal = palettes.obj[0]; // Authentic Wooden Sword uses OBJ[0] (black outline, green/brown hilt, pale blade)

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

        // Verified Link sword-swing body poses (identical in both Seasons and Ages):
        //   Up: 1A:5040, Down: 1A:50C0, Left: 1A:5100, Right: H-flip of 1A:5100
        let swing_up = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x5040), &link_pal, false)?;
        let swing_down = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x50C0), &link_pal, false)?;
        let swing_left = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x5100), &link_pal, false)?;
        let swing_right = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x5100), &link_pal, true)?;

        // Verified Wooden Sword vertical blade in Bank 1A (Seasons: 1A:6E00, Ages: 1A:6B20)
        let sword_addr = match rom.game_id() {
            GameId::Seasons => BankAddr::new(0x1A, 0x6E00),
            GameId::Ages => BankAddr::new(0x1A, 0x6B20),
        };
        let sword_up = decode_8x16_centered(rom, sword_addr, &sword_pal)?;
        let sword_right = rotate_90_cw(&sword_up);
        let sword_down = rotate_90_cw(&sword_right);
        let sword_left = rotate_90_cw(&sword_down);
        let sword_up_right = rotate_45_cw(&sword_up);
        let sword_down_right = rotate_90_cw(&sword_up_right);
        let sword_down_left = rotate_90_cw(&sword_down_right);
        let sword_up_left = rotate_90_cw(&sword_down_left);

        Ok(Self {
            walk: [
                [up_a, up_b],
                [right_a, right_b],
                [down_a, down_b],
                [left_a, left_b],
            ],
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

    pub fn swing_pose_rgba(&self, facing: Facing) -> &[u8; 16 * 16 * 4] {
        &self.swing_pose[facing.index()]
    }

    /// Computes `(sword_blade_index_0_to_7, offset_x_px, offset_y_px)` for Link's classic 3-phase
    /// 90-degree Zelda sword swing animation (`sword_timer` counts down from `14` to `1`).
    pub fn sword_swing_frame(facing: Facing, sword_timer: u8) -> Option<(usize, f32, f32)> {
        if sword_timer == 0 {
            return None;
        }
        // Phase 0 (ticks 14..=11): windup 90 deg CCW from facing
        // Phase 1 (ticks 10..=7):  diagonal 45 deg CCW from facing
        // Phase 2 (ticks 6..=1):   full thrust straight ahead in facing direction
        let phase = if sword_timer >= 11 {
            0
        } else if sword_timer >= 7 {
            1
        } else {
            2
        };

        let (blade_idx, ox, oy) = match (facing, phase) {
            // Facing Up: sweeps from Left -> Up-Left -> Up
            (Facing::Up, 0) => (6, -12.0, 0.0),
            (Facing::Up, 1) => (7, -10.0, -10.0),
            (Facing::Up, _) => (0, -2.0, -13.0),
            // Facing Right: sweeps from Up -> Up-Right -> Right
            (Facing::Right, 0) => (0, 0.0, -12.0),
            (Facing::Right, 1) => (1, 10.0, -10.0),
            (Facing::Right, _) => (2, 13.0, 1.0),
            // Facing Down: sweeps from Right -> Down-Right -> Down
            (Facing::Down, 0) => (2, 12.0, 0.0),
            (Facing::Down, 1) => (3, 10.0, 10.0),
            (Facing::Down, _) => (4, 2.0, 13.0),
            // Facing Left: sweeps from Down -> Down-Left -> Left
            (Facing::Left, 0) => (4, 0.0, 12.0),
            (Facing::Left, 1) => (5, -10.0, 10.0),
            (Facing::Left, _) => (6, -13.0, 1.0),
        };
        Some((blade_idx, ox, oy))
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
    let raw = rom.slice(addr, 64)?;
    let mut tiles = [Tile2bpp::default(); 4];
    for (i, slot) in tiles.iter_mut().enumerate() {
        slot.bytes.copy_from_slice(&raw[i * 16..(i + 1) * 16]);
    }

    let mut rgba = [0u8; 16 * 16 * 4];
    for y in 0..16 {
        let ty = y / 8;
        let py = y % 8;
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
    let raw = rom.slice(addr, 32)?;
    let mut top = Tile2bpp::default();
    let mut bot = Tile2bpp::default();
    top.bytes.copy_from_slice(&raw[0..16]);
    bot.bytes.copy_from_slice(&raw[16..32]);

    let mut rgba = [0u8; 16 * 16 * 4];
    for y in 0..16 {
        let tile = if y < 8 { top } else { bot };
        let py = y % 8;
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

fn rotate_90_cw(src: &[u8; 16 * 16 * 4]) -> [u8; 16 * 16 * 4] {
    let mut dst = [0u8; 16 * 16 * 4];
    for y in 0..16 {
        for x in 0..16 {
            let nx = 15 - y;
            let ny = x;
            let s = (y * 16 + x) * 4;
            let d = (ny * 16 + nx) * 4;
            dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    dst
}

fn rotate_45_cw(src: &[u8; 16 * 16 * 4]) -> [u8; 16 * 16 * 4] {
    let mut dst = [0u8; 16 * 16 * 4];
    let c = 7.5f32;
    let cos_a = std::f32::consts::FRAC_1_SQRT_2;
    let sin_a = std::f32::consts::FRAC_1_SQRT_2;
    for y in 0..16 {
        for x in 0..16 {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            // Inverse rotate (-45 deg) to sample nearest crisp pixel from vertical blade
            let sx = (dx * cos_a + dy * sin_a + c).round() as i32;
            let sy = (-dx * sin_a + dy * cos_a + c).round() as i32;
            if (0..16).contains(&sx) && (0..16).contains(&sy) {
                let s = ((sy as usize) * 16 + (sx as usize)) * 4;
                let d = (y * 16 + x) * 4;
                dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
            }
        }
    }
    dst
}
