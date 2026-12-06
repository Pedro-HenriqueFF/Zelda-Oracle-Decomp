# Verified SM83 ROM Specification (`AZ7E` Seasons & `AZ8E` Ages)

> **Purpose:** Persistent clean-room reference of every SM83 routine, ROM table, and hardware invariant verified directly from our local US/AU Rev 0 `.gbc` ROMs via `oracle-inspect`. Read this at the start of every fresh session so verified facts are never re-derived or approximated.

## Target ROMs (Runtime Only — Never Committed)
- **Oracle of Seasons (USA, Australia):** Code `AZ7E`, Title `ZELDA DIN`, 1 MiB (`64 × 16 KiB` banks), SHA-256 `862a51368fb30539...`
- **Oracle of Ages (USA, Australia):** Code `AZ8E`, Title `ZELDA NAYRU`, 1 MiB (`64 × 16 KiB` banks), SHA-256 `0b56b78a9e45452e...`

---

## 1. World, Tilesets & `$DB00` Collision Tables
- **Room Groups (`0..=5`):** 256 rooms/group (`0xRC` = `(row << 4) | col`). Small rooms (`10×8` metatiles = `160×128` px); Large dungeon/cave rooms (`15×11` metatiles = `240×176` px; `layout_group >= 5` in Seasons, `>= 4` in Ages).
- **Tileset Header (`8` bytes):** `collision_type = (b[0] >> 4) & 0x0F` (`wActiveCollisions`, `0..=5`). Always read `tileset.header.collision_type` per room — never hardcode from map group!
- **Exact `$DB00` Collision Decoder (`00:14FE..00:1559`):**
  - `< 0x10` (`00:1533`): `bit 3 (0x08) = TL`, `bit 2 (0x04) = TR`, `bit 1 (0x02) = BL`, `bit 0 (0x01) = BR`.
  - `>= 0x10` uses **two separate** 16-entry 2px-strip bitmask tables (`idx = col & 0x0F`; `0..=7` indexed by `local_x >> 1`, `8..=15` indexed by `local_y >> 1`):
    - **Enemies/Objects (`00:1507..00:1516`):** `[FF, C3, 03, C0, 00, C3, C3, 00, 00, C3, 03, C0, C1, C1, FF, FF]` (`0x10` = `0xFF` solid so ground enemies avoid pits/water).
    - **Link (`00:1523..00:1532`):** `[00, FF, 03, C0, C3, C3, C3, 00, 00, FF, 03, C0, C1, C1, FF, 00]` (`0x10` = `0x00` walkable so Link steps into pits/water).
  - **Link's Feet Hitbox:** `8×8` px (`x-4..=x+3`, `y-2..=y+5`) — exact fit through 8px `0xC3` vertical doorways/bridges (`x=4..=11`) and horizontal bridges (`y=4..=11`).

---

## 2. Warps, Doorways & Transitions
- **Warp Sources (`04:7457` S / `04:759E` A) & Destinations (`04:6D4E` S / `04:6F5B` A).**
- **Bank `01` Doorway/Stairs Tile Table (`01:60E8` S / `01:6238` A):** 6-entry pointer table indexed by `collision_type` (`0..=5`), 2-byte `(tile_id, flag)` entries terminated by `0x00`.
  - Seasons: `0`=overworld (`E6..EF`), `1`=Subrosia, `2`=Maku, `3`=Indoors/Caves (`34, 36, 4F, 44..47`), `4`=Dungeons (`44..47, 4F`).
  - Ages: `0`=overworld (`DC..DF, ED..EF`), `1`=Indoors/Caves (`34, 36, 44..47, AF`), `2`=Dungeons (`44..47, 4F`).
- **Exact `RoomEdge` Bitmask (`04:4722..04:473B`):**
  - `bit 0 (0x01)` = Top-Left (`x < split`), `bit 1 (0x02)` = Top-Right (`x >= split`), `bit 2 (0x04)` = Bottom-Left (`x < split`), `bit 3 (0x08)` = Bottom-Right (`x >= split`), where `split = 96` (small room) or `128` (large room).
- **Destination Spawn & Transitions (`05:4AC3` `wWarpDestPos` + `wWarpTransition`):**
  - `0xFF` (`dest_col=0xF, dest_row=0xF`): bottom-center entrance; `0xF_` (`dest_row=0xF`): bottom doorway at `dest_col`.
  - *TODO (Track A1):* Disassemble full `wWarpTransition` (`trans` byte) entry/exit walk-in, stairs-emerge, and drop-in state machine at `05:4AC3` in both ROMs.

---

## 3. Link Sprites, Sword, Shield, Cliff Ledges & Hazards
- **Link Base Walk (`06:5739` S, Bank `1A` identical in both ROMs):**
  - Up: `1A:4000` (step A), H-flip (step B); Left: `1A:4080`, `1A:40C0`; Right: H-flip of Left; Down: `1A:4200` (step A), H-flip (step B).
- **Link Wooden Sword (`06:5D1E` S / `06:5FEF` A, `07:5D92`/`07:600E`, `07:5E79`/`07:60FA`, `12:4F69..12:5015`):**
  - 10-tile hand-drawn sheet at `1A:6DC0` (S) / `1A:6DE0` (A) (identical).
  - 17-tick 4-phase timing (`3 + 3 + 8 + 3`), 2-pose body (`1A:5000/5080/5100` windup, `1A:5040/50C0/42C0` thrust), 3 px forward lunge (`12:4040..4061`), `sword.z = Link.z - 2`.
- **Link Shield Sprites (`1A:4400..1A:47FF`, identical in both ROMs):**
  - Passive & raised shield frames live in `1A:4400..1A:47FF`, mapped by Bank `06` `06:5739` table.
  - *TODO (Track A1):* Verify exact Bank `06` OAM flip/index mapping for all 4 directions (idle + walk, passive vs raised shield) so every direction matches GBC pixel-for-pixel.
- **Cliff-Ledge Jump Tables (`05:4717`, `05:4771` probe offsets, `05:7C9A` S / `05:7D09` A):**
  - 6-entry pointer table indexed by `collision_type` (`0..=5`) -> `(tile_id, angle)` pairs (`0x00=Up, 0x08=Right, 0x10=Down, 0x18=Left`), plus Seasons `0xDD` (`05:473E`).
  - `05:4771` probe offsets `(dy, dx)`: Up `(-6,0)`, Right `(0,+4)`, Down `(+8,0)`, Left `(0,-5)`.
  - Jump physics (`05:6DF0`): `speedZ = -$180`, horizontal speed `$50`, jump SFX `0x53`.
  - *TODO (Track A1):* Wire Link's exact jump sprite + ground shadow OAM sprite + gravity `$20`.
- **Hazards (`05:6E51`):**
  - Pits: `0xF3` (overworld), `0xF3..=0xF7` (caves/dungeons), `$DB00 = 0x10`. *TODO (Track A1):* Add exact pit-center suction & 3-frame Bank `1A` fall animation.
  - Deep Water: `0xFA..=0xFF` (`$DB00 = 0x10`). *TODO (Track A1):* Replace solid-blocking placeholder with exact drowning state (splash sprite, ½ heart damage, respawn at last safe dry tile) + shallow-water wading ripples.

---

## 4. Entities, Stats, Drops, Breakable Tiles & Metasprites
- **Room Objects:** Seasons `11:5B3B` (data bank `0x11`); Ages `15:432B` (data bank `0x12`).
- **`$F6` Random Enemy Placement (`10:608A`, `10:6127`):** Requires `col == 0x00` and excludes hazard tiles for land enemies; water-native enemies (`0x08` River Zora, `0x2D` Water Tektite, `0x35` Cheep-Cheep) spawn on water tiles (`>= 0xFA`).
- **Bank `3F` Enemy Stats, Drops & Pickups:** All table addresses live in `crates/oracle-rom/src/tables.rs` (`SEASONS_TABLES` & `AGES_TABLES`) and are verified by 53 E2E ROM tests (`crates/oracle-rom/tests/e2e_rom.rs`).
- **Gameplay Common Particles (`Interaction 0x00..=0x0F`, cut-bush leaves):** Loaded from `gfxHeaderComp[0x83]` (`02:512F` S / `02:5164` A) into VRAM Bank 1 `$8000..=$84DF` (78 tiles).
