# Unified Zelda Oracle Engine — Track-Based Decompilation Roadmap

> **Why Track-Based:** Instead of broad waterfall phases that implement tiny isolated pieces, every track below delivers a **bit-exact, SM83-verified playable loop** scoped to **1–3 focused sessions** (1 fresh session per milestone, zero mega-session compaction).

---

## Completed Foundation (Verified Against Both `AZ7E` & `AZ8E`)
- **ROM & Forensics (`oracle-rom`):** SHA-256 verification, Capcom decompression (modes 0–3), all 4,096 room layouts/tilesets/palettes/animations, Bank `04`/`01` warps, Bank `05` cliff ledges, room object lists, Bank `3F` enemy stats & drops, breakable tiles, OAM metasprites, and `oracle-inspect` CLI (`info`, `banks`, `hex`, `disasm`, `ptrs`, `dump-map`, `objects`, `room`).
- **Widescreen Engine (`oracle-world`, `oracle-render`, `oracle-app`):** Per-room isolated `wgpu` rendering for clash-free true widescreen (16:9/21:9), real ROM-tile border extension, multi-pass compositor (Day/Night lighting, water reflections, cloud shadows, Fog-of-War, CRT), authentic ROM 4-corner HUD + in-game minimap, framed PiP cave/house overlays with live interior NPCs, and `F1` Dev Inspector.
- **Core Simulation (`oracle-sim`):** 60 Hz deterministic multi-room `WorldSim`, exact SM83 `$DB00` Link (`00:1523`) & Enemy (`00:1507`) collisions, Wooden Sword 17-tick ROM animation & breakable-tile cutting, Wooden Shield blocking, vertical-slice enemy AI (Octorok, Moblins, Red/Green Zol, Gel, Keese, Stalfos), and **101 passing tests**.

---

## Active Roadmap (Session-Sized, Bit-Exact Tracks)

### Track A — Bit-Exact Core Link & Interactive World State *(2 Sessions)*
Finish **100% SM83-accurate Link** and persistent world interactivity before building dungeons and scripts on top.
- **Session A1 — Bit-Exact Link Mechanics & Warp Transitions:**
  - Disassemble & implement exact `05:4AC3` `wWarpTransition` spawn/walk-in/stairs-emerge behavior for caves, houses, and dungeons.
  - Fix Bank `06` (`06:5739`) exact directional OAM frames for Wooden Shield (idle & walk, passive vs raised).
  - Implement exact `05:6DF0` cliff-ledge jump sprite + ground shadow OAM + gravity `$20`.
  - Implement exact `05:6E51` pit-center suction + 3-frame Bank `1A` fall animation.
  - Implement exact deep-water drowning (splash animation, ½ heart penalty, safe-land respawn) & shallow-water wading ripples.
- **Session A2 — Persistent Room/Global Flags, Save Slots & Interactive Tiles:**
  - Pushable blocks (`0x1D`/blocks), floor switches, torches/braziers, treasure chests (open animation + item grant), locked doors & small keys.
  - Per-game persistent room flags, global story flags, and native save slot serialization (separate Seasons & Ages campaigns).

### Track B — Dialogue, Menus & Oracle Script Bytecode VM *(2 Sessions)*
Brings NPCs, shops, signs, cutscenes, and equipment management to life in both games.
- **Session B1 — Compressed Text & ROM Font Renderer:**
  - Decode Capcom's Huffman/dictionary text compression tables and 8×8 ROM font tiles in both `AZ7E` and `AZ8E`.
  - Render authentic framed widescreen dialogue boxes (choices, item-get banners, signposts).
- **Session B2 — Oracle Script Bytecode VM & Inventory Subscreen:**
  - Disassemble & implement the Oracle Script VM opcodes (`showtext`, `checkflag`, `setflag`, `giveitem`, `spawn`, NPC movement/dialogue, shop purchases, cutscene locks).
  - Implement interactive equipment/inventory subscreen (assigning items to quick-equip slots).

### Track C — End-to-End Playable Vertical Slice: Opening → Dungeon 1 *(2–3 Sessions)*
Proves every single gameplay subsystem end-to-end by making **Horon Village → Gnarled Root Dungeon (Seasons D1)** and **Lynna City → Spirit's Grave (Ages D1)** 100% playable from start to Essence.
- **Session C1 — Early-Game & D1 Items:**
  - SM83-exact Bombs, Power Bracelet (lifting/throwing pots & bushes), Seed Satchel (Ember/Scent/Pegasus/Gale/Mystery seeds), and Roc's Feather (jumping across pits).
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
