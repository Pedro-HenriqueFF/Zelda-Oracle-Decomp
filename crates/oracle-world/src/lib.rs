//! Unified world & chunk-streaming model supporting both Oracle of Seasons and Oracle of Ages
//! with independent campaigns, native save-linking, and living neighboring rooms.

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

    pub fn room_pixel_size(self) -> (i32, i32) {
        match self {
            Self::Dungeon { .. } => (DUNGEON_ROOM_WIDTH_PX, DUNGEON_ROOM_HEIGHT_PX),
            _ => (OVERWORLD_ROOM_WIDTH_PX, OVERWORLD_ROOM_HEIGHT_PX),
        }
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
        // 16:9 viewport centered around Horon Village room (0xD9 -> col 9, row 13)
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
}
