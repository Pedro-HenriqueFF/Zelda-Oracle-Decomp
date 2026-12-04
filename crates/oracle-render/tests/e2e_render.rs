//! Non-manual verification tests for Milestone M3 (`oracle-render`):
//! - Authentic ROM metasprite resolution across both `AZ7E` (Seasons) and `AZ8E` (Ages) for
//!   live enemies, projectiles, pickups, knockback flashes, and cut-bush leaf particles.
//! - Live `ReplaceTile` layout mutation verifying metatile change, `$DB00` collision update,
//!   and re-rendered room RGBA pixel change on real ROM overworld rooms.

use std::path::PathBuf;

use oracle_render::{apply_tile_replacement, resolve_entity_sprite_frame, EntityDrawInfo};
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
fn knockback_flash_tint_alternates_cleanly() {
    let mut info = draw_info(EntityKind::Enemy, ENEMY_OCTOROK, 0, 0, Facing::Down);
    assert_eq!(info.flash_tint(), [1.0, 1.0, 1.0, 1.0]);

    info.invuln_timer = 16;
    let t_even = info.flash_tint();
    info.invuln_timer = 14;
    let t_odd = info.flash_tint();
    assert_ne!(t_even, [1.0, 1.0, 1.0, 1.0]);
    assert_ne!(t_even, t_odd);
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
