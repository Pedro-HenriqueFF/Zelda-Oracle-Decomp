# Verified SM83 ROM Specification (`AZ7E` Seasons & `AZ8E` Ages)

> **Purpose:** Persistent clean-room reference of every SM83 routine, ROM table, and hardware invariant verified directly from our local US/AU Rev 0 `.gbc` ROMs via `oracle-inspect`. Read this at the start of every fresh session so verified facts are never re-derived or approximated.

## Target ROMs (Runtime Only — Never Committed)
- **Oracle of Seasons (USA, Australia):** Code `AZ7E`, Title `ZELDA DIN`, 1 MiB (`64 × 16 KiB` banks), SHA-256 `862a51368fb30539...`
- **Oracle of Ages (USA, Australia):** Code `AZ8E`, Title `ZELDA NAYRU`, 1 MiB (`64 × 16 KiB` banks), SHA-256 `0b56b78a9e45452e...`

---

## 1. World, Tilesets & `$DB00` Collision Tables
- **Room Groups (`0..=5`):** 256 rooms/group (`0xRC` = `(row << 4) | col`). Small rooms (`10×8` metatiles = `160×128` px); Large dungeon/cave rooms (`15×11` metatiles = `240×176` px; `layout_group >= 5` in Seasons, `>= 4` in Ages).
- **Exact Bank `00` HRAM RNG (`00:0161`, `00:041A`/`00:042F` S, `00:043E`/`00:0453` A):**
  - 2-byte state in HRAM `$FF94` (`hRng1`, lo) and `$FF95` (`hRng2`, hi), boot-initialized at `00:0161..00:0168` to `lo = $37, hi = $0D` (`0x0D37`).
  - `getRandomNumber`: `prod = u16::from_le([lo, hi]).wrapping_mul(3); hi = (prod >> 8) as u8; lo = hi.wrapping_add(old_lo); return lo`.
- **Bank `05` Link Movement, 8-Point Wall Probe & Corner-Nudge (`05:5C88`/`05:5D00`/`05:5D53` S, `05:5D97`/`05:5E0F`/`05:5E62`/`05:5E8D` A):**
  - 8-point wall probe (`$D033`) via `00:14BF`/`00:14D6` at `(-3,-3), (+2,-3), (-3,+7), (+2,+7), (-5,0), (-5,+5), (+4,0), (+4,+5)`. Ages `05:5E8D` applies `$D033` post-filter `0xDB => 0xC3`, `0xEE => 0xCC` (`apply_ages_wall_post_filter`).
  - `checkCornerNudge` (`05:5D00` S / `05:5E0F` A) redirects cardinal (or ±1) input perpendicular at **full current `speed`** (`$D010`, e.g. `256` subpx/t = `1.0 px/t`) with `eff_walls = 0` (no secondary collision guard); pure diagonals never nudge.
  - Bank `03` velocity table (`03:404B`): `speed = $28` -> `±256` cardinal / `±181` diag; `speed = $3C` (Pegasus) -> `±384` cardinal / `±271` diag (`0x010F`).
- **WRAM Bank 1 Object Pool (`$D000..$DFFF`) & Per-Game Globals:**
  - Interleaved 64-byte slots (`+$00` enabled, `+$01` id, `+$02` subid, `+$04` state, `+$05` state2, `+$06` counter1, `+$07` counter2, `+$08` direction, `+$09` angle, `+$0A..$0D` y/x, `+$0E..$0F` signed z, `+$10` speed, `+$14..$15` speedZ, `+$1C` oamFlags, `+$1D` oamTileIndexBase): Link `$D000`, Companion `$D100`, Parent Items `$D200..$D500`, Child Items `$D600..$DF00`, Interactions `$Dx40`, Enemies `$Dx80`, Parts `$DxC0`.
  - Globals (S / A): `wActiveGroup` (`$CC49` / `$CC2D`), `wActiveRoom` (`$CC4C` / `$CC30`), `wWarpDestGroup` (`$CC63` / `$CC47`), `wWarpDestRoom` (`$CC64` / `$CC48`), `wWarpTransition` (`$CC65` / `$CC49`), `wWarpDestPos` (`$CC66` / `$CC4A`), `wWarpTransition2` (`$CC67` / `$CC4B`), `wFadeCounter` (`$C4AB` both), `wInventoryB/A` (`$C680/$C681` / `$C688/$C689`), `wLinkHealth` (`$C6A2` / `$C6AA`, `05:5259`/`05:6B5B` S, `05:5355`/`05:6C0F` A), `wLinkMaxHealth` (`$C6A3` / `$C6AB`), `wNumBombs` (`$C6AA` / `$C6B0`), `wLinkInAir` (`$CC77` / `$CC5C`), `wRoomCollisions` (`$CE00`), `wRoomLayout` (`$CF00`), `wFrameCounter` (`$CC00`), OAM shadow (`$CB00..$CB9F`).
  - `updateAllObjects` (`00:3382` S): Link (`05:4000`), Items (`07:485A`), Collisions (`00:359C`), Enemies (`00:2E86` S / `00:2EA5` A — gated on `wScrollMode & 0x0E == 0`, `wTextIsActive == 0`, `wDisabledObjects & 0x84 == 0` where `wDisabledObjects` is `$CCA4` S / `$CC8A` A, and `wFadeCounter == 0`), Parts (`10:61DC`), Interactions (`00:3B0A`).
  - `checkObjectsCollided` (`00:1BCA..00:1BED` S / `00:1C04..00:1C27` A): half-open box overlap `dx in [-sum, sum)` with `sum = rA + rB`. Link's body collision radii (`$D026/$D027`) are `(ry=6, rx=6)`.
  - **Z-Height Contact Overlap (`00:1CAE..00:1CCE` S / `00:1CE8..00:1D08` A):** Link (`$D00F`) and object (`$Dx8F`) collide in Z only when `((link_z - 3) - obj_z + 7) as u8 < 0x0E` (airborne enemies with `z_subpx > 0` do not damage grounded Link).
  - Warp injection (`00:1970`/`01:599A`/`01:5A81`/`01:5C85` S, `00:1997`/`01:5B90`/`01:5C94`/`01:5E0E` A): setting `wWarpDestGroup = (group & 7) | 0x80`, `wWarpDestRoom = room`, `wWarpTransition = 0`, `wWarpDestPos = (ty << 4) | tx`, `wWarpTransition2 = 1` triggers an instant room warp.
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
- **Destination Spawn & Transitions (`05:49DF`/`05:4AC3` S, `05:4A26`/`05:4B0A` A — `wWarpDestPos` + `wWarpTransition`):**
  - `0xFF` (`dest_col=0xF, dest_row=0xF`): 4-entry `(y, x)` table at `05:4B19` S (`[80,50], [B0,78], [F0,50], [F0,78]`) indexed by `(bit6 << 1) | is_large_room` (bottom-center or top-center entrance).
  - `0xF_` (`dest_row=0xF, dest_col < 0xF`): doorway at `dest_col * 16 + 8` on the bottom (`bit 6 == 0`) or top (`bit 6 == 1`) edge.
  - `wWarpTransition & 0x0F` jump table (`05:49E5` S / `05:4A2C` A):
    - `0x00`: Instant arrival (facing from destination tile `05:4A30`).
    - `0x01` / `0x04`: Stairs emerge (`05:4A12` / `05:4B21`, SFX `0x6E`).
    - `0x02` / `0x03`: Doorway/cave **Walk-In** (`05:4A5E` S / `05:4AA5` A): `counter1 = 0x10` (16 ticks), direction from `05:4A91` (`bit 6 == 0` -> Up, `bit 6 == 1` -> Down), walks 16 px into the room.
    - `0x05` / `0x06`: Ceiling **Drop-In** (`05:4B32` / `05:4B83`, gravity `$20` / `$18`).
    - `0x07`: Dungeon **Walk-Out** (`05:4BDE`, walks Down `speed = $28`).

---

## 3. Link Sprites, Sword, Shield, Cliff Ledges & Hazards
- **Link Base Walk (`06:5739` S, Bank `1A` identical in both ROMs):**
  - Up: `1A:4000` (step A), H-flip (step B); Left: `1A:4080`, `1A:40C0`; Right: H-flip of Left; Down: `1A:4200` (step A), H-flip (step B).
- **Link Wooden Sword (`06:5D1E` S / `06:5FEF` A, `07:5D92`/`07:600E`, `07:5E79`/`07:60FA`, `12:4F69..12:5015`):**
  - 10-tile hand-drawn sheet at `1A:6DC0` (S) / `1A:6DE0` (A) (identical).
  - 17-tick 4-phase timing (`3 + 3 + 8 + 3`), 2-pose body (`1A:5000/5080/5100` windup, `1A:5040/50C0/42C0` thrust), 3 px forward lunge (`12:4040..4061`), `sword.z = Link.z - 2`.
- **Link Wooden Shield Sprites (`06:5739` S / `06:59B1` A -> `1A:4400..1A:47FF`, byte-for-byte identical in both ROMs):**
  - **Passive Wooden Shield** (`06:5871` step 0, `06:58FB` step 1; `oam = 00` unflipped for all 4 directions):
    - Up: `1A:4400`, `1A:4440`; Right: `1A:4500`, `1A:4540`; Down: `1A:4480`, `1A:44C0`; Left: `1A:4080`, `1A:40C0`.
  - **Raised Wooden Shield** (`06:5889` step 0, `06:590D` step 1; `oam = 00` unflipped for all 4 directions):
    - Up: `1A:4600`, `1A:4640`; Right: `1A:4780`, `1A:47C0`; Down: `1A:4680`, `1A:46C0`; Left: `1A:4700`, `1A:4740`.
- **Link Wall/Block Push Sprites (`06:5739` S / `06:59B1` A, identical in both ROMs):**
  - Step 0 (`0x64..0x67`): Up `1A:4A00` (`00`), Right `1A:4B00` (`01` H-flip), Down `1A:4AA0` (`04` 8×16 H-mirrored), Left `1A:4B00` (`00`).
  - Step 1 (`0x90..0x93`): Up `1A:4A40` (`00`), Right `1A:4B40` (`01` H-flip), Down `1A:4AC0` (`04` 8×16 H-mirrored), Left `1A:4B40` (`00`).
- **Authentic GBC Hit-Flash Palette Cycling (Link & Enemies):**
  - **Link (`05:4237..05:4255` S / `05:4279..05:4297` A):** While `$D02B` (`invincibilityCounter`) > 0, checks `bit 2, ($CC00)` (`wFrameCounter`, 4-tick cadence); when clear, writes `$0D` (`OBJ[5]`) to `$D01C` (`oamFlags`), otherwise restores `$D01B` (`oamFlagsBackup`).
  - **Enemies (`00:2EB2..00:2EE7` S / `00:2ED1..00:2F06` A):** While `$DxAB` (`invincibilityCounter`) > 0, checks `bit 2, ($CC00)`; when clear, sets `$Dx9C` palette bits to `OBJ[5]` (or `OBJ[2]` if `$Dx9B & 0x07 == 5`), otherwise restores `$Dx9B` (`oamFlagsBackup`).
- **Cliff-Ledge Jump Tables & Physics (`05:4717`, `05:4771` probe offsets, `05:7C9A` S / `05:7D09` A):**
  - 6-entry pointer table indexed by `collision_type` (`0..=5`) -> `(tile_id, angle)` pairs (`0x00=Up, 0x08=Right, 0x10=Down, 0x18=Left`), plus Seasons `0xDD` (`05:473E`).
  - `05:4771` probe offsets `(dy, dx)`: Up `(-6,0)`, Right `(0,+4)`, Down `(+8,0)`, Left `(0,-5)`.
  - Jump physics (`05:6DF0` + `05:5A3B` + `00:1F04`): `speedZ = -$180` (`+1.5 px/tick`), gravity `$20` (`0.125 px/tick²`, 24-tick airborne arc, peak `z = 9 px`), jump SFX `0x53`, ground shadow OAM drawn at `(x, y)` while `z > 0`.
- **Jump poses (`Anim 0x18`, `06:5CD6`: `09 d8, 09 dc, 06 e0` -> `06:59C1..06:59E4` S / `06:5C39..06:5C5C` A, 3-frame front-flip):** `1A:4C00`, `1A:4C20`, `1A:4C40`, `1A:4C60`, `1A:4CA0` with `12:4000..12:4035` OAM layouts (`00`=normal, `01`=H-flip, `02`=V-flip, `03`=HV-flip, `04`=8×16 H-mirrored, `05`=8×16 H-mirrored + V-flip). (`Anim 0x19`, `1A:58C0/5900`, is Roc's Cape glide.)
  - **Exact Z-Update (`00:1F04` S / `00:1F46` A):** `z` (`$D00E..$D00F`) is negative when airborne (`$FFxx`), `speedZ` (`$D014..$D015`) is negative upward (`$FE20` = `-480` = `1.875 px/t` for Roc's Feather `06:5134` S / `06:52F3` A), updates `z += speedZ` first, then `speedZ += gravity` (`$20`), peaking at `z = -15 px` (`0xF1`) on ticks 15–16 and landing on tick 31.
- **Tile Hazards, Pit Suction & Drowning (`05:7BAD` S / `05:7C6E` A `hazardCollisionTable`, `05:4275`, `05:5DD9`, `05:4EDC`):**
  - Per-`collision_type` (`0..=5`) `(tile_id, hazard_id)` tables: `0x01`/`0x02` = Pit, `0x05` = Tall Grass (`0xF8`/`0xF9` S, `0xF8` A), `0x06` = Stairs (`0xD0` overworld, `0x50..0x53` dungeon), `0x11` = Shallow / Wading Water (`0xFA`/`0xFB`/`0xFC` S, `0xF9` A), `0x07`/`0x17` = Deep Water (`0xFD` S, `0xFA`/`0xFC`/`0xFE`/`0xFF` A).
  - **Pit-Center Suction (`05:5DD9..05:5E25`, `05:4327` `$CCAC = $80`):** Walk speed halved while over pits; every 4 ticks (`$CCB5`), phase 0 pulls Y ±1 px toward `((y+5)&~0xF)+8`, phase 1 pulls X ±1 px toward `(x&~0xF)+8` (doubling pull cadence after 10 ticks so pit seams cannot be crossed on foot); once `(x%16)` and `(y%16)` are in `7..=9`, snaps to tile center (`05:4F11`) and triggers `Anim 0x0D` (`06:5C59`: `16 + 10 + 10 = 36` ticks -> `1A:4100`, `1A:4140` centered, `1A:4160` centered, SFX `0x65`), then deals ½ heart (`2` quarter-hearts, `05:4F82`), `60`-tick (`0x3C`) invuln (`05:4F90`), and respawns at `last_safe_pos`.
  - **Deep-Water Drowning (`05:436A`, `05:57D9`, `05:4F07`, `06:5C40`):** Walkable `$DB00 = 0x10` triggers 28-tick drowning splash (`1A:4F40`/`1A:4F60`, 8×16 H-mirrored `oam=0x12`), ½ heart damage, `60`-tick invuln, and respawn on last safe dry tile.
  - **Shallow-Water Wading (`hazard == 0x06`, `0xD0`) & Tall Grass (`hazard == 0x05`, `0xF8`/`0xF9`):** Distinct foot overlays (blue water ripples vs green grass rustle).
  - **Enemy Death Poof (`3F:6424` S / `3F:6426` A):** `Interaction 0x02` (`INTERAC_KILLENEMYPUFF`, `tile_base = 0x10`, not `0x00` bush leaves); `Interaction 0xB6` (`INTERAC_GASHA_SPOT`) is invisible until a Gasha Seed is planted.

---

## 4. Entities, Stats, Drops, Breakable Tiles & Metasprites
- **Room Objects:** Seasons `11:5B3B` (data bank `0x11`); Ages `15:432B` (data bank `0x12`).
- **`$F6` Random Enemy Placement (`10:607B`, `10:608A`, `10:6127`) & `$F7` Exact Placement (`11:5A37` S / `12:572D` A):**
  - `$F6` checks `flags & 0x04` (`10:607D`) for flying/collision-ignoring enemies; otherwise requires `$CE00 == 0x00` strictly and excludes `10:6127` hazard tiles (`>= 0xF3`, dungeon `0xD0`/`0x44..0x45`/`0x59..0x5F`) and cliff-ledge tiles. Water-native enemies (`0x08` River Zora, `0x2D` Water Tektite, `0x35` Cheep-Cheep) spawn on water tiles (`>= 0xFA`).
  - `$F7` places exact `(y, x)` spawns; ground enemies with `flags & 0x04 == 0` are audited against `$CE00 == 0x00` and nudged to the nearest valid adjacent walkable tile if a seasonal/coastal cliff overlaps them.
- **Persistent Room Flags (`wRoomFlags`) & Interactive Dungeon Metatiles:**
  - `getThisRoomFlags` (`00:1956` S / `00:197D` A) indexes 4 canonical 256-byte WRAM pages (`$C700..$CAFF`, 1,024 bytes) via `00:09A8` (S: `[C7, C8, C8, C8, C9, CA, C9, CA]`) and `00:09CC` (A: `[C7, C8, C7, C8, C9, CA, C9, CA]`). Bits: `0..3` = unlocked doors (U/R/D/L), `4` = visited, `5` = chest/item, `6` = keyblock/switch, `7` = room event (`$F4`/`$F5`).
  - Verified interactive metatile IDs in both ROMs (e.g., Seasons D1 `g4 r0A/0E/10/16`, Ages D1 `g4 r19/1A/1C/1D`): Pushable Blocks `0x18..=0x1D` (`0x18`=U, `0x19`=R, `0x1A`=D, `0x1B`=L, `0x1C`/`0x1D`=omni), Keyblock `0x1E`, Locked Doors `0x70..=0x73` (U/R/D/L), Floor Switches `0x0C` (unpressed) -> `0x0B` (pressed), Torches `0x08` (unlit) -> `0x09` (lit), Treasure Chests `0xF1` (closed) -> `0xF0` (open).
- **Bank `3F` Enemy Stats, Drops & Pickups:** All table addresses live in `crates/oracle-rom/src/tables.rs` (`SEASONS_TABLES` & `AGES_TABLES`) and are verified by E2E ROM tests (`crates/oracle-rom/tests/e2e_rom.rs`).
- **Verified Code Dispatch Tables (`oracle-inspect coverage`):**
  - `parentItemCodeTable`: `06:49A7` (S) / `06:4A02` (A), `32` (`0x20`) entries.
  - `itemCodeTable`: `07:48AA` (S) / `07:48C2` (A), `44` (`0x2C`) entries.
  - `enemyCodeTable`: `00:2F16` (S) / `00:2F34` (A), `128` (`0x80`) entries.
  - `partCodeTable`: `10:6223` (S, `0x54`) / `11:5E9F` (A, `0x5B`).
  - `interactionCodeTable`: `00:3B60` (S, `0xE8`) / `00:3B8B` (A, `0xE7`).
  - Verified Enemy IDs (both ROMs): `0x09` Octorok, `0x0B` Leever, `0x0C` Arrow Moblin, `0x12` Gibdo, `0x1A` Sand Crab, `0x1B` Spiny Beetle, `0x1E` Hardhat Beetle, `0x20` Arrow Masked Moblin, `0x22` Arrow Shrouded Stalfos, `0x31` Stalfos, `0x32` Keese, `0x34` Zol (`subid 0` = Green, `subid 1` = Red), `0x3D` Sword/Pig Moblin, `0x43` Gel.
  - **`ENEMY_OCTOROK` (`0x09`, `0C:45AB` S / `0D:458C` A) & `PART_OCTOROK_PROJECTILE` (`0x18`, `10:5089` S / `11:5026` A):**
    - Speed: `$14` (`128` subpx/t) for even `subid`, `$1E` (`192` subpx/t) for odd `subid`.
    - Tables (`0C:4632`/`468B`/`46B6` S, `0D:4613`/`466C`/`4697` A): shoot mask `[07, 07, 03, 03, 01]`, wait timers `[1E, 2D, 3C, 4B, 2D, 3C, 4B, 5A]`, walk timers `[19, 21, 29, 31]`.
    - States `0x00` (init via `0C:434F` single `(A, H, L)` RNG), `0x08` (shoot vs wait roll), `0x09` (wait countdown -> `0C:434F` + `1/4` chance `00:1E62`/`00:1EC3` aim at Link), `0x0A` (walk via `0C:414C`/`0C:429E` 4-point collision + `±$60` corner-nudge, wall bounce `0C:43C6`), `0x0B` (`16`-tick windup -> spawn `Part 0x18` at integer `(x, y)` + `SFX 0x51`).
    - `Part 0x18`: State `0` sets `speed = $50` (`512` subpx/t); State `1` checks `00:2142` room bounds & `00:14CA`/`00:14D6` projectile collision table, then moves; State `2->3` bounces back (`speed = $0A`, `vel_z = -$E0`, `g = $0E`, `counter1 = $20`).
  - **`ENEMY_ARROW_MOBLIN` (`0x0C`) & `ENEMY_ARROW_MASKED_MOBLIN` (`0x20`, shared `0C:498A` S / `0D:496B` A) & `PART_MOBLIN_ARROW` (`0x1A`, `10:5124` S / `11:50C1` A):**
    - `ecom_applyVelocityForTopDownEnemy` (`0C:4156` S / `0D:4156` A) uses `0C:425E` accumulated 4-probe table: Up `[(-5,-4),(4,-4)]`, Right `[(6,-1),(6,5)]`, Down `[(-5,7),(4,7)]`, Left `[(-7,-1),(-7,5)]`.
    - State `0x00` (`0C:49C3` S / `0D:49A4` A -> `0C:4A49` S / `0D:4A2A` A): `var3f |= 0x10`, `speed = $14` (`128` subpx/t), `ecom_setRandomCardinalAngle` (`0C:43C6`), `counter1 = 0x30 + (rand & 0x3F)`, `state = 0x08`, `direction = angle >> 3`.
    - State `0x08` (`0C:4A01` S / `0D:49E2` A): `counter1--`; if `0` or blocked by `0C:4156`, set `state = 0x09`, `counter1 = 0x08`.
    - State `0x09` (`0C:4A15` S / `0D:49F6` A): `counter1--`; when `0`, `ecom_setRandomCardinalAngle`, reset `counter1 = 0x30 + (rand & 0x3F)` & `state = 0x08`, `inc var30`; if `var30 & 1 != 0` and `(objectGetAngleTowardPoint + 4) & 0x18 == angle`, spawn `Part 0x1A`.
    - `Part 0x1A` (`10:5124` S / `11:50C1` A): State `0` sets `speed = $50` (`512` subpx/t) and applies `10:40FE` `(dy, dx, ry, rx)` offset `[(-8,-5,6,3), (2,8,3,6), (8,5,6,3), (2,-8,3,6)]`; State `1` checks `00:149B` bounds & `00:14CA` projectile collision, then `objectApplySpeed`; on solid hit transitions to State `2` (`10:40AF`/`10:40CF`, `speed = $0A`, `vel_z = -$E0`, `g = $0E`, `counter1 = $20`).
  - **`ENEMY_LEEVER` (`0x0B`, `0C:47AB` S / `0D:478C` A):**
    - State `0x00` (`0C:47F3` S / `0D:47D4` A): `counter1 = [0x10, 0x30, 0x50, 0x70][rand & 3]` (`0C:496F` S / `0D:4950` A), `state = 0x08` (burrowed, invisible).
    - `subid 0` (Red, `0C:4814` S / `0D:47F5` A) & `subid 1` (Blue, `0C:4876` S / `0D:4857` A): State `0x08` (`0C:4820`) counts `counter1--` -> picks open tile (`wRoomCollisions[c] == 0`) via `0C:4912` S / `0D:48F3` A (Red: `link_tile + offset[(facing<<2)|(wFrameCounter&3)]` from `0C:4946` S / `0D:4927` A; Blue: `rand & 0x77`) -> `00:2081` (`objectSetShortPosition`), `state = 0x09`, `anim 0` (`0C:741B` S / `0D:74AE` A: `18+1+8 = 27` ticks until `animParameter == 1`). State `0x09` -> `state = 0x0A`, `speed = 0x14`, `0C:43B4` cardinal aim at Link, `counter1 = (rand & 0x38) + 0x70` (`0C:4973`). State `0x0A` counts `counter1--` (Blue also re-aims if `rand < 0x14`), checks `0C:4204` (`a=1`, `$429E` wall/hole) -> if blocked or timer 0, burrows (`state = 0x0B`, `speed = 0x05`, `anim 2` `0C:742C` S / `0D:74BF` A: `8+1+15 = 24` ticks) -> `state = 0x08`.
  - **`ENEMY_KEESE` (`0x32`, `0D:473B` S / `0E:471C` A):**
    - Bank `03` 32-direction velocity table (`00:1FFF` S / `00:2041` A -> `03:404B`, `80` bytes = `40 × i16` LE per speed): `0x05` (`03:409B`), `0x0A` (`03:40EB`), `0x14` (`03:418B`), `0x1E` (`03:422B` -> `192` subpx/t = `0.75 px/t`).
    - State `0x00` (`0D:4764` S / `0E:4745` A): `subid 0` sets `state = 0x08`, `counter1 = 0x20` (`32`).
    - State `0x08` (`0D:4778` S / `0E:4759` A): `counter1--`; when `0`, `ecom_getRandomBits($1F3F)` (`0D:434F`) sets `angle = h & 0x1F`, `counter1 = 0xC0 + (l & 0x3F)`, `speed = 0x1E`, `state = 0x09`, `anim 1`.
    - State `0x09` (`0D:4799` S / `0E:477A` A): moves via `objectApplySpeed` (`00:1FDB`), bounces off room bounds via `ecom_bounceOffScreenBoundary` (`0D:42E5` S / `0E:42E5` A, tables `0D:431F`/`432F`); on even `wFrameCounter` (`($CC00) & 1 == 0`), `counter1--` -> if `0`, `state = 0x0A`; else `ecom_getRandomBits($0F1F)` -> if `(h & 0x0F) == 0`, `angle = l & 0x1F`.
    - State `0x0A` (`0D:47BF` S / `0E:47A0` A): while `counter1 < 0x68`, moves & bounces; `0D:483B` (`0D:4860` speed table `[1E, 14, 0A, 0A, 05, 05, 05, 05]` on `counter1 & 0x0F == 0`); `counter1++`; at `0x7F`, sets `state = 0x08`, `counter1 = 0x20 + (rand & 0x7F)`, `anim 0`.
  - **`ENEMY_ZOL` (`0x34`, `0D:494C` S / `0E:492D` A):**
    - `subid == 0` (Green Zol): State `0` sets `speed = 0x1E`, `state = 0x08`, `contact_damage = 0`; State `0x08` (`0D:49B9` S / `0E:499A` A) checks `00:1F60` (`|dx| + |dy| < 0x28`, strict `<`) -> `speedZ = -$0200`, `state = 0x09`, `counter2 = 4`; State `0x09` waits `32` ticks (`0C:75E2` `anim 0` `anim_param == 1`), then runs `00:1F04` (`g = 0x28`), landing to `state = 0x0A`, `counter1 = 0x30`; State `0x0A` counts `counter1` -> `state = 0x0B`, `speedZ = -$0200`, `ecom_updateAngleTowardTarget` (`0D:43BF`); State `0x0B` moves via `0D:4153` + `00:1F04` (`g = 0x28`), landing decrements `counter2` (`!= 0` -> `0x0A`, `== 0` -> `0x0C` hide `40` ticks -> `0x0D` `counter1 = 0x28` -> `0x08`).
    - `subid == 1` (Red Zol, `0D:4A5A` S / `0E:4A3B` A): State `0` sets `counter1 = 0x18`, `state = 0x08`; State `0x08` counts `counter1` -> `rand & 7 == 0` ? `0x0A` (`counter1 = 0x20`) : `0x09` (`counter1 = 0x10`, `speed = 0x14`, aim at Link); State `0x09` moves via `0D:4156` + `0D:42E5`; State `0x0A->0x0B` leaps (`speedZ = -$0200`, `speed = 0x28`, `g = 0x28`); sword hit enters State `0x0C` (`0D:496E` / `0D:4AE2`) and splits into 2 Gels (`0x43`).
  - **`ENEMY_GEL` (`0x43`, `0D:5D6A` S / `0E:5D44` A):**
    - State `0x00` (`0D:5DA1` S / `0E:5D7B` A): `counter1 = 0x10`, `state = 0x08`.
    - State `0x08` (`0D:5DAA` S / `0E:5D84` A): `counter1--`; when `0`, `rand & 7 == 0` ? `state = 0x0A, counter1 = 0x30` : `state = 0x09, counter1 = 0x08, speed = 0x0A, ecom_updateAngleTowardTarget` (`0D:43BF`).
    - State `0x09` (`0D:5DD4` S / `0E:5DAE` A): moves via `0D:4156`; `counter1--` -> `0` returns to `state = 0x08, counter1 = 0x10`.
    - State `0x0A` (`0D:5DE7` S / `0E:5DC1` A): `counter1--` -> `0` calls `0D:5E58` (`speedZ = -$0200`, `state = 0x0B`, `speed = 0x28`, `SFX 0x8F`) + `ecom_updateAngleTowardTarget`.
    - State `0x0B` (`0D:5DF2` S / `0E:5DCC` A): moves via `0D:4153` + `00:1F04` (`g = 0x28`); on land, returns to `state = 0x08, counter1 = 0x10`.
  - **`ENEMY_LYNEL` (`0x0D`, `0C:4A96` S / `0D:4A77` A) & `PART_LYNEL_BEAM` (`0x1B`, `10:51AF` S / `11:514C` A):**
    - State `0x00` (`0C:4AD8` S / `0D:4AB9` A): loads `var30 = [0x07, 0x03, 0x01][subid]` (`0C:4B05` S / `0D:4AE6` A), sets `var3f |= 0x10`, `state = 0x09`, `counter1 = 0x30 + (rand & 0x30)`, and calls `0C:4B80` (`0D:4B61` A) to pick cardinal angle (`rand & var30 != 0` random else toward Link) and speed (`$28` if `00:1FAC` centered within `0x0E` px and facing Link, else `$14`).
    - State `0x08` (`0C:4B26` S / `0D:4B07` A): `ecom_getRandomBits(var30, $30)` (`0C:434F`); if `(h & var30) == 0`, enters State `0x0A` (`counter1 = 0x08`, cardinal aim toward Link); else enters State `0x09` (`counter1 = 0x30 + (l & 0x30)`) + `0C:4B80`.
    - State `0x09` (`0C:4B4B` S / `0D:4B2C` A): `counter1--` -> `0` enters `0x08`; else `0C:4156` walk, re-running `0C:4B80` on wall block.
    - State `0x0A` (`0C:4B58` S / `0D:4B39` A): `counter1--` -> `0` spawns `Part 0x1B` (`0C:437C`), resets `counter1 = 0x30 + (rand & 0x30)`, `speed = $14`, `state = 0x09`.
    - `Part 0x1B` (`10:51AF` S / `11:514C` A): State `0` sets `speed = $78` (`768` subpx/t = `3.0 px/t`) and applies `10:40FE` cardinal `(dy, dx, ry, rx)` offset; State `1` checks `00:2142` room bounds (no wall collision), moves via `objectApplySpeed`, and toggles `oamFlags ^= 7` every 4 frames.
  - **`ENEMY_ROPE` (`0x10`, `0C:4E2A` S / `0D:4E0B` A):**
    - State `0x00` (`0C:4E65` S / `0D:4E46` A): `direction = $FF`, `speed = $0F` (`96` subpx/t), `state = 0x08`, `var3f |= 0x10` (`subid != 1`).
    - `subid == 0` (`0C:4EBF` S / `0D:4EA0` A): State `0x08` (`0C:4EC9` S / `0D:4EAA` A) sets `state = 0x09`, `var30 |= 0x80`, and falls through to State `0x09` (`0C:4ED4` S / `0D:4EB5` A): if `00:1FAC` centered with Link (`b = $0A`) and `counter2 == 0`, aims cardinal toward Link (`0C:43B4`), sets `state = 0x0A`, `speed = $32` (`320` subpx/t), updates horizontal anim (`0C:4FF6`). Else saturating `counter2--` (`0C:43A3`), wrapping `counter1--`; if `0` or blocked by `0C:4156`, calls `0C:4FE6` (`ecom_getRandomBits($1870)`: `angle = h & 0x18`, `counter1 = (l & 0x70) + 0x70`, `0C:4FF6` sets `direction = ((angle & 0x10) >> 4) ^ 1` for horizontal angles only).
    - State `0x0A` (`0C:4EFC` S / `0D:4EDD` A): charges via `0C:4156` at `$32`; on wall block returns to `state = 0x09`, `speed = $0F`, `counter2 = $40`, and calls `0C:4FE6`.
  - **`ENEMY_GIBDO` (`0x12`, `0C:5021` S / `0D:5002` A):**
    - State `0x00` (`0C:505D` S / `0D:503E` A -> `0C:435E`): `speed = $14` (`128` subpx/t), `state = 0x08`, visible.
    - State `0x08` (`0C:506F` S / `0D:5050` A): sets `state = 0x09`, calls `ecom_getRandomBits($187F)` (`0C:434F`), sets `angle = h & 0x18`, `counter1 = 0x40 + (l & 0x7F)`, animates (`00:275F` S / `00:2818` A).
    - State `0x09` (`0C:5084` S / `0D:5065` A): `counter1--`; if `0` or blocked by `ecom_applyVelocityForTopDownEnemy` (`0C:4156` S / `0D:4156` A), sets `state = 0x08`; animates.
    - Fire collision (`$AA == $9B` at `0C:502C` S / `0D:500D` A) enters State `0x0A` (`counter1 = $1E`, `invincibility = 0`), which counts down to `0` and transforms into `ENEMY_STALFOS` `subid 0x02` (`00:2E3A` S / `00:2E59` A).
  - **`ENEMY_SPARK` (`0x13`, `0C:50A2` S / `0D:5083` A):**
    - State `0x00` (`0C:50D9` S / `0D:50BA` A): probes adjacent walls via `0C:5197` (S) / `0D:5178` (A) in order `0x00 -> 0x08 -> 0x10` (returning `0x08, 0x10, 0x18`, else `0x00`), sets `speed = $28` (`256` subpx/t = 1 px/t), `state = 0x08`, visible (`0C:4364`).
    - State `0x08` (`0C:50E8` S / `0D:50C9` A): runs left-hand wall-hugger `0C:516A` (S) / `0D:514B` (A) -> probes `(angle - 8) & 0x18` via `0C:51BF` (S) / `0D:51A0` (A) (2-point probe table `0C:51E3` S / `0D:51C4` A calling `00:14F0` S / `00:1502` A `checkTileCollisionAt_disallowHoles`); if no wall on left and aligned to 8px grid on current axis (`0C:51AC` S / `0D:518D` A: `(y & 7) == 0` vertical, `(x & 7) == 0` horizontal), turns left; else if wall on left and wall ahead, turns right (`(angle + 8) & 0x18`); then calls `objectApplySpeed` (`00:1FDB` S / `00:201D` A) and animates.
  - **`ENEMY_TEKTITE` (`0x30`, `0D:450F` S / `0E:44F0` A):**
    - State `0x00` (`0D:453B` S / `0E:451C` A): `var31` = `$5A` (even `subid`, Blue) or `$2D` (odd `subid`, Red); `counter1 = (rand & 0x7F) + 1`, `speed = $32` (`320` subpx/t), `state = 0x08`, visible.
    - State `0x08` (`0D:456C` S / `0E:454D` A): `counter1--`; when `0`, `state = 0x09`, `counter1 = (rand & 0x7F) + var31`, `counter2 = $18` (`24`), `anim = 1`.
    - State `0x09` (`0D:4589` S / `0E:456A` A): `counter2--`; when `0`, `state = 0x0A`, `anim = 2`.
    - State `0x0A` (`0D:4594` S / `0E:4575` A): `state = 0x0B`; `rand & 7 != 0` selects `0D:45BA` (`vel_z = -$0156`, `g = $0E`), else `0D:45BD` (`vel_z = -$0180`, `g = $0C`) stored in `var30`; aims at Link (`0D:43BF`), `SFX 0x8F`.
    - State `0x0B` (`0D:45C0` S / `0E:45A1` A): `ecom_bounceOffScreenBoundary` (`0D:42E5`), `00:1F04` (`g = var30`); while airborne moves via `0D:4153`; on landing (`0D:45CD` S / `0E:45AE` A) sets `counter1 = (rand & 0x7F) + var31`, `state = 0x08`, `anim = 0`.
  - **`ENEMY_STALFOS` (`0x31`, `0D:45E4` S / `0E:45C5` A):**
    - Bank `03` 32-direction velocity table `0x32` (`03:436B`, `320` subpx/t): `[320, 313, 295, 266, 226, 177, 122, 62, 0]`; `0x28` (`03:42CB`, `256` subpx/t): `[256, 251, 236, 212, 181, 142, 97, 49, 0]`.
    - `0D:4718` (`subid != 0`): if Link is using an item/sword (`($CC7A S / $CC5F A) & 0xF0 != 0`) and `state < 0x0A` within `0x2C` Manhattan px (`00:1F60`), jumps to `state = 0x0A` (dodge leap: `speedZ = -$0200`, `speed = 0x32`, `angle = (toward + 0x10) & 0x1F`, `g = 0x20`).
    - State `0x00` (`0D:461D` S / `0E:45FE` A): enters State `0x08`.
    - State `0x08` (`0D:462F` S / `0E:4610` A): rolls `rand & 7` (for `subid == 2`, `0` -> State `0x0C` spawn `Part 0x1C`), else `0D:46CA`: `ecom_getRandomBits($1F0F, mask_a=$30)` -> `state = 0x09`, `speed = 0x14`, `counter1 = 0x20 + (a & 0x30)`, `angle = (l & 0x0F == 1) ? toward : (h & 0x1F)`.
    - State `0x09` (`0D:4648` S / `0E:4629` A): `counter1--` -> `0` sets `state = 0x08`; bounces off walls/holes via `ecom_bounceOffWallsAndHoles` (`0D:42DE` S / `0E:42DE` A) and moves via `objectApplySpeed`.
  - **`ENEMY_BABY_CUCCO` (`0x33`, `0D:488D` S / `0E:486E` A):**
    - State `0x00` (`0D:48A5` S / `0E:4886` A): `ecom_setSpeedAndState8AndVisible` (`speed = $0A` = `64` subpx/t, `state = 0x08`).
    - State `0x08` (`0D:4904` S / `0E:48E5` A): updates 32-dir `angle` toward Link (`0D:43BF`), sets horizontal `direction` (`0D:4939` S / `0E:491A` A: `1` if `angle < 0x10`, else `0`), checks `00:1F60` (S) / `00:1FA2` (A) Manhattan distance `< $10`: if `>= $10`, walks via `0D:4156` and animates; if `< $10`, calls `getRandomNumber` and hops on `(rand & $3F) == 0` (`state = 0x09`, `speedZ = -$00C0`).
    - State `0x09` (`0D:492E` S / `0E:490F` A): runs `00:1F04` (S) / `00:1F46` (A) `objectUpdateSpeedZ` with gravity `c = $12` (`18`); animates while airborne and decrements `state` back to `0x08` upon landing.
  - **Parts & Audio Tables:** `partDataTable` (`3F:6103` S / `3F:60CD` A, loader `3F:43C9..4400`, 8-byte `[gfx_id, coll_mode|0x80, (ry<<4)|rx, neg_dmg, health, oam_tile_base, oam_flags, ?]`), `PART_LIGHTABLE_TORCH` (`10:4524` S / `11:44CC` A), `PART_BUTTON` (`10:477C` S / `11:4724` A), Bank `39` sound/music pointer table (`39:57CF` S / `39:5748` A, 3 bytes `[bank_off, lo, hi]`).
- **Gameplay Common Particles (`Interaction 0x00..=0x0F`, cut-bush leaves):** Loaded from `gfxHeaderComp[0x83]` (`02:512F` S / `02:5164` A) into VRAM Bank 1 `$8000..=$84DF` (78 tiles).

---

## 5. Compressed Text Engine, Bank `1C` ROM Font, Signposts & Treasure Chests
- **Compressed Text Lookup (`00:184B`/`3F:4F88` S, `00:1872`/`3F:4F59` A):**
  - `showText` adds `+4` to logical group `b` (`raw_group = group + 4`) because raw groups `0x00..=0x03` are the 4 dictionary tables.
  - Pointer table base: **`1C:5C00`** (S) / **`1D:4000`** (A).
  - Text data base (`raw_group < 0x2C`): **`1C + $3382`** (`3F:4FE2` S) / **`1D + $1ED8`** (`3F:4FB3` A).
  - Text data base (`raw_group >= 0x2C`): **`1F + $07BC`** (`3F:4FFA` S) / **`21 + $058E`** (`3F:4FCB` A).
- **Control Code Dispatcher (`3F:5713` S / `3F:56E4` A):**
  - `0x00`: End string / pop dictionary stack; `0x01`: Newline; `0x02..=0x05 xx`: Dictionary groups `0..=3`; `0x06 xx`: Special 1bpp symbol (`<0x80` -> `1C:4000`) or 2bpp icon (`>=0x80` -> `1C:4600`); `0x07 xx`: Jump within group; `0x08`: Pause / choice option flag (`$D0C1 |= 0x10`); `0x09 xx`: Color (`3F:5804`: `0`=White, `1`=Red, `2`=Orange, `3`=Blue, `4`=Green); `0x0A xx`: Dynamic substitution (`0`=LinkName, `1`=KidName, `2`=Secret, `3`=Number); `0x0B xx`: Play SFX; `0x0C xx`: Extended (`0x00..0x07` choice cursor, `0x08..0x0F` speed, `0x10..0x17` wait, `0x20..0x27` box pos); `0x0D xx`: Wait frames; `0x0E xx`: Text speed/sound; `0x0F`: 0-operand control code (verified at `1E:50F0` `TX_0E02` = `... 08 0F 00`, 19 bytes exact).
- **Authentic Bank `1C` 8×16 ROM Font (`00:18A8` S / `00:18CF` A, identical in both ROMs):**
  - Main font (1bpp inverted, 16 bytes = 8×16 per glyph): **`1C:4720 + ch * 16`** (`0x20..=0x7F` ASCII-compatible).
  - Special 1bpp symbols: **`1C:4000`**; Special 2bpp icons (32 bytes): **`1C:4600`**.
- **Signposts (`0xF2`, `06:40B4..06:40EE` in both ROMs):**
  - Must face Up (`06:40B4`), else shows `TX_510E` (`"You can't read\nit from here!"`).
  - Group pointer table: **`06:7552`** (S) / **`06:7784`** (A) -> 3-byte `[tile_pos, room_id, text_idx]` terminated by `0x00` -> displays `TX_2E<text_idx>` (fallback `TX_0901`).
- **Treasure Chests (`0xF1` -> `0xF0`, `06:402D..06:40B3` in both ROMs):**
  - Must face Up (`06:402D`), else shows `TX_510D` (`"You can't open\nit from here!"`). Replaces tile with `0xF0`, sets `ROOMFLAG_BIT_ITEM`, plays `SFX 0x6C`.
  - Per-room `chestData` (`00:109A` S / `00:10CC` A): **`15:4F6C`** (S) / **`16:5108`** (A) -> 4-byte `[tile_pos, room_id, treasure_id, treasure_subid]` terminated by `0xFF`.
  - `treasureObjectData` (`15:463F` S / `16:4525` A): **`15:5129`** (S) / **`16:5332`** (A) -> 4-byte `[modes, param, text_idx_in_TX00, gfx_idx]` (bit 7 of byte 0 follows 16-bit LE subid pointer).
  - `Interaction 0x60` `collect_mode` (`09:4211..09:425E` S): `0` = item floats above open chest (Link stays facing Up in standing pose — used for Rupees, Small Keys, Rings, Bombs, Compass, Boss Key); `1 | 4` = 1-hand hold-up (`1A:4DA0`, item at `(-4, -14)`); `2 | 3 | 5` = 2-hand hold-up (`1A:4DE0`, item at `(0, -14)`).
  - Link item hold-up poses (`06:5748`/`06:574B` S, `06:59C0`/`06:59C3` A): 1-hand (`Anim 0x0E`, `1A:4DA0`, `oam=00`), 2-hand (`Anim 0x0F`, `1A:4DE0`, `oam=04` H-mirrored).
- **Track C1 Early-Game & D1 Item Tables (`06:49A7`/`07:48AA` S, `06:4A02`/`07:48C2` A):**
  - **Bank `06` `parentItemCodeTable`:** Bomb `[0x03]` (`06:4EA7` S / `06:505A` A), Power Bracelet `[0x16]` (`06:4F26` S / `06:50E6` A), Roc's Feather `[0x17]` (`06:5134` S / `06:52F3` A), Seed Satchel `[0x19]` (`06:4D6D` S / `06:4F2D` A).
  - **Bank `07` `itemCodeTable`:** Bomb child (`07:533D` S / `07:54A0` A), Power Bracelet thrown object (`07:6048` S / `07:62C6` A), Mystical Seeds `0x20..=0x24` (`07:4CC3` S / `07:4CED` A).
  - **Bank `06` Breakable Tile Weapon Masks (`06:76E4` S / `06:78DD` A):** Power Bracelet `0x0001` (`weapon_id 0x00`), Wooden Sword `0x0002` (`0x01`), Bombs `0x0010` (`0x04`), Ember Seeds `0x1000` (`0x0C`).
  - **Bank `3F` / `07` Item Animation & OAM Tables:** `itemGfxTable` (`3F:63A3` S / `3F:63A5` A, 3 bytes `[gfx_id, tile_base, oam_flags]`), `itemAnimationTable` (`07:6401` S / `07:6663` A), `itemOamDataTable` (`07:6461` S / `07:66C3` A -> Bank `0x12` S / `0x13` A).
  - **Roc's Feather (`06:5165` S, `Anim 0x18` `06:5CD6`):** `speedZ = $1E0` (`1.875 px/tick`), gravity `$20` (`30`-tick arc, peak `z ≈ 14` px), airborne pit & water immunity; 3-frame front-flip ticks `0..24` (`9+9+6`) + upright landing pose ticks `24..30`.
  - **Bombs (`07:533D`/`07:5386`/`07:53A3`/`07:543C`/`07:551F`/`07:61A0`/`07:4C1B` S, `07:54A0`/`07:559F`/`07:6482`/`07:64BA`/`07:64D2` A):** Pressing Bombs pulls out & auto-lifts overhead (`07:5386`, `SFX 0x52`); throwing (`07:53A3`) plants Link for the frame and spawns at exact `07:61A0` `±1 px` offset. `115`-tick fuse (`79` steady + `9 × 4`-tick flash, `wFrameCounter`-synced PyBoy-verified `f1` spawn -> `f116` detonation), `35`-tick explosion (`f116..=f150`, `oamTileIndexBase = 0x0C` & `oamFlags = 0x0A`, `SFX 0x6F`), `±20` px blast hitbox (`4` dmg to enemies, `2` quarter-hearts to Link), exact 9-point `07:551F` tile probes `[(-13,-13), (12,-13), (12,12), (-13,12), (0,-13), (12,0), (0,12), (-13,0), (0,0)]`. Thrown Bomb physics: `07:4C1B` wall probes `[Up:(0,-3), Right:(3,0), Down:(0,7), Left:(-3,0)]` + `applySpeed` run BEFORE `07:6220` -> `00:232F` bounce (`gravity = 0x1C` = 28, `vel_z0 = +240`, `speed = 0x3C` = `384` subpx/t, bounce `rebound = (-vel_z) >> 1` without gravity decrement on bounce frame, stops if `< 128`, `SFX 0x52`, horizontal speed reduced via `07:6270` table).
  - **Power Bracelet (`06:5841`/`06:584D`/`06:58D1`/`06:59A9` S, `06:50B3` / `Anim 0x16` `06:5CC8`, `07:6258`):** Grab poses (`1A:4800`/`4840`/`4820`), Pull/Lift poses `0xD0..0xD7` (`1A:4A40`/`4B80`/`4AC0` & `4A80`/`4BC0`/`4AE0`), Carry walk poses (`1A:4040`/`41C0`/`4180`/`5140`), `12`-tick grab, `11`-tick lift-up interpolation, `8`-tick throw `Anim 0x16` (`0xB0..0xB3` arm-swing + `SFX 0x51` at `06:50C7`), `384` subpx/tick throw + shatter drops & particles.
  - **Seed Satchel (`07:4CCF..07:4F35`, `07:4E4A` S / `07:4EA0` A, `07:65B6..07:6648` S, `Anim 0x21` `06:5D18`):** 8-tick Link drop arm-swing (`0xB0..0xB3`); Phase 0 airborne `8×16` seed pod (`gfx_id = 0x5C`, `z = 10` px, `vel_z = +32`, `vel = 192`, `g = 28`; Gale `z = 8` px, `vel = 0`); Phase 1 ground burst in `gfxHeaderComp[0x83]` VRAM Bank 1 via 4-byte `[oamFlags, tile_base, counter1, sfx]` table (`07:4E4A` S / `07:4EA0` A): Ember (`0x20`, `0x0A, 0x06, 58t, SFX 0x72`, spark->flame loop, torch `0x08->0x09` & sapling `0x1000`), Scent (`0x21`, `0x0B, 0x3C, 300t` w/ 60t blink, `SFX 0x85`, 2-frame cloud, enemy lure), Pegasus (`0x22`, `0x09, 0x18, SFX 0x72`, `480`-tick `1.5×` speed + 9t sparkle burst + `0x1A` 3-frame dust), Gale (`0x23`, `0x08..=0x0B` 4t palette shimmer `07:4F23`, `0x28, 50t, SFX 0x90`, 2-frame tornado), Mystery (`0x24`, `0x08, 0x18, SFX 0x7B`, 9t green sparkle + random effect).

---

## 6. Oracle Script Bytecode VM, NPC Script Tables & Shop Tables
- **Script Interpreter Trampolines (Bank `00`):**
  - **Seasons (`AZ7E`):** `runScript` (`00:250C`), `loadScript` (`00:24FE`), `setHighTextIndex` (`00:24F5`), `executeScript` (`00:24D2` -> Bank **`0x0B`**, `0B:4000` dispatcher, 125-entry `0x80..=0xFC` opcode jump table at **`0B:4009..0B:4102`**).
  - **Ages (`AZ8E`):** `runScript` (`00:2552`), `loadScript` (`00:2544`), `setHighTextIndex` (`00:253B`), `executeScript` (`00:2518` -> Bank **`0x0C`**, `0C:4000` dispatcher, 125-entry `0x80..=0xFC` opcode jump table at **`0C:4009..0C:4102`**).
- **Shared Script Bytecode ISA (`0B:4000` S / `0C:4000` A):**
  - `0x00` = `scriptend` (returns `carry = 1`); `0x01..=0x7F <lo>` = 2-byte big-endian `jump` (`0B:419D`).
  - `0x80`/`0x81` (`setstate`/`setstate2`), `0x83` (`loadscript`), `0x84`/`0x85`/`0xE6` (`spawninteraction`/`spawnenemy`/`spawnenemyhere`), `0x88` (`setcoords`), `0x89`/`0x8A`/`0x8B`/`0x8C`/`0x96` (`setangle`/`turntofacelink`/`setspeed`/`move_wait`/`setangleandanimation`), `0x97` (`runscript_settext` -> jumps to standard talk loop `0B:45D9` S / `0C:45F0` A), `0x98`/`0x99`/`0x9A`/`0x9C`/`0x9D`/`0x9F` (`showtext`/`checktext`/`settextid`/`showloadedtext`/`showtextdifferentforlinked` — note `0B:42B0`: reads 1 byte if `$D_70 != 0` high text index is set, else 2 bytes!), `0x9B`/`0x9E`/`0xEB` (`makeabuttonsensitive`/`checkabutton`/`initcollisions`), `0xB0`/`0xB1`/`0xCD..0xCF` (room flags), `0xB5`/`0xB6` (global flags), `0xB8..0xBE` (`lockinput`/`unlockinput`), `0xC0`/`0xC1` (`callscript`/`retscript`), `0xC3` (`jumpiftextopt`), `0xDD`/`0xDE`/`0xDF` (`giveitem`/`jumpifitemobtained`), `0xD7`/`0xF0..0xFC` (`delay`, exact 13-entry tick table at `0B:45CB` S: `[1, 4, 8, 10, 15, 20, 30, 40, 60, 90, 120, 180, 240]`), `0xEC..0xEF` (`moveup`/`moveright`/`movedown`/`moveleft`).
- **Interaction Code & NPC Script Pointer Tables:**
  - `interactionCodeTable`: **`00:3B60`** (S: `<0x5E` B08, `<0x89` B09, `<0xC8` B0A, `<0xD8` B0F, `>=0xD8` B15) / **`00:3B8B`** (A: `<0x3E` B08, `<0x67` B09, `<0x98` B0A, `<0xDC` B0B, `>=0xDC` B10).
  - Seasons generic NPC script table (`Interaction 0x24..=0x3F`, `08:56B5`): **`08:594A`** (2-level pointer table by `id - 0x24` -> `subid & 0x7F` into Bank `0B`, e.g., Horon Village `0x3D` -> `0B:51B3`).
  - Ages Lynna City NPC tables: `Interaction 0x3D` (`08:7E77` -> **`08:7F53`** -> `0C:5D90`), `Interaction 0x44` (`09:54CC` -> **`09:562A`** -> `0C:602B`).
- **Shopkeeper (`Interaction 0x46`) & Shop Items (`Interaction 0x47`, Horon `g3 rA6` & Lynna `g2 r5E`):**
  - High text group `0x0E` (`TX_0E00` greeting, `TX_0E02` = `subid 0x01` 3 Hearts 10R, `TX_0E03` = `subid 0x03` Wooden Shield 30R, `TX_0E04` = `subid 0x04` 10 Bombs 20R, `TX_0E06` insufficient Rupees).
  - Shop item price indices (`RUPEEVAL_*` -> `00:176A`/`00:1791`): **`08:4C93`** (S, 20 entries) / **`09:44BA`** (A, 22 entries).
  - Shop item `[treasure_id, subid]` rewards: **`08:4CCE`** (S) / **`09:44F7`** (A).
- **Inventory Subscreen (`02:554B..02:55B2` S / `02:5581..02:55E8` A):**
  - Exact GBC load order: `gfxHeaderComp[0x08]` (writes item icons & UI tiles to `$8000..$8FFF` unsigned VRAM) + uncompressed `gfxHeader[0x06]` + `gfxHeader[0x04]` + **`paletteHeader[0x0A]`** (olive-green/white Seasons, magenta/white Ages) + submenu tilemaps `gfxHeaderComp[0x09]` (4×4 Equipment grid at `02:5B0B`), `[0x0A]` (Items & Rings), `[0x0B]` (all 8 unique Essences in octagon, `0/4` Heart Piece, and chunky red-and-gold `SAVE` graphic).
  - `treasureDisplayData` (`00:16A5`->`3F:46FE` S / `00:16D6`->`3F:46F8` A): 3-byte upgradable-item override table **`3F:6D63`** (S) / **`3F:6D41`** (A) + 2-byte group pointer table **`3F:6D87`** (S) / **`3F:6D62`** (A) -> 7-byte entries rendered via `02:5CCF`/`02:5CEC` (`tile = c << 1`, `vbk = c >> 7`, `pal = (b + 2) & 7`, `$8000` unsigned addressing).
