//! Pure-Rust ROM loading, SHA-256 verification, MBC5 bank addressing, Sharp SM83 disassembly,
//! Capcom compression codecs, graphics/palette decoding, and world/room extraction for
//! The Legend of Zelda: Oracle of Ages (AZ8E) and Oracle of Seasons (AZ7E).

pub mod chests;
pub mod compress;
pub mod coverage;
pub mod drops;
pub mod enemies;
pub mod graphics;
pub mod metasprites;
pub mod objects;
pub mod rom;
pub mod scripts;
pub mod sha256;
pub mod sm83;
pub mod sprites;
pub mod tables;
pub mod text;
pub mod tiles_breakable;
pub mod ui_assets;
pub mod warps;
pub mod world_data;

pub use rom::{
    BankAddr, BankStats, GameId, OracleRom, RomError, RomHeader, RomSet, BANK_SIZE,
    EXPECTED_ROM_SIZE, KNOWN_SHA256_AGES_US, KNOWN_SHA256_SEASONS_US,
};

#[cfg(test)]
mod integration_tests {
    use std::collections::HashSet;
    use std::path::PathBuf;

    use super::*;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    #[test]
    fn verifies_local_oracle_roms_if_present() {
        let root = workspace_root();
        let Ok(roms) = RomSet::discover(&root) else {
            return;
        };

        assert!(
            roms.has_both(),
            "expected both Oracle of Seasons and Oracle of Ages .gbc files in workspace root"
        );

        let seasons = roms.seasons.as_ref().unwrap();
        assert_eq!(seasons.game_id(), GameId::Seasons);
        assert_eq!(seasons.header().game_code, "AZ7E");
        assert!(seasons.header().header_checksum_valid);
        assert!(seasons.header().global_checksum_valid);
        assert!(seasons.is_known_clean_dump());

        let ages = roms.ages.as_ref().unwrap();
        assert_eq!(ages.game_id(), GameId::Ages);
        assert_eq!(ages.header().game_code, "AZ8E");
        assert!(ages.header().header_checksum_valid);
        assert!(ages.header().global_checksum_valid);
        assert!(ages.is_known_clean_dump());

        // Entry point at 00:0100 on Game Boy cartridges begins with `nop; jp $0150`.
        for rom in roms.iter() {
            let entry = BankAddr::new(0, 0x0100);
            let insns = sm83::disassemble_range(entry, rom.slice_to_bank_end(entry).unwrap(), 2);
            assert_eq!(insns[0].text, "nop");
            assert!(insns[1].text.starts_with("jp $"));
        }
    }

    #[test]
    fn decodes_all_rooms_and_tilesets_in_both_roms() {
        let root = workspace_root();
        let Ok(roms) = RomSet::discover(&root) else {
            return;
        };

        for rom in roms.iter() {
            let mut seen_tilesets = HashSet::new();
            let seasons_to_test: &[u8] = if rom.game_id() == GameId::Seasons {
                &[0, 1, 2, 3]
            } else {
                &[0]
            };

            // Verify every room across groups 0..=5 (overworlds, subrosia/past, indoors, dungeons).
            for group in 0..=5u8 {
                for room_id in 0..=255u8 {
                    let raw_ts = world_data::load_room_tileset_id(rom, group, room_id)
                        .unwrap_or_else(|e| panic!("{} g{group} r{room_id:02x}: {e}", rom.game_id()));

                    for &season in seasons_to_test {
                        let header = world_data::load_tileset_header(rom, raw_ts, season)
                            .unwrap_or_else(|e| {
                                panic!("{} ts={raw_ts:02x} s={season}: {e}", rom.game_id())
                            });

                        if seen_tilesets.insert((raw_ts, season)) {
                            let loaded = world_data::load_tileset(rom, raw_ts, season)
                                .unwrap_or_else(|e| {
                                    panic!(
                                        "{} load_tileset ts={raw_ts:02x} s={season}: {e}",
                                        rom.game_id()
                                    )
                                });
                            assert_eq!(loaded.metatiles.len(), 256);
                        }

                        let layout =
                            world_data::load_room_layout(rom, header.layout_group, room_id)
                                .unwrap_or_else(|e| {
                                    panic!(
                                        "{} layout lg={} r={room_id:02x}: {e}",
                                        rom.game_id(),
                                        header.layout_group
                                    )
                                });
                        assert!(
                            (layout.width == 10 && layout.height == 8)
                                || (layout.width == 15 && layout.height == 11)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn loads_link_sprites_and_room_warps_from_both_roms() {
        let root = workspace_root();
        let Ok(roms) = RomSet::discover(&root) else {
            return;
        };

        for rom in roms.iter() {
            let link = sprites::LinkSprites::load_from_rom(rom, 0).expect("load Link sprites");
            // Verify non-empty alpha pixels in every directional frame.
            for facing in [
                sprites::Facing::Up,
                sprites::Facing::Right,
                sprites::Facing::Down,
                sprites::Facing::Left,
            ] {
                let frame = link.frame_rgba(facing, 0);
                let opaque = frame.as_chunks::<4>().0.iter().filter(|px| px[3] > 0).count();
                assert!(opaque > 60, "expected visible Link pixels for {facing:?}");
            }

            // Verify warp parsing across all overworld rooms (group 0) without errors.
            let mut total_warps = 0usize;
            for room_id in 0..=255u8 {
                let w = warps::load_room_warps(rom, 0, room_id).expect("parse warps");
                total_warps += w.len();
            }
            assert!(
                total_warps > 40,
                "expected dozens of overworld warps in {}, got {total_warps}",
                rom.game_id()
            );

            // Verify authentic ROM HUD assets & in-game minimaps decode cleanly for both games.
            let hud = ui_assets::HudAssets::load_from_rom(rom).expect("load HUD assets");
            let full_heart_opaque = hud.hearts[4]
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 0)
                .count();
            assert!(full_heart_opaque > 20, "expected visible ROM heart pixels");
            for alt in [false, true] {
                let mm = ui_assets::load_ingame_minimap(rom, alt).expect("load in-game minimap");
                assert!(mm.width >= 112 && mm.height >= 112);
            }
        }
    }

    #[test]
    fn decodes_all_room_objects_in_both_roms() {
        let root = workspace_root();
        let Ok(roms) = RomSet::discover(&root) else {
            return;
        };

        for rom in roms.iter() {
            let mut total_spawns = 0usize;
            let mut enemies = 0usize;
            let mut interactions = 0usize;
            let mut parts = 0usize;
            let mut non_empty_rooms = 0usize;

            for group in 0..8u8 {
                for room_id in 0..=255u8 {
                    let list = objects::load_room_objects(rom, group, room_id).unwrap_or_else(|e| {
                        panic!("{} objects g{group} r{room_id:02X}: {e}", rom.game_id())
                    });
                    if !list.spawns.is_empty() {
                        non_empty_rooms += 1;
                    }
                    for s in &list.spawns {
                        total_spawns += 1;
                        match s.kind {
                            objects::ObjectKind::Enemy => enemies += 1,
                            objects::ObjectKind::Interaction => interactions += 1,
                            objects::ObjectKind::Part => parts += 1,
                        }
                    }
                }
            }

            assert!(
                non_empty_rooms > 400,
                "expected hundreds of populated rooms in {}, got {non_empty_rooms}",
                rom.game_id()
            );
            assert!(
                total_spawns > 2000 && enemies > 500 && interactions > 500 && parts > 100,
                "unexpected object counts in {}: total={total_spawns} enemies={enemies} interactions={interactions} parts={parts}",
                rom.game_id()
            );
        }
    }

    #[test]
    fn parses_enemy_stats_from_both_roms() {
        let root = workspace_root();
        let Ok(roms) = RomSet::discover(&root) else {
            return;
        };

        for rom in roms.iter() {
            // Every valid enemy ID 0..0x80 at subid 0 must resolve cleanly.
            for enemy_id in 0..0x80u8 {
                let stats = enemies::lookup_enemy_stats(rom, enemy_id, 0)
                    .unwrap_or_else(|e| panic!("{} enemy 0x{enemy_id:02X}: {e}", rom.game_id()));
                assert!(stats.oam_flags < 16);
            }

            let octo_red = enemies::lookup_enemy_stats(rom, 0x09, 0).unwrap();
            assert_eq!(octo_red.collision_radius_y, 6);
            assert_eq!(octo_red.collision_radius_x, 6);
            assert_eq!(octo_red.contact_damage_quarter_hearts, 2);
            assert_eq!(octo_red.health, 2);
            assert_eq!(octo_red.oam_tile_base, 0);
            assert_eq!(octo_red.oam_flags, 2);

            let octo_blue = enemies::lookup_enemy_stats(rom, 0x09, 2).unwrap();
            assert_eq!(octo_blue.contact_damage_quarter_hearts, 4);
            assert_eq!(octo_blue.health, 3);
            assert_eq!(octo_blue.oam_flags, 1);

            // 0x0B Leever
            let leever = enemies::lookup_enemy_stats(rom, 0x0B, 0).unwrap();
            assert_eq!(leever.health, 3);
            assert_eq!(leever.contact_damage_quarter_hearts, 4);
            assert_eq!(leever.oam_tile_base, 0x0E);

            // 0x3D Sword/Pig Moblin
            let sword_moblin = enemies::lookup_enemy_stats(rom, 0x3D, 0).unwrap();
            assert_eq!(sword_moblin.health, 3);
            assert_eq!(sword_moblin.contact_damage_quarter_hearts, 6);

            let arrow_moblin = enemies::lookup_enemy_stats(rom, 0x0C, 0).unwrap();
            assert_eq!(arrow_moblin.health, 3);
            assert_eq!(arrow_moblin.contact_damage_quarter_hearts, 4);

            let masked_moblin = enemies::lookup_enemy_stats(rom, 0x20, 0).unwrap();
            assert_eq!(masked_moblin.health, 2);
            assert_eq!(masked_moblin.contact_damage_quarter_hearts, 4);

            // 0x12 Gibdo
            let gibdo = enemies::lookup_enemy_stats(rom, 0x12, 0).unwrap();
            assert_eq!(gibdo.health, 8);
            assert_eq!(gibdo.contact_damage_quarter_hearts, 8);

            // 0x31 Stalfos
            let stalfos = enemies::lookup_enemy_stats(rom, 0x31, 0).unwrap();
            assert_eq!(stalfos.health, 2);
            assert_eq!(stalfos.contact_damage_quarter_hearts, 4);

            let keese = enemies::lookup_enemy_stats(rom, 0x32, 0).unwrap();
            assert_eq!(keese.collision_radius_y, 4);
            assert_eq!(keese.collision_radius_x, 6);
            assert_eq!(keese.health, 1);
            assert_eq!(keese.contact_damage_quarter_hearts, 4);

            // 0x1B Spiny Beetle
            let spiny_beetle = enemies::lookup_enemy_stats(rom, 0x1B, 0).unwrap();
            assert_eq!(spiny_beetle.health, 2);
            assert_eq!(spiny_beetle.contact_damage_quarter_hearts, 4);

            // 0x34 Zol (sub0 Green, sub1 Red) & 0x43 Gel
            let zol_green = enemies::lookup_enemy_stats(rom, 0x34, 0).unwrap();
            assert_eq!(zol_green.health, 2);
            let zol_red = enemies::lookup_enemy_stats(rom, 0x34, 1).unwrap();
            assert_eq!(zol_red.health, 3);
            let gel = enemies::lookup_enemy_stats(rom, 0x43, 0).unwrap();
            assert_eq!(gel.health, 1);
            assert_eq!(gel.contact_damage_quarter_hearts, 4);
        }
    }

    #[test]
    fn parses_item_drops_and_part01_pickups_from_both_roms() {
        let root = workspace_root();
        let Ok(roms) = RomSet::discover(&root) else {
            return;
        };

        for rom in roms.iter() {
            for enemy_id in [0x09u8, 0x0B, 0x0C, 0x20, 0x12, 0x31, 0x32, 0x1B] {
                let spec = drops::lookup_enemy_drop_spec(rom, enemy_id)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{} enemy 0x{enemy_id:02X} drop spec missing", rom.game_id()));
                assert!(spec.prob_mask.iter().any(|&b| b != 0));
                let mut hits = 0usize;
                for p in 0..64u8 {
                    for r in 0..32u8 {
                        if let Some(subid) = spec.resolve_roll(p, r) {
                            assert!(subid <= 0x0F, "unexpected subid 0x{subid:02X}");
                            hits += 1;
                        }
                    }
                }
                assert!(hits > 0, "{} enemy 0x{enemy_id:02X} had zero drop hits", rom.game_id());
            }

            // Tile drop categories 1..=12
            assert!(drops::lookup_tile_drop_spec(rom, 0).unwrap().is_none());
            for cat in 1..=12u8 {
                let spec = drops::lookup_tile_drop_spec(rom, cat).unwrap().unwrap();
                assert!(spec.prob_mask.iter().any(|&b| b != 0));
            }

            // Part 0x01 pickup info
            let fairy = drops::part01_pickup_info(rom, 0x00).unwrap();
            assert_eq!(fairy.kind, drops::DropKind::Fairy);
            assert_eq!(fairy.heal_quarter_hearts, 24);
            assert_eq!(fairy.oam_flags, 2);

            let heart = drops::part01_pickup_info(rom, 0x01).unwrap();
            assert_eq!(heart.kind, drops::DropKind::Heart);
            assert_eq!(heart.heal_quarter_hearts, 4);
            assert_eq!(heart.oam_tile, 2);
            assert_eq!(heart.oam_flags, 5);

            let green_rupee = drops::part01_pickup_info(rom, 0x02).unwrap();
            assert_eq!(green_rupee.kind, drops::DropKind::GreenRupee);
            assert_eq!(green_rupee.rupee_value, 1);
            assert_eq!(green_rupee.oam_tile, 4);
            assert_eq!(green_rupee.oam_flags, 0);

            let blue_rupee = drops::part01_pickup_info(rom, 0x03).unwrap();
            assert_eq!(blue_rupee.kind, drops::DropKind::BlueRupee);
            assert_eq!(blue_rupee.rupee_value, 5);
            assert_eq!(blue_rupee.oam_tile, 6);
            assert_eq!(blue_rupee.oam_flags, 5);

            let bombs = drops::part01_pickup_info(rom, 0x04).unwrap();
            assert_eq!(bombs.kind, drops::DropKind::Bombs);
            assert_eq!(bombs.ammo_amount, 4);

            for seed_subid in 0x05..=0x09u8 {
                let seed = drops::part01_pickup_info(rom, seed_subid).unwrap();
                assert_eq!(seed.ammo_amount, 5);
            }

            let big_rupee = drops::part01_pickup_info(rom, 0x0F).unwrap();
            assert_eq!(big_rupee.rupee_value, 100);
        }
    }

    #[test]
    fn parses_breakable_tiles_and_wooden_sword_probes_from_both_roms() {
        let root = workspace_root();
        let Ok(roms) = RomSet::discover(&root) else {
            return;
        };

        for rom in roms.iter() {
            for group in 0..6u8 {
                let rules = tiles_breakable::load_breakable_tile_rules(rom, group)
                    .unwrap_or_else(|e| panic!("{} group {group}: {e}", rom.game_id()));
                assert!(!rules.is_empty());
            }

            let (bush_id, grass_id, flower_id, repl_ground, repl_cut_grass) = match rom.game_id() {
                GameId::Seasons => (0xC4u8, 0xC5u8, 0xC8u8, 0x04u8, 0xE6u8),
                GameId::Ages => (0xC5u8, 0xC9u8, 0xC8u8, 0x3Au8, 0xD7u8),
            };

            let bush = tiles_breakable::lookup_breakable_tile(rom, 0, bush_id)
                .unwrap()
                .expect("overworld bush rule");
            assert_ne!(bush.weapon_mask & tiles_breakable::WOODEN_SWORD_WEAPON_MASK, 0);
            assert_eq!(bush.drop_category, 1);
            assert_eq!(bush.particle_interaction_id, Some(0x00));
            assert_eq!(bush.replacement_tile_id, repl_ground);

            let grass = tiles_breakable::lookup_breakable_tile(rom, 0, grass_id)
                .unwrap()
                .expect("overworld grass rule");
            assert_ne!(grass.weapon_mask & tiles_breakable::WOODEN_SWORD_WEAPON_MASK, 0);
            assert_eq!(grass.sfx_id, Some(tiles_breakable::BREAK_TILE_SFX_ID));
            assert_eq!(grass.particle_interaction_id, Some(0x00));
            assert_eq!(grass.replacement_tile_id, repl_cut_grass);

            let flower = tiles_breakable::lookup_breakable_tile(rom, 0, flower_id)
                .unwrap()
                .expect("overworld flower rule");
            assert_ne!(flower.weapon_mask & tiles_breakable::WOODEN_SWORD_WEAPON_MASK, 0);
            assert_eq!(flower.particle_interaction_id, Some(0x00));
            assert_eq!(flower.replacement_tile_id, repl_ground);

            for facing in [
                sprites::Facing::Up,
                sprites::Facing::Right,
                sprites::Facing::Down,
                sprites::Facing::Left,
            ] {
                for phase in 0..=2u8 {
                    let (mask, probes) =
                        tiles_breakable::wooden_sword_tile_probes(rom, facing, phase).unwrap();
                    assert_eq!(mask, tiles_breakable::WOODEN_SWORD_WEAPON_MASK);
                    assert_eq!(probes.len(), 1);
                    assert!(probes[0].offset_x != 0 || probes[0].offset_y != 0);
                }
                let (_, sweep) =
                    tiles_breakable::wooden_sword_tile_probes(rom, facing, 3).unwrap();
                assert_eq!(sweep.len(), 3);
            }

            for pose in 0..12u8 {
                let hb = tiles_breakable::wooden_sword_hitbox(rom, pose).unwrap();
                assert!(hb.radius_x > 0 && hb.radius_y > 0);
            }
        }
    }

    #[test]
    fn decodes_vertical_slice_metasprites_from_both_roms() {
        let root = workspace_root();
        let Ok(roms) = RomSet::discover(&root) else {
            return;
        };

        let facings = [
            sprites::Facing::Up,
            sprites::Facing::Right,
            sprites::Facing::Down,
            sprites::Facing::Left,
        ];

        for rom in roms.iter() {
            let assert_nonempty_seq = |seq: &metasprites::SpriteSequence, label: &str| {
                assert!(
                    !seq.frames.is_empty(),
                    "{} {label} produced empty sequence",
                    rom.game_id()
                );
                for (i, frame) in seq.frames.iter().enumerate() {
                    assert_eq!(
                        frame.rgba.len(),
                        (frame.width * frame.height * 4) as usize,
                        "{} {label} frame {i} byte length mismatch",
                        rom.game_id()
                    );
                    let opaque = frame.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
                    let transparent =
                        frame.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] == 0).count();
                    assert!(
                        opaque > 4 && transparent > 0,
                        "{} {label} frame {i} opaque={opaque} transparent={transparent}",
                        rom.game_id()
                    );
                }
            };

            // Directional enemies (Octorok 0x09, Arrow Moblin 0x0C, Masked Moblin 0x20, Sword Moblin 0x3D)
            for enemy_id in [0x09u8, 0x0C, 0x20, 0x3D] {
                for &facing in &facings {
                    let seq = metasprites::load_object_sprite_sequence(
                        rom,
                        objects::ObjectKind::Enemy,
                        enemy_id,
                        0,
                        0,
                        facing,
                    )
                    .unwrap();
                    assert_nonempty_seq(&seq, &format!("enemy 0x{enemy_id:02X} {facing:?}"));
                }
            }

            // Non-directional enemies (Leever 0x0B, Gibdo 0x12, Spiny Beetle 0x1B, Stalfos 0x31, Keese 0x32, Zol 0x34, Gel 0x43)
            for (enemy_id, states) in [
                (0x0Bu8, &[0u8, 1, 2][..]),
                (0x12, &[0][..]),
                (0x1B, &[0][..]),
                (0x31, &[0, 1][..]),
                (0x32, &[0, 1][..]),
                (0x34, &[0][..]),
                (0x43, &[0][..]),
            ] {
                for &state in states {
                    let seq = metasprites::load_object_sprite_sequence(
                        rom,
                        objects::ObjectKind::Enemy,
                        enemy_id,
                        0,
                        state,
                        sprites::Facing::Down,
                    )
                    .unwrap();
                    assert_nonempty_seq(&seq, &format!("enemy 0x{enemy_id:02X} state={state}"));
                }
            }

            // Stalfos (0x31) only has 2 animation pointers (0, 1); state=2 must clamp to state=1 and NOT bleed into Keese (0x32)
            let stalfos_s1 = metasprites::load_object_sprite_sequence(
                rom,
                objects::ObjectKind::Enemy,
                0x31,
                0,
                1,
                sprites::Facing::Down,
            )
            .unwrap();
            let stalfos_s2 = metasprites::load_object_sprite_sequence(
                rom,
                objects::ObjectKind::Enemy,
                0x31,
                0,
                2,
                sprites::Facing::Down,
            )
            .unwrap();
            let keese_s0 = metasprites::load_object_sprite_sequence(
                rom,
                objects::ObjectKind::Enemy,
                0x32,
                0,
                0,
                sprites::Facing::Down,
            )
            .unwrap();
            assert_eq!(stalfos_s2, stalfos_s1);
            assert_ne!(stalfos_s2, keese_s0);

            // Pickups (Part 0x01: Fairy, Heart, Green/Blue Rupee, Bombs, Seeds)
            for subid in 0x00..=0x09u8 {
                let seq = metasprites::load_object_sprite_sequence(
                    rom,
                    objects::ObjectKind::Part,
                    0x01,
                    subid,
                    0,
                    sprites::Facing::Down,
                )
                .unwrap();
                assert_nonempty_seq(&seq, &format!("Part 0x01 subid 0x{subid:02X}"));
            }

            // Octorok Rock (Part 0x18)
            let rock = metasprites::load_object_sprite_sequence(
                rom,
                objects::ObjectKind::Part,
                0x18,
                0,
                0,
                sprites::Facing::Down,
            )
            .unwrap();
            assert_nonempty_seq(&rock, "Part 0x18 Rock");

            // Moblin Arrow (Part 0x1A) across all 4 facings
            for &facing in &facings {
                let arrow = metasprites::load_object_sprite_sequence(
                    rom,
                    objects::ObjectKind::Part,
                    0x1A,
                    0,
                    0,
                    facing,
                )
                .unwrap();
                assert_nonempty_seq(&arrow, &format!("Part 0x1A Arrow {facing:?}"));
            }

            // Cut-bush leaves (Interaction 0x00)
            let leaves = metasprites::load_object_sprite_sequence(
                rom,
                objects::ObjectKind::Interaction,
                0x00,
                0,
                0,
                sprites::Facing::Down,
            )
            .unwrap();
            assert_eq!(leaves.frames.len(), 8);
            assert_nonempty_seq(&leaves, "Interaction 0x00 leaves");

            // Key-based lookup wrapper
            let frame = metasprites::decode_object_sprite_frame(
                rom,
                metasprites::SpriteLookupKey {
                    game: rom.game_id(),
                    kind: objects::ObjectKind::Enemy,
                    rom_id: 0x09,
                    subid: 0,
                    state: 0,
                    anim_frame: 5,
                    facing: sprites::Facing::Right,
                },
            )
            .unwrap();
            assert_eq!(frame.width, 16);
            assert_eq!(frame.height, 16);
            assert_eq!(frame.origin_x, 8);
            assert_eq!(frame.origin_y, 8);
        }
    }

    #[test]
    fn enforces_table_bounds_and_interaction_subids_across_both_roms() {
        let root = workspace_root();
        let Ok(roms) = RomSet::discover(&root) else {
            return;
        };

        for rom in roms.iter() {
            let spec = tables::tables_for(rom.game_id());

            // 1. objectGfxHeaderTable bounds
            let last_gfx = metasprites::load_object_gfx_tiles(rom, spec.object_gfx_header_count - 1)
                .unwrap_or_else(|e| panic!("{} last valid gfx_id failed: {e}", rom.game_id()));
            assert_eq!(last_gfx.len(), 32);
            assert!(matches!(
                metasprites::load_object_gfx_tiles(rom, spec.object_gfx_header_count),
                Err(RomError::InvalidFormat(_))
            ));
            assert!(matches!(
                metasprites::load_object_gfx_tiles(rom, 0xFF),
                Err(RomError::InvalidFormat(_))
            ));
            let repro_ids: &[u8] = match rom.game_id() {
                GameId::Seasons => &[210, 215, 223, 224, 225, 227, 229, 239, 240, 241, 249, 252, 253],
                GameId::Ages => &[235, 240, 244, 245, 249, 250, 253, 254],
            };
            for &bad_id in repro_ids {
                assert!(
                    matches!(
                        metasprites::load_object_gfx_tiles(rom, bad_id),
                        Err(RomError::InvalidFormat(_))
                    ),
                    "{} gfx_id {bad_id} should be rejected",
                    rom.game_id()
                );
            }

            // 2. Enemy / Part / Interaction ID bounds & valid non-0x00 Interaction subid parsing
            assert!(matches!(
                metasprites::load_object_sprite_sequence(
                    rom,
                    objects::ObjectKind::Enemy,
                    0x80,
                    0,
                    0,
                    sprites::Facing::Down
                ),
                Err(RomError::InvalidFormat(_))
            ));
            for bad_part in [spec.part_count, 0xA5, 0xFF] {
                assert!(
                    matches!(
                        metasprites::load_object_sprite_sequence(
                            rom,
                            objects::ObjectKind::Part,
                            bad_part,
                            0,
                            0,
                            sprites::Facing::Down
                        ),
                        Err(RomError::InvalidFormat(_))
                    ),
                    "{} Part 0x{bad_part:02X} should be rejected",
                    rom.game_id()
                );
            }
            assert!(matches!(
                metasprites::load_object_sprite_sequence(
                    rom,
                    objects::ObjectKind::Part,
                    0x01,
                    0x10,
                    0,
                    sprites::Facing::Down
                ),
                Err(RomError::InvalidFormat(_))
            ));
            for bad_inter in [spec.interaction_count, 0xFF] {
                assert!(
                    matches!(
                        metasprites::load_object_sprite_sequence(
                            rom,
                            objects::ObjectKind::Interaction,
                            bad_inter,
                            0,
                            0,
                            sprites::Facing::Down
                        ),
                        Err(RomError::InvalidFormat(_))
                    ),
                    "{} Interaction 0x{bad_inter:02X} should be rejected",
                    rom.game_id()
                );
            }

            // Valid non-0x00 Interaction via fixed interactionData + subid tables (`0x60` & `0x0B`)
            let inter_60_0 = metasprites::load_object_sprite_sequence(
                rom,
                objects::ObjectKind::Interaction,
                0x60,
                0,
                0,
                sprites::Facing::Down,
            )
            .unwrap();
            let inter_60_1 = metasprites::load_object_sprite_sequence(
                rom,
                objects::ObjectKind::Interaction,
                0x60,
                1,
                0,
                sprites::Facing::Down,
            )
            .unwrap();
            assert!(!inter_60_0.frames.is_empty() && !inter_60_1.frames.is_empty());
            assert_ne!(inter_60_0, inter_60_1);

            let inter_0b_1 = metasprites::load_object_sprite_sequence(
                rom,
                objects::ObjectKind::Interaction,
                0x0B,
                1,
                0,
                sprites::Facing::Down,
            )
            .unwrap();
            let inter_0b_2 = metasprites::load_object_sprite_sequence(
                rom,
                objects::ObjectKind::Interaction,
                0x0B,
                2,
                0,
                sprites::Facing::Down,
            )
            .unwrap();
            // Interaction 0x0B subid 1 has bit 7 stop flag set, so subid 2 stops at subid 1.
            assert_eq!(inter_0b_2, inter_0b_1);

            // 3. sword_hitbox_table bounds (36 valid poses 0..36; 36 & 0xFF -> Err)
            for pose in 0..spec.sword_hitbox_count {
                let hb = tiles_breakable::wooden_sword_hitbox(rom, pose).unwrap();
                assert!(hb.radius_x > 0 && hb.radius_y > 0);
            }
            for bad_pose in [spec.sword_hitbox_count, 0xFF] {
                assert!(matches!(
                    tiles_breakable::wooden_sword_hitbox(rom, bad_pose),
                    Err(RomError::InvalidFormat(_))
                ));
            }

            // 4. Breakable tile collision group bounds (group >= 6 -> Err even when tile_id == 0x00)
            assert!(matches!(
                tiles_breakable::load_breakable_tile_rules(rom, 6),
                Err(RomError::InvalidFormat(_))
            ));
            assert!(matches!(
                tiles_breakable::lookup_breakable_tile(rom, 6, 0x00),
                Err(RomError::InvalidFormat(_))
            ));

            // 5. Drop table bounds & cross-ROM ground truth (0x0E None in both; 0x0F None in S, Some in A)
            assert!(matches!(
                drops::lookup_enemy_drop_spec(rom, 0x80),
                Err(RomError::InvalidFormat(_))
            ));
            assert!(drops::lookup_enemy_drop_spec(rom, 0x0E).unwrap().is_none());
            match rom.game_id() {
                GameId::Seasons => assert!(drops::lookup_enemy_drop_spec(rom, 0x0F).unwrap().is_none()),
                GameId::Ages => assert!(drops::lookup_enemy_drop_spec(rom, 0x0F).unwrap().is_some()),
            }
            assert!(matches!(
                drops::lookup_tile_drop_spec(rom, 16),
                Err(RomError::InvalidFormat(_))
            ));
            assert!(matches!(
                drops::part01_pickup_info(rom, 0x10),
                Err(RomError::InvalidFormat(_))
            ));
        }
    }
}
