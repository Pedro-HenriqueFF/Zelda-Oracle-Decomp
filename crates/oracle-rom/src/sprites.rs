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

    pub const fn from_index(idx: u8) -> Self {
        match idx & 3 {
            0 => Self::Up,
            1 => Self::Right,
            2 => Self::Down,
            _ => Self::Left,
        }
    }
}

/// Authentic GBC OAM palette slot used for Link hit-flash (`05:424d` S / `05:428f` A: `ld (hl), $0d` -> `OBJ[5]`).
pub const LINK_HIT_FLASH_PALETTE_SLOT: usize = 5;

/// Decoded 16x16 RGBA8 Link directional walk frames, passive & raised Wooden Shield frames,
/// pushing frames, cliff-ledge jump poses, 3-frame pit-fall & 2-frame water-splash sprites,
/// 2-pose sword-swing frames, and hand-drawn Wooden Sword blade sprites straight from ROM Bank 1A.
#[derive(Debug, Clone)]
pub struct LinkSprites {
    /// Walk frames: `[dir_idx][walk_frame]` (0=Up, 1=Right, 2=Down, 3=Left; step 0..2).
    pub walk: [[[u8; 16 * 16 * 4]; 2]; 4],
    /// Pushing frames (`Anim 0x05`/`0x06`, Bank `06` `0x5C..0x5F` step 0 & `0x88..0x8B` step 1):
    /// `[dir_idx][push_step]` (0=Up, 1=Right, 2=Down, 3=Left).
    pub push: [[[u8; 16 * 16 * 4]; 2]; 4],
    /// Passive Wooden Shield walk/idle frames directly from Bank `06` (`06:5871`/`06:58FB` S,
    /// `06:5AE9`/`06:5B73` A — identical Bank `1A` tiles in both ROMs): `[dir_idx][walk_frame]`.
    pub shield_passive: [[[u8; 16 * 16 * 4]; 2]; 4],
    /// Raised Wooden Shield walk/idle frames directly from Bank `06` (`06:5889`/`06:590D` S,
    /// `06:5B01`/`06:5B85` A — identical Bank `1A` tiles in both ROMs): `[dir_idx][walk_frame]`.
    pub shield_walk: [[[u8; 16 * 16 * 4]; 2]; 4],
    /// 3-frame jump / front-flip poses (`Anim 0x18`, `06:5CD6`: `09 d8, 09 dc, 06 e0` ->
    /// `06:59C1..06:59E4` S / `06:5C39..06:5C5C` A): `[dir_idx][phase 0..3]`.
    pub jump: [[[u8; 16 * 16 * 4]; 3]; 4],
    /// 3-frame falling-into-pit sprites (`Anim 0x0D`, `06:5751..06:5759` -> `1A:4100/4140/4160`).
    pub pit_fall: [[u8; 16 * 16 * 4]; 3],
    /// 2-frame deep-water drowning splash sprites (`Anim 0x0A`/`0x0C`, `06:575A..06:575F` -> `1A:4F40/4F60`).
    pub water_splash: [[u8; 16 * 16 * 4]; 2],
    /// Sword-swing windup body poses (`0xAC..0xAF` in `06:593D`): `[dir_idx]`.
    pub swing_windup: [[u8; 16 * 16 * 4]; 4],
    /// Sword-swing mid/thrust/retract body poses (`0xB0..0xB7` in `06:5949`): `[dir_idx]`.
    pub swing_pose: [[u8; 16 * 16 * 4]; 4],
    /// Hand-drawn Wooden Sword sprites decoded directly from `uncomp[0x1A]` (`1A:6DC0` S / `1A:6DE0` A)
    /// and Bank 12 OAM piece lists (`12:4F69..12:5015`):
    /// `0=Up, 1=UpRight, 2=Right, 3=DownRight, 4=Down, 5=DownLeft, 6=Left, 7=UpLeft`.
    pub sword_blades: [[u8; 16 * 16 * 4]; 8],
    /// Link 1-hand item hold-up pose (`Anim 0x0E`, `06:5748` S / `06:59C0` A -> `1A:4DA0`, `oam=00`).
    pub get_item_1hand: [u8; 16 * 16 * 4],
    /// Link 2-hand item hold-up pose (`Anim 0x0F`, `06:574B` S / `06:59C3` A -> `1A:4DE0`, `oam=04` mirrored).
    pub get_item_2hand: [u8; 16 * 16 * 4],
    /// Power Bracelet grab poses (`06:5841` S: Up `1A:4800`, Right `1A:4840` H, Down `1A:4820`, Left `1A:4840`): `[dir_idx]`.
    pub grab: [[u8; 16 * 16 * 4]; 4],
    /// Power Bracelet pull/lift/throw frame A (`06:59A9` `0xD0..0xD3`: Up `1A:4A40`, Right `1A:4B80` H, Down `1A:4AC0`, Left `1A:4B80`).
    pub pull_a: [[u8; 16 * 16 * 4]; 4],
    /// Power Bracelet pull/lift/throw frame B (`06:59B5` `0xD4..0xD7`: Up `1A:4A80`, Right `1A:4BC0` H, Down `1A:4AE0`, Left `1A:4BC0`).
    pub pull_b: [[u8; 16 * 16 * 4]; 4],
    /// Power Bracelet carrying walk poses (`06:584D`/`06:58D1` S): `[dir_idx][walk_step]`.
    pub carry: [[[u8; 16 * 16 * 4]; 2]; 4],
}

/// Authentic ROM-decoded animation sequences for Track C1 item entities (Bombs, Explosions,
/// 5 Mystical Seeds, and Pegasus Dust) straight from `itemGfxTable` / `itemAnimationTable` /
/// `itemOamDataTable` and `gfxHeaderComp[0x83]` VRAM Bank 1 (`07:4E4A` S / `07:4EA0` A).
#[derive(Debug, Clone)]
pub struct ItemEffectSprites {
    pub bomb: Vec<crate::metasprites::DecodedSpriteFrame>,
    pub explosion: Vec<crate::metasprites::DecodedSpriteFrame>,
    /// Airborne 8x16 seed pods (`item 0x20..=0x24`, `gfx_id = 0x5C`, `anim 0` frame 0).
    pub seed_pods: [crate::metasprites::DecodedSpriteFrame; 5],
    pub ember_flame: Vec<crate::metasprites::DecodedSpriteFrame>,
    pub scent_seed: Vec<crate::metasprites::DecodedSpriteFrame>,
    pub gale_wind: Vec<crate::metasprites::DecodedSpriteFrame>,
    /// Gale Seed tornado across OBJ palettes 0..=3 (`oamFlags = 0x08..=0x0B`) for `07:4F23` shimmer.
    pub gale_wind_palettes: [Vec<crate::metasprites::DecodedSpriteFrame>; 4],
    pub mystery_seed: Vec<crate::metasprites::DecodedSpriteFrame>,
    pub pegasus_burst: Vec<crate::metasprites::DecodedSpriteFrame>,
    pub pegasus_dust: Vec<crate::metasprites::DecodedSpriteFrame>,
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

        // Verified exact Bank 06 (`06:5739` S / `06:59B1` A) Link wall/block pushing sprites:
        //   Step 0 (`0x64..0x67`): Up 1A:4A00 (00), Right 1A:4B00 (01 H), Down 1A:4AA0 (04 mirr), Left 1A:4B00 (00)
        //   Step 1 (`0x90..0x93`): Up 1A:4A40 (00), Right 1A:4B40 (01 H), Down 1A:4AC0 (04 mirr), Left 1A:4B40 (00)
        let push_up_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4A00), &link_pal, false)?;
        let push_up_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4A40), &link_pal, false)?;
        let push_right_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4B00), &link_pal, true)?;
        let push_right_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4B40), &link_pal, true)?;
        let push_down_a = decode_8x16_mirrored(rom, BankAddr::new(0x1A, 0x4AA0), &link_pal)?;
        let push_down_b = decode_8x16_mirrored(rom, BankAddr::new(0x1A, 0x4AC0), &link_pal)?;
        let push_left_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4B00), &link_pal, false)?;
        let push_left_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4B40), &link_pal, false)?;

        // Verified exact Bank 06 (`06:5871`/`06:58FB` S, `06:5AE9`/`06:5B73` A) Passive Wooden
        // Shield walk/idle poses — `oam = 00` (unflipped!) for ALL 4 directions in both ROMs:
        //   Up:    1A:4400, 1A:4440
        //   Right: 1A:4500, 1A:4540
        //   Down:  1A:4480, 1A:44C0
        //   Left:  1A:4080, 1A:40C0 (shield on far side)
        let passive_up_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4400), &link_pal, false)?;
        let passive_up_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4440), &link_pal, false)?;
        let passive_right_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4500), &link_pal, false)?;
        let passive_right_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4540), &link_pal, false)?;
        let passive_down_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4480), &link_pal, false)?;
        let passive_down_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x44C0), &link_pal, false)?;
        let passive_left_a = left_a;
        let passive_left_b = left_b;

        // Verified exact Bank 06 (`06:5889`/`06:590D` S, `06:5B01`/`06:5B85` A) Raised Wooden
        // Shield walk/idle poses — `oam = 00` (unflipped!) for ALL 4 directions in both ROMs:
        //   Up:    1A:4600, 1A:4640
        //   Right: 1A:4780, 1A:47C0
        //   Down:  1A:4680, 1A:46C0
        //   Left:  1A:4700, 1A:4740
        let shield_up_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4600), &link_pal, false)?;
        let shield_up_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4640), &link_pal, false)?;
        let shield_right_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4780), &link_pal, false)?;
        let shield_right_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x47C0), &link_pal, false)?;
        let shield_down_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4680), &link_pal, false)?;
        let shield_down_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x46C0), &link_pal, false)?;
        let shield_left_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4700), &link_pal, false)?;
        let shield_left_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4740), &link_pal, false)?;

        // Verified exact Bank 06 (`06:5CD6`: `09 d8, 09 dc, 06 e0` -> `06:59C1..06:59E4` S,
        // `06:5C39..06:5C5C` A, `12:4000..12:4035` OAM layouts 0..5) 3-frame front-flip jump:
        //   Phase 0 (takeoff): Up 04->1A:4C00, Right 01->1A:4C60 H, Down 05->1A:4C40 MV, Left 00->1A:4C60
        //   Phase 1 (flip):    Up 04->1A:4C20, Right 01->1A:4CA0 H, Down 05->1A:4C00 MV, Left 00->1A:4CA0
        //   Phase 2 (tuck):    Up 04->1A:4C40, Right 02->1A:4C60 V, Down 05->1A:4C20 MV, Left 03->1A:4C60 HV
        let jump_up = [
            decode_8x16_mirrored_v(rom, BankAddr::new(0x1A, 0x4C00), &link_pal, false)?,
            decode_8x16_mirrored_v(rom, BankAddr::new(0x1A, 0x4C20), &link_pal, false)?,
            decode_8x16_mirrored_v(rom, BankAddr::new(0x1A, 0x4C40), &link_pal, false)?,
        ];
        let jump_right = [
            decode_16x16_obj_hv(rom, BankAddr::new(0x1A, 0x4C60), &link_pal, true, false)?,
            decode_16x16_obj_hv(rom, BankAddr::new(0x1A, 0x4CA0), &link_pal, true, false)?,
            decode_16x16_obj_hv(rom, BankAddr::new(0x1A, 0x4C60), &link_pal, false, true)?,
        ];
        let jump_down = [
            decode_8x16_mirrored_v(rom, BankAddr::new(0x1A, 0x4C40), &link_pal, true)?,
            decode_8x16_mirrored_v(rom, BankAddr::new(0x1A, 0x4C00), &link_pal, true)?,
            decode_8x16_mirrored_v(rom, BankAddr::new(0x1A, 0x4C20), &link_pal, true)?,
        ];
        let jump_left = [
            decode_16x16_obj_hv(rom, BankAddr::new(0x1A, 0x4C60), &link_pal, false, false)?,
            decode_16x16_obj_hv(rom, BankAddr::new(0x1A, 0x4CA0), &link_pal, false, false)?,
            decode_16x16_obj_hv(rom, BankAddr::new(0x1A, 0x4C60), &link_pal, true, true)?,
        ];

        // Verified exact Bank 06 (`06:5751..06:5759`, Anim 0x0D `06:5C59`: 16 + 10 + 10 ticks)
        // 3-frame falling-into-pit sprites:
        //   Frame 0: 00 04 41 -> 1A:4100 (16x16)
        //   Frame 1: 06 42 41 -> 1A:4140 (8x16 centered)
        //   Frame 2: 06 62 41 -> 1A:4160 (8x16 centered)
        let pit_0 = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4100), &link_pal, false)?;
        let pit_1 = decode_8x16_centered(rom, BankAddr::new(0x1A, 0x4140), &link_pal)?;
        let pit_2 = decode_8x16_centered(rom, BankAddr::new(0x1A, 0x4160), &link_pal)?;

        // Verified exact Bank 06 (`06:575A..06:575F`, Anim 0x0A/0x0C `06:5C40`)
        // 2-frame deep-water drowning splash sprites (oam=0x12 -> 8x16 H-mirrored to 16x16):
        //   Frame 0: 12 42 4f -> 1A:4F40
        //   Frame 1: 12 62 4f -> 1A:4F60
        let splash_pal = palettes.obj[2]; // Water/blue OBJ palette
        let splash_0 = decode_8x16_mirrored(rom, BankAddr::new(0x1A, 0x4F40), &splash_pal)?;
        let splash_1 = decode_8x16_mirrored(rom, BankAddr::new(0x1A, 0x4F60), &splash_pal)?;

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

        // Verified exact Bank 06 (`06:5748`/`06:574B` S, `06:59C0`/`06:59C3` A) item hold-up poses:
        //   1-hand (`Anim 0x0E`, frame 0x05): `00 a4 4d` -> `1A:4DA0` (16x16 unflipped)
        //   2-hand (`Anim 0x0F`, frame 0x06): `04 e2 4d` -> `1A:4DE0` (8x16 H-mirrored)
        let get_item_1hand = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4DA0), &link_pal, false)?;
        let get_item_2hand = decode_8x16_mirrored(rom, BankAddr::new(0x1A, 0x4DE0), &link_pal)?;

        // Verified exact Bank 06 (`06:5841` S) Power Bracelet grab poses (identical in both ROMs):
        //   Up: 1A:4800 (`oam=04` 8x16 H-mirrored), Right: 1A:4840 (`oam=01` H-flip),
        //   Down: 1A:4820 (`oam=04` 8x16 H-mirrored), Left: 1A:4840 (`oam=00`).
        let grab_up = decode_8x16_mirrored(rom, BankAddr::new(0x1A, 0x4800), &link_pal)?;
        let grab_right = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4840), &link_pal, true)?;
        let grab_down = decode_8x16_mirrored(rom, BankAddr::new(0x1A, 0x4820), &link_pal)?;
        let grab_left = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4840), &link_pal, false)?;

        // Verified exact Bank 06 (`06:59A9..06:59C0` S) Power Bracelet pull/lift/throw poses:
        //   pull_a (`0xD0..0xD3`): Up 1A:4A40, Right 1A:4B80 H, Down 1A:4AC0 mirr, Left 1A:4B80
        //   pull_b (`0xD4..0xD7`): Up 1A:4A80 mirr, Right 1A:4BC0 H, Down 1A:4AE0 mirr, Left 1A:4BC0
        let pull_a = [
            decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4A40), &link_pal, false)?,
            decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4B80), &link_pal, true)?,
            decode_8x16_mirrored(rom, BankAddr::new(0x1A, 0x4AC0), &link_pal)?,
            decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4B80), &link_pal, false)?,
        ];
        let pull_b = [
            decode_8x16_mirrored(rom, BankAddr::new(0x1A, 0x4A80), &link_pal)?,
            decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4BC0), &link_pal, true)?,
            decode_8x16_mirrored(rom, BankAddr::new(0x1A, 0x4AE0), &link_pal)?,
            decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4BC0), &link_pal, false)?,
        ];

        // Verified exact Bank 06 (`06:584D` step 0 / `06:58D1` step 1) Power Bracelet carrying walk:
        //   Up:    1A:4040 (`oam=00`), H-flip (`oam=01`)
        //   Right: 1A:41C0 H (`oam=01`), 1A:5140 H (`oam=01`)
        //   Down:  1A:4180 (`oam=00`), H-flip (`oam=01`)
        //   Left:  1A:41C0 (`oam=00`), 1A:5140 (`oam=00`)
        let carry_up_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4040), &link_pal, false)?;
        let carry_up_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4040), &link_pal, true)?;
        let carry_right_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x41C0), &link_pal, true)?;
        let carry_right_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x5140), &link_pal, true)?;
        let carry_down_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4180), &link_pal, false)?;
        let carry_down_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x4180), &link_pal, true)?;
        let carry_left_a = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x41C0), &link_pal, false)?;
        let carry_left_b = decode_16x16_obj(rom, BankAddr::new(0x1A, 0x5140), &link_pal, false)?;

        Ok(Self {
            walk: [
                [up_a, up_b],
                [right_a, right_b],
                [down_a, down_b],
                [left_a, left_b],
            ],
            push: [
                [push_up_a, push_up_b],
                [push_right_a, push_right_b],
                [push_down_a, push_down_b],
                [push_left_a, push_left_b],
            ],
            shield_passive: [
                [passive_up_a, passive_up_b],
                [passive_right_a, passive_right_b],
                [passive_down_a, passive_down_b],
                [passive_left_a, passive_left_b],
            ],
            shield_walk: [
                [shield_up_a, shield_up_b],
                [shield_right_a, shield_right_b],
                [shield_down_a, shield_down_b],
                [shield_left_a, shield_left_b],
            ],
            jump: [jump_up, jump_right, jump_down, jump_left],
            pit_fall: [pit_0, pit_1, pit_2],
            water_splash: [splash_0, splash_1],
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
            get_item_1hand,
            get_item_2hand,
            grab: [grab_up, grab_right, grab_down, grab_left],
            pull_a,
            pull_b,
            carry: [
                [carry_up_a, carry_up_b],
                [carry_right_a, carry_right_b],
                [carry_down_a, carry_down_b],
                [carry_left_a, carry_left_b],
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

impl ItemEffectSprites {
    /// Decodes all Track C1 item effect animation sequences directly from Bank `3F` `itemGfxTable`,
    /// Bank `07` `itemAnimationTable`, Bank `07` `itemOamDataTable`, `07:543C` (explosion `tile_base = 0x0C`),
    /// and `07:4E4A` S / `07:4EA0` A (seed burst `gfxHeaderComp[0x83]` VRAM Bank 1 table) in both ROMs.
    pub fn load_from_rom(rom: &OracleRom) -> Result<Self, RomError> {
        use crate::metasprites::{decode_item_sprite_sequence, decode_item_sprite_sequence_raw};
        let bomb = decode_item_sprite_sequence(rom, 0x03, 0, None)?.frames;
        // Bomb explosion (`07:543C` S / `07:559F` A): `gfxHeaderComp[0x83]` VRAM Bank 1, `tile_base = 0x0C`, `oamFlags = 0x0A` (`OBJ[2]`).
        let explosion = decode_item_sprite_sequence_raw(rom, 0x03, 1, 0x00, 0x0C, 0x0A)?.frames;

        // Airborne seed pods (`itemGfxTable[0x20..=0x24]`, `gfx_id = 0x5C`, `anim 0` frame 0).
        let pod_0 = decode_item_sprite_sequence(rom, 0x20, 0, None)?
            .frames
            .into_iter()
            .next()
            .ok_or_else(|| RomError::InvalidFormat("empty ember seed pod".into()))?;
        let pod_1 = decode_item_sprite_sequence(rom, 0x21, 0, None)?
            .frames
            .into_iter()
            .next()
            .ok_or_else(|| RomError::InvalidFormat("empty scent seed pod".into()))?;
        let pod_2 = decode_item_sprite_sequence(rom, 0x22, 0, None)?
            .frames
            .into_iter()
            .next()
            .ok_or_else(|| RomError::InvalidFormat("empty pegasus seed pod".into()))?;
        let pod_3 = decode_item_sprite_sequence(rom, 0x23, 0, None)?
            .frames
            .into_iter()
            .next()
            .ok_or_else(|| RomError::InvalidFormat("empty gale seed pod".into()))?;
        let pod_4 = decode_item_sprite_sequence(rom, 0x24, 0, None)?
            .frames
            .into_iter()
            .next()
            .ok_or_else(|| RomError::InvalidFormat("empty mystery seed pod".into()))?;

        // Ground bursts (`07:4E4A` S / `07:4EA0` A in `gfxHeaderComp[0x83]` VRAM Bank 1):
        let ember_flame = decode_item_sprite_sequence_raw(rom, 0x20, 0, 0x00, 0x06, 0x0A)?.frames;
        let scent_seed = decode_item_sprite_sequence_raw(rom, 0x21, 1, 0x00, 0x3C, 0x0B)?.frames;
        let gale_wind = decode_item_sprite_sequence_raw(rom, 0x23, 0, 0x00, 0x28, 0x09)?.frames;
        let gale_wind_palettes = [
            decode_item_sprite_sequence_raw(rom, 0x23, 0, 0x00, 0x28, 0x08)?.frames,
            gale_wind.clone(),
            decode_item_sprite_sequence_raw(rom, 0x23, 0, 0x00, 0x28, 0x0A)?.frames,
            decode_item_sprite_sequence_raw(rom, 0x23, 0, 0x00, 0x28, 0x0B)?.frames,
        ];
        let mystery_seed = decode_item_sprite_sequence_raw(rom, 0x24, 0, 0x00, 0x18, 0x08)?.frames;
        let pegasus_burst = decode_item_sprite_sequence_raw(rom, 0x22, 0, 0x00, 0x18, 0x09)?.frames;
        let pegasus_dust = decode_item_sprite_sequence(rom, 0x1A, 0, None)?.frames;

        Ok(Self {
            bomb,
            explosion,
            seed_pods: [pod_0, pod_1, pod_2, pod_3, pod_4],
            ember_flame,
            scent_seed,
            gale_wind,
            gale_wind_palettes,
            mystery_seed,
            pegasus_burst,
            pegasus_dust,
        })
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

/// Decodes a 2-tile (32-byte) 8x16 GBC OBJ sprite mirrored horizontally onto both halves of a
/// 16x16 RGBA8 buffer (used by Bank 06 symmetrical `oam=0x04` and `oam=0x12` entries).
pub fn decode_8x16_mirrored(
    rom: &OracleRom,
    addr: BankAddr,
    pal: &Palette,
) -> Result<[u8; 16 * 16 * 4], RomError> {
    decode_8x16_mirrored_v(rom, addr, pal, false)
}

/// Decodes a 2-tile (32-byte) 8x16 GBC OBJ sprite mirrored horizontally with optional vertical flip
/// (`oam=0x04` when `flip_y = false`, `oam=0x05` when `flip_y = true`).
pub fn decode_8x16_mirrored_v(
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
                let dst_l = (y * 16 + x) * 4;
                let dst_r = (y * 16 + (15 - x)) * 4;
                rgba[dst_l..dst_l + 4].copy_from_slice(&pal[color_idx]);
                rgba[dst_r..dst_r + 4].copy_from_slice(&pal[color_idx]);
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
