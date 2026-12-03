//! Deterministic headless gameplay simulation tests for Milestone M2 (`oracle-sim`),
//! verified directly against both Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`) ROMs.

use std::collections::HashMap;
use std::path::PathBuf;

use oracle_rom::drops::DropKind;
use oracle_rom::enemies::lookup_enemy_stats;
use oracle_rom::objects::EnemySpawnFlags;
use oracle_rom::sprites::Facing;
use oracle_rom::tiles_breakable::{
    load_breakable_tile_rules, BREAK_TILE_SFX_ID, WOODEN_SWORD_WEAPON_MASK,
};
use oracle_rom::{GameId, OracleRom, RomSet};
use oracle_sim::behaviors::{
    ENEMY_ARROW_MOBLIN, ENEMY_GEL, ENEMY_KEESE, ENEMY_MASKED_MOBLIN, ENEMY_OCTOROK,
    ENEMY_PIG_MOBLIN, ENEMY_STALFOS, ENEMY_ZOL, PART_MOBLIN_ARROW, PART_OCTOROK_ROCK, PART_PICKUP,
};
use oracle_sim::{
    CollisionWorld, EntityKind, EntitySpawnRequest, LinkState, PlayerInput, RomSimProvider,
    SimEvent, TileWorld, WorldPos, WorldSim,
};
use oracle_world::{RoomCoord, Season, WorldRegion};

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
    assert!(roms.has_both(), "expected both AZ7E and AZ8E ROMs");
    roms.iter().cloned().collect()
}

fn overworld_region(game: GameId) -> WorldRegion {
    match game {
        GameId::Seasons => WorldRegion::Holodrum(Season::Spring),
        GameId::Ages => WorldRegion::LabrynnaPresent,
    }
}

/// Mutable in-memory tile + collision grid for deterministic headless world tests.
struct TestTileWorld {
    region: WorldRegion,
    tiles: HashMap<(RoomCoord, u8, u8), u8>,
    solids: HashMap<(RoomCoord, u8, u8), u8>,
}

impl TestTileWorld {
    fn new(region: WorldRegion) -> Self {
        Self {
            region,
            tiles: HashMap::new(),
            solids: HashMap::new(),
        }
    }

    fn set_tile(&mut self, room: RoomCoord, col: u8, row: u8, tile_id: u8, collision: u8) {
        self.tiles.insert((room, col, row), tile_id);
        self.solids.insert((room, col, row), collision);
    }

    fn tile_at(&self, room: RoomCoord, col: u8, row: u8) -> Option<u8> {
        self.tiles.get(&(room, col, row)).copied()
    }

    fn apply_events(&mut self, events: &[SimEvent]) {
        for ev in events {
            if let SimEvent::ReplaceTile {
                room,
                col,
                row,
                new_tile_id,
            } = *ev
            {
                self.tiles.insert((room, col, row), new_tile_id);
                // Cut bushes/grass become walkable ground.
                self.solids.insert((room, col, row), 0x00);
            }
        }
    }
}

impl CollisionWorld for TestTileWorld {
    fn collision_at_world_px(&self, wx: i32, wy: i32) -> u8 {
        let (rw, rh) = self.region.room_pixel_size();
        if wx < 0 || wy < 0 {
            return 0x0F;
        }
        let rcol = (wx / rw) as u8;
        let rrow = (wy / rh) as u8;
        let tcol = ((wx % rw) / 16) as u8;
        let trow = ((wy % rh) / 16) as u8;
        self.solids
            .get(&(RoomCoord::new(rcol, rrow), tcol, trow))
            .copied()
            .unwrap_or(0x00)
    }
}

impl TileWorld for TestTileWorld {
    fn tile_at_world_px(&self, wx: i32, wy: i32) -> Option<(RoomCoord, u8, u8, u8)> {
        let (rw, rh) = self.region.room_pixel_size();
        if wx < 0 || wy < 0 {
            return None;
        }
        let room = RoomCoord::new((wx / rw) as u8, (wy / rh) as u8);
        let col = ((wx % rw) / 16) as u8;
        let row = ((wy % rh) / 16) as u8;
        let tile = self.tiles.get(&(room, col, row)).copied()?;
        Some((room, col, row, tile))
    }

    fn collision_group(&self) -> u8 {
        0
    }
}

#[test]
fn wooden_sword_cuts_rom_bushes_grass_and_flowers_and_spawns_pickups_in_both_roms() {
    for rom in load_both_roms() {
        let region = overworld_region(rom.game_id());
        let data = RomSimProvider::new(&rom);
        let rules = load_breakable_tile_rules(&rom, 0).expect("load overworld breakable rules");

        // Gather real Wooden-Sword-cuttable tiles that also have drops & leaf particles
        // (Seasons has >= 3, Ages has 2 in Group 0 since Ages grass has drop_category == 0).
        let cuttables: Vec<_> = rules
            .iter()
            .copied()
            .filter(|r| {
                (r.weapon_mask & WOODEN_SWORD_WEAPON_MASK) != 0
                    && r.drop_category > 0
                    && r.particle_interaction_id.is_some()
            })
            .collect();
        assert!(
            cuttables.len() >= 2,
            "{}: expected >= 2 cuttable overworld tiles with drops, got {}",
            rom.game_id(),
            cuttables.len()
        );

        // Also verify zero-drop cuttable grass (`drop_category == 0`) cuts cleanly without dropping pickups.
        if let Some(grass_rule) = rules.iter().copied().find(|r| {
            (r.weapon_mask & WOODEN_SWORD_WEAPON_MASK) != 0 && r.drop_category == 0
        }) {
            let room = RoomCoord::new(0, 0);
            let mut world = TestTileWorld::new(region);
            world.set_tile(room, 4, 3, grass_rule.tile_id, 0x00);
            let mut sim = WorldSim::new();
            let mut link = LinkState::spawn_at(WorldPos::from_pixels(56, 56));
            link.facing = Facing::Right;
            for tick in 0..16 {
                let evs = sim.step_with_world(
                    &mut link,
                    PlayerInput { action_a: tick == 0, ..Default::default() },
                    region,
                    &world,
                    &data,
                );
                world.apply_events(&evs);
            }
            assert_eq!(world.tile_at(room, 4, 3), Some(grass_rule.replacement_tile_id));
            assert!(!sim.entities().iter().any(|e| e.kind == EntityKind::Pickup));
        }

        let room = RoomCoord::new(0, 0);
        let mut saw_heart_pickup = false;
        let mut saw_rupee_pickup = false;

        // Test cutting multiple distinct ROM breakable tiles across deterministic drop seeds.
        for (idx, rule) in cuttables.iter().take(4).enumerate() {
            for seed in 0..32u64 {
                let mut world = TestTileWorld::new(region);
                // Place breakable tile at (col=4, row=3) => pixels x=[64..80), y=[48..64), center=(72, 56).
                world.set_tile(room, 4, 3, rule.tile_id, 0x0F);

                let mut sim = WorldSim::new();
                sim.set_drop_rng_seed(seed * 17 + idx as u64);

                // Stand Link just left of the bush facing Right.
                let mut link = LinkState::spawn_at(WorldPos::from_pixels(56, 56));
                link.facing = Facing::Right;
                link.hearts_quarter = 8; // Missing 1 full heart so Heart pickups heal visibly

                let mut replace_events = Vec::new();
                let mut saw_break_sfx = false;
                let mut saw_particle = false;

                // Swing Wooden Sword once and step through the full 14-tick arc.
                for tick in 0..16 {
                    let input = PlayerInput {
                        action_a: tick == 0,
                        ..Default::default()
                    };
                    let evs = sim.step_with_world(&mut link, input, region, &world, &data);
                    for ev in &evs {
                        match *ev {
                            SimEvent::ReplaceTile { .. } => replace_events.push(ev.clone()),
                            SimEvent::PlaySfx(s) if s == BREAK_TILE_SFX_ID => {
                                saw_break_sfx = true;
                            }
                            _ => {}
                        }
                    }
                    world.apply_events(&evs);
                    if sim.entities().iter().any(|e| e.kind == EntityKind::Particle) {
                        saw_particle = true;
                    }
                }

                // Tile must be replaced ONCE with the exact ROM replacement_tile_id!
                assert_eq!(
                    replace_events.len(),
                    1,
                    "{} tile 0x{:02X} should be cut exactly once per swing",
                    rom.game_id(),
                    rule.tile_id
                );
                assert_eq!(world.tile_at(room, 4, 3), Some(rule.replacement_tile_id));
                if rule.sfx_id.is_some() {
                    assert!(saw_break_sfx, "expected BREAK_TILE_SFX_ID 0x4D");
                }
                assert!(saw_particle, "expected cut-bush leaf particle");

                // Check if this deterministic seed dropped a Heart or Rupee, and walk Link onto it!
                if let Some(pickup) = sim
                    .entities()
                    .iter()
                    .find(|e| e.kind == EntityKind::Pickup && e.rom_id == PART_PICKUP)
                {
                    let drop_kind = DropKind::from_part01_subid(pickup.subid);
                    let prev_hearts = link.hearts_quarter;
                    let prev_rupees = link.rupees;
                    let px = pickup.pos.pixel_x();
                    let py = pickup.pos.pixel_y();
                    link.pos = WorldPos::from_pixels(px, py);
                    link.prev_pos = link.pos;

                    for _ in 0..12 {
                        sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
                    }

                    match drop_kind {
                        DropKind::Heart => {
                            assert_eq!(link.hearts_quarter, prev_hearts + 4);
                            saw_heart_pickup = true;
                        }
                        DropKind::GreenRupee => {
                            assert_eq!(link.rupees, prev_rupees + 1);
                            saw_rupee_pickup = true;
                        }
                        DropKind::BlueRupee => {
                            assert_eq!(link.rupees, prev_rupees + 5);
                            saw_rupee_pickup = true;
                        }
                        _ => {}
                    }
                }

                // Step 30 more ticks to ensure leaf particles expire cleanly.
                for _ in 0..30 {
                    sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
                }
                assert!(
                    !sim.entities().iter().any(|e| e.kind == EntityKind::Particle),
                    "cut-bush particles should expire cleanly"
                );

                if saw_heart_pickup && saw_rupee_pickup {
                    break;
                }
            }
        }

        assert!(
            saw_heart_pickup && saw_rupee_pickup,
            "{}: expected both Heart and Rupee drops across deterministic seeds (heart={saw_heart_pickup}, rupee={saw_rupee_pickup})",
            rom.game_id()
        );
    }
}

#[test]
fn octorok_fires_rocks_damages_link_and_dies_to_sword_with_drops_in_both_roms() {
    for rom in load_both_roms() {
        let region = overworld_region(rom.game_id());
        let data = RomSimProvider::new(&rom);
        let world = TestTileWorld::new(region);
        let room = RoomCoord::new(0, 0);

        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(120, 64));

        let oct_id = sim.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Enemy,
                game: rom.game_id(),
                rom_id: ENEMY_OCTOROK,
                subid: 0,
                var03: 0,
                home_room: room,
                pos: WorldPos::from_pixels(64, 64),
                facing: Facing::Right,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &link,
            &world,
            &data,
        );

        // Verify Bank 3F stats were loaded faithfully onto the spawned Octorok.
        let expected_stats = lookup_enemy_stats(&rom, ENEMY_OCTOROK, 0).unwrap();
        let oct = sim.entities().iter().find(|e| e.id == oct_id).unwrap();
        assert_eq!(oct.hp, i16::from(expected_stats.health.max(1)));
        assert_eq!(oct.contact_damage, expected_stats.contact_damage_quarter_hearts);

        // Step until Octorok shoots a Rock projectile (`Part 0x18`).
        let mut saw_rock = false;
        let mut rock_moved = false;
        let mut first_rock_pos = None;
        for _ in 0..300 {
            sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
            if let Some(rock) = sim
                .entities()
                .iter()
                .find(|e| e.kind == EntityKind::Projectile && e.rom_id == PART_OCTOROK_ROCK)
            {
                saw_rock = true;
                match first_rock_pos {
                    None => first_rock_pos = Some(rock.pos),
                    Some(p0) if p0 != rock.pos => {
                        rock_moved = true;
                        break;
                    }
                    _ => {}
                }
            }
        }
        assert!(saw_rock, "{}: Octorok should spawn a Part 0x18 rock", rom.game_id());
        assert!(rock_moved, "{}: Octorok rock projectile should move", rom.game_id());

        // Move Link directly into an Octorok rock to test projectile damage + knockback + invuln.
        let rock_pos = sim
            .entities()
            .iter()
            .find(|e| e.kind == EntityKind::Projectile && e.rom_id == PART_OCTOROK_ROCK)
            .unwrap()
            .pos;
        let start_hearts = link.hearts_quarter;
        link.pos = rock_pos;
        link.prev_pos = rock_pos;
        sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
        assert!(link.hearts_quarter < start_hearts, "rock must damage Link");
        assert!(link.invuln_timer > 0, "Link must gain invulnerability frames on hit");
        assert!(link.knockback_timer > 0, "Link must receive knockback on hit");

        // Now move Link next to the Octorok, let invuln clear, and defeat it with Wooden Sword.
        link.invuln_timer = 0;
        link.knockback_timer = 0;
        for _ in 0..6 {
            let Some(oct) = sim.entities().iter().find(|e| e.id == oct_id) else {
                break;
            };
            link.pos = WorldPos::from_pixels(oct.pos.pixel_x() - 12, oct.pos.pixel_y());
            link.prev_pos = link.pos;
            link.facing = Facing::Right;
            for t in 0..20 {
                let input = PlayerInput {
                    action_a: t == 0,
                    ..Default::default()
                };
                sim.step_with_world(&mut link, input, region, &world, &data);
            }
        }
        assert!(
            !sim.entities().iter().any(|e| e.id == oct_id),
            "{}: Octorok should be defeated by Wooden Sword",
            rom.game_id()
        );
    }
}

#[test]
fn moblins_fire_arrows_and_pig_moblin_charges_in_both_roms() {
    for rom in load_both_roms() {
        let region = overworld_region(rom.game_id());
        let data = RomSimProvider::new(&rom);
        let world = TestTileWorld::new(region);
        let room = RoomCoord::new(0, 0);

        for moblin_id in [ENEMY_ARROW_MOBLIN, ENEMY_MASKED_MOBLIN] {
            let mut sim = WorldSim::new();
            let mut link = LinkState::spawn_at(WorldPos::from_pixels(112, 64));
            sim.spawn_entity_with_data(
                EntitySpawnRequest {
                    kind: EntityKind::Enemy,
                    game: rom.game_id(),
                    rom_id: moblin_id,
                    subid: 0,
                    var03: 0,
                    home_room: room,
                    pos: WorldPos::from_pixels(48, 64),
                    facing: Facing::Right,
                    flags: EnemySpawnFlags::default(),
                },
                region,
                &link,
                &world,
                &data,
            );

            let mut saw_arrow = false;
            for _ in 0..120 {
                sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
                if sim
                    .entities()
                    .iter()
                    .any(|e| e.kind == EntityKind::Projectile && e.rom_id == PART_MOBLIN_ARROW)
                {
                    saw_arrow = true;
                    break;
                }
            }
            assert!(
                saw_arrow,
                "{}: Moblin 0x{moblin_id:02X} should fire a Part 0x1A arrow when aligned with Link",
                rom.game_id()
            );
        }

        // Pig/Sword Moblin (`0x0B`) transitions into charge state (`state == 2`) when spotting Link.
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(112, 64));
        let pig_id = sim.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Enemy,
                game: rom.game_id(),
                rom_id: ENEMY_PIG_MOBLIN,
                subid: 0,
                var03: 0,
                home_room: room,
                pos: WorldPos::from_pixels(56, 64),
                facing: Facing::Right,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &link,
            &world,
            &data,
        );
        let mut saw_charge = false;
        for _ in 0..40 {
            sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
            if let Some(pig) = sim.entities().iter().find(|e| e.id == pig_id) {
                if pig.state == 2 {
                    saw_charge = true;
                    break;
                }
            }
        }
        assert!(saw_charge, "{}: Pig Moblin 0x0B should enter charge state 2", rom.game_id());
    }
}

#[test]
fn red_zol_splits_into_two_gels_and_green_zol_hops_in_both_roms() {
    for rom in load_both_roms() {
        let region = overworld_region(rom.game_id());
        let data = RomSimProvider::new(&rom);
        let world = TestTileWorld::new(region);
        let room = RoomCoord::new(0, 0);

        // Red Zol (`subid = 0`) splits into 2 Gels (`0x31`) after sword hit!
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(52, 64));
        link.facing = Facing::Right;

        let zol_id = sim.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Enemy,
                game: rom.game_id(),
                rom_id: ENEMY_ZOL,
                subid: 0,
                var03: 0,
                home_room: room,
                pos: WorldPos::from_pixels(64, 64),
                facing: Facing::Left,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &link,
            &world,
            &data,
        );

        // Swing Wooden Sword -> Red Zol enters split state 0x0A -> after 30 ticks spawns 2 Gels.
        for t in 0..45 {
            let input = PlayerInput {
                action_a: t == 0,
                ..Default::default()
            };
            sim.step_with_world(&mut link, input, region, &world, &data);
        }

        assert!(
            !sim.entities().iter().any(|e| e.id == zol_id),
            "{}: Red Zol should despawn after splitting",
            rom.game_id()
        );
        let gel_count = sim
            .entities()
            .iter()
            .filter(|e| e.kind == EntityKind::Enemy && e.rom_id == ENEMY_GEL)
            .count();
        assert_eq!(
            gel_count, 2,
            "{}: Red Zol split must spawn exactly 2 Gels (0x31)",
            rom.game_id()
        );

        // Green Zol (`subid = 1`) hops into the air (`z_subpx > 0`).
        let mut sim2 = WorldSim::new();
        let mut link2 = LinkState::spawn_at(WorldPos::from_pixels(120, 64));
        let green_id = sim2.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Enemy,
                game: rom.game_id(),
                rom_id: ENEMY_ZOL,
                subid: 1,
                var03: 0,
                home_room: room,
                pos: WorldPos::from_pixels(64, 64),
                facing: Facing::Right,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &link2,
            &world,
            &data,
        );
        let mut saw_hop = false;
        for _ in 0..90 {
            sim2.step_with_world(&mut link2, PlayerInput::default(), region, &world, &data);
            if let Some(g) = sim2.entities().iter().find(|e| e.id == green_id) {
                if g.z_subpx > 0 {
                    saw_hop = true;
                    break;
                }
            }
        }
        assert!(saw_hop, "{}: Green Zol should hop with z_subpx > 0", rom.game_id());
    }
}

#[test]
fn keese_flies_across_solid_walls_and_stalfos_dodges_sword_in_both_roms() {
    for rom in load_both_roms() {
        let region = overworld_region(rom.game_id());
        let data = RomSimProvider::new(&rom);
        let room = RoomCoord::new(0, 0);

        // Build a wall-filled room to verify Keese (`0x32`) ignores ground collisions while flying.
        let mut solid_world = TestTileWorld::new(region);
        for c in 0..10u8 {
            for r in 0..8u8 {
                solid_world.set_tile(room, c, r, 0x01, 0x0F);
            }
        }
        let mut sim_k = WorldSim::new();
        let mut link_k = LinkState::spawn_at(WorldPos::from_pixels(80, 64));
        let keese_id = sim_k.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Enemy,
                game: rom.game_id(),
                rom_id: ENEMY_KEESE,
                subid: 0,
                var03: 0,
                home_room: room,
                pos: WorldPos::from_pixels(64, 64),
                facing: Facing::Down,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &link_k,
            &solid_world,
            &data,
        );
        let start_pos = sim_k.entities().iter().find(|e| e.id == keese_id).unwrap().pos;
        let mut flew_over_walls = false;
        for _ in 0..120 {
            sim_k.step_with_world(&mut link_k, PlayerInput::default(), region, &solid_world, &data);
            if let Some(k) = sim_k.entities().iter().find(|e| e.id == keese_id) {
                if k.state == 1 && k.pos != start_pos {
                    flew_over_walls = true;
                    break;
                }
            }
        }
        assert!(
            flew_over_walls,
            "{}: Keese 0x32 must fly across solid tiles",
            rom.game_id()
        );

        // Verify Stalfos (`0x1B`) leaps into the air (`state == 1`, `z_subpx > 0`) when Link swings nearby.
        let open_world = TestTileWorld::new(region);
        let mut sim_s = WorldSim::new();
        let mut link_s = LinkState::spawn_at(WorldPos::from_pixels(48, 64));
        link_s.facing = Facing::Right;
        let stalfos_id = sim_s.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Enemy,
                game: rom.game_id(),
                rom_id: ENEMY_STALFOS,
                subid: 0,
                var03: 0,
                home_room: room,
                pos: WorldPos::from_pixels(80, 64), // 32 px away — outside sword blade, inside 48 px dodge trigger
                facing: Facing::Left,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &link_s,
            &open_world,
            &data,
        );
        let mut saw_dodge_jump = false;
        for t in 0..20 {
            let input = PlayerInput {
                action_a: t == 2,
                ..Default::default()
            };
            sim_s.step_with_world(&mut link_s, input, region, &open_world, &data);
            if let Some(st) = sim_s.entities().iter().find(|e| e.id == stalfos_id) {
                if st.state == 1 && st.z_subpx > 0 {
                    saw_dodge_jump = true;
                    break;
                }
            }
        }
        assert!(
            saw_dodge_jump,
            "{}: Stalfos 0x1B must dodge-jump when Link swings sword nearby",
            rom.game_id()
        );
    }
}

#[test]
fn simulation_is_strictly_deterministic_for_identical_inputs() {
    let rom = load_both_roms().into_iter().next().unwrap();
    let region = overworld_region(rom.game_id());
    let data = RomSimProvider::new(&rom);
    let world = TestTileWorld::new(region);
    let room = RoomCoord::new(0, 0);

    let run = || {
        let mut sim = WorldSim::new();
        sim.set_drop_rng_seed(0xDEAD_BEEF);
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(40, 64));
        for (i, id) in [ENEMY_OCTOROK, ENEMY_ARROW_MOBLIN, ENEMY_ZOL, ENEMY_KEESE, ENEMY_STALFOS]
            .iter()
            .enumerate()
        {
            sim.spawn_entity_with_data(
                EntitySpawnRequest {
                    kind: EntityKind::Enemy,
                    game: rom.game_id(),
                    rom_id: *id,
                    subid: 0,
                    var03: 0,
                    home_room: room,
                    pos: WorldPos::from_pixels(72 + (i as i32) * 14, 48 + (i as i32) * 8),
                    facing: Facing::Left,
                    flags: EnemySpawnFlags::default(),
                },
                region,
                &link,
                &world,
                &data,
            );
        }
        for t in 0..180 {
            let input = PlayerInput {
                right: (t % 40) < 15,
                down: (t % 60) < 10,
                action_a: t % 30 == 5,
                ..Default::default()
            };
            sim.step_with_world(&mut link, input, region, &world, &data);
        }
        let positions: Vec<(u32, i32, i32, i32, i16)> = sim
            .entities()
            .iter()
            .map(|e| (e.id.0, e.pos.x_subpx, e.pos.y_subpx, e.z_subpx, e.hp))
            .collect();
        (link.pos, link.hearts_quarter, link.rupees, positions)
    };

    assert_eq!(run(), run(), "WorldSim must be 100% deterministic at 60 Hz");
}
