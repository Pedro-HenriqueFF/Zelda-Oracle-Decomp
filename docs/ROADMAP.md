# Unified Zelda Oracle Engine — Track-Based Decompilation Roadmap

> **Why Track-Based:** Instead of broad waterfall phases that implement tiny isolated pieces, every track below delivers a **bit-exact, SM83-verified playable loop** scoped to **1–3 focused sessions** (1 fresh session per milestone, zero mega-session compaction).

---

## Completed Foundation (Verified Against Both `AZ7E` & `AZ8E`)
- **ROM & Forensics (`oracle-rom`):** SHA-256 verification, Capcom decompression (modes 0–3), all 4,096 room layouts/tilesets/palettes/animations, Bank `04`/`01` warps, Bank `05` cliff ledges, room object lists, Bank `3F` enemy stats & drops, breakable tiles, OAM metasprites, and `oracle-inspect` CLI (`info`, `banks`, `hex`, `disasm`, `ptrs`, `dump-map`, `objects`, `room`).
- **Widescreen Engine (`oracle-world`, `oracle-render`, `oracle-app`):** Per-room isolated `wgpu` rendering for clash-free true widescreen (16:9/21:9), real ROM-tile border extension, multi-pass compositor (Day/Night lighting, water reflections, cloud shadows, Fog-of-War, CRT), authentic ROM 4-corner HUD + in-game minimap, framed PiP cave/house overlays with live interior NPCs, and `F1` Dev Inspector.
- **Core Simulation (`oracle-sim`):** 60 Hz deterministic multi-room `WorldSim`, exact SM83 `$DB00` Link (`00:1523`) & Enemy (`00:1507`) collisions, `05:4AC3` warp spawn & walk-in/stairs/drop-in choreography, Bank `06` passive/raised Wooden Shield, wall-pushing & item hold-up (`1A:4DA0`/`4DE0`) OAM frames, `05:6DF0`/`05:5A3B` cliff-ledge jump (`v0=$180`, gravity `$20`, jump sprite + ground shadow), `05:5DD9` pit-center suction + 3-frame Bank `1A` pit-fall animation, `05:7BAD`/`05:7C6E` deep-water drowning & shallow-water (`0x11`) wading ripples, authentic GBC `OBJ[5]`/`OBJ[2]` hit-flash palette cycling, smooth 16 px sliding pushable blocks, floor switches, torches, real ROM `chestData`/`treasureObjectData` chests, Bank `06` signposts, locked doors/keyblocks, persistent `wRoomFlags`/`wGlobalFlags` & binary `SaveSlot`s, Capcom compressed ROM text + Bank `1C` 8×16 font framed dialogue boxes, headless Oracle Script Bytecode VM (`0B:4000` S / `0C:4000` A) + live NPC dialogue & shop purchase flow, authentic ROM-font/icon interactive Equipment & Inventory Subscreen, Wooden Sword 17-tick ROM animation & breakable-tile cutting, vertical-slice enemy AI + fluttering Fairies, and **116 passing tests**.

---

## Active Roadmap (Session-Sized, Bit-Exact Tracks)

### Track A — Bit-Exact Core Link & Interactive World State *(2 Sessions)*
Finish **100% SM83-accurate Link** and persistent world interactivity before building dungeons and scripts on top.
- **Session A1 — Bit-Exact Link Mechanics & Warp Transitions *(Completed)*:**
  - [x] Disassembled & implemented exact `05:49DF`/`05:4AC3` (S) & `05:4A26`/`05:4B0A` (A) `wWarpTransition` spawn/walk-in/stairs-emerge/drop-in choreography for caves, houses, and dungeons.
  - [x] Fixed Bank `06` (`06:5739` S / `06:59B1` A) exact directional OAM frames for Wooden Shield (all 4 directions, idle & walk, passive `1A:4400..4540` vs raised `1A:4600..47C0`, unflipped `oam=00`).
  - [x] Implemented exact `05:6DF0`/`05:5A3B` cliff-ledge jump sprite (`Anim 0x19`, `1A:58C0/58E0/5900`) + ground shadow OAM + gravity `$20` (`v0 = $180`, 24-tick arc).
  - [x] Implemented exact `05:5DD9` pit-center suction + 3-frame Bank `1A` fall animation (`Anim 0x0D`, `16+10+10 = 36` ticks, `1A:4100/4140/4160`).
  - [x] Implemented exact `05:7BAD` (S) / `05:7C6E` (A) deep-water drowning (2-frame Bank `1A` splash `1A:4F40/4F60`, ½ heart penalty, `60`-tick invuln, safe-land respawn) & shallow-water wading ripples.
- **Session A2 — Persistent Room/Global Flags, Save Slots, Combat Polish & Interactive Tiles *(Completed)*:**
  - [x] Disassembled & implemented authentic GBC hit-flash palette cycling (`05:4237` Link `OBJ[5]`, `00:2EB2` S / `00:2ED1` A Enemy `OBJ[5]`/`OBJ[2]`, 4-tick cadence) replacing multiplicative red tint.
  - [x] Audited `$F6` (`10:607B`/`10:608A`) & `$F7` (`11:5A37` S / `12:572D` A) enemy spawn collision rules and pre-loaded streamed room chunks so ground monsters never spawn stuck inside walls or cliff tiles.
  - [x] Implemented Link Bank `06` pushing sprites (`0x5C..0x5F`, `0x88..0x8B`), pushable blocks (`0x18..=0x1D`, 16-tick delay + 16 px slide), floor switches (`0x0C`->`0x0B`), torches (`0x08`->`0x09` + live point lights), treasure chests (`0xF1`->`0xF0` + item grant), and locked doors (`0x70..=0x73`) / keyblocks (`0x1E`) + small key consumption.
  - [x] Implemented per-game persistent `wRoomFlags` (`00:09A8` S / `00:09CC` A 4-page layout), 128 global story flags (`wGlobalFlags`), and checksummed native binary `SaveSlot` serialization (separate Seasons & Ages campaigns).
  - [x] Added toggleable F1 Dev Inspector Interactive Mechanics Debug Sandbox (Overworld & Dungeon presets using real ROM tilesets/metatiles for both Seasons & Ages).

### Track B — Dialogue, Menus & Oracle Script Bytecode VM *(2 Sessions)*
Brings NPCs, shops, signs, cutscenes, and equipment management to life in both games.
- **Session B1 — Compressed Text & ROM Font Renderer *(Completed)*:**
  - [x] Disassembled & implemented Capcom's compressed ROM text decoder (`3F:4F88`/`3F:5713` S, `3F:4F59`/`3F:56E4` A: pointer tables, dictionary groups `0..=3`, color codes, substitutions, choices) and authentic Bank `1C` 8×16 ROM font (`1C:4720`/`4000`/`4600`) in both `AZ7E` and `AZ8E`.
  - [x] Built framed widescreen GBC dialogue & item-get box renderer (`oracle-render::DialogueState`) with typewriter reveal, fast-forward, pagination, and choice cursors using only authentic ROM font glyphs.
  - [x] Wired Bank `06` signpost reading (`0xF2`, `06:7552` S / `06:7784` A) and real ROM `chestData` (`15:4F6C` S / `16:5108` A) + `treasureObjectData` (`15:5129` S / `16:5332` A) chest rewards, Link 1-hand/2-hand item hold-up poses (`1A:4DA0`/`4DE0`), and item-get banners.
- **Session B2 — Oracle Script Bytecode VM & Inventory Subscreen *(Completed)*:**
  - [x] Disassembled & implemented the Capcom Oracle Script bytecode interpreter (`00:250C`/`0B:4000` S, `00:2552`/`0C:4000` A), NPC script pointer tables (`08:594A` S, `08:7F53`/`09:562A` A), and Shop Item tables (`08:4C93`/`08:4CCE` S, `09:44BA`/`09:44F7` A) in `oracle-rom` + headless `oracle-sim::script_vm`.
  - [x] Wired live A-press NPC dialogue & shop purchase flow (`TX_0E__` Yes/No prompts, rupee check, `TX_0E06`, reward grant) in `WorldSim` and `oracle-app` for overworld villagers and interior shopkeepers.
  - [x] Replaced placeholder pause menu with an interactive framed `InventorySubscreen` (`oracle-render::inventory`) using only authentic `Interaction 0x60` ROM item icons and Bank `1C` ROM font (zero system/TTF fonts), showing equipment, Essences, Dungeon Map/Compass/Boss Key, and A/B quick-equip slot assignment.

### Track C — End-to-End Playable Vertical Slice: Opening → Dungeon 1 *(2–3 Sessions)*
Proves every single gameplay subsystem end-to-end by making **Horon Village → Gnarled Root Dungeon (Seasons D1)** and **Lynna City → Spirit's Grave (Ages D1)** 100% playable from start to Essence.
- **Session C1 — Early-Game & D1 Items *(Completed)*:**
  - [x] Disassembled & implemented SM83-exact Bombs (`07:533D`/`07:5386`/`07:53A3`/`07:543C`/`07:551F`/`07:61A0`/`07:4C1B` S, `07:54A0`/`07:559F`/`07:6482`/`07:64BA`/`07:64D2` A: auto-lift `07:5386`, `116`-tick fuse, throw with `07:6220`/`07:6270` ground bounce, `±20` px blast, `07:543C` `tile_base = 0x0C` `35`-tick explosion, `BOMB_WEAPON_MASK = 0x0010` breaking cracked walls/blocks), Power Bracelet (`06:4F26`/`07:6048` S, `06:50E6`/`07:62C6` A: `12`-tick grab, Bank `1A` grab/carry sprites, `Anim 0x16` 8-tick throw `06:5CC8`, `384` subpx/tick throw & shatter drops), Seed Satchel (all 5 Mystical Seeds `0x20..=0x24` with `07:4CCF` pod drop arc + `07:4E4A` `gfxHeaderComp[0x83]` VRAM Bank 1 bursts, including Ember torch `0x08->0x09` ignition & `0x1000` sapling burning), and Roc's Feather (`06:5134` S / `06:52F3` A: `v0=$1E0`, `30`-tick arc, airborne pit/water immunity).
  - [x] Wired dynamic `LinkInventory` A/B quick-equip slot execution (`oracle-sim` + `oracle-app`), authentic ROM HUD A/B icons + Bomb/Seed ammo digits, and real-ROM E2E + visual composite gate tests (`target/visual_gate/`).
- **Autonomy & Differential Verification Harness *(Completed)*:**
  - [x] Replaced custom RNGs in `oracle-sim` with bit-exact Bank `00` HRAM RNG (`OracleRng`, `$FF94/$FF95`, `00:041A` S / `00:043E` A), added GBC `$Dx00`-aligned `Entity` fields, single-room `ParityMode`, and exact Bank `05` 8-point wall probe + full-speed corner-nudge (`05:5C88`/`05:5D00` S, `05:5D97`/`05:5E0F`/`05:5E8D` A `$DB/$EE` filter).
  - [x] Extended `tools/gbc_oracle.py` (PyBoy save-state/WRAM injection + JSON trace capture) and `crates/oracle-sim/tests/diff_oracle.rs`, passing tick-by-tick differential parity across all 8 traces on both `AZ7E` and `AZ8E` (`walk_nudge`, `rocs_feather`, `bomb_throw`, `rng_shovel`).
  - [x] Fixed legacy enemy IDs (`0x0B` Leever, `0x12` Gibdo, `0x1B` Spiny Beetle, `0x31` Stalfos, `0x34` Zol, `0x3D` Sword Moblin, `0x43` Gel) and added ROM-generated `docs/coverage.toml` + `oracle-inspect coverage --init / --set / --status` (**132 passing workspace tests**).
- **Session C2 — D1 Dungeon Rooms, Puzzles & Bosses:**
  - Full Seasons D1 (Goriya Bros mini-boss + Aquamentus boss + Fertile Soil Essence) and Ages D1 (Giant Ghini mini-boss + Pumpkin Head boss + Eternal Spirit Essence), including dungeon map/compass/boss key & locked-door progression.

### Track D — Native Audio Engine (`oracle-audio`) *(1–2 Sessions)*
- 4-channel GBC APU synthesizer (2 Pulse, 1 Wave, 1 Noise) outputting via `cpal`.
- Capcom sound driver music & SFX bytecode sequencer decoding directly from both ROMs, wired to all `SimEvent::PlaySfx` and room BGM transitions.

### Track E — Campaign Content Expansion (Iterative, Dungeon-by-Dungeon)
- Remaining items: Rod of Seasons, Harp of Ages, Boomerang, Slingshot, Seed Shooter, Magnet Gloves, Switch Hook, Cane of Somaria, Flippers, Mermaid Suit, Roc's Cape, Ring Box.
- Remaining ~55–65 enemy species, dungeon mini-bosses/bosses, Subrosia, Labrynna Past & Underwater, and Dungeons 2–8 + final towers.

### Track F — Native Linked Game, Secrets, Modding & HD-Retro Polish
- Direct save-slot linking Seasons ↔ Ages + classic GBC password encode/decode compatibility + Twinrova/Ganon finale.
- Data-driven modding hooks and deferred visual polish (exact per-metatile water reflection mask, layered cloud sprites, torch-linked dynamic lights).
