use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use oracle_rom::drops::{
    lookup_enemy_drop_spec, lookup_tile_drop_spec, part01_pickup_info, DropKind,
};
use oracle_rom::enemies::lookup_enemy_stats;
use oracle_rom::metasprites::{
    decode_object_sprite_frame, load_object_gfx_tiles, load_object_sprite_sequence,
    parse_oam_metasprite, rasterize_metasprite, DecodedSpriteFrame, MetaspriteFrame, OamPiece,
    SpriteLookupKey,
};
use oracle_rom::objects::ObjectKind;
use oracle_rom::sprites::Facing;
use oracle_rom::tables::tables_for;
use oracle_rom::tiles_breakable::{
    load_breakable_tile_rules, lookup_breakable_tile, wooden_sword_hitbox,
    wooden_sword_tile_probes, BREAK_TILE_SFX_ID, WOODEN_SWORD_WEAPON_MASK,
};
use oracle_rom::rom::compute_header_checksum;
use oracle_rom::{
    BankAddr, GameId, OracleRom, RomError, RomSet, BANK_SIZE, EXPECTED_ROM_SIZE,
    KNOWN_SHA256_AGES_US, KNOWN_SHA256_SEASONS_US,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("oracle-rom parent")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn discover_both_roms() -> (OracleRom, OracleRom) {
    let root = workspace_root();
    let roms = RomSet::discover(&root).unwrap_or_else(|e| {
        panic!(
            "failed to discover AZ7E/AZ8E .gbc ROMs in {}: {e}",
            root.display()
        )
    });
    assert!(
        roms.has_both(),
        "expected both Oracle of Seasons (AZ7E) and Oracle of Ages (AZ8E) .gbc ROMs in {}",
        root.display()
    );
    let seasons = roms
        .seasons
        .expect("Oracle of Seasons (AZ7E) ROM missing from workspace root");
    let ages = roms
        .ages
        .expect("Oracle of Ages (AZ8E) ROM missing from workspace root");
    assert!(
        seasons.is_known_clean_dump(),
        "AZ7E ROM is not expected clean US dump"
    );
    assert!(
        ages.is_known_clean_dump(),
        "AZ8E ROM is not expected clean US dump"
    );
    (seasons, ages)
}

fn oracle_inspect_bin() -> &'static str {
    env!("CARGO_BIN_EXE_oracle-inspect")
}

fn run_inspect(args: &[&str]) -> Output {
    Command::new(oracle_inspect_bin())
        .current_dir(workspace_root())
        .args(args)
        .output()
        .expect("failed to execute oracle-inspect")
}

fn parse_hex_dump_bytes(stdout: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let Some((left, _ascii)) = line.split_once('|') else {
            continue;
        };
        let mut parts = left.split_whitespace();
        let Some(_addr) = parts.next() else {
            continue;
        };
        for tok in parts {
            if tok.len() == 2 {
                if let Ok(b) = u8::from_str_radix(tok, 16) {
                    out.push(b);
                }
            }
        }
    }
    out
}

fn opaque_pixel_count(frame: &DecodedSpriteFrame) -> usize {
    frame
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] > 0)
        .count()
}

fn transparent_pixel_count(frame: &DecodedSpriteFrame) -> usize {
    frame
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] == 0)
        .count()
}

fn count_mask_bits(mask: &[u8; 8]) -> u32 {
    mask.iter().map(|b| b.count_ones()).sum()
}

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let pid = std::process::id();
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!("{prefix}_{pid}_{seq}_{nanos}"));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn synthetic_rom_with(game: GameId, fill: impl FnOnce(&mut [u8])) -> OracleRom {
    let mut bytes = vec![0u8; EXPECTED_ROM_SIZE];
    let code = match game {
        GameId::Seasons => b"AZ7E",
        GameId::Ages => b"AZ8E",
    };
    bytes[0x13F..0x143].copy_from_slice(code);
    fill(&mut bytes);
    bytes[0x14D] = compute_header_checksum(&bytes);
    OracleRom::from_bytes(PathBuf::from("synthetic_e2e.gbc"), bytes)
        .expect("build synthetic OracleRom")
}

// ============================================================================
// F1 — Enemy Stat Tables (T1-F1-01..05, T2-F1-01..05)
// ============================================================================

#[test]
fn t1_f1_01_octorok_stats_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let expected_gfx = match rom.game_id() {
            GameId::Seasons => 0x74,
            GameId::Ages => 0x8F,
        };
        let sub0 = lookup_enemy_stats(rom, 0x09, 0).expect("octorok subid 0");
        assert_eq!(sub0.gfx_id, expected_gfx);
        assert!(sub0.collision_type_bit7);
        assert_eq!(sub0.collision_mode, 0x10);
        assert_eq!(sub0.stat_idx, 0x08);
        assert_eq!(sub0.collision_radius_y, 6);
        assert_eq!(sub0.collision_radius_x, 6);
        assert_eq!(sub0.contact_damage_quarter_hearts, 2);
        assert_eq!(sub0.health, 2);
        assert_eq!(sub0.oam_tile_base, 0);
        assert_eq!(sub0.oam_flags, 2);

        let sub2 = lookup_enemy_stats(rom, 0x09, 2).expect("octorok subid 2");
        assert_eq!(sub2.gfx_id, expected_gfx);
        assert_eq!(sub2.stat_idx, 0x0C);
        assert_eq!(sub2.collision_radius_y, 6);
        assert_eq!(sub2.collision_radius_x, 6);
        assert_eq!(sub2.contact_damage_quarter_hearts, 4);
        assert_eq!(sub2.health, 3);
        assert_eq!(sub2.oam_flags, 1);

        let golden = lookup_enemy_stats(rom, 0x09, 4).expect("octorok subid 4");
        assert_eq!(golden.stat_idx, 0x3F);
        assert_eq!(golden.oam_flags, 3);
    }
}

#[test]
fn t1_f1_02_moblin_variants_stats_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        // 0x0B Leever
        let m_sub0 = lookup_enemy_stats(rom, 0x0B, 0).expect("leever 0x0B subid 0");
        assert_eq!(m_sub0.health, 3);
        assert_eq!(m_sub0.contact_damage_quarter_hearts, 4);
        assert_eq!(m_sub0.oam_tile_base, 0x0E);
        assert_eq!(m_sub0.oam_flags, 2);

        let m_sub1 = lookup_enemy_stats(rom, 0x0B, 1).expect("leever 0x0B subid 1");
        assert_eq!(m_sub1.health, 4);
        assert_eq!(m_sub1.contact_damage_quarter_hearts, 4);
        assert_eq!(m_sub1.oam_flags, 1);

        // 0x3D Sword/Pig Moblin
        let sm_sub0 = lookup_enemy_stats(rom, 0x3D, 0).expect("sword moblin 0x3D subid 0");
        assert_eq!(sm_sub0.health, 3);
        assert_eq!(sm_sub0.contact_damage_quarter_hearts, 6);

        // 0x0C Arrow Moblin
        let am_sub0 = lookup_enemy_stats(rom, 0x0C, 0).expect("arrow moblin 0x0C subid 0");
        assert_eq!(am_sub0.health, 3);
        assert_eq!(am_sub0.contact_damage_quarter_hearts, 4);

        let am_sub1 = lookup_enemy_stats(rom, 0x0C, 1).expect("arrow moblin 0x0C subid 1");
        assert_eq!(am_sub1.health, 5);
        assert_eq!(am_sub1.contact_damage_quarter_hearts, 4);

        // 0x20 Masked / Shrouded Moblin
        let mm_sub0 = lookup_enemy_stats(rom, 0x20, 0).expect("masked moblin 0x20 subid 0");
        assert_eq!(mm_sub0.health, 2);
        assert_eq!(mm_sub0.contact_damage_quarter_hearts, 4);

        let mm_sub1 = lookup_enemy_stats(rom, 0x20, 1).expect("masked moblin 0x20 subid 1");
        assert_eq!(mm_sub1.health, 3);
        assert_eq!(mm_sub1.contact_damage_quarter_hearts, 4);
    }
}

#[test]
fn t1_f1_03_gibdo_stalfos_zol_and_gel_stats_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let expected_gfx = match rom.game_id() {
            GameId::Seasons => 0x82,
            GameId::Ages => 0x9B,
        };
        // 0x12 Gibdo
        let gibdo = lookup_enemy_stats(rom, 0x12, 0).expect("gibdo 0x12");
        assert_eq!(gibdo.gfx_id, expected_gfx);
        assert_eq!(gibdo.stat_idx, 0x17);
        assert_eq!(gibdo.collision_radius_y, 6);
        assert_eq!(gibdo.collision_radius_x, 6);
        assert_eq!(gibdo.contact_damage_quarter_hearts, 8);
        assert_eq!(gibdo.health, 8);

        // 0x31 Stalfos
        let stalfos0 = lookup_enemy_stats(rom, 0x31, 0).expect("stalfos 0x31 subid 0");
        assert_eq!(stalfos0.gfx_id, expected_gfx);
        assert_eq!(stalfos0.stat_idx, 0x0A);
        assert_eq!(stalfos0.collision_radius_y, 6);
        assert_eq!(stalfos0.collision_radius_x, 6);
        assert_eq!(stalfos0.contact_damage_quarter_hearts, 4);
        assert_eq!(stalfos0.health, 2);

        let stalfos1 = lookup_enemy_stats(rom, 0x31, 1).expect("stalfos 0x31 subid 1");
        assert_eq!(stalfos1.stat_idx, 0x0C);
        assert_eq!(stalfos1.health, 3);

        let stalfos2 = lookup_enemy_stats(rom, 0x31, 2).expect("stalfos 0x31 subid 2");
        assert_eq!(stalfos2.stat_idx, 0x0E);
        assert_eq!(stalfos2.health, 4);

        // 0x34 Zol (sub0 Green, sub1 Red) & 0x43 Gel
        let zol_green = lookup_enemy_stats(rom, 0x34, 0).expect("zol 0x34 sub0");
        assert_eq!(zol_green.health, 2);
        let zol_red = lookup_enemy_stats(rom, 0x34, 1).expect("zol 0x34 sub1");
        assert_eq!(zol_red.health, 3);
        let gel = lookup_enemy_stats(rom, 0x43, 0).expect("gel 0x43");
        assert_eq!(gel.health, 1);
        assert_eq!(gel.contact_damage_quarter_hearts, 4);
    }
}

#[test]
fn t1_f1_04_keese_stats_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let expected_gfx = match rom.game_id() {
            GameId::Seasons => 0x84,
            GameId::Ages => 0x9D,
        };
        let keese = lookup_enemy_stats(rom, 0x32, 0).expect("keese 0x32");
        assert_eq!(keese.gfx_id, expected_gfx);
        assert_eq!(keese.stat_idx, 0x07);
        assert_eq!(keese.collision_radius_y, 4);
        assert_eq!(keese.collision_radius_x, 6);
        assert_eq!(keese.contact_damage_quarter_hearts, 4);
        assert_eq!(keese.health, 1);
        assert_eq!(keese.oam_tile_base, 0);
        assert_eq!(keese.oam_flags, 0);
    }
}

#[test]
fn t1_f1_05_spiny_beetle_stats_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let expected_gfx = match rom.game_id() {
            GameId::Seasons => 0x79,
            GameId::Ages => 0x94,
        };
        let spiny = lookup_enemy_stats(rom, 0x1B, 0).expect("spiny beetle 0x1B");
        assert_eq!(spiny.gfx_id, expected_gfx);
        assert!(spiny.collision_type_bit7);
        assert_eq!(spiny.stat_idx, 0x0A);
        assert_eq!(spiny.collision_radius_y, 6);
        assert_eq!(spiny.collision_radius_x, 6);
        assert_eq!(spiny.contact_damage_quarter_hearts, 4);
        assert_eq!(spiny.health, 2);
    }
}

#[test]
fn t2_f1_01_min_max_valid_enemy_ids_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let first = lookup_enemy_stats(rom, 0x00, 0).expect("enemy_id 0x00");
        assert!(first.oam_flags < 16);
        let last = lookup_enemy_stats(rom, 0x7F, 0).expect("enemy_id 0x7F");
        assert!(last.oam_flags < 16);
        for id in 0x00..=0x7Fu8 {
            let entry = lookup_enemy_stats(rom, id, 0)
                .unwrap_or_else(|e| panic!("{} enemy 0x{id:02X}: {e}", rom.game_id()));
            assert!(entry.oam_flags < 16);
        }
    }
}

#[test]
fn t2_f1_02_invalid_enemy_ids_rejected_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        for bad_id in [0x80u8, 0x81, 0xFE, 0xFF] {
            let err = lookup_enemy_stats(rom, bad_id, 0).unwrap_err();
            assert!(
                matches!(err, RomError::InvalidFormat(_)),
                "{} expected InvalidFormat for enemy 0x{bad_id:02X}, got {err:?}",
                rom.game_id()
            );
        }
    }
}

#[test]
fn t2_f1_03_subid_exceeding_table_clamps_to_last_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        assert_eq!(
            lookup_enemy_stats(rom, 0x09, 0xFF).unwrap(),
            lookup_enemy_stats(rom, 0x09, 4).unwrap()
        );
        assert_eq!(
            lookup_enemy_stats(rom, 0x0B, 0xFF).unwrap(),
            lookup_enemy_stats(rom, 0x0B, 2).unwrap()
        );
        assert_eq!(
            lookup_enemy_stats(rom, 0x31, 0xFF).unwrap(),
            lookup_enemy_stats(rom, 0x31, 3).unwrap()
        );
    }
}

#[test]
fn t2_f1_04_direct_stat_enemy_ignores_nonzero_subid_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        for subid in [1u8, 5, 0x7F, 0xFF] {
            assert_eq!(
                lookup_enemy_stats(rom, 0x12, subid).unwrap(),
                lookup_enemy_stats(rom, 0x12, 0).unwrap()
            );
            assert_eq!(
                lookup_enemy_stats(rom, 0x32, subid).unwrap(),
                lookup_enemy_stats(rom, 0x32, 0).unwrap()
            );
            assert_eq!(
                lookup_enemy_stats(rom, 0x1B, subid).unwrap(),
                lookup_enemy_stats(rom, 0x1B, 0).unwrap()
            );
        }
    }
}

#[test]
fn t2_f1_05_divergent_stat_0x1c_and_truncated_rom() {
    let (seasons, ages) = discover_both_roms();

    // Verify enemy_stat_table divergence at index 0x1C and 0x1D between AZ7E and AZ8E.
    let s_1c = seasons
        .slice(tables_for(GameId::Seasons).enemy_stat_table.offset(0x1C * 4), 4)
        .expect("seasons stat 0x1C");
    let a_1c = ages
        .slice(tables_for(GameId::Ages).enemy_stat_table.offset(0x1C * 4), 4)
        .expect("ages stat 0x1C");
    assert_eq!(s_1c, &[0x06, 0x06, 0xFC, 0x10]); // HP 16, dmg 4
    assert_eq!(a_1c, &[0x0A, 0x0A, 0xFE, 0x0C]); // HP 12, dmg 2
    assert_ne!(s_1c, a_1c);

    // Confirm an enemy referencing stat 0x1C in each ROM reflects the divergence through lookup_enemy_stats.
    let mut s_0x1c_enemies = Vec::new();
    let mut a_0x1c_enemies = Vec::new();
    for id in 0..0x80u8 {
        if lookup_enemy_stats(&seasons, id, 0).unwrap().stat_idx == 0x1C {
            s_0x1c_enemies.push(id);
        }
        if lookup_enemy_stats(&ages, id, 0).unwrap().stat_idx == 0x1C {
            a_0x1c_enemies.push(id);
        }
    }
    assert!(
        !s_0x1c_enemies.is_empty() && !a_0x1c_enemies.is_empty(),
        "expected enemies using stat_idx 0x1C in both ROMs"
    );
    assert_eq!(
        lookup_enemy_stats(&seasons, s_0x1c_enemies[0], 0).unwrap().health,
        16
    );
    assert_eq!(
        lookup_enemy_stats(&ages, a_0x1c_enemies[0], 0).unwrap().health,
        12
    );

    // Truncated 512-byte ROM buffer is cleanly rejected.
    let trunc = OracleRom::from_bytes(PathBuf::from("truncated.gbc"), vec![0u8; 512]);
    assert!(matches!(trunc, Err(RomError::InvalidRomSize { len: 512, .. })));

    // Synthetic ROM with invalid stat_idx >= enemy_stat_count is rejected without OOB.
    let bad_stat_rom = synthetic_rom_with(GameId::Seasons, |bytes| {
        let spec = tables_for(GameId::Seasons);
        let off = usize::from(spec.enemy_data_table.bank()) * BANK_SIZE
            + usize::from(spec.enemy_data_table.cpu_addr() - 0x4000);
        bytes[off] = 0x74;
        bytes[off + 1] = 0x90;
        bytes[off + 2] = spec.enemy_stat_count; // out of range (< 0x80 direct stat_idx)
        bytes[off + 3] = 0x20;
    });
    assert!(matches!(
        lookup_enemy_stats(&bad_stat_rom, 0x00, 0),
        Err(RomError::InvalidFormat(_))
    ));
}

// ============================================================================
// F2 — Item-Drop Tables (T1-F2-01..05, T2-F2-01..05)
// ============================================================================

#[test]
fn t1_f2_01_octorok_and_moblin_drop_specs_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let octo = lookup_enemy_drop_spec(rom, 0x09)
            .expect("octorok drop lookup")
            .expect("octorok has drop spec");
        assert_eq!(octo.prob_idx, 4);
        assert_eq!(octo.pool_idx, 14);
        assert_eq!(count_mask_bits(&octo.prob_mask), 24);

        let moblin = lookup_enemy_drop_spec(rom, 0x0B)
            .expect("moblin drop lookup")
            .expect("moblin has drop spec");
        assert_eq!(moblin.prob_idx, 6);
        assert_eq!(moblin.pool_idx, 1);
        assert_eq!(count_mask_bits(&moblin.prob_mask), 48);
    }
}

#[test]
fn t1_f2_02_tile_drop_categories_1_3_4_both_roms() {
    let (seasons, ages) = discover_both_roms();
    let expected = [
        (1u8, 2u8, 1u8, 8u32),  // 0x41: 12.5% (8/64), pool 1
        (3u8, 3u8, 5u8, 16u32), // 0x65: 25% (16/64), pool 5
        (4u8, 4u8, 6u8, 24u32), // 0x86: 37.5% (24/64), pool 6
    ];
    for (cat, prob_idx, pool_idx, bits) in expected {
        let s_spec = lookup_tile_drop_spec(&seasons, cat)
            .unwrap()
            .expect("seasons tile drop spec");
        let a_spec = lookup_tile_drop_spec(&ages, cat)
            .unwrap()
            .expect("ages tile drop spec");
        assert_eq!(s_spec, a_spec);
        assert_eq!(s_spec.prob_idx, prob_idx);
        assert_eq!(s_spec.pool_idx, pool_idx);
        assert_eq!(count_mask_bits(&s_spec.prob_mask), bits);
    }
}

#[test]
fn t1_f2_03_resolve_roll_probability_counts_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let cat1 = lookup_tile_drop_spec(rom, 1).unwrap().unwrap();
        let moblin = lookup_enemy_drop_spec(rom, 0x0B).unwrap().unwrap();

        let non_empty_slot_cat1 = cat1
            .pool
            .iter()
            .position(|&x| x != 0xFF)
            .expect("non-empty slot in pool 1") as u8;
        let cat1_hits = (0..64u8)
            .filter(|&p| cat1.resolve_roll(p, non_empty_slot_cat1).is_some())
            .count();
        assert_eq!(cat1_hits, 8);

        let non_empty_slot_moblin = moblin
            .pool
            .iter()
            .position(|&x| x != 0xFF)
            .expect("non-empty slot in moblin pool") as u8;
        let moblin_hits = (0..64u8)
            .filter(|&p| moblin.resolve_roll(p, non_empty_slot_moblin).is_some())
            .count();
        assert_eq!(moblin_hits, 48);

        for p in 0..64u8 {
            for r in 0..32u8 {
                let res = moblin.resolve_roll(p, r);
                if let Some(subid) = res {
                    assert_eq!(subid, moblin.pool[usize::from(r)]);
                    assert_ne!(subid, 0xFF);
                }
            }
        }
    }
}

#[test]
fn t1_f2_04_part01_heart_and_rupees_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let heart = part01_pickup_info(rom, 0x01).expect("part 0x01 heart");
        assert_eq!(heart.kind, DropKind::Heart);
        assert_eq!(heart.heal_quarter_hearts, 4);
        assert_eq!(heart.rupee_value, 0);
        assert_eq!(heart.oam_tile, 0x02);
        assert_eq!(heart.oam_flags, 0x05);

        let green = part01_pickup_info(rom, 0x02).expect("part 0x01 green rupee");
        assert_eq!(green.kind, DropKind::GreenRupee);
        assert_eq!(green.rupee_value, 1);
        assert_eq!(green.oam_tile, 0x04);
        assert_eq!(green.oam_flags, 0x00);

        let blue = part01_pickup_info(rom, 0x03).expect("part 0x01 blue rupee");
        assert_eq!(blue.kind, DropKind::BlueRupee);
        assert_eq!(blue.rupee_value, 5);
        assert_eq!(blue.oam_tile, 0x06);
        assert_eq!(blue.oam_flags, 0x05);
    }
}

#[test]
fn t1_f2_05_part01_fairy_bombs_seeds_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let fairy = part01_pickup_info(rom, 0x00).expect("part 0x01 fairy");
        assert_eq!(fairy.kind, DropKind::Fairy);
        assert_eq!(fairy.heal_quarter_hearts, 24);
        assert_eq!(fairy.oam_tile, 0x00);
        assert_eq!(fairy.oam_flags, 0x02);

        let bombs = part01_pickup_info(rom, 0x04).expect("part 0x01 bombs");
        assert_eq!(bombs.kind, DropKind::Bombs);
        assert_eq!(bombs.ammo_amount, 4);
        assert_ne!(bombs.oam_tile, 0);

        let expected_seeds = [
            (0x05u8, DropKind::EmberSeed),
            (0x06, DropKind::ScentSeed),
            (0x07, DropKind::PegasusSeed),
            (0x08, DropKind::GaleSeed),
            (0x09, DropKind::MysterySeed),
        ];
        for (subid, kind) in expected_seeds {
            let info = part01_pickup_info(rom, subid).expect("seed pickup");
            assert_eq!(info.kind, kind);
            assert_eq!(info.ammo_amount, 5);
            assert_ne!(info.oam_tile, 0);
        }
    }
}

#[test]
fn t2_f2_01_no_drop_0xff_and_tile_cat_0_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        assert_eq!(lookup_enemy_drop_spec(rom, 0x0E).unwrap(), None);
        assert_eq!(lookup_tile_drop_spec(rom, 0).unwrap(), None);
        for empty_cat in 13..=15u8 {
            assert_eq!(lookup_tile_drop_spec(rom, empty_cat).unwrap(), None);
        }
    }
}

#[test]
fn t2_f2_02_cross_rom_divergence_enemy_0x0f() {
    let (seasons, ages) = discover_both_roms();
    // Verified from 3f:4a75 (AZ7E) vs 3f:4a46 (AZ8E): enemy 0x0E is 0xFF in both,
    // while enemy 0x0F is 0xFF in Seasons vs 0x85 (prob_idx=4, pool_idx=5) in Ages.
    assert_eq!(lookup_enemy_drop_spec(&seasons, 0x0F).unwrap(), None);
    let ages_0f = lookup_enemy_drop_spec(&ages, 0x0F)
        .unwrap()
        .expect("Ages enemy 0x0F drop spec");
    assert_eq!(ages_0f.prob_idx, 4);
    assert_eq!(ages_0f.pool_idx, 5);
}

#[test]
fn t2_f2_03_resolve_roll_masks_out_of_range_inputs() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let spec = lookup_enemy_drop_spec(rom, 0x09).unwrap().unwrap();
        assert_eq!(spec.resolve_roll(64, 32), spec.resolve_roll(0, 0));
        assert_eq!(spec.resolve_roll(255, 255), spec.resolve_roll(63, 31));
        assert_eq!(spec.resolve_roll(129, 35), spec.resolve_roll(1, 3));
    }
}

#[test]
fn t2_f2_04_out_of_range_drop_category_and_enemy_id() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        for bad_cat in [16u8, 17, 255] {
            assert!(matches!(
                lookup_tile_drop_spec(rom, bad_cat),
                Err(RomError::InvalidFormat(_))
            ));
        }
        for bad_enemy in [0x80u8, 0xFF] {
            assert!(matches!(
                lookup_enemy_drop_spec(rom, bad_enemy),
                Err(RomError::InvalidFormat(_))
            ));
        }
    }
}

#[test]
fn t2_f2_05_part01_invalid_subids_rejected() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let unused = part01_pickup_info(rom, 0x0A).expect("unused slot 0x0A");
        assert_eq!(unused.kind, DropKind::Other(0x0A));
        assert_eq!(unused.heal_quarter_hearts, 0);
        assert_eq!(unused.rupee_value, 0);
        assert_eq!(unused.ammo_amount, 0);

        for bad_subid in [0x10u8, 0xFF] {
            assert!(matches!(
                part01_pickup_info(rom, bad_subid),
                Err(RomError::InvalidFormat(_))
            ));
        }
    }
}

// ============================================================================
// F3 — Breakable-Tile Tables (T1-F3-01..05, T2-F3-01..05)
// ============================================================================

#[test]
fn t1_f3_01_seasons_group0_breakable_tiles() {
    let (seasons, _) = discover_both_roms();
    let rules = load_breakable_tile_rules(&seasons, 0).expect("seasons group 0");

    let bush = rules.iter().find(|r| r.tile_id == 0xC4).expect("0xC4 bush");
    assert_eq!(bush.replacement_tile_id, 0x04);
    assert_eq!(bush.drop_category, 1);
    assert_eq!(bush.particle_interaction_id, Some(0x00));
    assert_ne!(bush.weapon_mask & WOODEN_SWORD_WEAPON_MASK, 0);

    let grass = rules.iter().find(|r| r.tile_id == 0xC5).expect("0xC5 grass");
    assert_eq!(grass.replacement_tile_id, 0xE6);
    assert_eq!(grass.sfx_id, Some(BREAK_TILE_SFX_ID));
    assert_eq!(grass.particle_interaction_id, Some(0x00));

    let flower = rules.iter().find(|r| r.tile_id == 0xC8).expect("0xC8 flower");
    assert_eq!(flower.replacement_tile_id, 0x04);
    assert_eq!(flower.drop_category, 3);
    assert_eq!(flower.weapon_mask, 0x30F6);
}

#[test]
fn t1_f3_02_ages_group0_breakable_tiles() {
    let (_, ages) = discover_both_roms();
    let rules = load_breakable_tile_rules(&ages, 0).expect("ages group 0");

    let bush = rules.iter().find(|r| r.tile_id == 0xC5).expect("0xC5 bush");
    assert_eq!(bush.replacement_tile_id, 0x3A);
    assert_eq!(bush.drop_category, 1);
    assert_eq!(bush.particle_interaction_id, Some(0x00));
    assert_ne!(bush.weapon_mask & WOODEN_SWORD_WEAPON_MASK, 0);

    let grass = rules.iter().find(|r| r.tile_id == 0xC9).expect("0xC9 grass");
    assert_eq!(grass.replacement_tile_id, 0xD7);
    assert_eq!(grass.sfx_id, Some(BREAK_TILE_SFX_ID));
    assert_eq!(grass.particle_interaction_id, Some(0x00));

    let flower = rules.iter().find(|r| r.tile_id == 0xC8).expect("0xC8 flower");
    assert_eq!(flower.replacement_tile_id, 0x3A);
    assert_eq!(flower.particle_interaction_id, Some(0x00));
}

#[test]
fn t1_f3_03_wooden_sword_weapon_mask_on_bush_and_grass() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let (bush_id, grass_id) = match rom.game_id() {
            GameId::Seasons => (0xC4u8, 0xC5u8),
            GameId::Ages => (0xC5u8, 0xC9u8),
        };
        let bush = lookup_breakable_tile(rom, 0, bush_id).unwrap().unwrap();
        let grass = lookup_breakable_tile(rom, 0, grass_id).unwrap().unwrap();
        assert_ne!(bush.weapon_mask & WOODEN_SWORD_WEAPON_MASK, 0);
        assert_ne!(grass.weapon_mask & WOODEN_SWORD_WEAPON_MASK, 0);

        for facing in [Facing::Up, Facing::Right, Facing::Down, Facing::Left] {
            let (mask0, probes0) = wooden_sword_tile_probes(rom, facing, 0).unwrap();
            assert_eq!(mask0, WOODEN_SWORD_WEAPON_MASK);
            assert_eq!(probes0.len(), 1);
            let (mask_sweep, probes_sweep) = wooden_sword_tile_probes(rom, facing, 3).unwrap();
            assert_eq!(mask_sweep, WOODEN_SWORD_WEAPON_MASK);
            assert_eq!(probes_sweep.len(), 3);
        }
    }
}

#[test]
fn t1_f3_04_dungeon_group4_breakable_rules_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let group4 = load_breakable_tile_rules(rom, 4).expect("group 4 rules");
        assert!(!group4.is_empty());
        for group in 0..6u8 {
            let rules = load_breakable_tile_rules(rom, group)
                .unwrap_or_else(|e| panic!("{} group {group}: {e}", rom.game_id()));
            assert!(!rules.is_empty());
        }
    }
}

#[test]
fn t1_f3_05_all_nonzero_drop_categories_resolve_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let mut checked = 0usize;
        for group in 0..6u8 {
            let rules = load_breakable_tile_rules(rom, group).unwrap();
            for rule in rules {
                if rule.drop_category > 0 {
                    let spec = lookup_tile_drop_spec(rom, rule.drop_category).unwrap();
                    assert!(
                        spec.is_some(),
                        "{} group {group} tile 0x{:02X} drop_category {} failed to resolve",
                        rom.game_id(),
                        rule.tile_id,
                        rule.drop_category
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 10, "expected >10 drop-enabled breakable tile rules");
    }
}

#[test]
fn t2_f3_01_non_breakable_tiles_return_none_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        for non_break in [0x00u8, 0x02, 0x03, 0xFF] {
            assert_eq!(
                lookup_breakable_tile(rom, 0, non_break).unwrap(),
                None,
                "{} tile 0x{non_break:02X} should not be breakable",
                rom.game_id()
            );
        }
    }
    // Replacement ground tiles (Seasons 0x04, Ages 0x3A) are shovel-diggable only (not sword-cuttable).
    let s_ground = lookup_breakable_tile(&seasons, 0, 0x04)
        .unwrap()
        .expect("Seasons 0x04 is shovel-diggable dirt");
    assert_eq!(s_ground.weapon_mask & WOODEN_SWORD_WEAPON_MASK, 0);
    let a_ground = lookup_breakable_tile(&ages, 0, 0x3A)
        .unwrap()
        .expect("Ages 0x3A is shovel-diggable dirt");
    assert_eq!(a_ground.weapon_mask & WOODEN_SWORD_WEAPON_MASK, 0);
}

#[test]
fn t2_f3_02_shared_action_idx_seasons_d8_c3() {
    let (seasons, ages) = discover_both_roms();
    let s_d8 = lookup_breakable_tile(&seasons, 0, 0xD8)
        .unwrap()
        .expect("Seasons 0xD8");
    let s_c3 = lookup_breakable_tile(&seasons, 0, 0xC3)
        .unwrap()
        .expect("Seasons 0xC3");
    assert_eq!(s_d8.action_idx, 6);
    assert_eq!(s_c3.action_idx, 6);
    assert_eq!(s_d8.drop_category, 4);
    assert_eq!(s_d8.replacement_tile_id, 0x04);
    assert_eq!(s_d8.particle_interaction_id, Some(0x01));
    assert_eq!(s_d8.weapon_mask, s_c3.weapon_mask);
    assert_eq!(s_d8.drop_category, s_c3.drop_category);
    assert_eq!(s_d8.replacement_tile_id, s_c3.replacement_tile_id);
    assert_eq!(s_d8.particle_interaction_id, s_c3.particle_interaction_id);

    // Ages also shares action indices across tiles (0x01 and 0x10 both map to action_idx 0x11)
    let a_01 = lookup_breakable_tile(&ages, 0, 0x01)
        .unwrap()
        .expect("Ages 0x01");
    let a_10 = lookup_breakable_tile(&ages, 0, 0x10)
        .unwrap()
        .expect("Ages 0x10");
    assert_eq!(a_01.action_idx, a_10.action_idx);
    assert_eq!(a_01.replacement_tile_id, a_10.replacement_tile_id);
}

#[test]
fn t2_f3_03_zero_drop_category_grass_no_drop_both_roms() {
    let (seasons, ages) = discover_both_roms();
    let s_grass = lookup_breakable_tile(&seasons, 0, 0xC5).unwrap().unwrap();
    assert_eq!(s_grass.drop_category, 0);
    assert_eq!(lookup_tile_drop_spec(&seasons, s_grass.drop_category).unwrap(), None);

    let a_grass = lookup_breakable_tile(&ages, 0, 0xC9).unwrap().unwrap();
    assert_eq!(a_grass.drop_category, 0);
    assert_eq!(lookup_tile_drop_spec(&ages, a_grass.drop_category).unwrap(), None);
}

#[test]
fn t2_f3_04_invalid_group_rejected_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        for bad_group in [6u8, 8, 255] {
            assert!(matches!(
                load_breakable_tile_rules(rom, bad_group),
                Err(RomError::InvalidFormat(_))
            ));
            assert!(matches!(
                lookup_breakable_tile(rom, bad_group, 0x00),
                Err(RomError::InvalidFormat(_))
            ));
            assert!(matches!(
                lookup_breakable_tile(rom, bad_group, 0xC4),
                Err(RomError::InvalidFormat(_))
            ));
        }
    }
}

#[test]
fn t2_f3_05_weapon_mask_rejects_non_matching_weapons() {
    let (seasons, ages) = discover_both_roms();
    let s_c8 = lookup_breakable_tile(&seasons, 0, 0xC8).unwrap().unwrap();
    let s_c4 = lookup_breakable_tile(&seasons, 0, 0xC4).unwrap().unwrap();
    assert_eq!(s_c8.weapon_mask, 0x30F6);
    assert_eq!(s_c4.weapon_mask, 0xB1B7);
    assert_ne!(s_c4.weapon_mask, s_c8.weapon_mask);
    // Bit 0 (0x0001) is rejected on 0xC8; Shovel bit (0x0040) & bit 3 (0x0008) are rejected on 0xC4,
    // while Wooden Sword bit (0x0002) matches both.
    assert_eq!(s_c8.weapon_mask & 0x0001, 0);
    assert_eq!(s_c8.weapon_mask & 0x0008, 0);
    assert_eq!(s_c4.weapon_mask & 0x0008, 0);
    assert_eq!(s_c4.weapon_mask & 0x0040, 0);
    assert_ne!(s_c8.weapon_mask & WOODEN_SWORD_WEAPON_MASK, 0);
    assert_ne!(s_c4.weapon_mask & WOODEN_SWORD_WEAPON_MASK, 0);

    let a_c5 = lookup_breakable_tile(&ages, 0, 0xC5).unwrap().unwrap();
    assert_eq!(a_c5.weapon_mask & 0x0040, 0);
    assert_ne!(a_c5.weapon_mask & WOODEN_SWORD_WEAPON_MASK, 0);

    for rom in [&seasons, &ages] {
        let count = tables_for(rom.game_id()).sword_hitbox_count;
        assert!(wooden_sword_hitbox(rom, count - 1).is_ok());
        assert!(matches!(
            wooden_sword_hitbox(rom, count),
            Err(RomError::InvalidFormat(_))
        ));
        assert!(matches!(
            wooden_sword_hitbox(rom, 0xFF),
            Err(RomError::InvalidFormat(_))
        ));
    }
}

// ============================================================================
// F4 — OBJ GFX & OAM Metasprites (T1-F4-01..06, T2-F4-01..06)
// ============================================================================

#[test]
fn t1_f4_01_octorok_and_rock_metasprites_both_roms() {
    let (seasons, ages) = discover_both_roms();
    let facings = [Facing::Up, Facing::Right, Facing::Down, Facing::Left];
    for rom in [&seasons, &ages] {
        let mut dir_frames = Vec::new();
        for facing in facings {
            let seq =
                load_object_sprite_sequence(rom, ObjectKind::Enemy, 0x09, 0, 0, facing)
                    .expect("octorok sprite sequence");
            assert!(seq.frames.len() >= 2);
            for frame in &seq.frames {
                assert!(frame.width >= 16 && frame.height >= 16);
                assert!(opaque_pixel_count(frame) > 40);
                assert!(transparent_pixel_count(frame) > 0);
            }
            assert_ne!(seq.frames[0], seq.frames[1]);
            dir_frames.push(seq.frames[0].clone());
        }
        assert_ne!(dir_frames[0], dir_frames[2]); // Up != Down
        assert_ne!(dir_frames[1], dir_frames[3]); // Right != Left

        let rock = load_object_sprite_sequence(rom, ObjectKind::Part, 0x18, 0, 0, Facing::Down)
            .expect("part 0x18 rock");
        assert!(!rock.frames.is_empty());
        assert!(opaque_pixel_count(&rock.frames[0]) >= 16);
    }
}

#[test]
fn t1_f4_02_moblin_variants_and_arrow_metasprites_both_roms() {
    let (seasons, ages) = discover_both_roms();
    let facings = [Facing::Up, Facing::Right, Facing::Down, Facing::Left];
    for rom in [&seasons, &ages] {
        for state in 0..=2u8 {
            let seq = load_object_sprite_sequence(rom, ObjectKind::Enemy, 0x0B, 0, state, Facing::Down)
                .expect("moblin 0x0B");
            assert!(!seq.frames.is_empty());
            assert!(opaque_pixel_count(&seq.frames[0]) > 50);
        }

        for enemy_id in [0x0Cu8, 0x20] {
            let mut dir_frames = Vec::new();
            for facing in facings {
                let seq = load_object_sprite_sequence(rom, ObjectKind::Enemy, enemy_id, 0, 0, facing)
                    .expect("directional moblin");
                assert!(!seq.frames.is_empty());
                assert!(opaque_pixel_count(&seq.frames[0]) > 50);
                dir_frames.push(seq.frames[0].clone());
            }
            assert_ne!(dir_frames[0], dir_frames[2]);
            assert_ne!(dir_frames[1], dir_frames[3]);
        }

        let mut arrow_dirs = Vec::new();
        for facing in facings {
            let arrow = load_object_sprite_sequence(rom, ObjectKind::Part, 0x1A, 0, 0, facing)
                .expect("part 0x1A arrow");
            assert!(!arrow.frames.is_empty());
            assert!(opaque_pixel_count(&arrow.frames[0]) > 8);
            arrow_dirs.push(arrow.frames[0].clone());
        }
        assert_ne!(arrow_dirs[0], arrow_dirs[2]);
        assert_ne!(arrow_dirs[1], arrow_dirs[3]);
    }
}

#[test]
fn t1_f4_03_zol_gel_keese_stalfos_metasprites_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        for (id, state) in [(0x12u8, 0u8), (0x31, 0), (0x31, 1), (0x1B, 0)] {
            let seq = load_object_sprite_sequence(rom, ObjectKind::Enemy, id, 0, state, Facing::Down)
                .unwrap_or_else(|e| panic!("{} enemy 0x{id:02X}: {e}", rom.game_id()));
            assert!(!seq.frames.is_empty());
            let f = &seq.frames[0];
            assert!(opaque_pixel_count(f) > 20);
            assert!(f.origin_x >= 0 && f.origin_x <= f.width as i32);
            assert!(f.origin_y >= 0 && f.origin_y <= f.height as i32);
        }

        let keese_rest =
            load_object_sprite_sequence(rom, ObjectKind::Enemy, 0x32, 0, 0, Facing::Down)
                .expect("keese rest");
        let keese_fly =
            load_object_sprite_sequence(rom, ObjectKind::Enemy, 0x32, 0, 1, Facing::Down)
                .expect("keese fly");
        assert!(!keese_rest.frames.is_empty() && keese_fly.frames.len() >= 2);
        assert_ne!(keese_rest.frames, keese_fly.frames);
    }
}

#[test]
fn t1_f4_04_part01_heart_and_rupee_colors_both_roms() {
    use oracle_rom::metasprites::load_object_sprite_sequence_with_palettes;

    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let heart =
            load_object_sprite_sequence(rom, ObjectKind::Part, 0x01, 0x01, 0, Facing::Down)
                .expect("heart sprite");
        let green =
            load_object_sprite_sequence(rom, ObjectKind::Part, 0x01, 0x02, 0, Facing::Down)
                .expect("green rupee sprite");
        let blue =
            load_object_sprite_sequence(rom, ObjectKind::Part, 0x01, 0x03, 0, Facing::Down)
                .expect("blue rupee sprite");

        let h0 = &heart.frames[0];
        let g0 = &green.frames[0];
        let b0 = &blue.frames[0];
        for f in [h0, g0, b0] {
            assert!(f.width >= 8 && f.height >= 16);
            assert!(opaque_pixel_count(f) > 20);
        }
        assert_ne!(h0.rgba, g0.rgba);
        assert_ne!(g0.rgba, b0.rgba);
        assert_ne!(h0.rgba, b0.rgba);

        let has_reddish = h0
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] == 255 && p[0] > p[1] && p[0] > p[2]);
        let has_greenish = g0
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] == 255 && p[1] > p[0] && p[1] > p[2]);
        assert!(has_reddish, "{} heart lacked reddish pixels", rom.game_id());
        assert!(has_greenish, "{} green rupee lacked greenish pixels", rom.game_id());

        // Authentic Part 0x01 subid 0x03 uses oam_flags = 0x05 (OBJ[5]); verify custom OBJ[5]
        // palette flows cleanly through load_object_sprite_sequence_with_palettes.
        let mut custom_obj_pals = [[[0, 0, 0, 255]; 4]; 8];
        custom_obj_pals[5] = [
            [0, 0, 0, 0],
            [180, 220, 255, 255],
            [24, 96, 248, 255],
            [0, 0, 0, 255],
        ];
        let blue_custom = load_object_sprite_sequence_with_palettes(
            rom,
            ObjectKind::Part,
            0x01,
            0x03,
            0,
            Facing::Down,
            &custom_obj_pals,
        )
        .expect("blue rupee custom palette");
        let has_bluish = blue_custom.frames[0]
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] == 255 && p[2] > p[0] && p[2] > p[1]);
        assert!(has_bluish, "{} blue rupee did not apply OBJ[5]", rom.game_id());
    }
}

#[test]
fn t1_f4_05_interaction00_cut_bush_leaves_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let leaves =
            load_object_sprite_sequence(rom, ObjectKind::Interaction, 0x00, 0, 0, Facing::Down)
                .expect("interaction 0x00 leaves");
        assert_eq!(leaves.frames.len(), 8);
        for (i, frame) in leaves.frames.iter().enumerate() {
            assert!(
                opaque_pixel_count(frame) > 8,
                "{} leaf frame {i} had too few opaque pixels",
                rom.game_id()
            );
            assert!(
                transparent_pixel_count(frame) > 0,
                "{} leaf frame {i} had no transparent background",
                rom.game_id()
            );
        }
        assert_ne!(leaves.frames[0], leaves.frames[7]);
    }
}

#[test]
fn t1_f4_06_object_gfx_compression_modes_both_roms() {
    let (seasons, ages) = discover_both_roms();

    // Target enemy GFX IDs plus one entry from each compression mode (0x00 Raw, 0x40 Lz5, 0x80 BlockMask16, 0xC0 Lz11)
    let seasons_ids = [0x74u8, 0x79, 0x82, 0x84, 0x07, 0x00, 0x05, 0x04];
    let ages_ids = [0x8Fu8, 0x94, 0x9B, 0x9D, 0x14, 0x00, 0x0E, 0x04];

    for (rom, ids) in [(&seasons, &seasons_ids[..]), (&ages, &ages_ids[..])] {
        let spec = tables_for(rom.game_id());
        let mut seen_modes = [false; 4];
        for &gfx_id in ids {
            let bank_byte = rom
                .read_u8(spec.object_gfx_header_table.offset(u16::from(gfx_id) * 3))
                .unwrap();
            seen_modes[usize::from((bank_byte >> 6) & 0x03)] = true;
            let tiles = load_object_gfx_tiles(rom, gfx_id)
                .unwrap_or_else(|e| panic!("{} gfx_id 0x{gfx_id:02X}: {e}", rom.game_id()));
            assert_eq!(tiles.len(), 32);
        }
        assert_eq!(
            seen_modes,
            [true, true, true, true],
            "{} did not cover all 4 GfxCompressionMode values",
            rom.game_id()
        );
    }
}

#[test]
fn t2_f4_01_invisible_watcher_enemy_0x59_no_panic_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let stats = lookup_enemy_stats(rom, 0x59, 0).expect("enemy 0x59 stats");
        assert_eq!(stats.gfx_id, 0x00);
        let gfx_res = load_object_gfx_tiles(rom, stats.gfx_id);
        assert!(gfx_res.is_ok(), "gfx_id 0x00 should decode cleanly");
        // Must handle invisible watcher sprite sequence cleanly without panicking (Ok or RomError).
        let _seq_res =
            load_object_sprite_sequence(rom, ObjectKind::Enemy, 0x59, 0, 0, Facing::Down);
    }
}

#[test]
fn t2_f4_02_octorok_out_of_range_anim_frame_and_subid_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let seq =
            load_object_sprite_sequence(rom, ObjectKind::Enemy, 0x09, 0, 0, Facing::Down).unwrap();
        let wrapped = decode_object_sprite_frame(
            rom,
            SpriteLookupKey {
                game: rom.game_id(),
                kind: ObjectKind::Enemy,
                rom_id: 0x09,
                subid: 0,
                state: 0,
                anim_frame: 255,
                facing: Facing::Down,
            },
        )
        .unwrap();
        assert_eq!(wrapped, seq.frames[255 % seq.frames.len()]);

        let clamped_sub =
            load_object_sprite_sequence(rom, ObjectKind::Enemy, 0x09, 255, 0, Facing::Down)
                .unwrap();
        let sub4 =
            load_object_sprite_sequence(rom, ObjectKind::Enemy, 0x09, 4, 0, Facing::Down).unwrap();
        assert_eq!(clamped_sub, sub4);
    }
}

#[test]
fn t2_f4_03_oam_xy_flip_symmetry_both_roms() {
    let (seasons, ages) = discover_both_roms();
    // Verify authentic Octorok Up frame 0 pieces (08 00 00 40 | 08 08 00 60) in Seasons
    let pieces = parse_oam_metasprite(&seasons, BankAddr::new(0x12, 0x5327)).unwrap();
    assert_eq!(pieces.pieces.len(), 2);
    assert_eq!(pieces.pieces[0].flags, 0x40);
    assert_eq!(pieces.pieces[1].flags, 0x60);

    for rom in [&seasons, &ages] {
        let seq =
            load_object_sprite_sequence(rom, ObjectKind::Enemy, 0x09, 0, 0, Facing::Up).unwrap();
        let frame = &seq.frames[0];
        assert_eq!(frame.width, 16);
        assert_eq!(frame.height, 16);
        for y in 0..16usize {
            for x in 0..8usize {
                let left = (y * 16 + x) * 4;
                let right = (y * 16 + (15 - x)) * 4;
                assert_eq!(
                    &frame.rgba[left..left + 4],
                    &frame.rgba[right..right + 4],
                    "{} Octorok Up frame 0 not X-symmetric at ({x},{y})",
                    rom.game_id()
                );
            }
        }
    }
}

#[test]
fn t2_f4_04_invalid_object_ids_rejected_both_roms() {
    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        let spec = tables_for(rom.game_id());
        assert!(matches!(
            load_object_sprite_sequence(rom, ObjectKind::Enemy, 0xFF, 0, 0, Facing::Down),
            Err(RomError::InvalidFormat(_))
        ));
        assert!(matches!(
            load_object_sprite_sequence(
                rom,
                ObjectKind::Part,
                spec.part_count,
                0,
                0,
                Facing::Down
            ),
            Err(RomError::InvalidFormat(_))
        ));
        assert!(matches!(
            load_object_sprite_sequence(
                rom,
                ObjectKind::Interaction,
                spec.interaction_count,
                0,
                0,
                Facing::Down
            ),
            Err(RomError::InvalidFormat(_))
        ));
        let wrong_game = match rom.game_id() {
            GameId::Seasons => GameId::Ages,
            GameId::Ages => GameId::Seasons,
        };
        assert!(matches!(
            decode_object_sprite_frame(
                rom,
                SpriteLookupKey {
                    game: wrong_game,
                    kind: ObjectKind::Enemy,
                    rom_id: 0x09,
                    subid: 0,
                    state: 0,
                    anim_frame: 0,
                    facing: Facing::Down,
                }
            ),
            Err(RomError::InvalidFormat(_))
        ));
    }
}

#[test]
fn t2_f4_05_negative_oam_offsets_adjust_origin_both_roms() {
    let (seasons, ages) = discover_both_roms();
    let leaf_oam = parse_oam_metasprite(&seasons, BankAddr::new(0x13, 0x4B9B)).unwrap();
    assert_eq!(leaf_oam.pieces[0].x_offset, -4); // 0xFC

    for rom in [&seasons, &ages] {
        let leaves =
            load_object_sprite_sequence(rom, ObjectKind::Interaction, 0x00, 0, 0, Facing::Down)
                .unwrap();
        assert_eq!(leaves.frames[0].origin_x, 12); // -(-4 - 8) = 12
        assert!(leaves.frames[0].width >= 20);
    }

    // Direct negative dx/dy rasterization check
    let tiles = load_object_gfx_tiles(&seasons, 0x74).unwrap();
    let pals = [[[0, 0, 0, 0], [255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]; 8];
    let neg_frame = MetaspriteFrame {
        pieces: vec![OamPiece {
            y_offset: -5,
            x_offset: -10,
            tile_index: 0,
            flags: 0,
        }],
    };
    let decoded = rasterize_metasprite(&neg_frame, &tiles, &pals, 0, 0).unwrap();
    assert_eq!(decoded.origin_x, 18); // -(-10 - 8)
    assert_eq!(decoded.origin_y, 21); // -(-5 - 16)
    assert_eq!(decoded.width, 8);
    assert_eq!(decoded.height, 16);
}

#[test]
fn t2_f4_06_corrupt_gfx_header_returns_error_not_panic() {
    for (game, mode_bank) in [
        (GameId::Seasons, 0x3Fu8), // Raw OOB at 3f:7fff
        (GameId::Seasons, 0x7F),   // Lz5 OOB
        (GameId::Ages, 0xBF),      // BlockMask16 OOB
        (GameId::Ages, 0xFF),      // Lz11 OOB
    ] {
        let corrupt = synthetic_rom_with(game, |bytes| {
            let spec = tables_for(game);
            let off = usize::from(spec.object_gfx_header_table.bank()) * BANK_SIZE
                + usize::from(spec.object_gfx_header_table.cpu_addr() - 0x4000);
            bytes[off] = mode_bank;
            bytes[off + 1] = 0x7F;
            bytes[off + 2] = 0xFF;
        });
        assert!(matches!(
            load_object_gfx_tiles(&corrupt, 0),
            Err(RomError::OutOfBounds { .. })
        ));
    }
}

// ============================================================================
// F5 — Cross-ROM Verification & oracle-inspect Consistency
// (T1-F5-01..05, T2-F5-01..05)
// ============================================================================

#[test]
fn t1_f5_01_cli_info_verifies_both_roms() {
    let out = run_inspect(&["info"]);
    assert!(
        out.status.success(),
        "oracle-inspect info failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("AZ7E"));
    assert!(stdout.contains(KNOWN_SHA256_SEASONS_US));
    assert!(stdout.contains("AZ8E"));
    assert!(stdout.contains(KNOWN_SHA256_AGES_US));
    assert!(stdout.contains("(OK)"));
}

#[test]
fn t1_f5_02_cli_disasm_enemy_loader_both_roms() {
    for game in ["seasons", "ages"] {
        let out = run_inspect(&["disasm", "--game", game, "--addr", "3f:4368", "--count", "25"]);
        assert!(
            out.status.success(),
            "disasm failed for {game}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("call $4337"));
        assert!(stdout.contains("call $42bb"));
        assert!(stdout.contains("bit 7, (hl)"));
    }
}

#[test]
fn t1_f5_03_cli_objects_seasons_d4_and_ages_74() {
    let s_out = run_inspect(&["objects", "--game", "seasons", "--group", "0", "--room", "d4"]);
    assert!(s_out.status.success());
    let s_stdout = String::from_utf8_lossy(&s_out.stdout);
    assert!(s_stdout.contains("Enemy id=0x09"));
    assert!(s_stdout.contains("( 56, 56)"));
    assert!(s_stdout.contains("( 88, 24)"));

    let a_out = run_inspect(&["objects", "--game", "ages", "--group", "0", "--room", "74"]);
    assert!(a_out.status.success());
    let a_stdout = String::from_utf8_lossy(&a_out.stdout);
    assert!(a_stdout.contains("Enemy id=0x09"));
    assert!(a_stdout.contains("Enemy id=0x0C"));
}

#[test]
fn t1_f5_04_cross_rom_shared_stats_and_tile_drops() {
    let (seasons, ages) = discover_both_roms();
    let s_stats = seasons
        .slice(tables_for(GameId::Seasons).enemy_stat_table, 0x1C * 4)
        .unwrap();
    let a_stats = ages
        .slice(tables_for(GameId::Ages).enemy_stat_table, 0x1C * 4)
        .unwrap();
    assert_eq!(s_stats, a_stats);

    for (enemy_id, subid) in [
        (0x09u8, 0u8),
        (0x09, 2),
        (0x0B, 0),
        (0x0B, 1),
        (0x0C, 0),
        (0x20, 0),
        (0x12, 0),
        (0x31, 0),
        (0x32, 0),
        (0x1B, 0),
    ] {
        let s = lookup_enemy_stats(&seasons, enemy_id, subid).unwrap();
        let a = lookup_enemy_stats(&ages, enemy_id, subid).unwrap();
        assert_eq!(s.stat_idx, a.stat_idx);
        assert_eq!(s.collision_radius_y, a.collision_radius_y);
        assert_eq!(s.collision_radius_x, a.collision_radius_x);
        assert_eq!(
            s.contact_damage_quarter_hearts,
            a.contact_damage_quarter_hearts
        );
        assert_eq!(s.health, a.health);
    }

    for cat in 1..=12u8 {
        assert_eq!(
            lookup_tile_drop_spec(&seasons, cat).unwrap(),
            lookup_tile_drop_spec(&ages, cat).unwrap()
        );
    }
}

#[test]
fn t1_f5_05_cli_hex_wooden_sword_hitbox_both_roms() {
    let s_out = run_inspect(&["hex", "--game", "seasons", "--addr", "07:5e79", "--len", "16"]);
    let a_out = run_inspect(&["hex", "--game", "ages", "--addr", "07:60fa", "--len", "16"]);
    assert!(s_out.status.success());
    assert!(a_out.status.success());

    let s_bytes = parse_hex_dump_bytes(&String::from_utf8_lossy(&s_out.stdout));
    let a_bytes = parse_hex_dump_bytes(&String::from_utf8_lossy(&a_out.stdout));
    assert_eq!(s_bytes.len(), 16);
    assert_eq!(s_bytes, a_bytes);
    assert_eq!(
        s_bytes,
        vec![
            0x09, 0x06, 0xFE, 0x10, 0x06, 0x09, 0xF2, 0x00, 0x09, 0x06, 0x00, 0xF1, 0x06, 0x09,
            0xF2, 0x00
        ]
    );
}

#[test]
fn t2_f5_01_cli_info_empty_temp_dir_fails_cleanly() {
    let guard = TempDirGuard::new("oracle_e2e_empty_roms");
    let dir_str = guard.path.to_str().expect("utf8 temp dir path");
    let out = run_inspect(&["info", "--dir", dir_str]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.is_empty());
    assert!(!stderr.contains("panicked"));
    assert!(stderr.contains("no Oracle of Ages/Seasons"));
}

#[test]
fn t2_f5_02_cli_hex_invalid_game_fails_cleanly() {
    let out = run_inspect(&["hex", "--game", "invalid", "--addr", "00:0100"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("seasons or ages"));
    assert!(!stderr.contains("panicked"));
}

#[test]
fn t2_f5_03_cli_hex_oob_bank_and_cross_bank_fails_cleanly() {
    for game in ["seasons", "ages"] {
        for (addr, len) in [("99:4000", "16"), ("00:7fff", "16"), ("01:7fff", "16")] {
            let out = run_inspect(&["hex", "--game", game, "--addr", addr, "--len", len]);
            assert!(!out.status.success(), "{game} {addr} should fail");
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(!stderr.is_empty());
            assert!(!stderr.contains("panicked"));
        }
    }
}

#[test]
fn t2_f5_04_cli_objects_invalid_group_fails_cleanly() {
    let out = run_inspect(&["objects", "--game", "ages", "--group", "8", "--room", "00"]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("object group 8 out of range"));
    assert!(!stderr.contains("panicked"));
}

#[test]
fn t2_f5_05_cli_ptrs_invalid_stride_fails_cleanly() {
    let out = run_inspect(&[
        "ptrs",
        "--game",
        "seasons",
        "--addr",
        "04:4000",
        "--stride",
        "5",
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--stride must be 2"));
    assert!(!stderr.contains("panicked"));
}

// ============================================================================
// Tier 3 — Cross-Feature Pairwise (T3-14: F5 + F1)
// ============================================================================

#[test]
fn t3_14_cli_hex_enemy_stat_table_matches_lookup_enemy_stats_both_roms() {
    let (seasons, ages) = discover_both_roms();
    let targets = [
        (0x09u8, 0u8),
        (0x09, 2),
        (0x09, 4),
        (0x0B, 0),
        (0x0B, 1),
        (0x0C, 0),
        (0x0C, 1),
        (0x20, 0),
        (0x20, 1),
        (0x12, 0),
        (0x31, 0),
        (0x31, 1),
        (0x31, 2),
        (0x32, 0),
        (0x1B, 0),
    ];

    for (rom, game_arg, addr_arg) in [
        (&seasons, "seasons", "3f:5ff3"),
        (&ages, "ages", "3f:5fb9"),
    ] {
        let stat_count = usize::from(tables_for(rom.game_id()).enemy_stat_count);
        let len_arg = (stat_count * 4).to_string();
        let out = run_inspect(&["hex", "--game", game_arg, "--addr", addr_arg, "--len", &len_arg]);
        assert!(out.status.success());
        let raw_table = parse_hex_dump_bytes(&String::from_utf8_lossy(&out.stdout));
        assert_eq!(raw_table.len(), stat_count * 4);

        for (enemy_id, subid) in targets {
            let entry = lookup_enemy_stats(rom, enemy_id, subid).unwrap();
            let off = usize::from(entry.stat_idx) * 4;
            let raw_ry = raw_table[off];
            let raw_rx = raw_table[off + 1];
            let raw_neg_dmg = raw_table[off + 2] as i8;
            let expected_dmg = if raw_neg_dmg < 0 {
                raw_neg_dmg.unsigned_abs()
            } else {
                0
            };
            let raw_hp = raw_table[off + 3];

            assert_eq!(entry.collision_radius_y, raw_ry);
            assert_eq!(entry.collision_radius_x, raw_rx);
            assert_eq!(entry.contact_damage_quarter_hearts, expected_dmg);
            assert_eq!(entry.health, raw_hp);
        }
    }
}

#[test]
fn b1_rom_font_and_compressed_text_decoder_both_roms() {
    use oracle_rom::chests::{
        load_group_chests, load_group_signposts, lookup_room_chest, lookup_rupee_value,
        lookup_signpost_text, lookup_treasure_object, CHEST_WRONG_SIDE_TEXT,
        SIGNPOST_WRONG_SIDE_TEXT, TREASURE_TEXT_GROUP,
    };
    use oracle_rom::sprites::LinkSprites;
    use oracle_rom::text::{decode_text, RomFont, TextSubstitutions};

    let (seasons, ages) = discover_both_roms();
    let subs = TextSubstitutions::default();

    for rom in [&seasons, &ages] {
        // 1. Authentic Bank 1C 8x16 ROM font glyphs
        let font = RomFont::load_from_rom(rom).expect("load Bank 1C ROM font");
        for ch in b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!?" {
            let mut lit = 0usize;
            for y in 0..RomFont::GLYPH_H {
                for x in 0..RomFont::GLYPH_W {
                    if font.glyph_pixel(*ch, x, y) {
                        lit += 1;
                    }
                }
            }
            assert!(
                lit >= 6,
                "{} font glyph '{}' (0x{:02X}) had only {lit} lit pixels",
                rom.game_id(),
                *ch as char,
                ch
            );
        }
        // Space (0x20) must be blank.
        let space_lit = (0..RomFont::GLYPH_H)
            .flat_map(|y| (0..RomFont::GLYPH_W).map(move |x| (x, y)))
            .filter(|&(x, y)| font.glyph_pixel(b' ', x, y))
            .count();
        assert_eq!(space_lit, 0, "{} space glyph should be blank", rom.game_id());

        // 2. Wrong-side chest & signpost texts (`TX_510D` / `TX_510E`)
        let wrong_chest =
            decode_text(rom, CHEST_WRONG_SIDE_TEXT.0, CHEST_WRONG_SIDE_TEXT.1, &subs).unwrap();
        assert!(
            wrong_chest.plain_text.contains("open"),
            "{} TX_510D unexpected: {:?}",
            rom.game_id(),
            wrong_chest.plain_text
        );
        let wrong_sign =
            decode_text(rom, SIGNPOST_WRONG_SIDE_TEXT.0, SIGNPOST_WRONG_SIDE_TEXT.1, &subs)
                .unwrap();
        assert!(
            wrong_sign.plain_text.contains("read"),
            "{} TX_510E unexpected: {:?}",
            rom.game_id(),
            wrong_sign.plain_text
        );

        // 3. Link 1-hand & 2-hand item hold-up poses (`1A:4DA0`, `1A:4DE0`)
        let link = LinkSprites::load_from_rom(rom, 0).unwrap();
        let h1_opaque = link
            .get_item_1hand
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 0)
            .count();
        let h2_opaque = link
            .get_item_2hand
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 0)
            .count();
        assert!(h1_opaque > 60 && h2_opaque > 60);

        // 4. Overworld signposts & dungeon chests decode cleanly
        let signs = load_group_signposts(rom, 0).unwrap();
        assert!(signs.len() >= 15, "{} expected >= 15 overworld signposts", rom.game_id());
        let chests_g4 = load_group_chests(rom, 4).unwrap();
        assert!(chests_g4.len() >= 40, "{} expected >= 40 group-4 chests", rom.game_id());
        for c in &chests_g4 {
            let info = lookup_treasure_object(rom, c.treasure_id, c.treasure_subid).unwrap();
            if let Some(ti) = info.text_index {
                let txt = decode_text(rom, TREASURE_TEXT_GROUP, ti, &subs).unwrap();
                assert!(!txt.plain_text.is_empty());
            }
        }
    }

    // 5. Game-specific real ROM ground truth checks
    // Seasons Horon Village Maku Tree Gate signpost (`g0 rD9 tile 0x43`)
    let (sg, si) = lookup_signpost_text(&seasons, 0, 0xD9, 0x43).unwrap();
    let s_sign = decode_text(&seasons, sg, si, &subs).unwrap();
    assert!(s_sign.plain_text.contains("Maku Tree Gate"));

    // Seasons D1 Gnarled Root Dungeon Wooden Sword chest (`g4 r06`) & 20-Rupee overworld chest (`g0 rF5`)
    let s_chest = lookup_room_chest(&seasons, 0, 0xF5).unwrap().unwrap();
    let s_info = lookup_treasure_object(&seasons, s_chest.treasure_id, s_chest.treasure_subid).unwrap();
    assert_eq!(s_chest.treasure_id, 0x28);
    assert_eq!(lookup_rupee_value(&seasons, s_info.param).unwrap(), 20);
    let s_txt = decode_text(&seasons, TREASURE_TEXT_GROUP, s_info.text_index.unwrap(), &subs).unwrap();
    assert!(s_txt.plain_text.contains("20 Rupees"));

    // Ages Lynna City signpost (`g0 r2A tile 0x35`) & D1 Spirit's Grave Small Key chest (`g4 r1A`)
    let (ag, ai) = lookup_signpost_text(&ages, 0, 0x2A, 0x35).unwrap();
    let a_sign = decode_text(&ages, ag, ai, &subs).unwrap();
    assert!(a_sign.plain_text.contains("Lynna City"));

    let a_chest = lookup_room_chest(&ages, 4, 0x1A).unwrap().unwrap();
    let a_info = lookup_treasure_object(&ages, a_chest.treasure_id, a_chest.treasure_subid).unwrap();
    assert_eq!(a_chest.treasure_id, 0x30); // Small Key
    let a_txt = decode_text(&ages, TREASURE_TEXT_GROUP, a_info.text_index.unwrap(), &subs).unwrap();
    assert!(a_txt.plain_text.contains("Small Key"));

    // 6. Big 200-Rupee (`Interaction 0x60`, subid `0x2E`) must decode full 16x16 OAM shape (`anim_idx = 3`).
    for rom in [&seasons, &ages] {
        let big_rupee = oracle_rom::metasprites::load_object_sprite_sequence(
            rom,
            oracle_rom::objects::ObjectKind::Interaction,
            0x60,
            0x2E,
            0,
            oracle_rom::sprites::Facing::Down,
        )
        .unwrap();
        assert_eq!(
            (big_rupee.frames[0].width, big_rupee.frames[0].height),
            (16, 16),
            "{}: Big 200-Rupee (Interaction 0x60 subid 0x2E) must be 16x16, not sliced 8x16",
            rom.game_id()
        );
    }
}

#[test]
fn b1_audit_all_signposts_across_every_room_in_both_roms() {
    use oracle_rom::chests::{load_group_signposts, lookup_signpost_text, SIGNPOST_FALLBACK_TEXT};
    use oracle_rom::text::{decode_text, TextSubstitutions};
    use oracle_rom::world_data::{load_room_layout, load_room_tileset_id, load_tileset_header};

    let (seasons, ages) = discover_both_roms();
    let subs = TextSubstitutions::default();

    for rom in [&seasons, &ages] {
        // 1. Every entry in Bank 06 signpostTextTable (`06:7552` S / `06:7784` A) must decode cleanly.
        let mut table_entries = 0usize;
        for group in 0..=5u8 {
            let entries = load_group_signposts(rom, group).unwrap();
            for e in entries {
                table_entries += 1;
                let dec = decode_text(rom, e.text_group, e.text_index, &subs)
                    .unwrap_or_else(|err| panic!("{} g{group} r{:02X}: {err}", rom.game_id(), e.room_id));
                assert!(
                    !dec.plain_text.trim().is_empty(),
                    "{} signpost g{group} r{:02X} tile=0x{:02X} decoded empty",
                    rom.game_id(),
                    e.room_id,
                    e.tile_pos
                );
            }
        }
        assert!(table_entries >= 15, "{} expected >= 15 signpost entries", rom.game_id());

        // 2. Scan every single room in groups 0..=5 for tile 0xF2 and verify lookup_signpost_text.
        let mut f2_tiles = 0usize;
        let mut matched_exact = 0usize;
        let mut fallback_used = 0usize;
        for group in 0..=5u8 {
            for room_id in 0..=255u8 {
                let ts_id = load_room_tileset_id(rom, group, room_id).unwrap();
                let header = load_tileset_header(rom, ts_id, 0).unwrap();
                let layout = load_room_layout(rom, header.layout_group, room_id).unwrap();
                for row in 0..layout.height {
                    for col in 0..layout.width {
                        if layout.get(col, row) == 0xF2 {
                            f2_tiles += 1;
                            let tile_pos = ((row as u8) << 4) | (col as u8);
                            let (tg, ti) = lookup_signpost_text(rom, group, room_id, tile_pos).unwrap();
                            let dec = decode_text(rom, tg, ti, &subs).unwrap();
                            assert!(!dec.plain_text.trim().is_empty());
                            if (tg, ti) == SIGNPOST_FALLBACK_TEXT {
                                fallback_used += 1;
                            } else {
                                matched_exact += 1;
                            }
                        }
                    }
                }
            }
        }
        println!(
            "{}: signpostTable entries={table_entries}, room 0xF2 tiles={f2_tiles} (exact={matched_exact}, fallback={fallback_used})",
            rom.game_id()
        );
        assert!(matched_exact >= 15);
    }
}

#[test]
fn b2_decode_real_rom_npc_scripts_and_shop_tables_both_roms() {
    use oracle_rom::scripts::{
        decode_script_instruction, load_shop_item, resolve_npc_script, ScriptInstruction,
    };
    use oracle_rom::text::{decode_text, TextSubstitutions};

    let (seasons, ages) = discover_both_roms();
    let subs = TextSubstitutions::default();

    // 1. Seasons Horon Village NPC `0x3D` (`08:594A` -> `08:59F6` -> `0B:51B3`)
    let s_npc = resolve_npc_script(&seasons, 0x3D, 0x80).expect("Seasons NPC 0x3D script");
    assert_eq!(s_npc.bank, 0x0B);
    assert_eq!(s_npc.addr, 0x51B3);
    let (inst0, next_pc) = decode_script_instruction(&seasons, s_npc.bank, s_npc.addr, false).unwrap();
    assert_eq!(
        inst0,
        ScriptInstruction::SetTextId {
            group: 0x10,
            index: 0x00,
        }
    );
    let (inst1, _) = decode_script_instruction(&seasons, s_npc.bank, next_pc, false).unwrap();
    assert!(matches!(inst1, ScriptInstruction::JumpIfMemoryEq { addr: 0xCC01, .. }));

    // 2. Ages Lynna City NPC `0x3D` (`08:7F53` -> `0C:5D90`) & `0x44` (`09:562A` -> `0C:602B`)
    let a_npc3d = resolve_npc_script(&ages, 0x3D, 0x00).expect("Ages NPC 0x3D script");
    assert_eq!(a_npc3d.bank, 0x0C);
    assert_eq!(a_npc3d.addr, 0x5D90);
    let (a_inst0, _) = decode_script_instruction(&ages, a_npc3d.bank, a_npc3d.addr, false).unwrap();
    assert_eq!(
        a_inst0,
        ScriptInstruction::JumpIfGlobalFlagSet {
            flag: 0x11,
            target: 0x5D97,
        }
    );

    let a_npc44 = resolve_npc_script(&ages, 0x44, 0x03).expect("Ages NPC 0x44 subid 3 script");
    assert_eq!(a_npc44.bank, 0x0C);
    let (a_44_0, _) = decode_script_instruction(&ages, a_npc44.bank, a_npc44.addr, false).unwrap();
    assert!(matches!(a_44_0, ScriptInstruction::RunScriptSetText { group: Some(0x16), .. }));

    // 3. Real ROM Shop Item Tables (`08:4C93`/`08:4CCE` S & `09:44BA`/`09:44F7` A) + TX_0E prompts
    for rom in [&seasons, &ages] {
        let hearts = load_shop_item(rom, 0x01).expect("shop subid 0x01 (3 Hearts)");
        let shield = load_shop_item(rom, 0x03).expect("shop subid 0x03 (Wooden Shield)");
        let bombs = load_shop_item(rom, 0x04).expect("shop subid 0x04 (10 Bombs)");
        assert_eq!((hearts.price, hearts.treasure_id, hearts.text_index), (10, 0x29, 0x02));
        assert_eq!((shield.price, shield.treasure_id, shield.text_index), (30, 0x01, 0x03));
        assert_eq!((bombs.price, bombs.treasure_id, bombs.text_index), (20, 0x03, 0x04));

        let greet = decode_text(rom, 0x0E, 0x00, &subs).unwrap();
        assert!(greet.plain_text.contains("Welcome"), "{}: {:?}", rom.game_id(), greet.plain_text);

        let no_rupees = decode_text(rom, 0x0E, 0x06, &subs).unwrap();
        assert!(
            no_rupees.plain_text.contains("Rupees"),
            "{}: {:?}",
            rom.game_id(),
            no_rupees.plain_text
        );

        let prompt_hearts = decode_text(rom, 0x0E, 0x02, &subs).unwrap();
        assert!(prompt_hearts.plain_text.contains("3 Hearts"));
        assert!(
            !prompt_hearts.plain_text.contains("Welcome"),
            "{}: TX_0E02 must terminate cleanly on 0x0F 0x00 without bleeding into TX_0E00",
            rom.game_id()
        );
    }
}

#[test]
fn track_c1_weapon_masks_and_sprites_both_roms() {
    use oracle_rom::sprites::{ItemEffectSprites, LinkSprites};
    use oracle_rom::tiles_breakable::{
        BOMB_WEAPON_MASK, EMBER_SEED_WEAPON_MASK, POWER_BRACELET_WEAPON_MASK,
    };
    use oracle_rom::ui_assets::decode_seed_hud_icon_16x16;

    let (seasons, ages) = discover_both_roms();

    // Verify Power Bracelet (0x0001), Bomb (0x0010), and Ember Seed (0x1000) weapon masks
    // against real overworld & D1 breakable tile rules in both ROMs.
    for rom in [&seasons, &ages] {
        let ow_bush = lookup_breakable_tile(rom, 0, 0xC5).unwrap().expect("overworld bush");
        assert_ne!(ow_bush.weapon_mask & POWER_BRACELET_WEAPON_MASK, 0);
        assert_ne!(ow_bush.weapon_mask & BOMB_WEAPON_MASK, 0);
        assert_ne!(ow_bush.weapon_mask & EMBER_SEED_WEAPON_MASK, 0);

        let d1_col_group = match rom.game_id() {
            oracle_rom::GameId::Seasons => 4,
            oracle_rom::GameId::Ages => 2,
        };
        let d1_cracked = lookup_breakable_tile(rom, d1_col_group, 0x30)
            .unwrap()
            .expect("D1 cracked wall 0x30");
        assert_ne!(d1_cracked.weapon_mask & BOMB_WEAPON_MASK, 0);

        let d1_pot = lookup_breakable_tile(rom, d1_col_group, 0x10)
            .unwrap()
            .expect("D1 pot 0x10");
        assert_ne!(d1_pot.weapon_mask & POWER_BRACELET_WEAPON_MASK, 0);

        // Link grab/pull/carry sprites and ItemEffectSprites must decode non-empty RGBA
        let link = LinkSprites::load_from_rom(rom, 0).expect("LinkSprites");
        for dir in 0..4 {
            assert!(link.grab[dir].as_chunks::<4>().0.iter().any(|p| p[3] > 0));
            assert!(link.pull_a[dir].as_chunks::<4>().0.iter().any(|p| p[3] > 0));
            assert!(link.pull_b[dir].as_chunks::<4>().0.iter().any(|p| p[3] > 0));
            for frame in &link.carry[dir] {
                assert!(frame.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
            }
        }

        let fx = ItemEffectSprites::load_from_rom(rom).expect("ItemEffectSprites");
        assert!(fx.bomb.len() >= 2);
        assert!(fx.explosion.len() >= 5);
        assert!(fx.ember_flame.len() >= 4);
        assert!(fx.scent_seed.len() >= 2);
        assert!(fx.gale_wind.len() >= 2);
        assert!(!fx.mystery_seed.is_empty());
        assert!(fx.pegasus_dust.len() >= 3);
        for seq in [
            &fx.bomb,
            &fx.explosion,
            &fx.ember_flame,
            &fx.scent_seed,
            &fx.gale_wind,
            &fx.mystery_seed,
            &fx.pegasus_dust,
        ] {
            for frame in seq {
                assert!(frame.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
            }
        }

        for seed_tid in 0x20..=0x24u8 {
            let icon = decode_seed_hud_icon_16x16(rom, seed_tid)
                .unwrap_or_else(|| panic!("{} seed 0x{seed_tid:02X}", rom.game_id()));
            assert!(icon.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
        }
    }

    // Seasons sapling 0xCA is burnable with Ember Seed (0x1000)
    let s_sapling = lookup_breakable_tile(&seasons, 0, 0xCA).unwrap().expect("Seasons sapling 0xCA");
    assert_ne!(s_sapling.weapon_mask & EMBER_SEED_WEAPON_MASK, 0);
}

#[test]
fn t2_f1_bank03_speed_vec_32dir_both_roms() {
    use oracle_rom::tables::lookup_speed_vec_32dir;

    let (seasons, ages) = discover_both_roms();
    for rom in [&seasons, &ages] {
        assert_eq!(lookup_speed_vec_32dir(rom, 0x00, 0x00), (0, 0));
        assert_eq!(lookup_speed_vec_32dir(rom, 0x28, 0x80), (0, 0));

        // Cardinal directions (Up=0x00, Right=0x08, Down=0x10, Left=0x18)
        for (speed, subpx) in [
            (0x05u8, 32i32),
            (0x0A, 64),
            (0x14, 128),
            (0x1E, 192),
            (0x28, 256),
            (0x32, 320),
            (0x3C, 384),
            (0x50, 512),
        ] {
            assert_eq!(lookup_speed_vec_32dir(rom, speed, 0x00), (0, -subpx));
            assert_eq!(lookup_speed_vec_32dir(rom, speed, 0x08), (subpx, 0));
            assert_eq!(lookup_speed_vec_32dir(rom, speed, 0x10), (0, subpx));
            assert_eq!(lookup_speed_vec_32dir(rom, speed, 0x18), (-subpx, 0));
        }

        // Exact diagonal (angle = 0x04 -> +x, -y)
        assert_eq!(lookup_speed_vec_32dir(rom, 0x28, 0x04), (181, -181));
        assert_eq!(lookup_speed_vec_32dir(rom, 0x3C, 0x04), (271, -271));
    }
}
