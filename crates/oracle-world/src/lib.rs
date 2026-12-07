//! Unified world & chunk-streaming model supporting both Oracle of Seasons and Oracle of Ages
//! with independent campaigns, native save-linking, living neighboring rooms, Fog-of-War,
//! quadrant collision helpers, and seamless border extension past playable map edges.

pub mod save;

pub use save::{
    GlobalFlags, RoomFlagsStore, SaveSlot, ROOMFLAG_BIT_DOOR_DOWN, ROOMFLAG_BIT_DOOR_LEFT,
    ROOMFLAG_BIT_DOOR_RIGHT, ROOMFLAG_BIT_DOOR_UP, ROOMFLAG_BIT_EVENT, ROOMFLAG_BIT_ITEM,
    ROOMFLAG_BIT_KEYBLOCK, ROOMFLAG_BIT_VISITED,
};

use std::collections::HashMap;

use oracle_rom::GameId;

/// Standard overworld room dimensions in pixels (10 x 8 metatiles of 16x16 px).
pub const OVERWORLD_ROOM_WIDTH_PX: i32 = 160;
pub const OVERWORLD_ROOM_HEIGHT_PX: i32 = 128;

/// Standard dungeon / large room dimensions in pixels (15 x 11 metatiles of 16x16 px).
pub const DUNGEON_ROOM_WIDTH_PX: i32 = 240;
pub const DUNGEON_ROOM_HEIGHT_PX: i32 = 176;

/// World grid dimensions (16 x 16 = 256 room slots per group in the original engine).
pub const WORLD_GRID_COLS: u8 = 16;
pub const WORLD_GRID_ROWS: u8 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorldRegion {
    /// Seasons Group 0: Holodrum overworld (4 season variants).
    Holodrum(Season),
    /// Seasons Group 1: Subrosia.
    Subrosia,
    /// Ages Group 0: Labrynna Present.
    LabrynnaPresent,
    /// Ages Group 1: Labrynna Past.
    LabrynnaPast,
    /// Indoors / caves / small interior rooms for a given game.
    Indoors { game: GameId, group: u8 },
    /// Large dungeon maps for a given game.
    Dungeon { game: GameId, group: u8 },
}

impl WorldRegion {
    pub fn game(self) -> GameId {
        match self {
            Self::Holodrum(_) | Self::Subrosia => GameId::Seasons,
            Self::LabrynnaPresent | Self::LabrynnaPast => GameId::Ages,
            Self::Indoors { game, .. } | Self::Dungeon { game, .. } => game,
        }
    }

    pub const fn group(self) -> u8 {
        match self {
            Self::Holodrum(_) | Self::LabrynnaPresent => 0,
            Self::Subrosia | Self::LabrynnaPast => 1,
            Self::Indoors { group, .. } | Self::Dungeon { group, .. } => group,
        }
    }

    pub fn room_pixel_size(self) -> (i32, i32) {
        match self {
            Self::Dungeon { .. } => (DUNGEON_ROOM_WIDTH_PX, DUNGEON_ROOM_HEIGHT_PX),
            _ => (OVERWORLD_ROOM_WIDTH_PX, OVERWORLD_ROOM_HEIGHT_PX),
        }
    }

    /// Returns true if this region is an outdoor overworld (receives day/night cycle, drifting
    /// cloud shadows, and seamless world-border extension).
    pub fn is_outdoor_overworld(self) -> bool {
        matches!(
            self,
            Self::Holodrum(_) | Self::LabrynnaPresent | Self::LabrynnaPast
        )
    }

    /// Returns `(playable_cols, playable_rows)` for this region so widescreen cameras extend
    /// scenery seamlessly past the playable edges instead of exposing unused ROM slots.
    pub fn playable_grid_bounds(self) -> (i32, i32) {
        match self {
            Self::LabrynnaPresent | Self::LabrynnaPast => (14, 14),
            _ => (16, 16),
        }
    }

    /// Returns true if `(col, row)` is an unused placeholder slot inside the ROM's 16x16 grid
    /// (such as Holodrum's unused `H` rooms at cols 8..=10, rows 0..=3, or Labrynna's `X` border).
    pub fn is_placeholder_room(self, col: i32, row: i32) -> bool {
        let (max_c, max_r) = self.playable_grid_bounds();
        if col < 0 || row < 0 || col >= max_c || row >= max_r {
            return true;
        }
        match self {
            // In Holodrum, cols 9..=10 rows 0..=3 and col 8 rows 2..=3 are unused 'H' placeholders.
            Self::Holodrum(_) => {
                (row <= 3 && (col == 9 || col == 10)) || ((row == 2 || row == 3) && col == 8)
            }
            _ => false,
        }
    }
}

/// Natural scenery type used when extending the visible world seamlessly beyond playable borders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderBiome {
    Ocean,
    Mountains,
    Forest,
    Desert,
    SkyClouds,
}

/// Chooses an appropriate border scenery biome for an out-of-bounds `(col, row)` chunk so
/// widescreen views past the playable edges look like a natural living continent.
pub fn border_biome_for(region: WorldRegion, col: i32, row: i32) -> BorderBiome {
    match region {
        WorldRegion::Holodrum(_) => {
            if row >= 15 || (row >= 14 && col <= 11) {
                BorderBiome::Ocean
            } else if col >= 12 && row >= 10 {
                BorderBiome::Desert
            } else if row < 0 || (row <= 3 && (8..=10).contains(&col)) {
                BorderBiome::Mountains
            } else if col < 0 {
                BorderBiome::Forest
            } else {
                BorderBiome::Ocean
            }
        }
        WorldRegion::LabrynnaPresent | WorldRegion::LabrynnaPast => {
            if row >= 11 || col >= 13 {
                BorderBiome::Ocean
            } else if row < 0 {
                BorderBiome::Mountains
            } else if col < 0 {
                BorderBiome::Forest
            } else {
                BorderBiome::SkyClouds
            }
        }
        _ => BorderBiome::Mountains,
    }
}

/// Coordinates of a single room slot within a 16x16 map group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RoomCoord {
    pub col: u8,
    pub row: u8,
}

impl RoomCoord {
    pub const fn new(col: u8, row: u8) -> Self {
        Self { col, row }
    }

    /// Packs `(col, row)` into the original GBC room index `0xRC` (high nibble = row, low nibble = col).
    pub const fn to_room_index(self) -> u8 {
        (self.row << 4) | (self.col & 0x0F)
    }

    /// Unpacks an original GBC room index `0xRC` into `(col, row)`.
    pub const fn from_room_index(index: u8) -> Self {
        Self {
            col: index & 0x0F,
            row: index >> 4,
        }
    }
}

/// Controls how a room interacts with neighboring rooms in true widescreen & multi-room simulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomBoundaryPolicy {
    /// Open overworld / connected dungeon rooms: continuous camera and shared simulation across borders.
    Seamless,
    /// Boss or lock-in puzzle room: camera clamps gently to arena while neighbors remain visible or dimmed.
    SoftClamp,
    /// Hard transition (cave entrance, house door, stairs, time portal).
    Portal,
}

/// Axis-aligned rectangle in continuous world pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldRect {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

/// Computes all active room coordinates visible inside a widescreen camera frustum
/// plus an extra simulation margin (in rooms) so neighboring rooms stay alive.
pub fn active_rooms_for_rect(
    region: WorldRegion,
    view: WorldRect,
    sim_margin_rooms: i32,
) -> Vec<RoomCoord> {
    let (room_w, room_h) = region.room_pixel_size();
    let min_col = ((view.min_x.floor() as i32).div_euclid(room_w) - sim_margin_rooms)
        .clamp(0, i32::from(WORLD_GRID_COLS) - 1);
    let max_col = ((view.max_x.ceil() as i32 - 1).div_euclid(room_w) + sim_margin_rooms)
        .clamp(0, i32::from(WORLD_GRID_COLS) - 1);
    let min_row = ((view.min_y.floor() as i32).div_euclid(room_h) - sim_margin_rooms)
        .clamp(0, i32::from(WORLD_GRID_ROWS) - 1);
    let max_row = ((view.max_y.ceil() as i32 - 1).div_euclid(room_h) + sim_margin_rooms)
        .clamp(0, i32::from(WORLD_GRID_ROWS) - 1);

    let mut coords = Vec::new();
    for row in min_row..=max_row {
        for col in min_col..=max_col {
            coords.push(RoomCoord::new(col as u8, row as u8));
        }
    }
    coords
}

/// Evaluates whether a specific `(local_x, local_y)` pixel inside a 16x16 metatile is solid
/// according to Capcom's exact SM83 `$DB00` collision decoder (`00:14fe..00:1559`):
///
/// - For `collision_byte < 0x10` (`00:1533`): bits encode the four 8x8 quadrants as
///   `bit 3 (0x08) = TL`, `bit 2 (0x04) = TR`, `bit 1 (0x02) = BL`, `bit 0 (0x01) = BR`.
///   (`0x0F` = full solid, `0x0C` = top half solid, `0x03` = bottom half solid, `0x00` = open.)
/// - For `collision_byte >= 0x10` (`00:1507` + `00:1540`): `collision_byte & 0x0F` indexes
///   Capcom's 16-entry 2px-strip bitmask table (vertical strips for `0..=7`, horizontal strips
///   for `8..=15`), handling narrow bridges, doorways (`0x11`), hallways (`0x19`), and solid
///   cliff ledges (`0x10`, `0x1E`, `0x1F`).
#[inline]
pub const fn is_quadrant_solid(collision_byte: u8, local_x: i32, local_y: i32) -> bool {
    if collision_byte < 0x10 {
        let qx = if local_x >= 8 { 1 } else { 0 };
        let qy = if local_y >= 8 { 1 } else { 0 };
        // `00:1533`: TL = bit 3, TR = bit 2, BL = bit 1, BR = bit 0.
        let shift = (1 - qy) * 2 + (1 - qx);
        ((collision_byte >> shift) & 1) != 0
    } else {
        // Exact `00:1507..00:1516` 2px-strip masks for `$DB00 >= 0x10`.
        const SPECIAL_MASKS: [u8; 16] = [
            0xFF, 0xC3, 0x03, 0xC0, 0x00, 0xC3, 0xC3, 0x00, // 0x10..=0x17 (indexed by local_x >> 1)
            0x00, 0xC3, 0x03, 0xC0, 0xC1, 0xC1, 0xFF, 0xFF, // 0x18..=0x1F (indexed by local_y >> 1)
        ];
        let idx = (collision_byte & 0x0F) as usize;
        let mask = SPECIAL_MASKS[idx];
        let strip = if idx < 8 {
            ((local_x >> 1) & 7) as u8
        } else {
            ((local_y >> 1) & 7) as u8
        };
        ((mask >> strip) & 1) != 0
    }
}

/// Evaluates whether `(local_x, local_y)` inside a 16x16 metatile is solid for **Link**
/// according to Capcom's exact SM83 Link collision table (`00:1517..00:1532`):
///
/// Identical to [`is_quadrant_solid`] for `collision_byte < 0x10`, while for `>= 0x10` it uses
/// `00:1523..00:1532` where `0x10` (pits `0xF3..=0xF7` and water `0xFA..=0xFF`) is `0x00`
/// (walkable so Link can step into pits or wade into shallow water, whereas enemies use `00:1507`
/// where `0x10` is `0xFF` solid).
#[inline]
pub const fn is_quadrant_solid_for_link(collision_byte: u8, local_x: i32, local_y: i32) -> bool {
    if collision_byte < 0x10 {
        is_quadrant_solid(collision_byte, local_x, local_y)
    } else {
        // Exact `00:1523..00:1532` 2px-strip masks for Link (`$DB00 >= 0x10`).
        const LINK_SPECIAL_MASKS: [u8; 16] = [
            0x00, 0xFF, 0x03, 0xC0, 0xC3, 0xC3, 0xC3, 0x00, // 0x10..=0x17
            0x00, 0xFF, 0x03, 0xC0, 0xC1, 0xC1, 0xFF, 0x00, // 0x18..=0x1F
        ];
        let idx = (collision_byte & 0x0F) as usize;
        let mask = LINK_SPECIAL_MASKS[idx];
        let strip = if idx < 8 {
            ((local_x >> 1) & 7) as u8
        } else {
            ((local_y >> 1) & 7) as u8
        };
        ((mask >> strip) & 1) != 0
    }
}

/// Evaluates whether `(local_x, local_y)` is solid for Link's 8-point Bank `05` wall probe
/// (`05:5D85` S / `05:5EA3` A -> `00:14BF`/`00:14D6` S, `00:14D1` A):
/// identical to [`is_quadrant_solid`] for `< 0x10`, and uses `00:14D6` for `>= 0x10`
/// (`[00, C3, 03, C0, 00, C3, C3, 00, 00, C3, 03, C0, C0, C1, FF, 00]`).
#[inline]
pub const fn is_wall_probe_solid_for_link(collision_byte: u8, local_x: i32, local_y: i32) -> bool {
    if collision_byte < 0x10 {
        is_quadrant_solid(collision_byte, local_x, local_y)
    } else {
        const WALL_PROBE_MASKS: [u8; 16] = [
            0x00, 0xC3, 0x03, 0xC0, 0x00, 0xC3, 0xC3, 0x00, // 0x10..=0x17
            0x00, 0xC3, 0x03, 0xC0, 0xC0, 0xC1, 0xFF, 0x00, // 0x18..=0x1F
        ];
        let idx = (collision_byte & 0x0F) as usize;
        let mask = WALL_PROBE_MASKS[idx];
        let strip = if idx < 8 {
            ((local_x >> 1) & 7) as u8
        } else {
            ((local_y >> 1) & 7) as u8
        };
        ((mask >> strip) & 1) != 0
    }
}

/// Tracks per-room Fog-of-War exploration state across both games and all groups,
/// with smooth per-room reveal interpolation (`0.0 = shrouded`, `1.0 = fully revealed`).
#[derive(Debug, Clone, Default)]
pub struct FogOfWar {
    /// Target visited state: `(game, group, room_id) -> revealed_alpha (0.0..=1.0)`.
    revealed: HashMap<(GameId, u8, u8), f32>,
    /// Rooms marked discovered (target alpha = 1.0).
    discovered: HashMap<(GameId, u8, u8), bool>,
}

impl FogOfWar {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks `(game, group, room_id)` as visited (and optionally softly peeks immediate neighbors).
    pub fn discover_room(&mut self, game: GameId, group: u8, room_id: u8) {
        self.discovered.insert((game, group, room_id), true);
        self.revealed.entry((game, group, room_id)).or_insert(0.0);
    }

    /// Immediately reveals a room with zero fade-in (used for starting spawn room).
    pub fn reveal_instant(&mut self, game: GameId, group: u8, room_id: u8) {
        self.discovered.insert((game, group, room_id), true);
        self.revealed.insert((game, group, room_id), 1.0);
    }

    /// Smoothly animates fog dissolution for newly discovered rooms.
    pub fn update(&mut self, dt_secs: f32) {
        let speed = 2.4 * dt_secs;
        for (&key, &is_disc) in &self.discovered {
            if is_disc {
                let alpha = self.revealed.entry(key).or_insert(0.0);
                *alpha = (*alpha + speed).min(1.0);
            }
        }
    }

    /// Returns the fog opacity (`0.0 = completely clear`, `1.0 = completely unexplored`).
    pub fn fog_opacity(&self, game: GameId, group: u8, room_id: u8) -> f32 {
        let rev = self.revealed.get(&(game, group, room_id)).copied().unwrap_or(0.0);
        (1.0 - rev).clamp(0.0, 1.0)
    }

    pub fn is_discovered(&self, game: GameId, group: u8, room_id: u8) -> bool {
        self.discovered
            .get(&(game, group, room_id))
            .copied()
            .unwrap_or(false)
    }

    pub fn reset(&mut self) {
        self.revealed.clear();
        self.discovered.clear();
    }
}

/// Represents a standalone campaign save slot (Seasons or Ages), with optional native linking
/// to a completed save from the opposite game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignSlot {
    pub game: GameId,
    pub hero_name: String,
    pub is_linked_game: bool,
    pub linked_source_slot: Option<u8>,
    pub essences_mask: u8,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_index_roundtrip() {
        let coord = RoomCoord::new(0x09, 0x0C);
        assert_eq!(coord.to_room_index(), 0xC9);
        assert_eq!(RoomCoord::from_room_index(0xC9), coord);
    }

    #[test]
    fn widescreen_active_rooms_include_neighbors() {
        let view = WorldRect {
            min_x: 9.0 * 160.0 - 80.0,
            min_y: 13.0 * 128.0 - 20.0,
            max_x: 10.0 * 160.0 + 80.0,
            max_y: 14.0 * 128.0 + 20.0,
        };
        let rooms = active_rooms_for_rect(WorldRegion::Holodrum(Season::Spring), view, 1);
        assert!(rooms.contains(&RoomCoord::new(9, 13)));
        assert!(rooms.contains(&RoomCoord::new(8, 13)));
        assert!(rooms.contains(&RoomCoord::new(10, 13)));
        assert!(rooms.contains(&RoomCoord::new(9, 12)));
        assert!(rooms.contains(&RoomCoord::new(9, 14)));
    }

    #[test]
    fn quadrant_collision_masks() {
        assert!(!is_quadrant_solid(0x00, 4, 4));
        assert!(is_quadrant_solid(0x0F, 12, 12));
        // SM83 `00:1533`: Top half solid = bits 3 & 2 (`0x0C`), Bottom half solid = bits 1 & 0 (`0x03`).
        assert!(is_quadrant_solid(0x0C, 2, 2));
        assert!(is_quadrant_solid(0x0C, 12, 2));
        assert!(!is_quadrant_solid(0x0C, 2, 12));
        assert!(!is_quadrant_solid(0x0C, 12, 12));
        assert!(!is_quadrant_solid(0x03, 2, 2));
        assert!(is_quadrant_solid(0x03, 2, 12));
        // SM83 `00:1507`: `0x10` cliff ledge is full solid; `0x11` vertical doorway leaves center 8px open.
        assert!(is_quadrant_solid(0x10, 8, 8));
        assert!(is_quadrant_solid(0x11, 1, 8));
        assert!(!is_quadrant_solid(0x11, 8, 8));
        assert!(is_quadrant_solid(0x11, 14, 8));
    }

    #[test]
    fn fog_of_war_dissolves_smoothly() {
        let mut fog = FogOfWar::new();
        assert_eq!(fog.fog_opacity(GameId::Seasons, 0, 0xD9), 1.0);
        fog.discover_room(GameId::Seasons, 0, 0xD9);
        fog.update(0.25);
        let mid = fog.fog_opacity(GameId::Seasons, 0, 0xD9);
        assert!(mid > 0.0 && mid < 1.0);
        fog.update(1.0);
        assert_eq!(fog.fog_opacity(GameId::Seasons, 0, 0xD9), 0.0);
    }
}
