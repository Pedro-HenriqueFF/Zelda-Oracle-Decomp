//! Pure-Rust ROM loading, SHA-256 verification, MBC5 bank addressing, Sharp SM83 disassembly,
//! Capcom compression codecs, graphics/palette decoding, and world/room extraction for
//! The Legend of Zelda: Oracle of Ages (AZ8E) and Oracle of Seasons (AZ7E).

pub mod compress;
pub mod graphics;
pub mod objects;
pub mod rom;
pub mod sha256;
pub mod sm83;
pub mod sprites;
pub mod tables;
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
}
