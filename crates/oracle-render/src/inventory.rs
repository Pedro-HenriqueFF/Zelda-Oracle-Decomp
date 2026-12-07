//! Authentic original Game Boy Color (`160 × 128`) 3-Submenu Inventory Screen!
//!
//! Decodes the **exact original ROM artwork, olive-green (Seasons) / magenta (Ages) stone-brick
//! borders, crisp white panels, Heart Piece outline, and palettes** directly from the SM83
//! Bank `02` inventory loader (`02:554B..02:55B2` S / `02:5581..02:55E8` A):
//! - **Submenu 0 (`gfxHeaderComp[0x09]`):** 4×4 Equipment Grid (`16` slots, `$CBD0`)
//! - **Submenu 1 (`gfxHeaderComp[0x0A]`):** Secondary / Dungeon Items & Ring Box strip
//! - **Submenu 2 (`gfxHeaderComp[0x0B]`):** 8 Essences Octagon, Heart Pieces (`0/4`), and `SAVE`
//!
//! Uses ONLY authentic ROM tilemaps, `Interaction 0x60` item sprites, and Bank `1C` ROM font
//! glyphs (zero system/TTF fonts).

use std::collections::HashMap;

use oracle_rom::text::RomFont;
use oracle_rom::ui_assets::{
    decode_inventory_cursor_8x16, decode_inventory_item_cell_24x16,
    decode_inventory_item_icon_16x16, decode_seed_hud_icon_16x16, decode_treasure_icon_16x16,
    load_authentic_inventory_bg, HudAssets,
};
use oracle_rom::{GameId, OracleRom};
use oracle_sim::{EquipmentItem, LinkInventory};

/// Native GBC width of the authentic Inventory Subscreen (`20 × 8 = 160` px).
pub const INVENTORY_W: u32 = 160;
/// Native GBC height of the authentic Inventory Subscreen body + description box (`16 × 8 = 128` px).
pub const INVENTORY_H: u32 = 128;

const GRID_COLS: usize = 4;
const GRID_ROWS: usize = 4;
const GRID_SLOTS: usize = GRID_COLS * GRID_ROWS; // Exact 16-slot 4×4 grid (`02:5846`)

/// Exact octagon coordinates `(x, y)` of the 8 Essences inside Submenu 2 (`gfxHeaderComp[0x0B]`),
/// verified directly against `inv_s2.png` / `inv_a2.png` tilemap positions (`rows 3/5/8/10`).
const ESSENCE_OCTAGON_POS: [(usize, usize); 8] = [
    (32, 16), // Essence 1 (top-left)
    (56, 16), // Essence 2 (top-right)
    (72, 32), // Essence 3 (upper-right)
    (72, 56), // Essence 4 (lower-right)
    (56, 72), // Essence 5 (bottom-right)
    (32, 72), // Essence 6 (bottom-left)
    (16, 56), // Essence 7 (lower-left)
    (16, 32), // Essence 8 (upper-left)
];

/// Pre-decoded authentic ROM inventory backgrounds (`0x09`/`0x0A`/`0x0B`) and item sprites.
#[derive(Debug, Clone)]
pub struct InventoryIcons {
    /// Original `160 × 128` RGBA8 ROM background for Submenu 0 (Equipment 4×4 grid, `gfx[0x09]`).
    pub bg_submenu0: Vec<u8>,
    /// Original `160 × 128` RGBA8 ROM background for Submenu 1 (Dungeon Items & Rings, `gfx[0x0A]`).
    pub bg_submenu1: Vec<u8>,
    /// Original `160 × 128` RGBA8 ROM background for Submenu 2 (8 Essences Octagon + Heart + SAVE, `gfx[0x0B]`).
    pub bg_submenu2: Vec<u8>,
    /// Authentic `24 × 16` ROM inventory cells (item icon + `L-1` level badge from `02:5383`).
    pub item_cells: HashMap<EquipmentItem, [u8; 24 * 16 * 4]>,
    /// Authentic `8 × 16` ROM OAM cursor sprites (`02:5937`: `(left_hflip, right_normal)`).
    pub cursor_left: [u8; 8 * 16 * 4],
    pub cursor_right: [u8; 8 * 16 * 4],
    pub dungeon_map: [u8; 16 * 16 * 4],
    pub compass: [u8; 16 * 16 * 4],
    pub boss_key: [u8; 16 * 16 * 4],
    pub small_key: [u8; 16 * 16 * 4],
    /// Authentic 16×16 ROM icons for all 5 Mystical Seeds (`0x20..=0x24`).
    pub seed_icons: [[u8; 16 * 16 * 4]; 5],
    /// Authentic 8×8 ROM digits `0..=9` for Bomb/Seed ammo counts.
    pub digits: [[u8; 8 * 8 * 4]; 10],
}

impl InventoryIcons {
    /// Extracts all 3 authentic ROM submenu backgrounds (`gfx[0x08]/[0x06]/[0x04]/[0x09..=0x0B]`
    /// + `pal[0x0A]`), `24 × 16` item+level cells (`3F:6D63`/`3F:6D87`), and the `02:5937` OAM cursor.
    pub fn load_from_rom(rom: &OracleRom) -> Option<Self> {
        let hud = HudAssets::load_from_rom(rom).ok()?;
        let (_, _, bg_submenu0) = load_authentic_inventory_bg(rom, 0).ok()?;
        let (_, _, bg_submenu1) = load_authentic_inventory_bg(rom, 1).ok()?;
        let (_, _, bg_submenu2) = load_authentic_inventory_bg(rom, 2).ok()?;
        let (cursor_left, cursor_right) = decode_inventory_cursor_8x16(rom)?;
        let game = rom.game_id();

        let mut item_cells = HashMap::new();
        for item in EquipmentItem::ALL {
            let tid = item.treasure_id(game);
            let cell = decode_inventory_item_cell_24x16(rom, tid, 1).unwrap_or_else(|| {
                let fallback = decode_treasure_icon_16x16(rom, tid, 0x00).unwrap_or_else(|| {
                    match item {
                        EquipmentItem::Sword => hud.item_icons[0],
                        EquipmentItem::Shield => hud.item_icons[1],
                        EquipmentItem::RocsFeather | EquipmentItem::Shovel => hud.item_icons[2],
                        _ => hud.item_icons[3],
                    }
                });
                let mut buf = [0u8; 24 * 16 * 4];
                for y in 0..16 {
                    for x in 0..16 {
                        let s = (y * 16 + x) * 4;
                        let d = (y * 24 + x) * 4;
                        buf[d..d + 4].copy_from_slice(&fallback[s..s + 4]);
                    }
                }
                buf
            });
            item_cells.insert(item, cell);
        }
        let dungeon_map = decode_inventory_item_icon_16x16(rom, 0x33)
            .or_else(|| decode_treasure_icon_16x16(rom, 0x33, 0x00))
            .unwrap_or(hud.item_icons[2]);
        let compass = decode_inventory_item_icon_16x16(rom, 0x32)
            .or_else(|| decode_treasure_icon_16x16(rom, 0x32, 0x00))
            .unwrap_or(hud.item_icons[3]);
        let boss_key = decode_inventory_item_icon_16x16(rom, 0x31)
            .or_else(|| decode_treasure_icon_16x16(rom, 0x31, 0x00))
            .unwrap_or(hud.item_icons[1]);
        let small_key = decode_inventory_item_icon_16x16(rom, 0x30)
            .or_else(|| decode_treasure_icon_16x16(rom, 0x30, 0x00))
            .unwrap_or(hud.item_icons[1]);
        let seed_icons = std::array::from_fn(|i| {
            decode_seed_hud_icon_16x16(rom, 0x20 + i as u8).unwrap_or(hud.item_icons[3])
        });

        Some(Self {
            bg_submenu0,
            bg_submenu1,
            bg_submenu2,
            item_cells,
            cursor_left,
            cursor_right,
            dungeon_map,
            compass,
            boss_key,
            small_key,
            seed_icons,
            digits: hud.digits,
        })
    }
}

/// Interactive cursor & 3-page submenu state mirroring `$CBD0` (4×4 grid) and `$CBCF` (`0..=2`).
#[derive(Debug, Clone, Default)]
pub struct InventorySubscreen {
    /// `0` = Equipment (`0x09`), `1` = Secondary/Dungeon/Rings (`0x0A`), `2` = Essences/Hearts/SAVE (`0x0B`).
    pub submenu: u8,
    /// Active cursor slot `0..=15` inside the 4×4 Equipment grid (`$CBD0`).
    pub cursor_index: usize,
    pub blink_tick: u32,
}

impl InventorySubscreen {
    pub fn tick(&mut self) {
        self.blink_tick = self.blink_tick.wrapping_add(1);
    }

    /// Cycles through the 3 authentic GBC submenus (`0 -> 1 -> 2 -> 0`, matching `Select` on GBC).
    pub fn toggle_submenu(&mut self) {
        self.submenu = (self.submenu + 1) % 3;
    }

    pub fn move_cursor(&mut self, dx: i32, dy: i32) {
        let col = (self.cursor_index % GRID_COLS) as i32;
        let row = (self.cursor_index / GRID_COLS) as i32;
        let next_col = (col + dx).rem_euclid(GRID_COLS as i32) as usize;
        let next_row = (row + dy).rem_euclid(GRID_ROWS as i32) as usize;
        self.cursor_index = (next_row * GRID_COLS + next_col) % GRID_SLOTS;
    }

    pub fn selected_item(&self) -> Option<EquipmentItem> {
        EquipmentItem::ALL.get(self.cursor_index).copied()
    }

    /// Assigns the currently highlighted collected item to quick-equip slot A (`Z`/`J`/`Space`).
    pub fn equip_selected_a(&self, inv: &mut LinkInventory) -> bool {
        self.selected_item()
            .is_some_and(|item| inv.assign_slot_a(item))
    }

    /// Assigns the currently highlighted collected item to quick-equip slot B (`X`/`K`).
    pub fn equip_selected_b(&self, inv: &mut LinkInventory) -> bool {
        self.selected_item()
            .is_some_and(|item| inv.assign_slot_b(item))
    }

    /// Renders the authentic original GBC `160 × 128` Inventory Subscreen using the real ROM
    /// tilemap background (`gfx[0x09]` / `[0x0A]` / `[0x0B]`), ROM item sprites, and Bank `1C` font.
    #[allow(clippy::too_many_arguments)]
    pub fn render_rgba(
        &self,
        game: GameId,
        inv: &LinkInventory,
        essences_mask: u8,
        _rupees: u16,
        keys: u8,
        font: &RomFont,
        icons: &InventoryIcons,
    ) -> (u32, u32, Vec<u8>) {
        let w = INVENTORY_W as usize;
        let mut rgba = match self.submenu {
            0 => icons.bg_submenu0.clone(),
            1 => icons.bg_submenu1.clone(),
            _ => icons.bg_submenu2.clone(),
        };

        let ink_black = [16u8, 16, 24, 255];

        match self.submenu {
            0 => {
                // Submenu 0 (`gfx[0x09]`): Exact original 4×4 Equipment Grid (`02:5B0B`: cols 3,7,11,15; rows 1,4,7,10)
                for idx in 0..GRID_SLOTS {
                    let col = idx % GRID_COLS;
                    let row = idx / GRID_COLS;
                    let sx = 24 + col * 32;
                    let sy = 8 + row * 24;

                    if let Some(&item) = EquipmentItem::ALL.get(idx) {
                        if inv.has_item(item) {
                            if item == EquipmentItem::SeedSatchel {
                                blit_16x16(
                                    &mut rgba,
                                    w,
                                    sx,
                                    sy,
                                    &icons.seed_icons[inv.selected_seed.index()],
                                    1.0,
                                );
                                blit_ammo_2digit(&mut rgba, w, sx + 8, sy + 8, inv.selected_seed_count(), &icons.digits);
                            } else {
                                if let Some(cell) = icons.item_cells.get(&item) {
                                    blit_24x16(&mut rgba, w, sx, sy, cell);
                                }
                                if item == EquipmentItem::Bombs {
                                    blit_ammo_2digit(&mut rgba, w, sx + 8, sy + 8, inv.bombs, &icons.digits);
                                }
                            }
                        }
                    }

                    // Authentic ROM OAM cursor (`02:5937`: left H-flipped at `sx - 8`, right at `sx + 24`, `OBJ[2]`)
                    if idx == self.cursor_index {
                        blit_8x16(&mut rgba, w, sx - 8, sy, &icons.cursor_left);
                        blit_8x16(&mut rgba, w, sx + 24, sy, &icons.cursor_right);
                    }
                }

                // Bottom white description box (`y = 104..120`, closed by bottom border at `y = 120..128`)
                let label = match self.selected_item() {
                    Some(EquipmentItem::SeedSatchel) if inv.has_item(EquipmentItem::SeedSatchel) => {
                        inv.selected_seed.label()
                    }
                    Some(item) if inv.has_item(item) => item.label(game),
                    _ => "",
                };
                draw_rom_text_flat(&mut rgba, w, font, 12, 102, label, ink_black);
            }
            1 => {
                // Submenu 1 (`gfx[0x0A]`): Secondary Items, Dungeon Items (upper box) & Rings (lower strip)
                if inv.has_boss_key {
                    blit_16x16(&mut rgba, w, 24, 34, &icons.boss_key, 1.0);
                }
                if keys > 0 {
                    blit_16x16(&mut rgba, w, 52, 34, &icons.small_key, 1.0);
                }
                if inv.has_compass {
                    blit_16x16(&mut rgba, w, 80, 34, &icons.compass, 1.0);
                }
                if inv.has_dungeon_map {
                    blit_16x16(&mut rgba, w, 108, 34, &icons.dungeon_map, 1.0);
                }
                draw_rom_text_flat(&mut rgba, w, font, 12, 102, "ITEMS & RINGS", ink_black);
            }
            _ => {
                // Submenu 2 (`gfx[0x0B]`): `bg_submenu2` ALREADY contains all 8 unique ROM Essences,
                // the `0/4` Heart Piece graphic, and the authentic chunky red-and-gold `SAVE` graphic!
                // Mirror `02:5BD1..02:5BF8`: blank uncollected Essences to crisp white (`#F8F8F8`).
                for (i, &(ex, ey)) in ESSENCE_OCTAGON_POS.iter().enumerate() {
                    let has_ess = (essences_mask & (1u8 << i)) != 0;
                    if !has_ess {
                        for y in 0..16 {
                            for x in 0..16 {
                                put_px(
                                    &mut rgba,
                                    w,
                                    (ex + x) as i32,
                                    (ey + y) as i32,
                                    [248, 248, 248, 255],
                                );
                            }
                        }
                    }
                }

                let title = match game {
                    GameId::Seasons => "ESSENCES",
                    GameId::Ages => "ESSENCES",
                };
                draw_rom_text_flat(&mut rgba, w, font, 12, 102, title, ink_black);
            }
        }

        (INVENTORY_W, INVENTORY_H, rgba)
    }
}

#[inline]
fn put_px(rgba: &mut [u8], w: usize, x: i32, y: i32, color: [u8; 4]) {
    let h = (rgba.len() / (w * 4)) as i32;
    if x >= 0 && y >= 0 && x < w as i32 && y < h {
        let off = ((y as usize) * w + (x as usize)) * 4;
        rgba[off..off + 4].copy_from_slice(&color);
    }
}

fn blit_24x16(rgba: &mut [u8], w: usize, ox: usize, oy: usize, src: &[u8; 24 * 16 * 4]) {
    for y in 0..16 {
        for x in 0..24 {
            let s = (y * 24 + x) * 4;
            if src[s + 3] == 0 {
                continue;
            }
            put_px(
                rgba,
                w,
                (ox + x) as i32,
                (oy + y) as i32,
                [src[s], src[s + 1], src[s + 2], 255],
            );
        }
    }
}

fn blit_8x16(rgba: &mut [u8], w: usize, ox: usize, oy: usize, src: &[u8; 8 * 16 * 4]) {
    for y in 0..16 {
        for x in 0..8 {
            let s = (y * 8 + x) * 4;
            if src[s + 3] == 0 {
                continue;
            }
            put_px(
                rgba,
                w,
                (ox + x) as i32,
                (oy + y) as i32,
                [src[s], src[s + 1], src[s + 2], 255],
            );
        }
    }
}

fn blit_16x16(
    rgba: &mut [u8],
    w: usize,
    ox: usize,
    oy: usize,
    src: &[u8; 16 * 16 * 4],
    alpha: f32,
) {
    for y in 0..16 {
        for x in 0..16 {
            let s = (y * 16 + x) * 4;
            if src[s + 3] == 0 {
                continue;
            }
            let c = [
                (f32::from(src[s]) * alpha) as u8,
                (f32::from(src[s + 1]) * alpha) as u8,
                (f32::from(src[s + 2]) * alpha) as u8,
                255,
            ];
            put_px(rgba, w, (ox + x) as i32, (oy + y) as i32, c);
        }
    }
}

fn draw_rom_text_flat(
    rgba: &mut [u8],
    w: usize,
    font: &RomFont,
    ox: i32,
    oy: i32,
    text: &str,
    fg: [u8; 4],
) {
    for (ci, ch) in text.bytes().enumerate() {
        let px = ox + (ci * RomFont::GLYPH_W) as i32;
        for gy in 0..RomFont::GLYPH_H {
            for gx in 0..RomFont::GLYPH_W {
                if font.glyph_pixel(ch, gx, gy) {
                    put_px(rgba, w, px + gx as i32, oy + gy as i32, fg);
                }
            }
        }
    }
}

fn blit_ammo_2digit(
    rgba: &mut [u8],
    w: usize,
    ox: usize,
    oy: usize,
    count: u8,
    digits: &[[u8; 8 * 8 * 4]; 10],
) {
    let c = count.min(99) as usize;
    let d_tens = c / 10;
    let d_ones = c % 10;
    for (slot, d) in [d_tens, d_ones].into_iter().enumerate() {
        let src = &digits[d];
        for y in 0..8 {
            for x in 0..8 {
                let s = (y * 8 + x) * 4;
                if src[s + 3] == 0 {
                    continue;
                }
                // Inventory background is crisp white (`#F8F8F8`), so render bright digit strokes
                // in crisp GBC ink black (`[16, 16, 24, 255]`) for high-contrast legibility.
                let is_stroke = src[s] > 180 && src[s + 1] > 180 && src[s + 2] > 180;
                if is_stroke {
                    put_px(rgba, w, (ox + slot * 8 + x) as i32, (oy + y) as i32, [16, 16, 24, 255]);
                }
            }
        }
    }
}
