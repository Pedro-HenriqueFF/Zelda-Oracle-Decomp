//! Non-manual verification tests for Milestone M3 (`oracle-render`):
//! - Authentic ROM metasprite resolution across both `AZ7E` (Seasons) and `AZ8E` (Ages) for
//!   live enemies, projectiles, pickups, knockback flashes, and cut-bush leaf particles.
//! - Live `ReplaceTile` layout mutation verifying metatile change, `$DB00` collision update,
//!   and re-rendered room RGBA pixel change on real ROM overworld rooms.

use std::path::PathBuf;

use oracle_render::{
    apply_tile_replacement, build_debug_sandbox_layout, resolve_entity_sprite_frame,
    DebugSandboxKind, EntityDrawInfo,
};
use oracle_rom::sprites::Facing;
use oracle_rom::tiles_breakable::{load_breakable_tile_rules, WOODEN_SWORD_WEAPON_MASK};
use oracle_rom::world_data::{
    load_room_layout, load_room_tileset_id, load_tileset, render_room_rgba,
};
use oracle_rom::{OracleRom, RomSet};
use oracle_sim::behaviors::{
    ENEMY_ARROW_MOBLIN, ENEMY_GEL, ENEMY_KEESE, ENEMY_MASKED_MOBLIN, ENEMY_OCTOROK,
    ENEMY_PIG_MOBLIN, ENEMY_STALFOS, ENEMY_ZOL, INTERACTION_BUSH_LEAVES, PART_MOBLIN_ARROW,
    PART_OCTOROK_ROCK, PART_PICKUP,
};
use oracle_sim::EntityKind;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn load_both_roms() -> Vec<OracleRom> {
    let roms = RomSet::discover(workspace_root())
        .expect("both Oracle of Seasons (AZ7E) and Oracle of Ages (AZ8E) ROMs must be present");
    assert!(roms.has_both());
    roms.iter().cloned().collect()
}

fn draw_info(kind: EntityKind, rom_id: u8, subid: u8, state: u8, facing: Facing) -> EntityDrawInfo {
    EntityDrawInfo {
        kind,
        rom_id,
        subid,
        var03: 0,
        state,
        anim_frame: 0,
        timer: 0,
        facing,
        x: 80.0,
        y: 64.0,
        z: 0.0,
        invuln_timer: 0,
        blink_hidden: false,
    }
}

#[test]
fn resolves_authentic_rom_sprites_for_all_vertical_slice_entities_in_both_roms() {
    for rom in load_both_roms() {
        let cases: &[(EntityKind, u8, u8, u8, Facing, &str)] = &[
            (EntityKind::Enemy, ENEMY_OCTOROK, 0, 0, Facing::Down, "Octorok Down"),
            (EntityKind::Enemy, ENEMY_OCTOROK, 1, 0, Facing::Right, "Blue Octorok Right"),
            (EntityKind::Enemy, ENEMY_PIG_MOBLIN, 0, 0, Facing::Left, "Sword/Pig Moblin"),
            (EntityKind::Enemy, ENEMY_ARROW_MOBLIN, 0, 0, Facing::Up, "Arrow Moblin"),
            (EntityKind::Enemy, ENEMY_MASKED_MOBLIN, 0, 0, Facing::Down, "Masked Moblin"),
            (EntityKind::Enemy, ENEMY_ZOL, 1, 0, Facing::Down, "Red Zol"),
            (EntityKind::Enemy, ENEMY_GEL, 0, 0, Facing::Down, "Gel"),
            (EntityKind::Enemy, ENEMY_KEESE, 0, 0, Facing::Down, "Keese Rest"),
            (EntityKind::Enemy, ENEMY_KEESE, 0, 1, Facing::Down, "Keese Fly"),
            (EntityKind::Enemy, ENEMY_STALFOS, 0, 0, Facing::Down, "Stalfos"),
            (EntityKind::Projectile, PART_OCTOROK_ROCK, 0, 0, Facing::Right, "Octorok Rock"),
            (EntityKind::Projectile, PART_MOBLIN_ARROW, 0, 0, Facing::Left, "Moblin Arrow"),
            (EntityKind::Pickup, PART_PICKUP, 0x01, 0, Facing::Down, "Heart Pickup"),
            (EntityKind::Pickup, PART_PICKUP, 0x02, 0, Facing::Down, "Green Rupee Pickup"),
            (EntityKind::Pickup, PART_PICKUP, 0x03, 0, Facing::Down, "Blue Rupee Pickup"),
            (EntityKind::Particle, INTERACTION_BUSH_LEAVES, 0, 0, Facing::Down, "Bush Leaves"),
            // Unknown particle IDs must fall back cleanly to cut-bush leaves instead of disappearing.
            (EntityKind::Particle, 0x09, 0, 0, Facing::Down, "Fallback Particle"),
        ];

        for &(kind, rom_id, subid, state, facing, label) in cases {
            let info = draw_info(kind, rom_id, subid, state, facing);
            let frame = resolve_entity_sprite_frame(&rom, &info).unwrap_or_else(|| {
                panic!("{}: expected ROM sprite frame for {label}", rom.game_id())
            });
            assert!(frame.width >= 8 && frame.height >= 8);
            let opaque_px = frame
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 0)
                .count();
            assert!(
                opaque_px >= 8,
                "{}: {label} sprite had too few opaque pixels ({opaque_px})",
                rom.game_id()
            );
        }

        // Invisible item-drop watcher (Enemy 0x59) must NOT resolve a sprite.
        let watcher = draw_info(EntityKind::Enemy, 0x59, 0, 0, Facing::Down);
        assert!(resolve_entity_sprite_frame(&rom, &watcher).is_none());
    }
}

#[test]
fn authentic_gbc_hit_flash_cycles_obj_palette_in_both_roms() {
    for rom in load_both_roms() {
        let mut info = draw_info(EntityKind::Enemy, ENEMY_OCTOROK, 0, 0, Facing::Down);
        // Authentic GBC hit-flash never uses a multiplicative red tint overlay.
        assert_eq!(info.flash_tint(), [1.0, 1.0, 1.0, 1.0]);
        assert!(!info.is_hit_flashing());

        let normal_frame =
            resolve_entity_sprite_frame(&rom, &info).expect("normal Octorok sprite");

        // Exact 4-tick cadence (`bit 2, wFrameCounter` at `00:2EC5` S / `00:2EE4` A).
        info.invuln_timer = 12; // bit 2 set -> flash active (`OBJ[5]`)
        assert!(info.is_hit_flashing());
        assert_eq!(info.flash_tint(), [1.0, 1.0, 1.0, 1.0]);
        let flash_frame =
            resolve_entity_sprite_frame(&rom, &info).expect("hit-flash Octorok sprite");

        assert_eq!(normal_frame.width, flash_frame.width);
        assert_eq!(normal_frame.height, flash_frame.height);
        assert_ne!(
            normal_frame.rgba, flash_frame.rgba,
            "{}: GBC OBJ[5] hit-flash must remap sprite palette pixels",
            rom.game_id()
        );

        info.invuln_timer = 8; // bit 2 clear -> normal palette
        assert!(!info.is_hit_flashing());
    }
}

#[test]
fn debug_mechanics_sandbox_renders_real_rom_tiles_in_both_roms() {
    for rom in load_both_roms() {
        for (kind, group, sample_room) in [
            (
                DebugSandboxKind::Overworld,
                0u8,
                if rom.game_id() == oracle_rom::GameId::Seasons {
                    0xE8u8
                } else {
                    0x77u8
                },
            ),
            (
                DebugSandboxKind::Dungeon,
                4u8,
                if rom.game_id() == oracle_rom::GameId::Seasons {
                    0x0Eu8
                } else {
                    0x1Au8
                },
            ),
        ] {
            let raw_ts = load_room_tileset_id(&rom, group, sample_room).unwrap();
            let tileset = load_tileset(&rom, raw_ts, 0).unwrap();
            let layout = build_debug_sandbox_layout(rom.game_id(), kind);
            let (w, h, rgba) = render_room_rgba(&tileset, &layout);
            assert_eq!(w as usize, layout.width * 16);
            assert_eq!(h as usize, layout.height * 16);
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            if kind == DebugSandboxKind::Dungeon {
                assert!(layout.tiles.contains(&0x1D), "pushable block present");
                assert!(layout.tiles.contains(&0x0C), "floor switch present");
                assert!(layout.tiles.contains(&0xF1), "treasure chest present");
                assert!(layout.tiles.contains(&0x70), "locked door present");
                let (shallow, deep) = if rom.game_id() == oracle_rom::GameId::Seasons {
                    (0xFAu8, 0xFDu8)
                } else {
                    (0xF9u8, 0xFAu8)
                };
                assert!(layout.tiles.contains(&0x08), "unlit torch present");
                assert!(layout.tiles.contains(&0x09), "lit torch present");
                assert!(layout.tiles.contains(&shallow), "dungeon shallow water present");
                assert!(layout.tiles.contains(&deep), "deep water present");
                assert!(layout.tiles.contains(&0xF4), "pit present");
            }
        }
    }
}

#[test]
fn live_replace_tile_updates_layout_collision_and_rendered_pixels_in_both_roms() {
    for rom in load_both_roms() {
        let rules = load_breakable_tile_rules(&rom, 0).expect("load overworld breakable rules");
        let bush_rule = rules
            .iter()
            .copied()
            .find(|r| (r.weapon_mask & WOODEN_SWORD_WEAPON_MASK) != 0 && r.drop_category > 0)
            .expect("expected a cuttable bush rule");

        // Find a real overworld room in Group 0 containing `bush_rule.tile_id`.
        let mut found = None;
        'room_search: for room_id in 0..=255u8 {
            let raw_ts = load_room_tileset_id(&rom, 0, room_id).unwrap();
            let tileset = load_tileset(&rom, raw_ts, 0).unwrap();
            let layout = load_room_layout(&rom, tileset.header.layout_group, room_id).unwrap();
            let mut hit = None;
            for r in 0..layout.height {
                for c in 0..layout.width {
                    if layout.get(c, r) == bush_rule.tile_id {
                        hit = Some((c as u8, r as u8));
                        break;
                    }
                }
                if hit.is_some() {
                    break;
                }
            }
            if let Some((c, r)) = hit {
                found = Some((tileset, layout, c, r));
                break 'room_search;
            }
        }

        let (tileset, mut layout, col, row) = found.unwrap_or_else(|| {
            panic!(
                "{}: expected at least one Group 0 room containing cuttable tile 0x{:02X}",
                rom.game_id(),
                bush_rule.tile_id
            )
        });

        let col_before = tileset.metatiles[usize::from(layout.get(col as usize, row as usize))].collision;
        let (_, _, rgba_before) = render_room_rgba(&tileset, &layout);

        // Apply live `ReplaceTile` update!
        assert!(apply_tile_replacement(
            &mut layout,
            col,
            row,
            bush_rule.replacement_tile_id
        ));
        // Repeating the exact same replacement is a no-op (returns false).
        assert!(!apply_tile_replacement(
            &mut layout,
            col,
            row,
            bush_rule.replacement_tile_id
        ));

        let col_after = tileset.metatiles[usize::from(layout.get(col as usize, row as usize))].collision;
        let (_, _, rgba_after) = render_room_rgba(&tileset, &layout);

        assert_eq!(layout.get(col as usize, row as usize), bush_rule.replacement_tile_id);
        assert_eq!(col_after, 0x00, "{}: cut bush replacement must be walkable", rom.game_id());
        assert_ne!(
            rgba_before, rgba_after,
            "{}: re-rendered room RGBA must change after ReplaceTile",
            rom.game_id()
        );
        // Most bushes are solid (0x0F) before cutting; at minimum collision did not become more solid.
        assert!(col_after <= col_before);
    }
}

#[test]
fn b1_framed_dialogue_box_renders_real_rom_font_both_roms() {
    use oracle_render::{DialogueState, DIALOGUE_BOX_H, DIALOGUE_BOX_W};
    use oracle_rom::chests::{lookup_room_chest, lookup_treasure_object, TREASURE_TEXT_GROUP};
    use oracle_rom::text::{decode_text, RomFont, TextSubstitutions};

    let subs = TextSubstitutions::default();
    for rom in load_both_roms() {
        let font = RomFont::load_from_rom(&rom).expect("load ROM font");

        // Decode a multi-page chest item-get banner from Dungeon 1 in each ROM
        let (group, room_id) = match rom.game_id() {
            oracle_rom::GameId::Seasons => (4u8, 0x06u8), // Wooden Sword chest
            oracle_rom::GameId::Ages => (4u8, 0x1Au8),    // Small Key chest
        };
        let chest = lookup_room_chest(&rom, group, room_id).unwrap().unwrap();
        let info = lookup_treasure_object(&rom, chest.treasure_id, chest.treasure_subid).unwrap();
        let decoded = decode_text(&rom, TREASURE_TEXT_GROUP, info.text_index.unwrap(), &subs).unwrap();

        let mut dlg = DialogueState::default();
        dlg.open(&decoded, true);
        assert!(dlg.active);
        assert!(dlg.pages.len() >= 2, "{} expected multi-page item-get text", rom.game_id());

        // Typewriter reveal starts at 0 chars and advances over ticks
        assert_eq!(dlg.revealed_chars, 0);
        for _ in 0..10 {
            dlg.tick(false);
        }
        assert!(dlg.revealed_chars >= 4);

        // First confirm snaps current page to complete, second confirm advances to page 1
        assert_eq!(dlg.confirm(), None);
        assert!(dlg.is_page_complete());
        let (w, h, rgba) = dlg.render_rgba(&font);
        assert_eq!((w, h), (DIALOGUE_BOX_W, DIALOGUE_BOX_H));
        // Count bright foreground glyph pixels rendered from Bank 1C font
        let bright_px = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 200 && p[1] > 200 && p[3] == 255)
            .count();
        assert!(
            bright_px > 120,
            "{}: expected visible Bank 1C ROM font pixels in dialogue box, got {bright_px}",
            rom.game_id()
        );

        // Advance through all remaining pages until box closes
        let mut safety = 0;
        while dlg.active && safety < 20 {
            let _ = dlg.confirm();
            safety += 1;
        }
        assert!(!dlg.active, "{}: dialogue should close after last page", rom.game_id());
    }
}

#[test]
fn b2_inventory_subscreen_renders_rom_icons_and_swaps_ab_slots_both_roms() {
    use oracle_render::{InventoryIcons, InventorySubscreen, INVENTORY_H, INVENTORY_W};
    use oracle_rom::text::RomFont;
    use oracle_sim::{EquipmentItem, LinkInventory};

    for rom in load_both_roms() {
        let font = RomFont::load_from_rom(&rom).expect("load Bank 1C ROM font");
        let icons = InventoryIcons::load_from_rom(&rom).expect("load ROM inventory icons");

        let mut inv = LinkInventory::default();
        inv.grant_item(EquipmentItem::Bombs, rom.game_id());
        inv.has_dungeon_map = true;
        inv.has_compass = true;

        let mut ui = InventorySubscreen::default();
        // Default: Slot A = Sword, Slot B = Shield. Move cursor to Shield (idx 1) and equip to A -> swaps!
        ui.move_cursor(1, 0);
        assert_eq!(ui.selected_item(), Some(EquipmentItem::Shield));
        assert!(ui.equip_selected_a(&mut inv));
        assert_eq!(inv.slot_a, Some(EquipmentItem::Shield));
        assert_eq!(inv.slot_b, Some(EquipmentItem::Sword));

        // Move cursor to Bombs (idx 2) and equip to B
        ui.move_cursor(1, 0);
        assert_eq!(ui.selected_item(), Some(EquipmentItem::Bombs));
        assert!(ui.equip_selected_b(&mut inv));
        assert_eq!(inv.slot_b, Some(EquipmentItem::Bombs));

        let (w, h, rgba0) = ui.render_rgba(rom.game_id(), &inv, 0b0000_0011, 125, 2, &font, &icons);
        assert_eq!((w, h), (INVENTORY_W, INVENTORY_H));
        assert_eq!(rgba0.len(), (INVENTORY_W * INVENTORY_H * 4) as usize);

        // Toggle to Submenu 1 (Essences & Dungeon Items) and verify distinct ROM background artwork!
        ui.toggle_submenu();
        let (_, _, rgba1) = ui.render_rgba(rom.game_id(), &inv, 0b0000_0011, 125, 2, &font, &icons);
        assert_ne!(rgba0, rgba1, "{}: Submenu 0 and Submenu 1 must render distinct ROM artwork", rom.game_id());
    }
}

fn write_rgba_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }
    fn adler32(data: &[u8]) -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in data {
            a = (a + u32::from(byte)) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    }
    fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let mut crc_buf = Vec::with_capacity(4 + payload.len());
        crc_buf.extend_from_slice(tag);
        crc_buf.extend_from_slice(payload);
        out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
    }

    let mut raw = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0); // Filter type 0 (None)
        let row_start = y * width as usize * 4;
        raw.extend_from_slice(&rgba[row_start..row_start + width as usize * 4]);
    }
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut pos = 0usize;
    while pos < raw.len() {
        let chunk_len = (raw.len() - pos).min(65535);
        let is_last = pos + chunk_len == raw.len();
        zlib.push(u8::from(is_last));
        let len16 = chunk_len as u16;
        zlib.extend_from_slice(&len16.to_le_bytes());
        zlib.extend_from_slice(&(!len16).to_le_bytes());
        zlib.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);

    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(path, png).expect("write composite PNG");
}

#[test]
fn track_c1_visual_composite_gate_both_roms() {
    use oracle_render::{InventoryIcons, InventorySubscreen, INVENTORY_H, INVENTORY_W};
    use oracle_rom::sprites::{ItemEffectSprites, LinkSprites};
    use oracle_rom::text::RomFont;
    use oracle_rom::ui_assets::{decode_seed_hud_icon_16x16, HudAssets};
    use oracle_rom::world_data::{load_room_layout, load_room_tileset_id, load_tileset, render_room_rgba};
    use oracle_sim::{EquipmentItem, LinkInventory, SeedKind};

    let scratch = std::env::var_os("ORACLE_VISUAL_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("target").join("visual_gate"));

    for rom in load_both_roms() {
        let tag = match rom.game_id() {
            oracle_rom::GameId::Seasons => "seasons",
            oracle_rom::GameId::Ages => "ages",
        };
        let font = RomFont::load_from_rom(&rom).expect("ROM font");
        let icons = InventoryIcons::load_from_rom(&rom).expect("inventory icons");
        let hud = HudAssets::load_from_rom(&rom).expect("HUD assets");
        let link_sprites = LinkSprites::load_from_rom(&rom, 0).expect("Link sprites");
        let fx = ItemEffectSprites::load_from_rom(&rom).expect("ItemEffectSprites");

        // 1. Full composite Inventory Subscreen with all Track C1 items & ammo
        let mut inv = LinkInventory::default();
        for item in [
            EquipmentItem::Bombs,
            EquipmentItem::PowerBracelet,
            EquipmentItem::SeedSatchel,
            EquipmentItem::RocsFeather,
        ] {
            inv.grant_item(item, rom.game_id());
        }
        inv.bombs = 20;
        inv.seeds = [20; 5];
        inv.selected_seed = SeedKind::Ember;
        inv.assign_slot_a(EquipmentItem::Bombs);
        inv.assign_slot_b(EquipmentItem::SeedSatchel);

        let ui = InventorySubscreen {
            cursor_index: 4, // Seed Satchel
            ..Default::default()
        };
        let (iw, ih, inv_rgba) = ui.render_rgba(rom.game_id(), &inv, 0x0F, 150, 1, &font, &icons);
        assert_eq!((iw, ih), (INVENTORY_W, INVENTORY_H));
        write_rgba_png(
            &scratch.join(format!("c1_inventory_{tag}.png")),
            iw,
            ih,
            &inv_rgba,
        );

        // 2. Full composite Gameplay Sprite & HUD Sheet over real ROM Overworld room
        let room_id = match rom.game_id() {
            oracle_rom::GameId::Seasons => 0xE8,
            oracle_rom::GameId::Ages => 0x78,
        };
        let ts_id = load_room_tileset_id(&rom, 0, room_id).unwrap();
        let ts = load_tileset(&rom, ts_id, 0).unwrap();
        let layout = load_room_layout(&rom, 0, room_id).unwrap();
        let (rw, rh, mut canvas) = render_room_rgba(&ts, &layout);
        assert_eq!((rw, rh), (160, 128));

        let alpha_blit = |dst: &mut [u8], dx: usize, dy: usize, w: usize, h: usize, src: &[u8]| {
            for y in 0..h {
                for x in 0..w {
                    let s = (y * w + x) * 4;
                    if src[s + 3] == 0 {
                        continue;
                    }
                    let tx = dx + x;
                    let ty = dy + y;
                    if tx < 160 && ty < 128 {
                        let d = (ty * 160 + tx) * 4;
                        dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
                    }
                }
            }
        };

        let alpha_blit_frame = |dst: &mut [u8], cx: i32, cy: i32, f: &oracle_rom::metasprites::DecodedSpriteFrame| {
            let dx0 = cx - f.origin_x;
            let dy0 = cy - f.origin_y;
            for y in 0..f.height as i32 {
                for x in 0..f.width as i32 {
                    let s = ((y as u32 * f.width + x as u32) * 4) as usize;
                    if f.rgba[s + 3] == 0 {
                        continue;
                    }
                    let tx = dx0 + x;
                    let ty = dy0 + y;
                    if (0..160).contains(&tx) && (0..128).contains(&ty) {
                        let d = (ty as usize * 160 + tx as usize) * 4;
                        dst[d..d + 4].copy_from_slice(&f.rgba[s..s + 4]);
                    }
                }
            }
        };

        // Top row: Link Throw (`swing_pose`), Carry Walk (with transparent lifted bush/rock via render_metatile_obj_rgba),
        // Carry Bomb (native 8x16), Jump + HUD A/B slots
        let carry_tid = match rom.game_id() {
            oracle_rom::GameId::Seasons => 0xC0, // Liftable rock
            oracle_rom::GameId::Ages => 0xC5,    // Liftable bush
        };
        let carry_obj = oracle_rom::world_data::render_metatile_obj_rgba(&ts, carry_tid);
        alpha_blit(&mut canvas, 12, 24, 16, 16, &link_sprites.swing_pose[2]);
        alpha_blit(&mut canvas, 36, 24, 16, 16, &link_sprites.carry[2][0]);
        alpha_blit(&mut canvas, 36, 10, 16, 16, &carry_obj);
        alpha_blit(&mut canvas, 62, 24, 16, 16, &link_sprites.carry[2][1]);
        alpha_blit_frame(&mut canvas, 70, 16, &fx.bomb[0]);
        alpha_blit(&mut canvas, 88, 24, 16, 16, &link_sprites.jump[2][1]);

        // Middle row: Bomb, Bomb Flash, Explosion stages 0, 1, 3, 4, 5 (`tile_base = 0x0C`)
        alpha_blit_frame(&mut canvas, 14, 60, &fx.bomb[0]);
        alpha_blit_frame(&mut canvas, 30, 60, &fx.bomb[1]);
        alpha_blit_frame(&mut canvas, 50, 60, &fx.explosion[0]);
        alpha_blit_frame(&mut canvas, 72, 60, &fx.explosion[1]);
        alpha_blit_frame(&mut canvas, 98, 60, &fx.explosion[3]);
        alpha_blit_frame(&mut canvas, 134, 60, &fx.explosion[4]);

        // Bottom row: Seed Pod, Ember Flame, Scent Cloud, Gale Tornado, Mystery Burst, Pegasus Burst, Pegasus Dust
        let ember_flame_f = fx.ember_flame.get(3).unwrap_or(&fx.ember_flame[0]);
        let gale_tornado_f = fx.gale_wind.get(1).unwrap_or(&fx.gale_wind[0]);
        let mystery_f = fx.mystery_seed.get(2).unwrap_or(&fx.mystery_seed[0]);
        let pegasus_f = fx.pegasus_burst.get(2).unwrap_or(&fx.pegasus_burst[0]);
        alpha_blit_frame(&mut canvas, 14, 102, &fx.seed_pods[0]);
        alpha_blit_frame(&mut canvas, 34, 102, ember_flame_f);
        alpha_blit_frame(&mut canvas, 56, 102, &fx.scent_seed[0]);
        alpha_blit_frame(&mut canvas, 78, 102, gale_tornado_f);
        alpha_blit_frame(&mut canvas, 100, 102, mystery_f);
        alpha_blit_frame(&mut canvas, 122, 102, pegasus_f);
        alpha_blit_frame(&mut canvas, 144, 102, &fx.pegasus_dust[0]);

        // HUD A/B slot icons (Bomb + Ember Seed) + digits "20"
        let bomb_icon = oracle_rom::ui_assets::decode_inventory_item_icon_16x16(&rom, 0x03).unwrap();
        let ember_icon = decode_seed_hud_icon_16x16(&rom, 0x20).unwrap();
        alpha_blit(&mut canvas, 120, 16, 16, 16, &bomb_icon);
        alpha_blit(&mut canvas, 120, 32, 8, 8, &hud.digits[2]);
        alpha_blit(&mut canvas, 128, 32, 8, 8, &hud.digits[0]);
        alpha_blit(&mut canvas, 140, 16, 16, 16, &ember_icon);
        alpha_blit(&mut canvas, 140, 32, 8, 8, &hud.digits[2]);
        alpha_blit(&mut canvas, 148, 32, 8, 8, &hud.digits[0]);

        write_rgba_png(
            &scratch.join(format!("c1_sprites_hud_{tag}.png")),
            rw,
            rh,
            &canvas,
        );
    }
}
