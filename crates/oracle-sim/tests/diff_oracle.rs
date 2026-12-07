//! Generic Data-Driven Differential Verification Harness comparing `oracle-sim` (`WorldSim`
//! in `ParityMode`) tick-by-tick against ground-truth PyBoy GBC WRAM/OAM traces
//! (`dumps/traces/*.json`) generated from declarative `tests/scenarios/*.json` specs for both
//! Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`).
//!
//! When PyBoy traces are absent (e.g. fresh clone without `dumps/traces/`), trace-diff tests
//! skip cleanly unless `ORACLE_REQUIRE_TRACES=1` is set in the environment.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use oracle_rom::world_data::{
    load_room_layout, load_room_tileset_id, load_tileset, LoadedTileset, RoomLayout,
};
use oracle_rom::{GameId, OracleRom, RomSet};
use oracle_sim::entity::{ITEM_ENT_BOMB, ITEM_ENT_EXPLOSION};
use oracle_sim::{
    CollisionWorld, EntityKind, EquipmentItem, LinkState, OracleRng, ParityMode, PlayerInput,
    RomSimProvider, TileWorld, WorldPos, WorldSim, WramLinkSnapshot, WramObjectSnapshot,
    WramSnapshot,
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

fn scenarios_dir() -> PathBuf {
    workspace_root().join("tests").join("scenarios")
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
// Minimal zero-dependency JSON parser for PyBoy differential trace & scenario files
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
    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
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
    fn field_bool(&self, k: &str) -> bool {
        self.field(k).and_then(JsonVal::as_bool).unwrap_or(false)
    }
    fn field_str(&self, k: &str) -> Option<&str> {
        self.field(k).and_then(JsonVal::as_str)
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
            "[diff_oracle] skipping {name} (not found at {}; run `.venv\\Scripts\\python.exe tools\\gbc_oracle.py --run-scenarios tests\\scenarios`)",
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

fn parse_hex_u16(s: &str) -> u16 {
    u16::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16).unwrap_or(0)
}

fn build_wram_snapshot(game: GameId, trace: &JsonVal, world: &SingleRoomRomWorld) -> WramSnapshot {
    let meta = trace.field("meta").expect("trace meta");
    let snap = meta
        .field("initial_snapshot")
        .expect("trace meta.initial_snapshot required (regenerate traces via gbc_oracle.py)");
    let rng_arr = snap.field("rng").unwrap().as_arr().unwrap();
    let l = snap.field("link").unwrap();

    let link = WramLinkSnapshot {
        x: l.field_i64("x") as u8,
        x_sub: l.field_i64("x_sub") as u8,
        y: l.field_i64("y") as u8,
        y_sub: l.field_i64("y_sub") as u8,
        z: l.field_i64("z") as i8,
        z_sub: l.field_i64("z_sub") as u8,
        speed_z: l.field_i64("speed_z") as i16,
        facing: l.field_i64("direction") as u8,
        angle: l.field_i64("angle") as u8,
        adjacent_walls: l.field_i64("adjacent_walls") as u8,
        in_air: l.field_i64("in_air") as u8,
        health: l.field("health").and_then(JsonVal::as_i64).unwrap_or(12) as u8,
        max_health: l.field("max_health").and_then(JsonVal::as_i64).unwrap_or(12) as u8,
        invincibility: l.field_i64("invincibility") as u8,
        knockback: l.field_i64("knockback") as u8,
        inv_a: snap.field_i64("inv_a") as u8,
        inv_b: snap.field_i64("inv_b") as u8,
        num_bombs: snap.field_i64("num_bombs") as u8,
    };

    let mut objects = Vec::new();
    for obj in snap.field("objects").unwrap().as_arr().unwrap() {
        let kind = match obj.field_str("kind").unwrap_or("") {
            "enemy" => EntityKind::Enemy,
            "part" => EntityKind::Part,
            "interaction" => EntityKind::Interaction,
            "item" => EntityKind::Pickup,
            _ => continue,
        };
        let mut vars = [0u8; 16];
        if let Some(arr) = obj.field("vars_30_3f").and_then(JsonVal::as_arr) {
            for (i, v) in arr.iter().take(16).enumerate() {
                vars[i] = v.as_i64().unwrap_or(0) as u8;
            }
        }
        objects.push(WramObjectSnapshot {
            kind,
            wram_addr: parse_hex_u16(obj.field_str("addr").unwrap_or("0")),
            rom_id: obj.field_i64("id") as u8,
            subid: obj.field_i64("subid") as u8,
            var03: obj.field_i64("var03") as u8,
            state: obj.field_i64("state") as u8,
            state2: obj.field_i64("state2") as u8,
            counter1: obj.field_i64("counter1") as u8,
            counter2: obj.field_i64("counter2") as u8,
            direction: obj.field_i64("direction") as u8,
            angle: obj.field_i64("angle") as u8,
            x: obj.field_i64("x") as u8,
            x_sub: obj.field_i64("x_sub") as u8,
            y: obj.field_i64("y") as u8,
            y_sub: obj.field_i64("y_sub") as u8,
            z: obj.field_i64("z") as i8,
            z_sub: obj.field_i64("z_sub") as u8,
            speed: obj.field_i64("speed") as u8,
            speed_z: obj.field_i64("speed_z") as i16,
            oam_flags: obj.field_i64("oam_flags") as u8,
            oam_tile_base: obj.field_i64("oam_tile_base") as u8,
            invincibility: obj.field_i64("invincibility") as u8,
            knockback: obj.field_i64("knockback") as u8,
            vars_30_3f: vars,
        });
    }

    WramSnapshot {
        game,
        group: snap.field_i64("group") as u8,
        room_id: snap.field_i64("room") as u8,
        room_width_px: i32::from(world.layout.width as u16 * 16),
        room_height_px: i32::from(world.layout.height as u16 * 16),
        frame_counter: snap.field_i64("frame_counter") as u8,
        rng_lo: rng_arr[0].as_i64().unwrap() as u8,
        rng_hi: rng_arr[1].as_i64().unwrap() as u8,
        link,
        objects,
    }
}

struct ScenarioDiffChecks<'a> {
    check_link_pos: bool,
    check_adjacent_walls: bool,
    check_link_z: bool,
    check_bomb_lifecycle: bool,
    require_walk_coverage: bool,
    expect_airborne_frames: Option<i64>,
    min_rng_transitions: usize,
    check_enemies: &'a [u8],
    check_parts: &'a [u8],
    require_part_seen: &'a [u8],
}

fn validate_scenario_covers(
    scen_name: &str,
    covers: &[&str],
    checks: &ScenarioDiffChecks<'_>,
) -> Result<(), String> {
    for &cov in covers {
        if let Some(hex) = cov.strip_prefix("enemies.0x") {
            let eid = u8::from_str_radix(hex, 16)
                .map_err(|_| format!("{scen_name}: invalid enemy cover {cov:?}"))?;
            if !checks.check_enemies.contains(&eid) {
                return Err(format!(
                    "{scen_name}: covers {cov} requires {eid} in diff.check_enemies"
                ));
            }
        } else if let Some(hex) = cov.strip_prefix("parts.0x") {
            let pid = u8::from_str_radix(hex, 16)
                .map_err(|_| format!("{scen_name}: invalid part cover {cov:?}"))?;
            if !checks.check_parts.contains(&pid) || !checks.require_part_seen.contains(&pid) {
                return Err(format!(
                    "{scen_name}: covers {cov} requires {pid} in diff.check_parts and diff.require_part_seen"
                ));
            }
        } else if cov == "items.0x03" || cov == "mechanics.bomb_throw_bounce_explosion" {
            if !checks.check_bomb_lifecycle {
                return Err(format!(
                    "{scen_name}: covers {cov} requires diff.check_bomb_lifecycle=true"
                ));
            }
        } else if cov == "items.0x17" || cov == "mechanics.rocs_feather_jump" {
            if !checks.check_link_z || checks.expect_airborne_frames.is_none() {
                return Err(format!(
                    "{scen_name}: covers {cov} requires diff.check_link_z=true and diff.expect_airborne_frames"
                ));
            }
        } else if cov == "mechanics.bank00_rng" {
            if checks.min_rng_transitions < 3 {
                return Err(format!(
                    "{scen_name}: covers {cov} requires diff.min_rng_transitions >= 3"
                ));
            }
        } else if cov == "mechanics.link_walk_collision_corner_nudge" {
            if !checks.check_link_pos
                || !checks.check_adjacent_walls
                || !checks.require_walk_coverage
            {
                return Err(format!(
                    "{scen_name}: covers {cov} requires check_link_pos, check_adjacent_walls, and require_walk_coverage"
                ));
            }
        } else {
            return Err(format!(
                "{scen_name}: cover {cov:?} has no category-specific verifier rule in diff_oracle.rs (fail-closed)"
            ));
        }
    }
    Ok(())
}

fn run_declarative_scenario(spec_path: &Path) {
    let raw = std::fs::read_to_string(spec_path).expect("read scenario JSON");
    let spec = JsonParser::parse(&raw).expect("parse scenario JSON");
    let scen_name = spec
        .field_str("name")
        .unwrap_or_else(|| spec_path.file_stem().unwrap().to_str().unwrap());

    let covers = spec
        .field("covers")
        .and_then(JsonVal::as_arr)
        .expect("scenario must declare non-empty covers");
    assert!(!covers.is_empty(), "{scen_name}: covers must not be empty");
    assert!(
        spec.field("seasons").is_some() && spec.field("ages").is_some(),
        "{scen_name}: scenario must define both seasons and ages"
    );

    let diff = spec.field("diff").expect("scenario must declare diff config");
    let allowlist = diff
        .field("unmapped_allowlist")
        .and_then(JsonVal::as_arr)
        .unwrap_or_else(|| panic!("{scen_name}: diff.unmapped_allowlist must be present"));
    let mut allow: HashSet<&str> = HashSet::new();
    for entry in allowlist {
        let name = entry.as_str().unwrap_or("");
        assert!(
            matches!(
                name,
                "anim_counter"
                    | "anim_param"
                    | "invincibility"
                    | "knockback"
                    | "oam_flags"
                    | "oam_tile_base"
                    | "var03"
                    | "state2"
                    | "counter2"
                    | "vars_30_3f_other"
                    | "link_health"
                    | "link_state"
                    | "link_invincibility"
                    | "link_knockback"
            ),
            "{scen_name}: unknown unmapped_allowlist field {name:?}"
        );
        allow.insert(name);
    }

    let check_link_pos = diff.field_bool("check_link_pos");
    let check_adjacent_walls = diff.field_bool("check_adjacent_walls");
    let check_link_z = diff.field_bool("check_link_z");
    let check_bomb_lifecycle = diff.field_bool("check_bomb_lifecycle");
    let require_walk_coverage = diff.field_bool("require_walk_coverage");
    let expect_airborne_frames = diff.field("expect_airborne_frames").and_then(JsonVal::as_i64);
    let min_rng_transitions = diff.field_i64("min_rng_transitions") as usize;
    let check_rng_mode = diff.field_str("check_rng").unwrap_or("exact");

    let check_enemies: Vec<u8> = diff
        .field("check_enemies")
        .and_then(JsonVal::as_arr)
        .map(|a| a.iter().filter_map(JsonVal::as_i64).map(|v| v as u8).collect())
        .unwrap_or_default();
    let check_parts: Vec<u8> = diff
        .field("check_parts")
        .and_then(JsonVal::as_arr)
        .map(|a| a.iter().filter_map(JsonVal::as_i64).map(|v| v as u8).collect())
        .unwrap_or_default();
    let require_part_seen: Vec<u8> = diff
        .field("require_part_seen")
        .and_then(JsonVal::as_arr)
        .map(|a| a.iter().filter_map(JsonVal::as_i64).map(|v| v as u8).collect())
        .unwrap_or_default();

    // Enforce strict fail-closed coupling between `covers` declarations and active `diff` checks.
    let cover_strs: Vec<&str> = covers.iter().filter_map(JsonVal::as_str).collect();
    assert_eq!(
        cover_strs.len(),
        covers.len(),
        "{scen_name}: every entry in covers must be a string"
    );
    let checks = ScenarioDiffChecks {
        check_link_pos,
        check_adjacent_walls,
        check_link_z,
        check_bomb_lifecycle,
        require_walk_coverage,
        expect_airborne_frames,
        min_rng_transitions,
        check_enemies: &check_enemies,
        check_parts: &check_parts,
        require_part_seen: &require_part_seen,
    };
    validate_scenario_covers(scen_name, &cover_strs, &checks)
        .unwrap_or_else(|e| panic!("{e}"));

    for (game, prefix) in [(GameId::Seasons, "seasons"), (GameId::Ages, "ages")] {
        let trace_file = format!("{prefix}_{scen_name}.json");
        let Some(trace) = load_trace_if_present(&trace_file) else {
            continue;
        };
        let rom = load_rom(game);
        let data = RomSimProvider::new(&rom);
        let meta = trace.field("meta").unwrap();
        let group = meta.field_i64("group") as u8;
        let room_id = meta.field_i64("room") as u8;
        let world = SingleRoomRomWorld::load(&rom, group, room_id);
        let region = region_for(game, group);
        let snap = build_wram_snapshot(game, &trace, &world);
        let (mut sim, mut link) = WorldSim::load_from_wram_snapshot(&snap, &data);

        let frames = trace.field("frames").unwrap().as_arr().unwrap();
        assert!(!frames.is_empty(), "{game} {scen_name}: empty frames");

        let mut prev_pos = (i32::from(snap.link.x), i32::from(snap.link.y));
        let (mut saw_left, mut saw_right, mut saw_up, mut saw_down, mut saw_diag) =
            (false, false, false, false, false);
        let (mut saw_nudge_x, mut saw_nudge_y, mut saw_wall_stop) = (false, false, false);

        let mut gbc_air: Vec<i32> = Vec::new();
        let mut sim_air: Vec<i32> = Vec::new();

        let mut gbc_bomb_air: Vec<(usize, i32, i32, i32, i32)> = Vec::new();
        let mut gbc_bomb_land: Option<usize> = None;
        let mut gbc_bomb_explode: Option<usize> = None;
        let mut gbc_exp_oam: Option<(u8, u8)> = None;
        let mut sim_bomb_air: Vec<(usize, i32, i32, i32, i32)> = Vec::new();
        let mut sim_bomb_land: Option<usize> = None;
        let mut sim_bomb_explode: Option<usize> = None;
        let mut sim_exp_oam: Option<(u8, u8)> = None;

        let mut prev_rng = (sim.rng_state().lo, sim.rng_state().hi);
        let mut rng_transitions = 0usize;
        let mut parts_seen: HashSet<u8> = HashSet::new();

        for (idx, f) in frames.iter().enumerate() {
            // GBC executes joypad inputs on the following frame (1-frame input lag).
            let inputs = if idx == 0 {
                PlayerInput::default()
            } else {
                buttons_to_input(frames[idx - 1].field("inputs").unwrap().as_arr().unwrap())
            };
            sim.step_with_world(&mut link, inputs, region, &world, &data);

            let frame_idx = f.field_i64("frame");
            let gl = f.field("link").unwrap();
            let gx = gl.field_i64("x") as i32;
            let gy = gl.field_i64("y") as i32;
            let gz = gl.field_i64("z") as i32;
            let gwalls = gl.field_i64("adjacent_walls") as u8;
            let sx = link.pos.pixel_x() - world.origin_x;
            let sy = link.pos.pixel_y() - world.origin_y;

            if check_link_pos || check_link_z || !check_enemies.is_empty() {
                if !allow.contains("link_health") {
                    if let Some(g_hp) = gl.field("health").and_then(JsonVal::as_i64) {
                        assert_eq!(
                            link.hearts_quarter, g_hp as u8,
                            "{game} {scen_name} frame {frame_idx}: link health mismatch (sim={}, gbc={g_hp})",
                            link.hearts_quarter
                        );
                    }
                }
                if !allow.contains("link_state") {
                    let sim_state = if link.death_timer > 0 { 4u8 } else { 1u8 };
                    let g_state = gl.field_i64("state") as u8;
                    assert_eq!(
                        sim_state, g_state,
                        "{game} {scen_name} frame {frame_idx}: link state mismatch (sim={sim_state}, gbc={g_state})"
                    );
                }
                if !allow.contains("link_invincibility") {
                    let g_inv = gl.field_i64("invincibility") as u8;
                    assert_eq!(
                        link.invuln_timer, g_inv,
                        "{game} {scen_name} frame {frame_idx}: link invincibility mismatch (sim={}, gbc={g_inv})",
                        link.invuln_timer
                    );
                }
                if !allow.contains("link_knockback") {
                    let g_kb = gl.field_i64("knockback") as u8;
                    assert_eq!(
                        link.knockback_timer, g_kb,
                        "{game} {scen_name} frame {frame_idx}: link knockback mismatch (sim={}, gbc={g_kb})",
                        link.knockback_timer
                    );
                }
            }
            if check_link_pos {
                assert_eq!(
                    (sx, sy),
                    (gx, gy),
                    "{game} {scen_name} frame {frame_idx}: link ({sx},{sy}) != GBC ({gx},{gy}) (sim_walls=0x{:02X}, gbc_walls=0x{:02X})",
                    link.adjacent_walls,
                    gwalls
                );
            }
            if check_adjacent_walls {
                assert_eq!(
                    link.adjacent_walls, gwalls,
                    "{game} {scen_name} frame {frame_idx}: adjacent_walls mismatch"
                );
            }
            if check_link_z {
                if gz < 0 {
                    gbc_air.push(-gz);
                }
                if link.z_subpx > 0 {
                    sim_air.push((link.z_subpx + 255) >> 8);
                }
            }

            // RNG check
            let trng = f.field("rng").unwrap().as_arr().unwrap();
            let cur_gbc_rng = (
                trng[0].as_i64().unwrap() as u8,
                trng[1].as_i64().unwrap() as u8,
            );
            if cur_gbc_rng != prev_rng {
                rng_transitions += 1;
            }
            match check_rng_mode {
                "exact" => {
                    assert_eq!(
                        (sim.rng_state().lo, sim.rng_state().hi),
                        cur_gbc_rng,
                        "{game} {scen_name} frame {frame_idx}: RNG drift (sim={:02X?}, gbc={cur_gbc_rng:02X?})",
                        (sim.rng_state().lo, sim.rng_state().hi)
                    );
                }
                "until_explosion" => {
                    if sim_bomb_explode.is_none() {
                        assert_eq!(
                            (sim.rng_state().lo, sim.rng_state().hi),
                            cur_gbc_rng,
                            "{game} {scen_name} frame {frame_idx}: RNG drift before explosion"
                        );
                    }
                }
                "monotonic_steps" => {
                    if cur_gbc_rng != prev_rng {
                        let mut rng = OracleRng::from_hram(prev_rng.0, prev_rng.1);
                        let mut matched = false;
                        for _ in 0..8 {
                            let _ = rng.next_byte();
                            if (rng.lo, rng.hi) == cur_gbc_rng {
                                matched = true;
                                break;
                            }
                        }
                        assert!(
                            matched,
                            "{game} {scen_name} frame {frame_idx}: live GBC RNG {prev_rng:02X?} -> {cur_gbc_rng:02X?} did not match Bank 00 OracleRng"
                        );
                        sim.set_rng(rng);
                    }
                }
                other => panic!("unknown check_rng mode: {other}"),
            }
            prev_rng = cur_gbc_rng;

            // Walk coverage tracking
            if require_walk_coverage && idx > 0 {
                let dx = sx - prev_pos.0;
                let dy = sy - prev_pos.1;
                if dx < 0 { saw_left = true; }
                if dx > 0 { saw_right = true; }
                if dy < 0 { saw_up = true; }
                if dy > 0 { saw_down = true; }
                if dx != 0 && dy != 0 { saw_diag = true; }
                if inputs.left && !inputs.up && !inputs.down && dy != 0 { saw_nudge_y = true; }
                if inputs.up && !inputs.left && !inputs.right && dx != 0 { saw_nudge_x = true; }
                if link.pushing { saw_wall_stop = true; }
                prev_pos = (sx, sy);
            }

            // Bomb lifecycle tracking
            let gbc_objs = f.field("objects").unwrap().as_arr().unwrap();
            if check_bomb_lifecycle {
                for obj in gbc_objs {
                    if obj.field_str("addr") == Some("0xD700") {
                        let st = obj.field_i64("state");
                        let st2 = obj.field_i64("state2");
                        let x = obj.field_i64("x") as i32;
                        let y = obj.field_i64("y") as i32;
                        let z = obj.field_i64("z") as i32;
                        let sz = obj.field_i64("speed_z") as i32;
                        if st == 2 && st2 == 3 {
                            gbc_bomb_air.push((idx, x, y, -z, sz));
                        } else if st == 1 && gbc_bomb_land.is_none() {
                            gbc_bomb_land = Some(idx);
                        } else if st == 255 && gbc_bomb_explode.is_none() {
                            gbc_bomb_explode = Some(idx);
                            gbc_exp_oam = Some((
                                obj.field_i64("oam_tile_base") as u8,
                                obj.field_i64("oam_flags") as u8,
                            ));
                        }
                    }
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
                        sim_bomb_air.push((idx, bx, by, bz_ceil, -bomb.vel_z));
                    } else if bomb.state == 1 && sim_bomb_land.is_none() {
                        sim_bomb_land = Some(idx);
                    }
                }
                if let Some(exp) = sim
                    .entities()
                    .iter()
                    .find(|e| e.alive && e.kind == EntityKind::Projectile && e.rom_id == ITEM_ENT_EXPLOSION)
                {
                    if sim_bomb_explode.is_none() {
                        sim_bomb_explode = Some(idx);
                        sim_exp_oam = Some((exp.oam_tile_base, exp.oam_flags));
                    }
                }
            }

            // Enemies per-frame lockstep check
            for &eid in &check_enemies {
                let g_enemies: Vec<&JsonVal> = gbc_objs
                    .iter()
                    .filter(|o| o.field_str("kind") == Some("enemy") && o.field_i64("id") == i64::from(eid))
                    .collect();
                let s_enemies: Vec<_> = sim
                    .entities()
                    .iter()
                    .filter(|e| e.alive && e.kind == EntityKind::Enemy && e.rom_id == eid)
                    .collect();
                assert_eq!(
                    s_enemies.len(),
                    g_enemies.len(),
                    "{game} {scen_name} frame {frame_idx}: enemy 0x{eid:02X} count sim={} != gbc={}",
                    s_enemies.len(),
                    g_enemies.len()
                );
                for (se, ge) in s_enemies.iter().zip(g_enemies.iter()) {
                    let sx_px = (se.pos.x_subpx >> 8) - world.origin_x;
                    let sx_sub = (se.pos.x_subpx & 0xFF) as u8;
                    let sy_px = (se.pos.y_subpx >> 8) - world.origin_y;
                    let sy_sub = (se.pos.y_subpx & 0xFF) as u8;
                    let g_vars = ge.field("vars_30_3f").unwrap().as_arr().unwrap();
                    let g_tuple = (
                        ge.field_i64("subid") as u8,
                        ge.field_i64("state") as u8,
                        ge.field_i64("counter1") as u8,
                        ge.field_i64("angle") as u8,
                        ge.field_i64("direction") as u8,
                        ge.field_i64("x") as i32,
                        ge.field_i64("x_sub") as u8,
                        ge.field_i64("y") as i32,
                        ge.field_i64("y_sub") as u8,
                        g_vars[0].as_i64().unwrap() as u8,
                        g_vars[2].as_i64().unwrap() as u8,
                    );
                    let s_tuple = (
                        se.subid,
                        se.state,
                        se.counter1,
                        se.angle,
                        se.facing.index() as u8,
                        sx_px,
                        sx_sub,
                        sy_px,
                        sy_sub,
                        se.vars_30_3f[0],
                        se.vars_30_3f[2],
                    );
                    assert_eq!(
                        s_tuple, g_tuple,
                        "{game} {scen_name} frame {frame_idx}: enemy 0x{eid:02X} (sub,st,c1,ang,dir,x,xs,y,ys,v30,v32) sim != gbc"
                    );
                    if !allow.contains("var03") {
                        assert_eq!(se.var03, ge.field_i64("var03") as u8, "{game} {scen_name} frame {frame_idx}: enemy 0x{eid:02X} var03 mismatch");
                    }
                    if !allow.contains("state2") {
                        assert_eq!(se.state2, ge.field_i64("state2") as u8, "{game} {scen_name} frame {frame_idx}: enemy 0x{eid:02X} state2 mismatch");
                    }
                    if !allow.contains("counter2") {
                        assert_eq!(se.counter2, ge.field_i64("counter2") as u8, "{game} {scen_name} frame {frame_idx}: enemy 0x{eid:02X} counter2 mismatch");
                    }
                    if !allow.contains("invincibility") {
                        assert_eq!(se.invuln_timer, ge.field_i64("invincibility") as u8, "{game} {scen_name} frame {frame_idx}: enemy 0x{eid:02X} invincibility mismatch");
                    }
                    if !allow.contains("knockback") {
                        assert_eq!(se.knockback_timer, ge.field_i64("knockback") as u8, "{game} {scen_name} frame {frame_idx}: enemy 0x{eid:02X} knockback mismatch");
                    }
                    if !allow.contains("oam_flags") {
                        assert_eq!(se.oam_flags, ge.field_i64("oam_flags") as u8, "{game} {scen_name} frame {frame_idx}: enemy 0x{eid:02X} oam_flags mismatch");
                    }
                    if !allow.contains("oam_tile_base") {
                        assert_eq!(se.oam_tile_base, ge.field_i64("oam_tile_base") as u8, "{game} {scen_name} frame {frame_idx}: enemy 0x{eid:02X} oam_tile_base mismatch");
                    }
                    if !allow.contains("vars_30_3f_other") {
                        for idx_v in (0..16).filter(|&i| i != 0 && i != 2) {
                            let gv = g_vars[idx_v].as_i64().unwrap() as u8;
                            assert_eq!(se.vars_30_3f[idx_v], gv, "{game} {scen_name} frame {frame_idx}: enemy 0x{eid:02X} var3{:x} mismatch", idx_v);
                        }
                    }
                }
            }

            // Parts / Projectiles per-frame lockstep check
            for &pid in &check_parts {
                let g_parts: Vec<&JsonVal> = gbc_objs
                    .iter()
                    .filter(|o| o.field_str("kind") == Some("part") && o.field_i64("id") == i64::from(pid))
                    .collect();
                let s_parts: Vec<_> = sim
                    .entities()
                    .iter()
                    .filter(|e| {
                        e.alive
                            && matches!(e.kind, EntityKind::Part | EntityKind::Projectile)
                            && e.rom_id == pid
                    })
                    .collect();
                assert_eq!(
                    s_parts.len(),
                    g_parts.len(),
                    "{game} {scen_name} frame {frame_idx}: part 0x{pid:02X} count sim={} != gbc={}",
                    s_parts.len(),
                    g_parts.len()
                );
                if !s_parts.is_empty() {
                    parts_seen.insert(pid);
                }
                for (sp, gp) in s_parts.iter().zip(g_parts.iter()) {
                    let sx_px = (sp.pos.x_subpx >> 8) - world.origin_x;
                    let sx_sub = (sp.pos.x_subpx & 0xFF) as u8;
                    let sy_px = (sp.pos.y_subpx >> 8) - world.origin_y;
                    let sy_sub = (sp.pos.y_subpx & 0xFF) as u8;
                    let g_tuple = (
                        gp.field_i64("state") as u8,
                        gp.field_i64("angle") as u8,
                        gp.field_i64("x") as u8,
                        gp.field_i64("x_sub") as u8,
                        gp.field_i64("y") as u8,
                        gp.field_i64("y_sub") as u8,
                        gp.field_i64("speed") as u8,
                    );
                    let s_tuple = (
                        sp.state,
                        sp.angle,
                        sx_px as u8,
                        sx_sub,
                        sy_px as u8,
                        sy_sub,
                        sp.speed,
                    );
                    assert_eq!(
                        s_tuple, g_tuple,
                        "{game} {scen_name} frame {frame_idx}: part 0x{pid:02X} (st,ang,x,xs,y,ys,spd) sim != gbc"
                    );
                    if !allow.contains("var03") {
                        assert_eq!(sp.var03, gp.field_i64("var03") as u8, "{game} {scen_name} frame {frame_idx}: part 0x{pid:02X} var03 mismatch");
                    }
                    if !allow.contains("state2") {
                        assert_eq!(sp.state2, gp.field_i64("state2") as u8, "{game} {scen_name} frame {frame_idx}: part 0x{pid:02X} state2 mismatch");
                    }
                    if !allow.contains("counter2") {
                        assert_eq!(sp.counter2, gp.field_i64("counter2") as u8, "{game} {scen_name} frame {frame_idx}: part 0x{pid:02X} counter2 mismatch");
                    }
                    if !allow.contains("invincibility") {
                        assert_eq!(sp.invuln_timer, gp.field_i64("invincibility") as u8, "{game} {scen_name} frame {frame_idx}: part 0x{pid:02X} invincibility mismatch");
                    }
                    if !allow.contains("knockback") {
                        assert_eq!(sp.knockback_timer, gp.field_i64("knockback") as u8, "{game} {scen_name} frame {frame_idx}: part 0x{pid:02X} knockback mismatch");
                    }
                    if !allow.contains("oam_flags") {
                        assert_eq!(sp.oam_flags, gp.field_i64("oam_flags") as u8, "{game} {scen_name} frame {frame_idx}: part 0x{pid:02X} oam_flags mismatch");
                    }
                    if !allow.contains("oam_tile_base") {
                        assert_eq!(sp.oam_tile_base, gp.field_i64("oam_tile_base") as u8, "{game} {scen_name} frame {frame_idx}: part 0x{pid:02X} oam_tile_base mismatch");
                    }
                    if !allow.contains("vars_30_3f_other") {
                        let g_vars = gp.field("vars_30_3f").unwrap().as_arr().unwrap();
                        for (idx_v, gv_val) in g_vars.iter().take(16).enumerate() {
                            let gv = gv_val.as_i64().unwrap() as u8;
                            assert_eq!(sp.vars_30_3f[idx_v], gv, "{game} {scen_name} frame {frame_idx}: part 0x{pid:02X} var3{:x} mismatch", idx_v);
                        }
                    }
                }
            }
        }

        if require_walk_coverage {
            assert!(saw_left && saw_right && saw_up && saw_down, "{game} {scen_name}: must test all 4 cardinal moves");
            assert!(saw_diag, "{game} {scen_name}: must test diagonal movement");
            assert!(saw_nudge_y, "{game} {scen_name}: must observe Bank 05 corner-nudge along Y");
            assert!(saw_nudge_x, "{game} {scen_name}: must observe Bank 05 corner-nudge along X");
            assert!(saw_wall_stop, "{game} {scen_name}: must observe solid wall stop");
        }
        if let Some(exp_air) = expect_airborne_frames {
            assert_eq!(gbc_air.len() as i64, exp_air, "{game} {scen_name}: GBC airborne length");
            assert_eq!(sim_air, gbc_air, "{game} {scen_name}: Z arc must match GBC 1:1");
        }
        if check_bomb_lifecycle {
            assert!(gbc_bomb_air.len() >= 30, "{game} {scen_name}: expected thrown bomb bounce arc");
            assert_eq!(sim_bomb_air, gbc_bomb_air, "{game} {scen_name}: bomb arc must match GBC 1:1");
            assert_eq!(sim_bomb_land, gbc_bomb_land, "{game} {scen_name}: bomb land frame must match");
            assert_eq!(sim_bomb_explode, gbc_bomb_explode, "{game} {scen_name}: bomb explode frame must match");
            assert_eq!(gbc_exp_oam, Some((0x0C, 0x0A)));
            assert_eq!(sim_exp_oam, gbc_exp_oam);
        }
        for &pid in &require_part_seen {
            assert!(
                parts_seen.contains(&pid),
                "{game} {scen_name}: expected part 0x{pid:02X} to spawn and match during trace"
            );
        }
        assert!(
            rng_transitions >= min_rng_transitions,
            "{game} {scen_name}: expected >= {min_rng_transitions} RNG transitions, got {rng_transitions}"
        );
    }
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

    // 4. Exact Bank 00:1BCA + Bank 3F partDataTable (rx=2, ry=2) vs Link $D026/$D027 (6, 6):
    //    Matches ages_octorok_ai frame 161 (32,87) miss vs frame 162 (30,87) hit 1:1.
    let mut rock_sim = WorldSim::new_parity(ParityMode::gbc_overworld(RoomCoord::from_room_index(0x64)));
    let link_at_24_88 = LinkState::spawn_at(WorldPos::from_pixels(24, 88));
    let rock_id = rock_sim.spawn_entity_with_data(
        oracle_sim::EntitySpawnRequest {
            kind: EntityKind::Projectile,
            game: GameId::Ages,
            rom_id: 0x18,
            subid: 0,
            var03: 0,
            home_room: RoomCoord::from_room_index(0x64),
            pos: WorldPos::from_pixels(32, 87),
            facing: oracle_rom::sprites::Facing::Left,
            flags: Default::default(),
        },
        WorldRegion::LabrynnaPresent,
        &link_at_24_88,
        &SingleRoomRomWorld::load(&load_rom(GameId::Ages), 0, 0x64),
        &RomSimProvider::new(&load_rom(GameId::Ages)),
    );
    let rock = rock_sim.entities().iter().find(|e| e.id == rock_id).unwrap();
    assert_eq!((rock.hitbox.half_w, rock.hitbox.half_h), (2, 2));
    assert!(!link_at_24_88.body_hitbox().overlaps(link_at_24_88.pos, rock.hitbox, WorldPos::from_pixels(32, 87)));
    assert!(link_at_24_88.body_hitbox().overlaps(link_at_24_88.pos, rock.hitbox, WorldPos::from_pixels(30, 87)));
}

#[test]
fn covers_validator_fails_closed_on_unverified_categories() {
    let checks = ScenarioDiffChecks {
        check_link_pos: true,
        check_adjacent_walls: true,
        check_link_z: true,
        check_bomb_lifecycle: false,
        require_walk_coverage: false,
        expect_airborne_frames: Some(30),
        min_rng_transitions: 5,
        check_enemies: &[],
        check_parts: &[],
        require_part_seen: &[],
    };
    for bad in [
        "interactions.0x46",
        "items.0x05",
        "script_opcodes.0x98",
        "audio.0x01",
        "dungeons.0x01",
        "mechanics.unverified_fake",
    ] {
        let err = validate_scenario_covers("test_scen", &[bad], &checks).unwrap_err();
        assert!(
            err.contains("fail-closed"),
            "expected fail-closed error for {bad}, got: {err}"
        );
    }
}

#[test]
fn diff_all_declarative_scenarios_both_roms() {
    let mut specs: Vec<PathBuf> = std::fs::read_dir(scenarios_dir())
        .expect("read tests/scenarios")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    specs.sort();
    assert!(!specs.is_empty(), "expected declarative scenarios in tests/scenarios/");
    for spec_path in specs {
        run_declarative_scenario(&spec_path);
    }
}
