//! Differential Verification Harness comparing `oracle-sim` (`WorldSim` in `ParityMode`)
//! tick-by-tick against ground-truth PyBoy GBC WRAM/OAM traces (`dumps/traces/*.json`) for
//! both Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`).
//!
//! When PyBoy traces are absent (e.g. fresh clone without `dumps/traces/`), trace-diff tests
//! skip cleanly unless `ORACLE_REQUIRE_TRACES=1` is set in the environment.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use oracle_rom::sprites::Facing;
use oracle_rom::world_data::{
    load_room_layout, load_room_tileset_id, load_tileset, LoadedTileset, RoomLayout,
};
use oracle_rom::{GameId, OracleRom, RomSet};
use oracle_sim::entity::{ITEM_ENT_BOMB, ITEM_ENT_EXPLOSION};
use oracle_sim::{
    CollisionWorld, EntityKind, EquipmentItem, LinkState, OracleRng, ParityMode, PlayerInput,
    RomSimProvider, TileWorld, WorldPos, WorldSim,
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

fn trace_dir() -> PathBuf {
    std::env::var_os("ORACLE_TRACE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("dumps").join("traces"))
}

fn require_traces() -> bool {
    std::env::var("ORACLE_REQUIRE_TRACES").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn load_rom(game: GameId) -> OracleRom {
    let roms = RomSet::discover(workspace_root())
        .expect("both Oracle of Seasons (AZ7E) and Oracle of Ages (AZ8E) ROMs must be present");
    roms.get(game).expect("requested ROM present").clone()
}

fn region_for(game: GameId, group: u8) -> WorldRegion {
    match (game, group) {
        (GameId::Seasons, 0) => WorldRegion::Holodrum(Season::Spring),
        (GameId::Seasons, 1) => WorldRegion::Subrosia,
        (GameId::Ages, 0) => WorldRegion::LabrynnaPresent,
        (GameId::Ages, 1) => WorldRegion::LabrynnaPast,
        _ => WorldRegion::Indoors { game, group },
    }
}

/// Real-ROM single-room `TileWorld` matching a single GBC screen (`160x128` or `240x176`).
struct SingleRoomRomWorld {
    room: RoomCoord,
    origin_x: i32,
    origin_y: i32,
    tileset: LoadedTileset,
    layout: RoomLayout,
}

impl SingleRoomRomWorld {
    fn load(rom: &OracleRom, group: u8, room_id: u8) -> Self {
        let ts_id = load_room_tileset_id(rom, group, room_id).expect("tileset id");
        let tileset = load_tileset(rom, ts_id, 0).expect("tileset");
        let layout = load_room_layout(rom, tileset.header.layout_group, room_id).expect("layout");
        let room = RoomCoord::from_room_index(room_id);
        let rw = i32::from(layout.width as u16 * 16);
        let rh = i32::from(layout.height as u16 * 16);
        Self {
            room,
            origin_x: i32::from(room.col) * rw,
            origin_y: i32::from(room.row) * rh,
            tileset,
            layout,
        }
    }
}

impl CollisionWorld for SingleRoomRomWorld {
    fn collision_at_world_px(&self, wx: i32, wy: i32) -> u8 {
        let lx = wx - self.origin_x;
        let ly = wy - self.origin_y;
        if lx < 0 || ly < 0 {
            return 0x0F;
        }
        let col = (lx / 16) as usize;
        let row = (ly / 16) as usize;
        if col >= self.layout.width || row >= self.layout.height {
            return 0x0F;
        }
        let tid = self.layout.get(col, row);
        self.tileset.metatiles[usize::from(tid)].collision
    }
}

impl TileWorld for SingleRoomRomWorld {
    fn tile_at_world_px(&self, wx: i32, wy: i32) -> Option<(RoomCoord, u8, u8, u8)> {
        let lx = wx - self.origin_x;
        let ly = wy - self.origin_y;
        if lx < 0 || ly < 0 {
            return None;
        }
        let col = (lx / 16) as usize;
        let row = (ly / 16) as usize;
        if col >= self.layout.width || row >= self.layout.height {
            return None;
        }
        let tid = self.layout.get(col, row);
        Some((self.room, col as u8, row as u8, tid))
    }

    fn collision_group(&self) -> u8 {
        self.tileset.header.collision_type
    }
}

// ============================================================================
// Minimal zero-dependency JSON parser for PyBoy differential trace files
// ============================================================================

#[derive(Debug, Clone)]
#[allow(dead_code)]
enum JsonVal {
    Null,
    Bool(bool),
    Num(i64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(HashMap<String, JsonVal>),
}

impl JsonVal {
    fn as_obj(&self) -> Option<&HashMap<String, JsonVal>> {
        match self {
            Self::Obj(m) => Some(m),
            _ => None,
        }
    }
    fn as_arr(&self) -> Option<&[JsonVal]> {
        match self {
            Self::Arr(a) => Some(a),
            _ => None,
        }
    }
    fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Num(n) => Some(*n),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }
    fn field(&self, k: &str) -> Option<&JsonVal> {
        self.as_obj()?.get(k)
    }
    fn field_i64(&self, k: &str) -> i64 {
        self.field(k).and_then(JsonVal::as_i64).unwrap_or(0)
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn parse(src: &'a str) -> Result<JsonVal, String> {
        let mut p = Self {
            bytes: src.as_bytes(),
            pos: 0,
        };
        p.parse_val()
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn expect(&mut self, ch: u8) -> Result<(), String> {
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&ch) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at {}", ch as char, self.pos))
        }
    }

    fn parse_val(&mut self) -> Result<JsonVal, String> {
        match self.peek().ok_or("unexpected EOF")? {
            b'{' => self.parse_obj(),
            b'[' => self.parse_arr(),
            b'"' => Ok(JsonVal::Str(self.parse_str()?)),
            b't' => {
                self.pos += 4;
                Ok(JsonVal::Bool(true))
            }
            b'f' => {
                self.pos += 5;
                Ok(JsonVal::Bool(false))
            }
            b'n' => {
                self.pos += 4;
                Ok(JsonVal::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_num(),
            other => Err(format!("unexpected byte {} at {}", other as char, self.pos)),
        }
    }

    fn parse_str(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' {
                let esc = self.bytes.get(self.pos).copied().ok_or("EOF in escape")?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    _ => out.push(esc as char),
                }
            } else {
                out.push(b as char);
            }
        }
        Err("unterminated string".into())
    }

    fn parse_num(&mut self) -> Result<JsonVal, String> {
        let start = self.pos;
        if self.bytes[self.pos] == b'-' {
            self.pos += 1;
        }
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|e| e.to_string())?;
        // Handle integer or truncate float if any
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        let n: i64 = s.parse().map_err(|e: std::num::ParseIntError| e.to_string())?;
        Ok(JsonVal::Num(n))
    }

    fn parse_arr(&mut self) -> Result<JsonVal, String> {
        self.expect(b'[')?;
        let mut arr = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonVal::Arr(arr));
        }
        loop {
            arr.push(self.parse_val()?);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonVal::Arr(arr));
                }
                _ => return Err(format!("expected ',' or ']' at {}", self.pos)),
            }
        }
    }

    fn parse_obj(&mut self) -> Result<JsonVal, String> {
        self.expect(b'{')?;
        let mut map = HashMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonVal::Obj(map));
        }
        loop {
            let k = self.parse_str()?;
            self.expect(b':')?;
            let v = self.parse_val()?;
            map.insert(k, v);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonVal::Obj(map));
                }
                _ => return Err(format!("expected ',' or '}}' at {}", self.pos)),
            }
        }
    }
}

fn load_trace_if_present(name: &str) -> Option<JsonVal> {
    let path = trace_dir().join(name);
    if !Path::new(&path).exists() {
        if require_traces() {
            panic!("ORACLE_REQUIRE_TRACES=1 but missing trace file {}", path.display());
        }
        eprintln!(
            "[diff_oracle] skipping {name} (not found at {}; run `python tools/gbc_oracle.py --generate-standard-traces`)",
            path.display()
        );
        return None;
    }
    let raw = std::fs::read_to_string(&path).expect("read trace JSON");
    Some(JsonParser::parse(&raw).expect("parse trace JSON"))
}

fn buttons_to_input(arr: &[JsonVal]) -> PlayerInput {
    let mut inp = PlayerInput::default();
    for v in arr {
        match v.as_str().unwrap_or("") {
            "up" => inp.up = true,
            "down" => inp.down = true,
            "left" => inp.left = true,
            "right" => inp.right = true,
            "a" => inp.action_a = true,
            "b" => inp.action_b = true,
            _ => {}
        }
    }
    inp
}

// ============================================================================
// Always-on unit & invariant parity tests (no PyBoy trace files required)
// ============================================================================

#[test]
fn bank00_rng_and_parity_invariants_always_run() {
    // 1. Exact Bank 00 SM83 RNG sequence from boot default ($37, $0D)
    let mut rng = OracleRng::boot_default();
    assert_eq!(rng.next_byte(), 0x5E);
    assert_eq!(rng.next_byte(), 0xD4);
    assert_eq!(rng.next_byte(), 0x38);

    // 2. ParityMode restricts streaming to single GBC room
    let room = RoomCoord::new(7, 9);
    let sim = WorldSim::new_parity(ParityMode::gbc_overworld(room));
    assert_eq!(sim.parity_mode, Some(ParityMode::gbc_overworld(room)));
    assert_eq!(sim.rng_state(), OracleRng::boot_default());

    // 3. Roc's Feather 30-frame arc peaks at 15.0 px (3840 subpx)
    let rom = load_rom(GameId::Seasons);
    let data = RomSimProvider::new(&rom);
    let world = SingleRoomRomWorld::load(&rom, 0, 0x97);
    let region = region_for(GameId::Seasons, 0);
    let mut sim_f = WorldSim::new_parity(ParityMode::gbc_overworld(RoomCoord::from_room_index(0x97)));
    let mut link = LinkState::spawn_at(WorldPos::from_pixels(world.origin_x + 96, world.origin_y + 96));
    link.inventory.grant_item(EquipmentItem::RocsFeather, GameId::Seasons);
    link.inventory.assign_slot_b(EquipmentItem::RocsFeather);

    let mut heights = Vec::new();
    for t in 0..34 {
        sim_f.step_with_world(
            &mut link,
            PlayerInput {
                action_b: t == 0,
                ..Default::default()
            },
            region,
            &world,
            &data,
        );
        heights.push(link.z_subpx);
    }
    assert_eq!(*heights.iter().max().unwrap(), 3840);
    assert_eq!(heights[30], 480);
    assert_eq!(heights[31], 0);
}

// ============================================================================
// Differential PyBoy GBC Trace Tests (Seasons AZ7E & Ages AZ8E)
// ============================================================================

#[test]
fn diff_link_walk_collision_corner_nudge_both_roms() {
    for (game, file) in [
        (GameId::Seasons, "seasons_walk_nudge.json"),
        (GameId::Ages, "ages_walk_nudge.json"),
    ] {
        let Some(trace) = load_trace_if_present(file) else {
            continue;
        };
        let rom = load_rom(game);
        let data = RomSimProvider::new(&rom);
        let meta = trace.field("meta").unwrap();
        let group = meta.field_i64("group") as u8;
        let room_id = meta.field_i64("room") as u8;
        let init_link = meta.field("initial_link").unwrap();
        let start_x = init_link.field_i64("x") as i32;
        let start_y = init_link.field_i64("y") as i32;

        let world = SingleRoomRomWorld::load(&rom, group, room_id);
        let region = region_for(game, group);
        let mut sim = WorldSim::new_parity(ParityMode::gbc_overworld(RoomCoord::from_room_index(room_id)));
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(
            world.origin_x + start_x,
            world.origin_y + start_y,
        ));
        link.facing = Facing::Left;
        link.warp_cooldown = 0;

        let frames = trace.field("frames").unwrap().as_arr().unwrap();
        // GBC processes joypad 1 frame after PyBoy presses it (first movement frame is f=1).
        let first_move_idx = frames
            .iter()
            .position(|f| {
                let l = f.field("link").unwrap();
                l.field_i64("x") != i64::from(start_x) || l.field_i64("y") != i64::from(start_y)
            })
            .expect("expected movement in walk_nudge trace");

        let mut saw_nudge_y = false;
        let mut saw_nudge_x = false;
        let mut saw_wall_stop = false;
        let mut saw_left = false;
        let mut saw_right = false;
        let mut saw_up = false;
        let mut saw_down = false;
        let mut saw_diag = false;
        let mut prev_pos = (start_x, start_y);

        for idx in first_move_idx..frames.len() {
            let f = &frames[idx];
            // GBC executes joypad inputs on the following frame (1-frame input lag).
            let inp_arr = frames[idx - 1].field("inputs").unwrap().as_arr().unwrap();
            let inputs = buttons_to_input(inp_arr);
            sim.step_with_world(&mut link, inputs, region, &world, &data);

            let gl = f.field("link").unwrap();
            let gx = gl.field_i64("x") as i32;
            let gy = gl.field_i64("y") as i32;
            let gwalls = gl.field_i64("adjacent_walls") as u8;
            let sx = link.pos.pixel_x() - world.origin_x;
            let sy = link.pos.pixel_y() - world.origin_y;
            let frame_idx = f.field_i64("frame");

            assert_eq!(
                (sx, sy),
                (gx, gy),
                "{game} walk_nudge frame {frame_idx}: sim ({sx},{sy}) != GBC ({gx},{gy}) (sim_walls=0x{:02X}, gbc_walls=0x{:02X})",
                link.adjacent_walls,
                gwalls
            );
            assert_eq!(
                link.adjacent_walls, gwalls,
                "{game} walk_nudge frame {frame_idx}: adjacent_walls mismatch"
            );
            let trng = f.field("rng").unwrap().as_arr().unwrap();
            assert_eq!(
                (sim.rng_state().lo, sim.rng_state().hi),
                (trng[0].as_i64().unwrap() as u8, trng[1].as_i64().unwrap() as u8),
                "{game} walk_nudge frame {frame_idx}: unexpected RNG drift"
            );

            let dx = sx - prev_pos.0;
            let dy = sy - prev_pos.1;
            if dx < 0 { saw_left = true; }
            if dx > 0 { saw_right = true; }
            if dy < 0 { saw_up = true; }
            if dy > 0 { saw_down = true; }
            if dx != 0 && dy != 0 { saw_diag = true; }
            if inputs.left && !inputs.up && !inputs.down && dy != 0 {
                saw_nudge_y = true;
            }
            if inputs.up && !inputs.left && !inputs.right && dx != 0 {
                saw_nudge_x = true;
            }
            if link.pushing {
                saw_wall_stop = true;
            }
            prev_pos = (sx, sy);
        }
        assert!(saw_left && saw_right && saw_up && saw_down, "{game}: must test all 4 cardinal moves");
        assert!(saw_diag, "{game}: must test diagonal movement");
        assert!(saw_nudge_y, "{game}: must observe Bank 05 corner-nudge along Y");
        assert!(saw_nudge_x, "{game}: must observe Bank 05 corner-nudge along X");
        assert!(saw_wall_stop, "{game}: must observe solid wall stop");
    }
}

#[test]
fn diff_rocs_feather_jump_arc_both_roms() {
    for (game, file) in [
        (GameId::Seasons, "seasons_rocs_feather.json"),
        (GameId::Ages, "ages_rocs_feather.json"),
    ] {
        let Some(trace) = load_trace_if_present(file) else {
            continue;
        };
        let rom = load_rom(game);
        let data = RomSimProvider::new(&rom);
        let meta = trace.field("meta").unwrap();
        let group = meta.field_i64("group") as u8;
        let room_id = meta.field_i64("room") as u8;
        let init_link = meta.field("initial_link").unwrap();
        let start_x = init_link.field_i64("x") as i32;
        let start_y = init_link.field_i64("y") as i32;

        let world = SingleRoomRomWorld::load(&rom, group, room_id);
        let region = region_for(game, group);
        let mut sim = WorldSim::new_parity(ParityMode::gbc_overworld(RoomCoord::from_room_index(room_id)));
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(
            world.origin_x + start_x,
            world.origin_y + start_y,
        ));
        link.warp_cooldown = 0;
        link.inventory.grant_item(EquipmentItem::RocsFeather, game);
        link.inventory.assign_slot_b(EquipmentItem::RocsFeather);

        let frames = trace.field("frames").unwrap().as_arr().unwrap();
        let gbc_air: Vec<i32> = frames
            .iter()
            .filter_map(|f| {
                let z = f.field("link")?.field_i64("z") as i32;
                if z < 0 { Some(-z) } else { None }
            })
            .collect();
        assert_eq!(gbc_air.len(), 30, "{game}: GBC Roc's Feather arc must be 30 airborne frames");

        let mut sim_air = Vec::new();
        for t in 0..35 {
            sim.step_with_world(
                &mut link,
                PlayerInput {
                    action_b: t == 0,
                    ..Default::default()
                },
                region,
                &world,
                &data,
            );
            if link.z_subpx > 0 {
                // GBC `z_int = (z_signed_subpx >> 8)` is floor(z_signed); for negative z, `-(z_signed >> 8)` == ceil(|z|)!
                let ceil_px = (link.z_subpx + 255) >> 8;
                sim_air.push(ceil_px);
            }
        }
        assert_eq!(sim_air, gbc_air, "{game}: Roc's Feather tick-by-tick Z arc must match GBC 1:1");
        let last_rng = frames.last().unwrap().field("rng").unwrap().as_arr().unwrap();
        assert_eq!(
            (sim.rng_state().lo, sim.rng_state().hi),
            (last_rng[0].as_i64().unwrap() as u8, last_rng[1].as_i64().unwrap() as u8),
            "{game}: Roc's Feather must have zero spurious RNG drift"
        );
    }
}

#[test]
fn diff_bomb_throw_bounce_and_explosion_oam_both_roms() {
    for (game, file) in [
        (GameId::Seasons, "seasons_bomb_throw.json"),
        (GameId::Ages, "ages_bomb_throw.json"),
    ] {
        let Some(trace) = load_trace_if_present(file) else {
            continue;
        };
        let rom = load_rom(game);
        let data = RomSimProvider::new(&rom);
        let meta = trace.field("meta").unwrap();
        let group = meta.field_i64("group") as u8;
        let room_id = meta.field_i64("room") as u8;
        let init_link = meta.field("initial_link").unwrap();
        let start_x = init_link.field_i64("x") as i32;
        let start_y = init_link.field_i64("y") as i32;

        let world = SingleRoomRomWorld::load(&rom, group, room_id);
        let region = region_for(game, group);
        let mut sim = WorldSim::new_parity(ParityMode::gbc_overworld(RoomCoord::from_room_index(room_id)));
        let mut link = LinkState::spawn_at(WorldPos::from_pixels(
            world.origin_x + start_x,
            world.origin_y + start_y,
        ));
        link.facing = Facing::Right;
        link.warp_cooldown = 0;
        link.inventory.grant_item(EquipmentItem::Bombs, game);
        link.inventory.bombs = 10;
        link.inventory.assign_slot_b(EquipmentItem::Bombs);

        let frames = trace.field("frames").unwrap().as_arr().unwrap();
        let mut gbc_air_frames: Vec<(usize, i32, i32, i32, i32)> = Vec::new();
        let mut gbc_land_frame: Option<usize> = None;
        let mut gbc_explode_frame: Option<usize> = None;
        let mut gbc_explosion_tile_flags: Option<(u8, u8)> = None;
        for (i, f) in frames.iter().enumerate() {
            for obj in f.field("objects").unwrap().as_arr().unwrap() {
                if obj.field("addr").and_then(JsonVal::as_str) == Some("0xD700") {
                    let st = obj.field_i64("state");
                    let st2 = obj.field_i64("state2");
                    let x = obj.field_i64("x") as i32;
                    let y = obj.field_i64("y") as i32;
                    let z = obj.field_i64("z") as i32;
                    let sz = obj.field_i64("speed_z") as i32;
                    if st == 2 && st2 == 3 {
                        gbc_air_frames.push((i, x, y, -z, sz));
                    } else if st == 1 && gbc_land_frame.is_none() {
                        gbc_land_frame = Some(i);
                    } else if st == 255 && gbc_explode_frame.is_none() {
                        gbc_explode_frame = Some(i);
                        gbc_explosion_tile_flags = Some((
                            obj.field_i64("oam_tile_base") as u8,
                            obj.field_i64("oam_flags") as u8,
                        ));
                    }
                }
            }
        }
        assert!(gbc_air_frames.len() >= 30, "{game}: expected thrown bomb bounce arc in trace");
        let gbc_land_frame = gbc_land_frame.expect("expected bomb landing frame in trace");
        let gbc_explode_frame = gbc_explode_frame.expect("expected bomb detonation frame in trace");
        assert_eq!(
            gbc_explosion_tile_flags,
            Some((0x0C, 0x0A)),
            "{game}: GBC bomb explosion must use oam_tile_base=0x0C, oam_flags=0x0A"
        );

        // Drive `WorldSim` with the EXACT same button schedule from `trace["frames"]`
        // (1-frame GBC joypad delay: trace frame `i` processes `trace["frames"][i - 1]["inputs"]`).
        let mut sim_air_frames: Vec<(usize, i32, i32, i32, i32)> = Vec::new();
        let mut sim_land_frame: Option<usize> = None;
        let mut sim_explode_frame: Option<usize> = None;
        let mut sim_explosion_oam: Option<(u8, u8)> = None;

        for i in 1..frames.len() {
            let inp_arr = frames[i - 1].field("inputs").unwrap().as_arr().unwrap();
            let inputs = buttons_to_input(inp_arr);
            sim.step_with_world(&mut link, inputs, region, &world, &data);

            if sim_explode_frame.is_none() {
                let trng = frames[i].field("rng").unwrap().as_arr().unwrap();
                assert_eq!(
                    (sim.rng_state().lo, sim.rng_state().hi),
                    (trng[0].as_i64().unwrap() as u8, trng[1].as_i64().unwrap() as u8),
                    "{game} bomb_throw frame {i}: unexpected RNG drift"
                );
            }

            if let Some(bomb) = sim
                .entities()
                .iter()
                .find(|e| e.alive && e.kind == EntityKind::Projectile && e.rom_id == ITEM_ENT_BOMB)
            {
                let bx = bomb.pos.pixel_x() - world.origin_x;
                let by = bomb.pos.pixel_y() - world.origin_y;
                let bz_ceil = (bomb.z_subpx + 255) >> 8;
                if bomb.state == 2 && bomb.state2 == 3 {
                    sim_air_frames.push((i, bx, by, bz_ceil, -bomb.vel_z));
                } else if bomb.state == 1 && sim_land_frame.is_none() {
                    sim_land_frame = Some(i);
                }
            }
            if let Some(exp) = sim
                .entities()
                .iter()
                .find(|e| e.alive && e.kind == EntityKind::Projectile && e.rom_id == ITEM_ENT_EXPLOSION)
            {
                if sim_explode_frame.is_none() {
                    sim_explode_frame = Some(i);
                    sim_explosion_oam = Some((exp.oam_tile_base, exp.oam_flags));
                }
            }
        }

        assert_eq!(
            sim_air_frames, gbc_air_frames,
            "{game}: thrown bomb tick-by-tick (frame, x, y, z, vel_z) must match GBC 1:1"
        );
        assert_eq!(
            sim_land_frame,
            Some(gbc_land_frame),
            "{game}: thrown bomb landing frame must match GBC 1:1"
        );
        assert_eq!(
            sim_explode_frame,
            Some(gbc_explode_frame),
            "{game}: bomb detonation frame must match GBC 1:1"
        );
        assert_eq!(
            sim_explosion_oam,
            gbc_explosion_tile_flags,
            "{game}: sim explosion OAM (tile_base, flags) must match GBC"
        );
    }
}

#[test]
fn diff_bank00_rng_live_trace_both_roms() {
    for (game, file) in [
        (GameId::Seasons, "seasons_rng_shovel.json"),
        (GameId::Ages, "ages_rng_shovel.json"),
    ] {
        let Some(trace) = load_trace_if_present(file) else {
            continue;
        };
        let meta = trace.field("meta").unwrap();
        let init_rng = meta.field("initial_rng").unwrap().as_arr().unwrap();
        let mut sim = WorldSim::new_parity(ParityMode::gbc_overworld(RoomCoord::from_room_index(
            meta.field_i64("room") as u8,
        )));
        let mut rng = OracleRng::from_hram(
            init_rng[0].as_i64().unwrap() as u8,
            init_rng[1].as_i64().unwrap() as u8,
        );
        sim.set_rng(rng);

        let frames = trace.field("frames").unwrap().as_arr().unwrap();
        let mut prev = (rng.lo, rng.hi);
        let mut transitions = 0usize;

        for f in frames {
            let trng = f.field("rng").unwrap().as_arr().unwrap();
            let cur = (
                trng[0].as_i64().unwrap() as u8,
                trng[1].as_i64().unwrap() as u8,
            );
            if cur != prev {
                transitions += 1;
                let mut matched = false;
                for _ in 0..8 {
                    let _ = rng.next_byte();
                    if (rng.lo, rng.hi) == cur {
                        matched = true;
                        break;
                    }
                }
                assert!(
                    matched,
                    "{game} frame {}: live GBC RNG {:?} -> {:?} did not match Bank 00 OracleRng",
                    f.field_i64("frame"),
                    prev,
                    cur
                );
                sim.set_rng(rng);
                assert_eq!((sim.rng_state().lo, sim.rng_state().hi), cur);
                prev = cur;
            }
        }
        assert!(
            transitions >= 3,
            "{game}: expected >= 3 live RNG transitions in {file}, got {transitions}"
        );
    }
}
