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
    collision_type_override: Option<u8>,
}

impl TestTileWorld {
    fn new(region: WorldRegion) -> Self {
        Self {
            region,
            tiles: HashMap::new(),
            solids: HashMap::new(),
            collision_type_override: None,
        }
    }

    fn with_collision_type(region: WorldRegion, col_type: u8) -> Self {
        Self {
            region,
            tiles: HashMap::new(),
            solids: HashMap::new(),
            collision_type_override: Some(col_type),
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
        self.collision_type_override.unwrap_or(0)
    }

    fn collision_type_at_world_px(&self, _wx: i32, _wy: i32) -> u8 {
        self.collision_type_override.unwrap_or(0)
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

                // Step 36 more ticks to ensure 32-tick 8-frame leaf particles expire cleanly.
                for _ in 0..36 {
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

#[test]
fn random_spawns_respect_terrain_and_offscreen_exact_spawns_do_not_spill() {
    use oracle_rom::objects::{load_room_objects, RoomObjectList};
    use oracle_sim::RoomObjectProvider;

    struct SingleRomProvider<'a> {
        rom: &'a OracleRom,
        group: u8,
    }
    impl RoomObjectProvider for SingleRomProvider<'_> {
        fn game_id(&self) -> GameId {
            self.rom.game_id()
        }
        fn room_objects(&self, room: RoomCoord) -> Option<RoomObjectList> {
            load_room_objects(self.rom, self.group, room.to_room_index()).ok()
        }
    }

    let seasons = load_both_roms()
        .into_iter()
        .find(|r| r.game_id() == GameId::Seasons)
        .expect("Seasons ROM required");
    let region = WorldRegion::Holodrum(Season::Spring);
    let data = RomSimProvider::new(&seasons);
    let provider = SingleRomProvider { rom: &seasons, group: 0 };

    // Load actual ROM layouts + collisions for rA7 (off-screen Interaction 0xA5 at y=248) and
    // rB8 (Gnarled Root Lake with $F6 River Zora Enemy 0x08).
    let room_a7 = RoomCoord::from_room_index(0xA7);
    let room_b8 = RoomCoord::from_room_index(0xB8);
    let mut world = TestTileWorld::new(region);
    for coord in [room_a7, room_b8] {
        let rid = coord.to_room_index();
        let ts_id = oracle_rom::world_data::load_room_tileset_id(&seasons, 0, rid).unwrap();
        let ts = oracle_rom::world_data::load_tileset(&seasons, ts_id, 0).unwrap();
        let layout =
            oracle_rom::world_data::load_room_layout(&seasons, ts.header.layout_group, rid)
                .unwrap();
        for row in 0..layout.height {
            for col in 0..layout.width {
                let tid = layout.get(col, row);
                world.set_tile(
                    coord,
                    col as u8,
                    row as u8,
                    tid,
                    ts.metatiles[usize::from(tid)].collision,
                );
            }
        }
    }

    let mut sim = WorldSim::new();
    let link = LinkState::spawn_at(WorldPos::from_pixels(
        i32::from(room_b8.col) * 160 + 80,
        i32::from(room_b8.row) * 128 + 64,
    ));
    sim.sync_active_rooms_with_data(region, &[room_a7, room_b8], 0, &link, &provider, &world, &data);

    // 1. rA7 Interaction 0xA5 (pos y=248 >= 128) must NOT be marked has_position (no neighbor spill).
    for ent in sim.entities().iter().filter(|e| e.home_room == room_a7) {
        assert!(
            !ent.has_position,
            "off-screen spawn in rA7 (y=248) must stay hidden, not spill into rB7"
        );
    }

    // 2. rB8 River Zoras (Enemy 0x08) must spawn strictly on water tiles (tile_id >= 0xFA).
    let zoras: Vec<_> = sim
        .entities()
        .iter()
        .filter(|e| e.home_room == room_b8 && e.kind == EntityKind::Enemy && e.rom_id == 0x08)
        .collect();
    assert!(!zoras.is_empty(), "Gnarled Root Lake (rB8) should spawn River Zoras");
    for z in zoras {
        let (_, _, _, tid) = world
            .tile_at_world_px(z.pos.pixel_x(), z.pos.pixel_y())
            .expect("River Zora must be on a valid rB8 tile");
        assert!(
            tid >= 0xFA,
            "River Zora spawned on non-water tile 0x{tid:02X} at ({}, {})",
            z.pos.pixel_x(),
            z.pos.pixel_y()
        );
    }
}

#[test]
fn link_can_enter_horon_and_lynna_houses_and_shops_in_both_roms() {
    use oracle_rom::warps::{is_warp_door_tile, load_room_warps};
    use oracle_sim::check_warp_trigger_with_world;

    for rom in load_both_roms() {
        let region = overworld_region(rom.game_id());
        let data = RomSimProvider::new(&rom);
        // Test an AnyDoorTile shop room AND a multi-door Tile room in both ROMs:
        // Seasons: rE8 (Horon Shop, AnyDoorTile -> g3 r91 0xFF) and rF9 (Horon SE, Tile -> g3 rA4/rA5)
        // Ages:    r58 (Lynna Shop, AnyDoorTile -> g2 rEE 0xFF) and r68 (Lynna, Tile -> g2 r5E 0xF2/0xF6)
        let test_rooms: [u8; 2] = match rom.game_id() {
            GameId::Seasons => [0xE8, 0xF9],
            GameId::Ages => [0x58, 0x68],
        };

        for rid in test_rooms {
            let coord = RoomCoord::from_room_index(rid);
            let ts_id = oracle_rom::world_data::load_room_tileset_id(&rom, 0, rid).unwrap();
            let ts = oracle_rom::world_data::load_tileset(&rom, ts_id, 0).unwrap();
            let layout =
                oracle_rom::world_data::load_room_layout(&rom, ts.header.layout_group, rid)
                    .unwrap();
            let warps = load_room_warps(&rom, 0, rid).unwrap();
            assert!(!warps.is_empty(), "{}: room 0x{rid:02X} must have warps", rom.game_id());

            let mut world = TestTileWorld::new(region);
            let mut any_door_pos = None;
            for row in 0..layout.height {
                for col in 0..layout.width {
                    let tid = layout.get(col, row);
                    world.set_tile(
                        coord,
                        col as u8,
                        row as u8,
                        tid,
                        ts.metatiles[usize::from(tid)].collision,
                    );
                    if any_door_pos.is_none() && is_warp_door_tile(&rom, 0, tid).unwrap() {
                        any_door_pos = Some((col as i32, row as i32));
                    }
                }
            }
            // If the room uses explicit `Tile` warps, target the first indoor `Tile` doorway;
            // otherwise (`AnyDoorTile`), target the room's doorway tile from Bank `01`.
            let (dc, dr) = warps
                .iter()
                .find_map(|w| match w.trigger {
                    oracle_rom::warps::WarpTrigger::Tile { col, row } if w.is_indoor_cave() => {
                        Some((i32::from(col), i32::from(row)))
                    }
                    _ => None,
                })
                .or(any_door_pos)
                .unwrap_or_else(|| {
                    panic!("{}: no doorway tile found in room 0x{rid:02X}", rom.game_id())
                });

            // Place Link just below the doorway and walk Up straight into the door!
            let start_x = i32::from(coord.col) * 160 + dc * 16 + 8;
            let start_y = i32::from(coord.row) * 128 + (dr + 1) * 16 + 6;
            let mut link = LinkState::spawn_at(WorldPos::from_pixels(start_x, start_y));
            link.warp_cooldown = 0;
            link.facing = Facing::Up;

            let mut triggered = None;
            for _ in 0..35 {
                link.step(
                    PlayerInput {
                        up: true,
                        ..Default::default()
                    },
                    &world,
                );
                if let Some(w) =
                    check_warp_trigger_with_world(&link, region, &warps, &world, &data)
                {
                    triggered = Some(w);
                    break;
                }
            }
            let warp = triggered.unwrap_or_else(|| {
                panic!(
                    "{}: Link walking Up into door ({dc},{dr}) of room 0x{rid:02X} failed to trigger warp (final local pos=({},{}))",
                    rom.game_id(),
                    link.pos.pixel_x().rem_euclid(160),
                    link.pos.pixel_y().rem_euclid(128),
                )
            });

            // Verify spawn_pixels decodes 0xFF / 0xF_ sentinels cleanly inside the destination room
            // and `apply_warp_choreography` walks Link into the interior cleanly (`05:4AC3`/`05:4A5E`)!
            let (sx, sy) = warp.spawn_pixels(160, 128);
            assert!(
                (8..152).contains(&sx) && (8..124).contains(&sy),
                "{}: room 0x{rid:02X} warp spawn ({sx}, {sy}) out of interior bounds (raw col={}, row={})",
                rom.game_id(),
                warp.dest_col,
                warp.dest_row
            );

            // Now enter the ACTUAL destination interior room with its real ROM tileset, `$DB00`
            // collisions, and exit warps, and verify Link can walk Down cleanly back outside!
            let dest_region = WorldRegion::Indoors {
                game: rom.game_id(),
                group: warp.dest_group,
            };
            let dest_ts_id =
                oracle_rom::world_data::load_room_tileset_id(&rom, warp.dest_group, warp.dest_room)
                    .unwrap();
            let dest_ts = oracle_rom::world_data::load_tileset(&rom, dest_ts_id, 0).unwrap();
            let dest_layout = oracle_rom::world_data::load_room_layout(
                &rom,
                dest_ts.header.layout_group,
                warp.dest_room,
            )
            .unwrap();
            let dest_warps = load_room_warps(&rom, warp.dest_group, warp.dest_room).unwrap();
            let mut dest_world = TestTileWorld::new(dest_region);
            let local_origin = RoomCoord::new(0, 0);
            for row in 0..dest_layout.height {
                for col in 0..dest_layout.width {
                    let tid = dest_layout.get(col, row);
                    dest_world.set_tile(
                        local_origin,
                        col as u8,
                        row as u8,
                        tid,
                        dest_ts.metatiles[usize::from(tid)].collision,
                    );
                }
            }
            let mut cave_link = LinkState::spawn_at(WorldPos::from_pixels(sx, sy));
            cave_link.warp_cooldown = 0;
            cave_link.facing = Facing::Down;
            let mut exited = false;
            for _ in 0..35 {
                cave_link.step_with_tiles(
                    PlayerInput {
                        down: true,
                        ..Default::default()
                    },
                    &dest_world,
                );
                if check_warp_trigger_with_world(
                    &cave_link,
                    dest_region,
                    &dest_warps,
                    &dest_world,
                    &data,
                )
                .is_some()
                {
                    exited = true;
                    break;
                }
            }
            assert!(
                exited,
                "{}: Link walking Down from ({sx},{sy}) inside g{} r{:02X} failed to exit (final pos=({},{}))",
                rom.game_id(),
                warp.dest_group,
                warp.dest_room,
                cave_link.pos.pixel_x(),
                cave_link.pos.pixel_y()
            );

            // Verify shop interiors populate live ROM objects (shopkeepers/counters) in local space.
            if (rom.game_id() == GameId::Seasons && rid == 0xE8)
                || (rom.game_id() == GameId::Ages && rid == 0x58)
            {
                let objs =
                    oracle_rom::objects::load_room_objects(&rom, warp.dest_group, warp.dest_room)
                        .unwrap();
                assert!(
                    !objs.spawns.is_empty(),
                    "{}: shop interior g{} r{:02X} must have ROM NPC/object spawns",
                    rom.game_id(),
                    warp.dest_group,
                    warp.dest_room
                );
            }
        }
    }
}

#[test]
fn water_drowns_and_wades_pit_sucks_and_cliff_ledge_hops_with_exact_gravity() {
    let region = WorldRegion::Holodrum(Season::Spring);
    let room = RoomCoord::new(0, 0);

    // 1. Tall grass (`0xF8`) sets `in_tall_grass = true` (NOT `wading`); shallow water (`0xD0`)
    // sets `wading = true`; deep water (`0xFD`) triggers 28-tick drowning, 1/2-heart & safe respawn!
    let mut water_world = TestTileWorld::new(region);
    water_world.set_tile(room, 4, 3, 0xF8, 0x00); // tall grass (05:7BAD hazard 0x05)
    water_world.set_tile(room, 5, 3, 0xD0, 0x00); // shallow puddle (05:7BAD hazard 0x06)
    water_world.set_tile(room, 6, 3, 0xFD, 0x10); // deep water (05:7BAD hazard 0x07)
    let mut link = LinkState::spawn_at(WorldPos::from_pixels(3 * 16 + 8, 3 * 16 + 8));
    let start_hearts = link.hearts_quarter;
    let mut saw_tall_grass = false;
    let mut saw_wading = false;
    let mut saw_drowning = false;
    let mut saw_splash_frame = false;
    for _ in 0..95 {
        link.step_with_tiles(
            PlayerInput {
                right: !saw_drowning,
                ..Default::default()
            },
            &water_world,
        );
        if link.in_tall_grass {
            assert!(!link.wading, "tall grass 0xF8 must NOT trigger shallow-water wading ripples");
            saw_tall_grass = true;
        }
        if link.wading {
            saw_wading = true;
        }
        if link.drown_timer > 0 {
            saw_drowning = true;
            if link.drown_splash_frame().is_some() {
                saw_splash_frame = true;
            }
        }
    }
    assert!(saw_tall_grass, "walking over 0xF8 must set in_tall_grass=true");
    assert!(saw_wading, "Link should wade through shallow water 0xD0 with wading=true");
    assert!(saw_drowning, "stepping into deep water 0xFD must trigger drown_timer");
    assert!(saw_splash_frame, "drowning must expose 2-frame splash animation");
    assert_eq!(link.drown_timer, 0, "drowning should finish within 95 ticks");
    assert_eq!(
        link.hearts_quarter,
        start_hearts - 2,
        "drowning must deal exactly 1/2 heart (2 quarter-hearts)"
    );
    assert!(
        link.pos.pixel_x() < 5 * 16,
        "drowning must respawn Link on last safe dry tile before water, got x={}",
        link.pos.pixel_x()
    );

    // 2. Line of pits (`0xF3` at cols 4..=5): Link cannot sprint across a pit line — suction slows
    // Link (`$CCAC = $80`) and pulls him into the 36-tick 3-frame fall!
    let mut pit_world = TestTileWorld::new(region);
    pit_world.set_tile(room, 4, 3, 0xF3, 0x10);
    pit_world.set_tile(room, 5, 3, 0xF3, 0x10);
    let mut pit_link = LinkState::spawn_at(WorldPos::from_pixels(3 * 16 + 8, 3 * 16 + 5));
    let pit_start_hearts = pit_link.hearts_quarter;
    let mut saw_suction = false;
    let mut saw_frames = [false; 3];
    for _ in 0..95 {
        pit_link.step_with_tiles(
            PlayerInput {
                right: !saw_frames[0],
                ..Default::default()
            },
            &pit_world,
        );
        if pit_link.pit_suction_counter > 0 {
            saw_suction = true;
        }
        if let Some(f) = pit_link.pit_fall_frame() {
            saw_frames[f] = true;
        }
    }
    assert!(saw_suction, "walking over pits 0xF3 must engage 05:5DD9 suction");
    assert_eq!(
        saw_frames,
        [true, true, true],
        "pit fall must play all 3 Bank 1A frames (16 + 10 + 10 = 36 ticks)"
    );
    assert_eq!(pit_link.pit_fall_timer, 0, "pit recovery should finish within 95 ticks");
    assert_eq!(
        pit_link.hearts_quarter,
        pit_start_hearts - 2,
        "falling in a pit must deal exactly 1/2 heart (2 quarter-hearts)"
    );
    assert!(
        pit_link.pos.pixel_x() < 4 * 16,
        "pit recovery must return Link to safe ground before the hole, got x={}",
        pit_link.pos.pixel_x()
    );

    // 2b. Approaching a pit UP from below must also pull Link into the pit (never push him back out!).
    let mut pit_up_link = LinkState::spawn_at(WorldPos::from_pixels(4 * 16 + 8, 4 * 16 + 8));
    let mut fell_from_below = false;
    for _ in 0..70 {
        pit_up_link.step_with_tiles(
            PlayerInput {
                up: !fell_from_below,
                ..Default::default()
            },
            &pit_world,
        );
        if pit_up_link.pit_fall_timer > 0 {
            fell_from_below = true;
        }
    }
    assert!(
        fell_from_below,
        "walking UP into a pit from below must pull Link into the pit and trigger pit_fall_timer"
    );

    // 3. One-way cliff ledge (real Seasons `0x54` / `col = 0x0F`): pushing Up is blocked;
    // pushing Down hops airborne with exact `05:6DF0` `v0 = $180` and `05:5A3B` gravity `$20`.
    let seasons = load_both_roms()
        .into_iter()
        .find(|r| r.game_id() == GameId::Seasons)
        .unwrap();
    let s_data = RomSimProvider::new(&seasons);
    let mut ledge_world = TestTileWorld::new(region);
    ledge_world.set_tile(room, 4, 3, 0x54, 0x0F);
    // Test pushing Up from below the ledge -> strictly blocked!
    let mut up_link = LinkState::spawn_at(WorldPos::from_pixels(4 * 16 + 8, 4 * 16 + 8));
    for _ in 0..30 {
        up_link.step_with_sim_data(
            PlayerInput {
                up: true,
                ..Default::default()
            },
            &ledge_world,
            &s_data,
        );
    }
    assert!(
        up_link.pos.pixel_y() >= 4 * 16,
        "pushing Up against 0x54 ledge must stay below row 3 (y >= 64), got y={}",
        up_link.pos.pixel_y()
    );
    assert_eq!(up_link.z_subpx, 0);

    // Test pushing Down from above the ledge -> hops into row 4 with exact `$20` gravity arc!
    let mut down_link = LinkState::spawn_at(WorldPos::from_pixels(4 * 16 + 8, 2 * 16 + 8));
    let mut max_z = 0i32;
    for _ in 0..50 {
        down_link.step_with_sim_data(
            PlayerInput {
                down: true,
                ..Default::default()
            },
            &ledge_world,
            &s_data,
        );
        max_z = max_z.max(down_link.z_subpx);
    }
    assert!(
        max_z >= (8 << 8),
        "cliff-ledge hop with v0=$180, g=$20 must reach peak z >= 8 px, got {} subpx",
        max_z
    );
    assert!(
        down_link.pos.pixel_y() >= 4 * 16,
        "cliff-ledge hop must land Link cleanly below row 3 (y >= 64), got y={}",
        down_link.pos.pixel_y()
    );
}

#[test]
fn wooden_shield_deflects_projectiles_and_blocks_enemies_and_zero_hearts_respawns() {
    for rom in load_both_roms() {
        let region = overworld_region(rom.game_id());
        let data = RomSimProvider::new(&rom);
        let world = TestTileWorld::new(region);
        let room = RoomCoord::new(0, 0);

        // 1. Raised Wooden Shield (`action_b`) deflects an incoming Octorok rock with 0 damage & SFX 0x58.
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(48, 64));
        link.facing = Facing::Right;
        let start_hearts = link.hearts_quarter;
        sim.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Projectile,
                game: rom.game_id(),
                rom_id: PART_OCTOROK_ROCK,
                subid: 0,
                var03: 0,
                home_room: room,
                pos: WorldPos::from_pixels(62, 64),
                facing: Facing::Left,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &link,
            &world,
            &data,
        );
        let mut saw_clink = false;
        for _ in 0..20 {
            let events = sim.step_with_world(
                &mut link,
                PlayerInput {
                    action_b: true,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            if events.iter().any(|e| matches!(e, SimEvent::PlaySfx(0x58))) {
                saw_clink = true;
            }
        }
        assert!(
            saw_clink,
            "{}: Wooden Shield must emit PlaySfx(0x58) when deflecting an Octorok rock",
            rom.game_id()
        );
        assert_eq!(
            link.hearts_quarter, start_hearts,
            "{}: Wooden Shield must block all projectile damage",
            rom.game_id()
        );
        assert!(
            !sim.entities().iter().any(|e| e.kind == EntityKind::Projectile),
            "{}: deflected Octorok rock must despawn",
            rom.game_id()
        );

        // 2. Lethal damage triggers 0-heart death spin and respawns Link cleanly with full hearts.
        let respawn = WorldPos::from_pixels(80, 64);
        let mut dying_link = LinkState::spawn_at(respawn);
        dying_link.pos = WorldPos::from_pixels(120, 96);
        dying_link.apply_damage(dying_link.hearts_quarter, 0, 0);
        assert_eq!(dying_link.hearts_quarter, 0);
        assert!(dying_link.death_timer > 0);
        for _ in 0..50 {
            dying_link.step_with_tiles(PlayerInput::default(), &world);
        }
        assert_eq!(dying_link.death_timer, 0);
        assert_eq!(
            dying_link.hearts_quarter, dying_link.max_hearts_quarter,
            "{}: respawn after 0 hearts must refill hearts",
            rom.game_id()
        );
        assert_eq!(
            dying_link.pos, respawn,
            "{}: respawn after 0 hearts must return Link to respawn_pos",
            rom.game_id()
        );
        assert!(dying_link.invuln_timer > 0);
    }
}

#[test]
fn real_rom_caves_can_be_exited_across_groups_and_edge_masks_in_both_roms() {
    use oracle_rom::warps::load_room_warps;
    use oracle_sim::check_warp_trigger_with_world;

    let roms = load_both_roms();
    let seasons = roms.iter().find(|r| r.game_id() == GameId::Seasons).unwrap();
    let ages = roms.iter().find(|r| r.game_id() == GameId::Ages).unwrap();

    // Helper: load a real ROM cave room into a local (0,0) TestTileWorld with its exact
    // `tileset.header.collision_type` and verify walking from `(sx, sy)` triggers an exit warp.
    let verify_cave_exit = |rom: &OracleRom,
                            group: u8,
                            room_id: u8,
                            region: WorldRegion,
                            start_px: (i32, i32),
                            input: PlayerInput,
                            label: &str| {
        let data = RomSimProvider::new(rom);
        let ts_id = oracle_rom::world_data::load_room_tileset_id(rom, group, room_id).unwrap();
        let ts = oracle_rom::world_data::load_tileset(rom, ts_id, 0).unwrap();
        let layout =
            oracle_rom::world_data::load_room_layout(rom, ts.header.layout_group, room_id).unwrap();
        let warps = load_room_warps(rom, group, room_id).unwrap();
        let mut world = TestTileWorld::with_collision_type(region, ts.header.collision_type);
        let origin = RoomCoord::new(0, 0);
        for row in 0..layout.height {
            for col in 0..layout.width {
                let tid = layout.get(col, row);
                world.set_tile(
                    origin,
                    col as u8,
                    row as u8,
                    tid,
                    ts.metatiles[usize::from(tid)].collision,
                );
            }
        }
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(start_px.0, start_px.1));
        link.warp_cooldown = 0;
        let mut exited = None;
        for _ in 0..45 {
            link.step_with_sim_data(input, &world, &data);
            if let Some(w) = check_warp_trigger_with_world(&link, region, &warps, &world, &data) {
                exited = Some(w);
                break;
            }
        }
        assert!(
            exited.is_some(),
            "{label}: Link failed to exit {} g{group} r{room_id:02X} (col_type={}, final pos=({},{}))",
            rom.game_id(),
            ts.header.collision_type,
            link.pos.pixel_x(),
            link.pos.pixel_y()
        );
    };

    // 1. Seasons Windmill Cave g5 rB0 (large 15x11, Bottom-Left RoomEdge mask=4 at col 5)
    verify_cave_exit(
        seasons,
        5,
        0xB0,
        WorldRegion::Dungeon {
            game: GameId::Seasons,
            group: 5,
        },
        (5 * 16 + 8, 9 * 16 + 8),
        PlayerInput {
            down: true,
            ..Default::default()
        },
        "Seasons g5 rB0 Bottom-Left exit",
    );

    // 2. Seasons Windmill Cave g5 rB2 (large 15x11, Bottom-Right RoomEdge mask=8 at col 10!)
    verify_cave_exit(
        seasons,
        5,
        0xB2,
        WorldRegion::Dungeon {
            game: GameId::Seasons,
            group: 5,
        },
        (10 * 16 + 8, 9 * 16 + 8),
        PlayerInput {
            down: true,
            ..Default::default()
        },
        "Seasons g5 rB2 Bottom-Right exit (04:4722 mask=8)",
    );

    // 3. Ages g2 r9E (small 10x8, col_type=1): BOTH bottom RoomEdge exit AND top-left stairs AnyDoorTile!
    verify_cave_exit(
        ages,
        2,
        0x9E,
        WorldRegion::Indoors {
            game: GameId::Ages,
            group: 2,
        },
        (4 * 16 + 15, 6 * 16 + 8),
        PlayerInput {
            down: true,
            ..Default::default()
        },
        "Ages g2 r9E Bottom exit",
    );
    verify_cave_exit(
        ages,
        2,
        0x9E,
        WorldRegion::Indoors {
            game: GameId::Ages,
            group: 2,
        },
        (2 * 16 + 8, 16 + 8),
        PlayerInput {
            left: true,
            ..Default::default()
        },
        "Ages g2 r9E Stairs AnyDoorTile exit (col_type=1)",
    );

    // 4. Ages g4 r24 (large 15x11, Bottom-Left RoomEdge mask=4 at col 7)
    verify_cave_exit(
        ages,
        4,
        0x24,
        WorldRegion::Dungeon {
            game: GameId::Ages,
            group: 4,
        },
        (7 * 16 + 8, 9 * 16 + 8),
        PlayerInput {
            down: true,
            ..Default::default()
        },
        "Ages g4 r24 Bottom-Left exit",
    );
}

#[test]
fn real_rom_cliff_ledges_hop_real_pits_fall_rivers_block_and_shield_sprites_load() {
    let roms = load_both_roms();
    let seasons = roms.iter().find(|r| r.game_id() == GameId::Seasons).unwrap();
    let ages = roms.iter().find(|r| r.game_id() == GameId::Ages).unwrap();

    // 1. Real ROM Seasons cliff ledge (`g0 rD8`, col 1 row 3 `CF:03` over row 4 `54:0F` -> lands on row 5 `01:00`).
    {
        let region = WorldRegion::Holodrum(Season::Spring);
        let data = RomSimProvider::new(seasons);
        let ts_id = oracle_rom::world_data::load_room_tileset_id(seasons, 0, 0xD8).unwrap();
        let ts = oracle_rom::world_data::load_tileset(seasons, ts_id, 0).unwrap();
        let layout =
            oracle_rom::world_data::load_room_layout(seasons, ts.header.layout_group, 0xD8)
                .unwrap();
        let mut world = TestTileWorld::with_collision_type(region, ts.header.collision_type);
        let origin = RoomCoord::new(0, 0);
        for row in 0..layout.height {
            for col in 0..layout.width {
                let tid = layout.get(col, row);
                world.set_tile(
                    origin,
                    col as u8,
                    row as u8,
                    tid,
                    ts.metatiles[usize::from(tid)].collision,
                );
            }
        }
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(16 + 8, 2 * 16 + 8));
        let mut max_z = 0i32;
        for _ in 0..55 {
            link.step_with_sim_data(
                PlayerInput {
                    down: true,
                    ..Default::default()
                },
                &world,
                &data,
            );
            max_z = max_z.max(link.z_subpx);
        }
        assert!(max_z > 0, "Seasons g0 rD8 real cliff CF:03 must launch Link airborne");
        assert!(
            link.pos.pixel_y() >= 5 * 16,
            "Seasons g0 rD8 real cliff hop must land Link on row 5 (y >= 80), got y={}",
            link.pos.pixel_y()
        );
    }

    // 2. Real ROM Ages cliff ledge (`g0 r79`, col 1 row 4 `06:03` over row 5 `64:0F` -> lands on row 6 `1B:00`).
    {
        let region = WorldRegion::LabrynnaPresent;
        let data = RomSimProvider::new(ages);
        let ts_id = oracle_rom::world_data::load_room_tileset_id(ages, 0, 0x79).unwrap();
        let ts = oracle_rom::world_data::load_tileset(ages, ts_id, 0).unwrap();
        let layout =
            oracle_rom::world_data::load_room_layout(ages, ts.header.layout_group, 0x79).unwrap();
        let mut world = TestTileWorld::with_collision_type(region, ts.header.collision_type);
        let origin = RoomCoord::new(0, 0);
        for row in 0..layout.height {
            for col in 0..layout.width {
                let tid = layout.get(col, row);
                world.set_tile(
                    origin,
                    col as u8,
                    row as u8,
                    tid,
                    ts.metatiles[usize::from(tid)].collision,
                );
            }
        }
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(16 + 8, 3 * 16 + 8));
        let mut max_z = 0i32;
        for _ in 0..55 {
            link.step_with_sim_data(
                PlayerInput {
                    down: true,
                    ..Default::default()
                },
                &world,
                &data,
            );
            max_z = max_z.max(link.z_subpx);
        }
        assert!(max_z > 0, "Ages g0 r79 real cliff 06:03/64:0F must launch Link airborne");
        assert!(
            link.pos.pixel_y() >= 6 * 16,
            "Ages g0 r79 real cliff hop must land Link on row 6 (y >= 96), got y={}",
            link.pos.pixel_y()
        );
    }

    // 3. Real ROM Ages cave pits (`g2 r9E`, `F5:10` at col 3 row 1): Link steps IN and falls, NOT blocked!
    {
        let region = WorldRegion::Indoors {
            game: GameId::Ages,
            group: 2,
        };
        let data = RomSimProvider::new(ages);
        let ts_id = oracle_rom::world_data::load_room_tileset_id(ages, 2, 0x9E).unwrap();
        let ts = oracle_rom::world_data::load_tileset(ages, ts_id, 0).unwrap();
        let layout =
            oracle_rom::world_data::load_room_layout(ages, ts.header.layout_group, 0x9E).unwrap();
        let mut world = TestTileWorld::with_collision_type(region, ts.header.collision_type);
        let origin = RoomCoord::new(0, 0);
        for row in 0..layout.height {
            for col in 0..layout.width {
                let tid = layout.get(col, row);
                world.set_tile(
                    origin,
                    col as u8,
                    row as u8,
                    tid,
                    ts.metatiles[usize::from(tid)].collision,
                );
            }
        }
        // Start on solid floor at col 2 row 1 (`6D:18`) and walk Right into real pit `F5:10` (col 3 row 1).
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(2 * 16 + 8, 16 + 8));
        let start_hearts = link.hearts_quarter;
        let mut saw_fall = false;
        for _ in 0..80 {
            link.step_with_sim_data(
                PlayerInput {
                    right: !saw_fall,
                    ..Default::default()
                },
                &world,
                &data,
            );
            if link.pit_fall_timer > 0 {
                saw_fall = true;
            }
        }
        assert!(saw_fall, "Ages g2 r9E real pit F5:10 must let Link step in and fall (not block!)");
        assert_eq!(link.pit_fall_timer, 0);
        assert_eq!(link.hearts_quarter, start_hearts - 2);
    }

    // 4. Real ROM Ages river (`g0 r77`, `FA:10` at cols 1..2): Link steps in, drowns (splash,
    // 1/2-heart penalty), and respawns on last safe dry ground!
    {
        let region = WorldRegion::LabrynnaPresent;
        let data = RomSimProvider::new(ages);
        let ts_id = oracle_rom::world_data::load_room_tileset_id(ages, 0, 0x77).unwrap();
        let ts = oracle_rom::world_data::load_tileset(ages, ts_id, 0).unwrap();
        let layout =
            oracle_rom::world_data::load_room_layout(ages, ts.header.layout_group, 0x77).unwrap();
        let mut world = TestTileWorld::with_collision_type(region, ts.header.collision_type);
        let origin = RoomCoord::new(0, 0);
        for row in 0..layout.height {
            for col in 0..layout.width {
                let tid = layout.get(col, row);
                world.set_tile(
                    origin,
                    col as u8,
                    row as u8,
                    tid,
                    ts.metatiles[usize::from(tid)].collision,
                );
            }
        }
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(4 * 16 + 8, 2 * 16 + 8));
        let start_hearts = link.hearts_quarter;
        let mut saw_drown = false;
        for _ in 0..80 {
            link.step_with_sim_data(
                PlayerInput {
                    left: !saw_drown,
                    ..Default::default()
                },
                &world,
                &data,
            );
            if link.drown_timer > 0 {
                saw_drown = true;
            }
        }
        assert!(saw_drown, "Ages g0 r77 real river FA:10 must trigger drowning");
        assert_eq!(link.drown_timer, 0);
        assert_eq!(link.hearts_quarter, start_hearts - 2);
        assert!(
            link.pos.pixel_x() >= 3 * 16,
            "Ages g0 r77 drowning must respawn Link on safe shore (x >= 48), got x={}",
            link.pos.pixel_x()
        );
    }

    // 5. Real ROM Link Bank 06 / Bank 1A sprites (passive & raised Wooden Shield, jump, 3-frame
    // pit-fall, 2-frame water splash) decode cleanly in BOTH ROMs!
    for rom in &roms {
        let sprites = oracle_rom::sprites::LinkSprites::load_from_rom(rom, 0).unwrap();
        let count_opaque = |buf: &[u8; 16 * 16 * 4]| -> usize {
            buf.as_chunks::<4>().0.iter().filter(|px| px[3] > 0).count()
        };
        for dir in 0..4 {
            for (phase, frame) in sprites.jump[dir].iter().enumerate() {
                assert!(
                    count_opaque(frame) > 30,
                    "{}: jump[{dir}][{phase}] must have opaque pixels",
                    rom.game_id()
                );
            }
            assert_ne!(
                sprites.jump[dir][0], sprites.jump[dir][1],
                "{}: jump[{dir}] front-flip phases 0 and 1 must differ",
                rom.game_id()
            );
            for step in 0..2 {
                assert!(count_opaque(&sprites.shield_passive[dir][step]) > 40);
                assert!(count_opaque(&sprites.shield_walk[dir][step]) > 40);
                assert_ne!(
                    sprites.shield_walk[dir][step], sprites.walk[dir][step],
                    "{}: raised shield_walk[{dir}][{step}] must differ from unshielded walk",
                    rom.game_id()
                );
            }
        }
        // Left & Right raised shield sprites are distinct unflipped Bank 1A frames (`1A:4700` vs `1A:4780`).
        assert_ne!(sprites.shield_walk[1][0], sprites.shield_walk[3][0]);
        for (f, frame) in sprites.pit_fall.iter().enumerate() {
            assert!(count_opaque(frame) >= 10, "pit_fall[{f}] must be non-empty");
        }
        assert_ne!(sprites.pit_fall[0], sprites.pit_fall[1]);
        assert_ne!(sprites.pit_fall[1], sprites.pit_fall[2]);
        for (f, frame) in sprites.water_splash.iter().enumerate() {
            assert!(count_opaque(frame) >= 12, "water_splash[{f}] must be non-empty");
        }
        assert_ne!(sprites.water_splash[0], sprites.water_splash[1]);
    }
}

#[test]
fn real_rom_warp_choreography_and_hazard_tables_match_both_roms() {
    use oracle_rom::warps::{load_room_warps, tile_hazard, TileHazard, WarpChoreography};

    let roms = load_both_roms();
    let seasons = roms.iter().find(|r| r.game_id() == GameId::Seasons).unwrap();
    let ages = roms.iter().find(|r| r.game_id() == GameId::Ages).unwrap();

    // 1. Verify Bank 05 `hazardCollisionTable` (`05:7BAD` S / `05:7C6E` A) exact per-game mappings:
    assert_eq!(tile_hazard(seasons, 0, 0xF3).unwrap(), TileHazard::Pit);
    assert_eq!(tile_hazard(seasons, 0, 0xF8).unwrap(), TileHazard::TallGrass);
    assert_eq!(tile_hazard(seasons, 0, 0xF9).unwrap(), TileHazard::TallGrass);
    assert_eq!(tile_hazard(seasons, 0, 0xD0).unwrap(), TileHazard::Other(0x06)); // Stairs
    assert_eq!(tile_hazard(seasons, 0, 0xFA).unwrap(), TileHazard::ShallowWater);
    assert_eq!(tile_hazard(seasons, 0, 0xFD).unwrap(), TileHazard::DeepWater);

    assert_eq!(tile_hazard(ages, 0, 0xF3).unwrap(), TileHazard::Pit);
    assert_eq!(tile_hazard(ages, 0, 0xF8).unwrap(), TileHazard::TallGrass);
    assert_eq!(tile_hazard(ages, 0, 0xD0).unwrap(), TileHazard::Other(0x06)); // Stairs
    assert_eq!(tile_hazard(ages, 0, 0xF9).unwrap(), TileHazard::ShallowWater); // Ages 0xF9 is shallow water!
    assert_eq!(tile_hazard(ages, 0, 0xFA).unwrap(), TileHazard::DeepWater);

    // 2. Verify `05:4AC3` / `05:4A5E` WalkIn choreography on Horon Shop (`rE8`) & Lynna Shop (`r58`).
    for (rom, rid) in [(seasons, 0xE8u8), (ages, 0x58u8)] {
        let warps = load_room_warps(rom, 0, rid).unwrap();
        let shop_warp = warps.iter().find(|w| w.is_indoor_cave()).expect("shop warp");
        let (sx, sy) = shop_warp.spawn_pixels(160, 128);
        let choreo = shop_warp.choreography();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(sx, sy));
        link.apply_warp_choreography(choreo);
        let region = WorldRegion::Indoors {
            game: rom.game_id(),
            group: shop_warp.dest_group,
        };
        let empty = TestTileWorld::new(region);
        for _ in 0..20 {
            link.step_with_tiles(PlayerInput::default(), &empty);
        }
        assert_eq!(link.warp_walk_timer, 0);
        if matches!(choreo, WarpChoreography::WalkIn { facing: Facing::Up, .. }) {
            assert!(
                link.pos.pixel_y() < sy,
                "{}: WalkIn choreography must walk Link Up from y={sy}, got y={}",
                rom.game_id(),
                link.pos.pixel_y()
            );
        }
    }
}

#[test]
fn interactive_tiles_push_block_switch_chest_locked_door_and_torch_in_both_roms() {
    use oracle_world::{ROOMFLAG_BIT_DOOR_UP, ROOMFLAG_BIT_ITEM, ROOMFLAG_BIT_KEYBLOCK};

    for rom in load_both_roms() {
        let region = WorldRegion::Dungeon {
            game: rom.game_id(),
            group: 4,
        };
        let data = RomSimProvider::new(&rom);
        let room = RoomCoord::new(0, 0);
        let mut world = TestTileWorld::new(region);
        // Set up dungeon floor (`0xA0`), pushable block (`0x1D`) next to floor switch (`0x0C`),
        // closed treasure chest (`0xF1`), locked door (`0x70`), and unlit torch (`0x08`).
        for r in 0..11u8 {
            for c in 0..15u8 {
                world.set_tile(room, c, r, 0xA0, 0x00);
            }
        }
        world.set_tile(room, 5, 5, 0x1D, 0x0F); // pushable block
        world.set_tile(room, 6, 5, 0x0C, 0x00); // floor switch right next to it
        world.set_tile(room, 3, 3, 0xF1, 0x0F); // closed chest
        world.set_tile(room, 7, 1, 0x70, 0x0F); // locked door up
        world.set_tile(room, 9, 5, 0x08, 0x0F); // unlit torch

        let mut sim = WorldSim::new();

        // 1. Open Treasure Chest (`0xF1` -> `0xF0`, grants Small Key + 20 Rupees + ROOMFLAG_BIT_ITEM).
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(3 * 16 + 8, 4 * 16 + 2));
        link.facing = Facing::Up;
        let evs = sim.step_with_world(
            &mut link,
            PlayerInput {
                action_a: true,
                ..Default::default()
            },
            region,
            &world,
            &data,
        );
        assert!(evs.iter().any(|e| matches!(
            e,
            SimEvent::ReplaceTile { col: 3, row: 3, new_tile_id: 0xF0, .. }
        )));
        assert!(evs.iter().any(|e| matches!(
            e,
            SimEvent::SetRoomFlag { flag_mask, .. } if (*flag_mask & ROOMFLAG_BIT_ITEM) != 0
        )));
        assert!(link.item_hold_timer > 0, "{}: opening chest must trigger Link item hold-up pose", rom.game_id());
        assert_eq!(link.rupees, 20, "{}: fallback chest must grant 20 Rupees", rom.game_id());
        link.item_hold_timer = 0;
        link.keys = 1; // Supply a Small Key for the locked-door check below.

        // 2. Push Block (`0x1D`) Right for 16 ticks -> enters smooth 16-tick slide -> settles on Switch (`0x0C`).
        link.pos = WorldPos::from_pixels(4 * 16 + 12, 5 * 16 + 8);
        link.prev_pos = link.pos;
        link.facing = Facing::Right;
        let mut saw_sliding = false;
        let mut pushed_block = false;
        let mut hit_switch = false;
        for _ in 0..48 {
            let evs = sim.step_with_world(
                &mut link,
                PlayerInput {
                    right: !saw_sliding,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            if !sim.sliding_blocks().is_empty() {
                saw_sliding = true;
            }
            for ev in evs {
                match ev {
                    SimEvent::ReplaceTile {
                        col: 6,
                        row: 5,
                        new_tile_id: 0x1D,
                        ..
                    } => pushed_block = true,
                    SimEvent::SetRoomFlag { flag_mask, .. }
                        if (flag_mask & ROOMFLAG_BIT_KEYBLOCK) != 0 =>
                    {
                        hit_switch = true;
                    }
                    _ => {}
                }
            }
            if pushed_block {
                break;
            }
        }
        assert!(saw_sliding, "{}: pushable block 0x1D must animate smoothly over 16 ticks", rom.game_id());
        assert!(pushed_block, "{}: 16-tick push + 16-tick slide must settle block 0x1D onto (6,5)", rom.game_id());
        assert!(hit_switch, "{}: sliding block onto switch 0x0C must set keyblock flag", rom.game_id());

        // 3. Push against Locked Door (`0x70`) with 1 Small Key -> unlocks & consumes key.
        link.pos = WorldPos::from_pixels(7 * 16 + 8, 2 * 16 + 2);
        link.prev_pos = link.pos;
        link.facing = Facing::Up;
        let mut unlocked = false;
        for _ in 0..16 {
            let evs = sim.step_with_world(
                &mut link,
                PlayerInput {
                    up: true,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            if evs.iter().any(|e| matches!(
                e,
                SimEvent::SetRoomFlag { flag_mask, .. } if (*flag_mask & ROOMFLAG_BIT_DOOR_UP) != 0
            )) {
                unlocked = true;
                break;
            }
        }
        assert!(unlocked, "{}: locked door 0x70 must unlock when Link has a key", rom.game_id());
        assert_eq!(link.keys, 0, "{}: unlocking door must consume 1 Small Key", rom.game_id());

        // 4. Strike Unlit Torch (`0x08` -> `0x09`).
        link.pos = WorldPos::from_pixels(8 * 16 + 8, 5 * 16 + 8);
        link.prev_pos = link.pos;
        link.facing = Facing::Right;
        link.prev_action_a = false;
        link.sword_timer = 0;
        let mut sword_lit_torch = false;
        for tick in 0..18 {
            let evs = sim.step_with_world(
                &mut link,
                PlayerInput {
                    action_a: tick == 0,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            if evs.iter().any(|e| matches!(
                e,
                SimEvent::ReplaceTile { col: 9, row: 5, new_tile_id: 0x09, .. }
            )) {
                sword_lit_torch = true;
            }
        }
        assert!(
            !sword_lit_torch,
            "{}: Wooden Sword must NOT ignite unlit torch 0x08",
            rom.game_id()
        );

        // Now equip Seed Satchel (Ember Seeds) and ignite torch 0x08 -> 0x09!
        link.inventory.grant_item(oracle_sim::EquipmentItem::SeedSatchel, rom.game_id());
        link.inventory.assign_slot_a(oracle_sim::EquipmentItem::SeedSatchel);
        let mut ember_lit_torch = false;
        for tick in 0..10 {
            let evs = sim.step_with_world(
                &mut link,
                PlayerInput {
                    action_a: tick == 0,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            if evs.iter().any(|e| matches!(
                e,
                SimEvent::ReplaceTile { col: 9, row: 5, new_tile_id: 0x09, .. }
            )) {
                ember_lit_torch = true;
                break;
            }
        }
        assert!(
            ember_lit_torch,
            "{}: Ember Seed must ignite unlit torch 0x08 to 0x09",
            rom.game_id()
        );
    }
}

#[test]
fn f6_and_f7_enemy_spawns_avoid_solid_walls_and_cliffs_in_both_roms() {
    use oracle_rom::objects::{
        EventPhase, ObjectKind, ObjectPosition, RoomObjectList, RoomObjectSpawn,
    };
    use oracle_rom::BankAddr;
    use oracle_sim::RoomObjectProvider;

    struct SingleListProvider {
        game: GameId,
        list: RoomObjectList,
    }
    impl RoomObjectProvider for SingleListProvider {
        fn game_id(&self) -> GameId {
            self.game
        }
        fn room_objects(&self, _room: RoomCoord) -> Option<RoomObjectList> {
            Some(self.list.clone())
        }
    }

    for rom in load_both_roms() {
        let region = overworld_region(rom.game_id());
        let data = RomSimProvider::new(&rom);
        let room = RoomCoord::new(0, 0);
        let mut world = TestTileWorld::new(region);
        // Place solid cliff wall on top half (rows 0..4) and walkable sand on bottom half (rows 4..7).
        for r in 0..8u8 {
            for c in 0..10u8 {
                if r < 4 {
                    world.set_tile(room, c, r, 0x52, 0x0F);
                } else {
                    world.set_tile(room, c, r, 0xAF, 0x00);
                }
            }
        }
        // Spawn a `$F7` exact-position Leever (`0x1A`) overlapping the cliff wall at `(5, 3)`,
        // plus two `$F6` random-position Leevers. None may end up inside a solid tile!
        let provider = SingleListProvider {
            game: rom.game_id(),
            list: RoomObjectList {
                group: 0,
                room_id: 0,
                stream_addr: BankAddr::new(0x11, 0x4000),
                spawns: vec![
                    RoomObjectSpawn {
                        kind: ObjectKind::Enemy,
                        id: 0x1A,
                        subid: 0,
                        var03: None,
                        position: ObjectPosition::Exact {
                            x: 5 * 16 + 8,
                            y: 3 * 16 + 8,
                        },
                        flags: EnemySpawnFlags::default(),
                        condition_mask: 0xFF,
                        event_phase: EventPhase::Always,
                        source_opcode: 0xF7,
                    },
                    RoomObjectSpawn {
                        kind: ObjectKind::Enemy,
                        id: 0x1A,
                        subid: 0,
                        var03: None,
                        position: ObjectPosition::Random { count: 2 },
                        flags: EnemySpawnFlags::default(),
                        condition_mask: 0xFF,
                        event_phase: EventPhase::Always,
                        source_opcode: 0xF6,
                    },
                ],
            },
        };
        let mut sim = WorldSim::new();
        let link = LinkState::spawn_at(WorldPos::from_pixels(80, 96));
        sim.sync_active_rooms_with_data(region, &[room], 0, &link, &provider, &world, &data);
        assert_eq!(sim.entities().len(), 3);
        for ent in sim.entities() {
            let col = world.collision_at_world_px(ent.pos.pixel_x(), ent.pos.pixel_y());
            assert_eq!(
                col, 0x00,
                "{}: ground enemy 0x{:02X} spawned on solid tile (col=0x{col:02X}) at ({}, {})",
                rom.game_id(),
                ent.rom_id,
                ent.pos.pixel_x(),
                ent.pos.pixel_y()
            );
        }
    }
}

#[test]
fn overworld_sandbox_all_four_cliff_ledges_jump_in_seasons() {
    let roms = load_both_roms();
    let seasons = roms.iter().find(|r| r.game_id() == GameId::Seasons).unwrap();
    let raw_ts = oracle_rom::world_data::load_room_tileset_id(seasons, 0, 0xE8).unwrap();
    let ts = oracle_rom::world_data::load_tileset(seasons, raw_ts, 0).unwrap();
    let region = overworld_region(GameId::Seasons);
    let data = RomSimProvider::new(seasons);
    let room = RoomCoord::new(0, 0);
    let mut world = TestTileWorld::new(region);
    for r in 0..8u8 {
        for c in 0..10u8 {
            world.set_tile(room, c, r, 0x04, ts.metatiles[0x04].collision);
        }
    }
    let ledges: &[(u8, u8, u8, Facing, i32, i32)] = &[
        (2, 4, 0x2A, Facing::Up, 2 * 16 + 8, 5 * 16 + 8),
        (4, 4, 0x54, Facing::Down, 4 * 16 + 8, 3 * 16 + 8),
        (6, 4, 0x25, Facing::Left, 7 * 16 + 8, 4 * 16 + 8),
        (8, 4, 0x26, Facing::Right, 7 * 16 + 8, 4 * 16 + 8),
    ];
    for &(c, r, tid, _, _, _) in ledges {
        world.set_tile(room, c, r, tid, ts.metatiles[usize::from(tid)].collision);
    }
    for &(c, r, tid, dir, sx, sy) in ledges {
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(sx, sy));
        let input = match dir {
            Facing::Up => PlayerInput { up: true, ..Default::default() },
            Facing::Down => PlayerInput { down: true, ..Default::default() },
            Facing::Left => PlayerInput { left: true, ..Default::default() },
            Facing::Right => PlayerInput { right: true, ..Default::default() },
        };
        let mut hopped = false;
        for _ in 0..32 {
            link.step_with_sim_data(input, &world, &data);
            if link.ledge_hop_timer > 0 {
                hopped = true;
                break;
            }
        }
        assert!(
            hopped,
            "Seasons Overworld ledge 0x{tid:02X} ({dir:?}) at ({c},{r}) col=0x{:02X} did NOT trigger hop! final pos=({}, {})",
            ts.metatiles[usize::from(tid)].collision,
            link.pos.pixel_x(),
            link.pos.pixel_y()
        );
    }
}

#[test]
fn b1_signpost_reading_and_real_rom_chest_opening_both_roms() {
    use oracle_rom::chests::{CHEST_WRONG_SIDE_TEXT, SIGNPOST_WRONG_SIDE_TEXT, TREASURE_TEXT_GROUP};
    use oracle_rom::text::{decode_text, TextSubstitutions};

    let subs = TextSubstitutions::default();
    for rom in load_both_roms() {
        let provider = RomSimProvider::new(&rom);

        // 1. Real overworld signpost (`0xF2`) reading:
        //    Seasons Horon Village Maku Tree Gate (`g0 rD9`, tile `0x43` -> col 3, row 4)
        //    Ages Lynna City (`g0 r2A`, tile `0x35` -> col 5, row 3)
        let (region_ow, sign_room_id, sign_col, sign_row, expected_substr) = match rom.game_id() {
            GameId::Seasons => (
                WorldRegion::Holodrum(Season::Spring),
                0xD9u8,
                3u8,
                4u8,
                "Maku Tree Gate",
            ),
            GameId::Ages => (WorldRegion::LabrynnaPresent, 0x2Au8, 5u8, 3u8, "Lynna City"),
        };
        let sign_room = RoomCoord::from_room_index(sign_room_id);
        let mut ow_world = TestTileWorld::new(region_ow);
        ow_world.set_tile(sign_room, sign_col, sign_row, 0xF2, 0x0F);

        let sign_wx = i32::from(sign_room.col) * 160 + i32::from(sign_col) * 16 + 8;
        let sign_wy = i32::from(sign_room.row) * 128 + i32::from(sign_row) * 16 + 8;

        // Facing Up from below the signpost -> real decoded ROM text
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(sign_wx, sign_wy + 12));
        link.facing = Facing::Up;
        let events = sim.step_with_world(
            &mut link,
            PlayerInput {
                action_a: true,
                ..Default::default()
            },
            region_ow,
            &ow_world,
            &provider,
        );
        let (sg, si, item_get) = events
            .iter()
            .find_map(|e| match *e {
                SimEvent::ShowText {
                    group,
                    index,
                    item_get,
                } => Some((group, index, item_get)),
                _ => None,
            })
            .expect("signpost A-press must emit ShowText");
        assert!(!item_get);
        let decoded = decode_text(&rom, sg, si, &subs).unwrap();
        assert!(
            decoded.plain_text.contains(expected_substr),
            "{} signpost decoded {:?}",
            rom.game_id(),
            decoded.plain_text
        );

        // Facing Down from above the signpost -> `TX_510E` wrong-side text
        let mut link_back = LinkState::spawn_at(WorldPos::from_pixels(sign_wx, sign_wy - 12));
        link_back.facing = Facing::Down;
        let events_back = sim.step_with_world(
            &mut link_back,
            PlayerInput {
                action_a: true,
                ..Default::default()
            },
            region_ow,
            &ow_world,
            &provider,
        );
        assert!(events_back.iter().any(|e| matches!(
            *e,
            SimEvent::ShowText { group, index, item_get: false }
                if (group, index) == SIGNPOST_WRONG_SIDE_TEXT
        )));

        // 2. Real ROM chest (`0xF1` -> `0xF0`) with `chestData` + Link item hold-up pose:
        //    Seasons `g0 rF5` (20 Rupees), Ages `g4 r1A` (Small Key)
        let (ch_region, ch_room_id, ch_col, ch_row, expect_rupees, expect_keys, expect_text) =
            match rom.game_id() {
                GameId::Seasons => (
                    WorldRegion::Holodrum(Season::Spring),
                    0xF5u8,
                    1u8,
                    1u8,
                    20u16,
                    0u8,
                    "20 Rupees",
                ),
                GameId::Ages => (
                    WorldRegion::Dungeon {
                        game: GameId::Ages,
                        group: 4,
                    },
                    0x1Au8,
                    12u8,
                    2u8,
                    0u16,
                    1u8,
                    "Small Key",
                ),
            };
        let (rw, rh) = ch_region.room_pixel_size();
        let ch_room = RoomCoord::from_room_index(ch_room_id);
        let mut ch_world = TestTileWorld::new(ch_region);
        ch_world.set_tile(ch_room, ch_col, ch_row, 0xF1, 0x0F);

        let ch_wx = i32::from(ch_room.col) * rw + i32::from(ch_col) * 16 + 8;
        let ch_wy = i32::from(ch_room.row) * rh + i32::from(ch_row) * 16 + 8;

        // Wrong side (facing Down) -> TX_510D and chest stays closed
        let mut link_wrong = LinkState::spawn_at(WorldPos::from_pixels(ch_wx, ch_wy - 12));
        link_wrong.facing = Facing::Down;
        let ev_wrong = sim.step_with_world(
            &mut link_wrong,
            PlayerInput {
                action_a: true,
                ..Default::default()
            },
            ch_region,
            &ch_world,
            &provider,
        );
        assert!(ev_wrong.iter().any(|e| matches!(
            *e,
            SimEvent::ShowText { group, index, item_get: false }
                if (group, index) == CHEST_WRONG_SIDE_TEXT
        )));
        assert!(!ev_wrong.iter().any(|e| matches!(e, SimEvent::ReplaceTile { .. })));

        // Front side (facing Up) -> opens chest, grants real ROM item, sets hold-up pose & item-get text!
        let mut link_chest = LinkState::spawn_at(WorldPos::from_pixels(ch_wx, ch_wy + 12));
        link_chest.facing = Facing::Up;
        let ev_open = sim.step_with_world(
            &mut link_chest,
            PlayerInput {
                action_a: true,
                ..Default::default()
            },
            ch_region,
            &ch_world,
            &provider,
        );
        assert!(ev_open.iter().any(|e| matches!(
            *e,
            SimEvent::ReplaceTile { new_tile_id: 0xF0, .. }
        )));
        assert!(link_chest.item_hold_timer > 0);
        assert_eq!(link_chest.rupees, expect_rupees);
        assert_eq!(link_chest.keys, expect_keys);
        let (tg, ti) = ev_open
            .iter()
            .find_map(|e| match *e {
                SimEvent::ShowText {
                    group,
                    index,
                    item_get: true,
                } => Some((group, index)),
                _ => None,
            })
            .expect("opening chest must emit item_get ShowText");
        assert_eq!(tg, TREASURE_TEXT_GROUP);
        let item_txt = decode_text(&rom, tg, ti, &subs).unwrap();
        assert!(
            item_txt.plain_text.contains(expect_text),
            "{} chest item-get decoded {:?}",
            rom.game_id(),
            item_txt.plain_text
        );
    }

    // 3. Regression test: walking over Lynna City brick path tiles (`0x0C` on Ages Overworld,
    //    `g0 r68`) must NEVER trigger the dungeon floor-switch (`0x0C` -> `0x0B` right ledge)!
    let ages = load_both_roms().into_iter().find(|r| r.game_id() == GameId::Ages).unwrap();
    let provider = RomSimProvider::new(&ages);
    let region = WorldRegion::LabrynnaPresent;
    let room = RoomCoord::from_room_index(0x68);
    let mut world = TestTileWorld::new(region);
    world.set_tile(room, 4, 5, 0x0C, 0x00);
    let wx = i32::from(room.col) * 160 + 4 * 16 + 8;
    let wy = i32::from(room.row) * 128 + 5 * 16 + 8;
    let mut sim = WorldSim::new();
    let mut link = LinkState::spawn_at(WorldPos::from_pixels(wx, wy));
    let events = sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &provider);
    assert!(
        !events.iter().any(|e| matches!(e, SimEvent::ReplaceTile { .. })),
        "Ages Overworld brick path 0x0C must NEVER be replaced with 0x0B right ledge!"
    );
}

#[test]
fn b2_script_vm_executes_real_rom_npcs_and_shop_purchase_both_roms() {
    use oracle_rom::text::{decode_text, TextSubstitutions};
    use oracle_world::{GlobalFlags, RoomFlagsStore};

    let subs = TextSubstitutions::default();
    for rom in load_both_roms() {
        let game = rom.game_id();
        let region = overworld_region(game);
        let provider = RomSimProvider::new(&rom);
        let world = TestTileWorld::new(region);
        let mut room_flags = RoomFlagsStore::new();
        let mut global_flags = GlobalFlags::new();

        // 1. Spawn a real Horon Village (Seasons 0x3D) / Lynna City (Ages 0x44) NPC in WorldSim
        let (npc_id, npc_subid) = match game {
            GameId::Seasons => (0x3Du8, 0x80u8),
            GameId::Ages => (0x44u8, 0x03u8),
        };
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(80, 76));
        link.facing = Facing::Up;
        sim.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Interaction,
                game,
                rom_id: npc_id,
                subid: npc_subid,
                var03: 0,
                home_room: RoomCoord::new(0, 0),
                pos: WorldPos::from_pixels(80, 62),
                facing: Facing::Down,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &link,
            &world,
            &provider,
        );
        assert_eq!(sim.active_script_count(), 1, "{game}: NPC script must attach on spawn");

        // Step script once so NPC initializes (`settextid`/`makeabuttonsensitive`/`runscript_settext`)
        let _ = sim.step_scripts(
            region,
            &link,
            &mut room_flags,
            &mut global_flags,
            &link.inventory.obtained_treasures,
            &provider,
        );

        // Link facing AWAY from the NPC must NOT talk to them (tight facing cone check!)
        link.facing = Facing::Down;
        let away_ev = sim.step_with_world(
            &mut link,
            PlayerInput {
                action_a: true,
                ..Default::default()
            },
            region,
            &world,
            &provider,
        );
        assert!(
            !away_ev.iter().any(|e| matches!(e, SimEvent::ShowText { .. })),
            "{game}: Link facing away from NPC must not trigger dialogue"
        );
        link.sword_timer = 0;
        link.prev_action_a = false;

        // Solid NPC collision check: trying to walk Up directly into the NPC at y=62 pushes Link back!
        link.facing = Facing::Up;
        for _ in 0..20 {
            sim.step_with_world(
                &mut link,
                PlayerInput {
                    up: true,
                    ..Default::default()
                },
                region,
                &world,
                &provider,
            );
        }
        assert!(
            link.pos.pixel_y() >= 68,
            "{game}: solid NPC collision must prevent Link from walking through NPC (y={})",
            link.pos.pixel_y()
        );

        // Press A facing the NPC -> Link must NOT swing sword, and script must emit real ROM dialogue!
        let step_ev = sim.step_with_world(
            &mut link,
            PlayerInput {
                action_a: true,
                ..Default::default()
            },
            region,
            &world,
            &provider,
        );
        assert_eq!(link.sword_timer, 0, "{game}: talking to NPC must not swing sword");
        let script_ev = sim.step_scripts(
            region,
            &link,
            &mut room_flags,
            &mut global_flags,
            &link.inventory.obtained_treasures,
            &provider,
        );
        let show = step_ev
            .into_iter()
            .chain(script_ev)
            .find_map(|e| match e {
                SimEvent::ShowText { group, index, .. } => Some((group, index)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{game}: talking to NPC 0x{npc_id:02X} must emit ShowText"));
        let decoded = decode_text(&rom, show.0, show.1, &subs).unwrap();
        assert!(
            !decoded.plain_text.trim().is_empty(),
            "{game}: NPC dialogue TX_{:02X}{:02X} must be non-empty",
            show.0,
            show.1
        );

        // 2. Shop Item (`Interaction 0x47`, subid 0x01 = 3 Hearts, 10 Rupees -> TX_0E02) purchase flow:
        //    - Insufficient rupees -> TX_0E06 ("You don't have enough Rupees.")
        //    - Sufficient rupees -> deducts exact ROM price (10R) & heals Link!
        let mut shop_sim = WorldSim::new();
        let mut buyer = LinkState::spawn_at(WorldPos::from_pixels(80, 54));
        buyer.facing = Facing::Up;
        buyer.rupees = 5; // too poor
        buyer.hearts_quarter = 4;
        shop_sim.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Interaction,
                game,
                rom_id: 0x47,
                subid: 0x01,
                var03: 0,
                home_room: RoomCoord::new(0, 0),
                pos: WorldPos::from_pixels(80, 40),
                facing: Facing::Down,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &buyer,
            &world,
            &provider,
        );
        let prompt_ev = shop_sim.step_with_world(
            &mut buyer,
            PlayerInput {
                action_a: true,
                ..Default::default()
            },
            region,
            &world,
            &provider,
        );
        assert!(prompt_ev.iter().any(|e| matches!(e, SimEvent::ShowText { group: 0x0E, index: 0x02, .. })));
        let fail_ev = shop_sim.on_dialogue_closed(0, &mut buyer, &provider);
        assert!(
            fail_ev.iter().any(|e| matches!(e, SimEvent::ShowText { group: 0x0E, index: 0x06, .. })),
            "{game}: insufficient rupees must show TX_0E06"
        );
        assert_eq!(buyer.rupees, 5);

        // Now give Link enough rupees and buy it!
        buyer.rupees = 100;
        buyer.prev_action_a = false;
        let _ = shop_sim.step_with_world(
            &mut buyer,
            PlayerInput {
                action_a: true,
                ..Default::default()
            },
            region,
            &world,
            &provider,
        );
        let ok_ev = shop_sim.on_dialogue_closed(0, &mut buyer, &provider);
        assert!(
            ok_ev.iter().any(|e| matches!(e, SimEvent::SpendRupees(p) if *p > 0)),
            "{game}: successful shop purchase must emit SpendRupees"
        );
        assert!(buyer.rupees < 100);
        assert_eq!(buyer.hearts_quarter, buyer.max_hearts_quarter);
    }
}

#[test]
fn track_c1_rocs_feather_pit_jump_both_roms() {
    for rom in load_both_roms() {
        let region = overworld_region(rom.game_id());
        let mut world = TestTileWorld::new(region);
        // Place a pit tile (0xF3) at col 4, row 3 (x = 64..80, y = 48..64)
        world.set_tile(RoomCoord::new(0, 0), 4, 3, 0xF3, 0x10);

        let data = RomSimProvider::new(&rom);
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(54, 56));
        link.facing = Facing::Right;
        link.inventory.grant_item(oracle_sim::EquipmentItem::RocsFeather, rom.game_id());
        link.inventory.assign_slot_a(oracle_sim::EquipmentItem::RocsFeather);

        let mut max_z = 0i32;
        let mut jumped = false;
        for tick in 0..32 {
            let evs = sim.step_with_world(
                &mut link,
                PlayerInput {
                    right: true,
                    action_a: tick == 0,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            if tick == 0 {
                assert!(evs.iter().any(|e| matches!(e, SimEvent::PlaySfx(0x53))));
                assert!(link.rocs_feather_jump);
                jumped = true;
            }
            max_z = max_z.max(link.z_subpx);
            assert_eq!(link.pit_fall_timer, 0, "{}: airborne Link must not fall in pit", rom.game_id());
        }
        assert!(jumped);
        assert!(max_z >= (12 << 8), "{}: Roc's Feather peak z must reach >= 12 px", rom.game_id());
        assert_eq!(link.hearts_quarter, 12);
        assert!(link.pos.pixel_x() >= 80, "{}: Link must clear pit to x >= 80, got {}", rom.game_id(), link.pos.pixel_x());
    }
}

#[test]
fn track_c1_bombs_break_cracked_tiles_and_damage_both_roms() {
    for rom in load_both_roms() {
        let game = rom.game_id();
        let col_group = match game {
            GameId::Seasons => 4,
            GameId::Ages => 2,
        };
        let region = WorldRegion::Dungeon { game, group: 4 };
        let mut world = TestTileWorld::with_collision_type(region, col_group);
        // Cracked wall (0x30) at (5, 3) -> center (88, 56)
        world.set_tile(RoomCoord::new(0, 0), 5, 3, 0x30, 0x0F);

        let data = RomSimProvider::new(&rom);
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(72, 56));
        link.facing = Facing::Right;
        link.inventory.grant_item(oracle_sim::EquipmentItem::Bombs, game);
        link.inventory.assign_slot_b(oracle_sim::EquipmentItem::Bombs);
        let initial_bombs = link.inventory.bombs;

        // Spawn an enemy near (88, 64)
        let enemy_id = sim.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Enemy,
                game,
                rom_id: 0x09,
                subid: 0,
                var03: 0,
                home_room: RoomCoord::new(0, 0),
                pos: WorldPos::from_pixels(88, 64),
                facing: Facing::Left,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &link,
            &world,
            &data,
        );
        if let Some(e) = sim.entities_mut().iter_mut().find(|e| e.id == enemy_id) {
            e.hp = 4;
        }

        // Place bomb on tick 0, then stay within ±20 px to also verify self-damage
        let mut cracked_broken = false;
        let mut explode_sfx = false;
        for tick in 0..=oracle_sim::BOMB_FUSE_TICKS + 4 {
            let evs = sim.step_with_world(
                &mut link,
                PlayerInput {
                    action_b: tick == 0,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            for ev in evs {
                if let SimEvent::ReplaceTile { col: 5, row: 3, .. } = ev {
                    cracked_broken = true;
                }
                if let SimEvent::PlaySfx(0x6F) = ev {
                    explode_sfx = true;
                }
            }
        }
        assert_eq!(link.inventory.bombs, initial_bombs - 1);
        assert!(explode_sfx, "{game}: bomb explosion must play SFX 0x6F");
        assert!(cracked_broken, "{game}: bomb must break D1 cracked tile 0x30");
        assert!(link.hearts_quarter < 12, "{game}: bomb blast must hurt nearby Link");
        let enemy_alive = sim.entities().iter().any(|e| e.id == enemy_id && e.alive);
        assert!(!enemy_alive, "{game}: bomb blast (4 dmg) must defeat 4-HP enemy");
    }
}

#[test]
fn track_c1_power_bracelet_lift_carry_throw_both_roms() {
    for rom in load_both_roms() {
        let game = rom.game_id();
        let col_group = match game {
            GameId::Seasons => 4,
            GameId::Ages => 2,
        };
        let region = WorldRegion::Dungeon { game, group: 4 };
        let mut world = TestTileWorld::with_collision_type(region, col_group);
        // Liftable pot (0x10) at (5, 3) -> center (88, 56)
        world.set_tile(RoomCoord::new(0, 0), 5, 3, 0x10, 0x0F);

        let data = RomSimProvider::new(&rom);
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(72, 56));
        link.facing = Facing::Right;
        link.inventory.grant_item(oracle_sim::EquipmentItem::PowerBracelet, game);
        link.inventory.assign_slot_b(oracle_sim::EquipmentItem::PowerBracelet);

        // Hold Power Bracelet for 12 ticks to lift pot 0x10
        let mut lifted_tile = false;
        for _ in 0..oracle_sim::BRACELET_GRAB_TICKS {
            let evs = sim.step_with_world(
                &mut link,
                PlayerInput {
                    right: true,
                    action_b: true,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            if evs.iter().any(|e| matches!(e, SimEvent::ReplaceTile { col: 5, row: 3, .. })) {
                lifted_tile = true;
            }
        }
        assert!(lifted_tile, "{game}: Power Bracelet must replace lifted pot tile 0x10");
        assert!(link.carrying.is_some(), "{game}: Link must enter carrying state");

        // Release B, then press B to throw pot and wait for shatter SFX 0x4D
        let _ = sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
        let mut shattered = false;
        for tick in 0..45 {
            let evs = sim.step_with_world(
                &mut link,
                PlayerInput {
                    action_b: tick == 0,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            if evs.iter().any(|e| matches!(e, SimEvent::PlaySfx(0x4D))) {
                shattered = true;
                break;
            }
        }
        assert!(link.carrying.is_none(), "{game}: Link must release pot on throw");
        assert!(shattered, "{game}: thrown pot must shatter with SFX 0x4D");
    }
}

#[test]
fn track_c1_seed_satchel_all_5_seeds_and_ab_swap_both_roms() {
    for rom in load_both_roms() {
        let game = rom.game_id();
        let col_group = match game {
            GameId::Seasons => 4,
            GameId::Ages => 2,
        };
        let region = WorldRegion::Dungeon { game, group: 4 };
        let mut world = TestTileWorld::with_collision_type(region, col_group);
        world.set_tile(RoomCoord::new(0, 0), 5, 3, 0x08, 0x0F); // Unlit torch at (88, 56)

        let data = RomSimProvider::new(&rom);
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(74, 56));
        link.facing = Facing::Right;
        link.inventory.grant_item(oracle_sim::EquipmentItem::SeedSatchel, game);
        link.inventory.seeds = [10; 5];
        link.inventory.assign_slot_a(oracle_sim::EquipmentItem::SeedSatchel);

        // 1. Ember Seed ignites torch 0x08 -> 0x09 (drop arc -> burst)
        link.inventory.selected_seed = oracle_sim::SeedKind::Ember;
        let mut lit = false;
        for tick in 0..20 {
            let evs = sim.step_with_world(
                &mut link,
                PlayerInput {
                    action_a: tick == 0,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            if evs.iter().any(|e| matches!(e, SimEvent::ReplaceTile { col: 5, row: 3, new_tile_id: 0x09, .. })) {
                lit = true;
                break;
            }
        }
        assert!(lit, "{game}: Ember Seed must ignite torch 0x08 -> 0x09");
        assert_eq!(link.inventory.seed_count(oracle_sim::SeedKind::Ember), 9);

        // 2. Scent Seed sets scent_seed_pos after landing
        link.inventory.selected_seed = oracle_sim::SeedKind::Scent;
        let _ = sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
        for tick in 0..20 {
            let _ = sim.step_with_world(
                &mut link,
                PlayerInput {
                    action_a: tick == 0,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
        }
        assert!(sim.scent_seed_pos.is_some(), "{game}: Scent Seed must set scent_seed_pos");

        // 3. Pegasus Seed activates 480-tick 1.5x speed boost
        link.inventory.selected_seed = oracle_sim::SeedKind::Pegasus;
        let _ = sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
        let _ = sim.step_with_world(&mut link, PlayerInput { action_a: true, ..Default::default() }, region, &world, &data);
        assert!(link.pegasus_timer >= 479, "{game}: Pegasus Seed must activate speed boost");

        // 4. Gale Seed spawns whirlwind damaging nearby enemy after landing
        let gale_enemy = sim.spawn_entity_with_data(
            EntitySpawnRequest {
                kind: EntityKind::Enemy,
                game,
                rom_id: 0x09,
                subid: 0,
                var03: 0,
                home_room: RoomCoord::new(0, 0),
                pos: WorldPos::from_pixels(78, 56),
                facing: Facing::Left,
                flags: EnemySpawnFlags::default(),
            },
            region,
            &link,
            &world,
            &data,
        );
        link.inventory.selected_seed = oracle_sim::SeedKind::Gale;
        let _ = sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
        for tick in 0..20 {
            let _ = sim.step_with_world(
                &mut link,
                PlayerInput {
                    action_a: tick == 0,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
        }
        assert!(
            !sim.entities().iter().any(|e| e.id == gale_enemy && e.alive),
            "{game}: Gale Seed whirlwind must damage/defeat nearby enemy"
        );

        // 5. Mystery Seed consumes 1 seed
        link.inventory.selected_seed = oracle_sim::SeedKind::Mystery;
        let _ = sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
        let _ = sim.step_with_world(&mut link, PlayerInput { action_a: true, ..Default::default() }, region, &world, &data);
        assert_eq!(link.inventory.seed_count(oracle_sim::SeedKind::Mystery), 9);

        // 6. A/B quick-equip slot swap: equip Sword back to A -> pressing A swings sword!
        link.inventory.assign_slot_a(oracle_sim::EquipmentItem::Sword);
        let _ = sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
        let _ = sim.step_with_world(&mut link, PlayerInput { action_a: true, ..Default::default() }, region, &world, &data);
        assert!(link.sword_timer > 0, "{game}: swapping Sword to Slot A must immediately swing on A");
    }
}

#[test]
fn track_c1_thrown_bomb_bounce_and_throw_anim_both_roms() {
    for rom in load_both_roms() {
        let game = rom.game_id();
        let region = overworld_region(game);
        let world = TestTileWorld::new(region);
        let data = RomSimProvider::new(&rom);
        let mut sim = WorldSim::new();
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(32, 64));
        link.facing = Facing::Right;
        link.inventory.grant_item(oracle_sim::EquipmentItem::Bombs, game);
        link.inventory.bombs = 5;
        link.inventory.assign_slot_a(oracle_sim::EquipmentItem::Bombs);

        // Place bomb on A
        let _ = sim.step_with_world(
            &mut link,
            PlayerInput { action_a: true, ..Default::default() },
            region,
            &world,
            &data,
        );
        let _ = sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);

        // Lift bomb with A
        let _ = sim.step_with_world(
            &mut link,
            PlayerInput { action_a: true, ..Default::default() },
            region,
            &world,
            &data,
        );
        assert!(link.carrying.as_ref().is_some_and(|c| c.is_bomb));
        let _ = sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);

        // Throw bomb with A: Anim 0x16 -> throw_timer == 8, SFX 0x51
        let throw_evs = sim.step_with_world(
            &mut link,
            PlayerInput { action_a: true, ..Default::default() },
            region,
            &world,
            &data,
        );
        assert_eq!(link.throw_timer, 8, "{game}: throw_timer must match Anim 0x16 (8 ticks)");
        assert!(
            throw_evs.iter().any(|e| matches!(e, SimEvent::PlaySfx(0x51))),
            "{game}: throw must play SFX 0x51"
        );

        // Track z_subpx bounces across 70 ticks
        let mut bounce_sfx_count = 0usize;
        let mut saw_rebound_up = false;
        let mut prev_z = i32::MAX;
        for _ in 0..70 {
            let evs = sim.step_with_world(&mut link, PlayerInput::default(), region, &world, &data);
            bounce_sfx_count += evs.iter().filter(|e| matches!(e, SimEvent::PlaySfx(0x52))).count();
            if let Some(bomb) = sim.entities().iter().find(|e| e.alive && e.rom_id == oracle_sim::entity::ITEM_ENT_BOMB) {
                if prev_z == 0 && bomb.z_subpx > 0 {
                    saw_rebound_up = true;
                }
                prev_z = bomb.z_subpx;
            }
        }
        assert!(saw_rebound_up, "{game}: thrown bomb must bounce upward off the ground (`07:6220`)");
        assert!(bounce_sfx_count >= 2, "{game}: thrown bomb must emit SFX 0x52 on bounces");
        let settled_bomb = sim
            .entities()
            .iter()
            .find(|e| e.alive && e.rom_id == oracle_sim::entity::ITEM_ENT_BOMB)
            .expect("bomb should still be ticking before fuse ends");
        assert_eq!(settled_bomb.z_subpx, 0, "{game}: bomb must settle at z=0 after bouncing");
        assert_eq!(settled_bomb.vel_x, 0, "{game}: bomb must stop horizontally after settling");
    }
}
