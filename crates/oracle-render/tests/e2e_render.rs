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
        state,
        anim_frame: 0,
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
            (EntityKind::Enemy, ENEMY_PIG_MOBLIN, 0, 0, Facing::Left, "Pig Moblin"),
            (EntityKind::Enemy, ENEMY_ARROW_MOBLIN, 0, 0, Facing::Up, "Arrow Moblin"),
            (EntityKind::Enemy, ENEMY_MASKED_MOBLIN, 0, 0, Facing::Down, "Masked Moblin"),
            (EntityKind::Enemy, ENEMY_ZOL, 0, 0, Facing::Down, "Red Zol"),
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
                opaque_px > 10,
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
