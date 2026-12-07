# Unified Zelda Oracle Engine (Clean-Room Rust Port)

A clean-room native PC engine written in **Rust** for *The Legend of Zelda: Oracle of Seasons* (`AZ7E`) and *The Legend of Zelda: Oracle of Ages* (`AZ8E`), reading all game data directly from user-supplied Game Boy Color `.gbc` ROMs at runtime.

> **Legal Notice:** This repository contains **zero** copyrighted assets, ROMs, graphics, audio, text, or disassembled proprietary source code. You must supply your own legally obtained US/AU Rev 0 `.gbc` ROM files to run the engine.

## Goals & Features

- **Authentic Dual-Game Flow:** Hosts both *Oracle of Seasons* and *Oracle of Ages* in a single application with separate standalone campaigns, progression, and save slots, plus planned native support for the original **Linked Game & Secrets** system.
- **True Widescreen & Living World:** Arbitrary aspect ratios (16:9, 21:9, etc.) with per-room tileset & palette isolation (no GBC VRAM clashes), continuous world coordinates, and multi-room simulation across room boundaries.
- **Clean-Room Rust Architecture:** Pure Rust (`unsafe_code = "forbid"` workspace-wide) powered by `wgpu`, `winit`, `egui`, and `cpal`, with built-in ROM verification and SM83 forensics tooling.
- **Optional Modern Enhancements:** Dynamic lighting & day/night cycle, water reflections, drifting clouds, Fog-of-War, seamless ROM-tile border extension, 4-corner ROM-asset HUD, framed cave/menu overlays, and an optional CRT post-process filter.

## Workspace Architecture

| Crate | Purpose |
| --- | --- |
| `crates/oracle-rom` | Pure ROM loading, SHA-256 verification, Capcom decompression, tileset/room/warp/sprite/HUD parsers, and SM83 inspection CLI (`oracle-inspect`). Zero GPU/window/audio dependencies. |
| `crates/oracle-world` | World & room grid, `$DB00` quadrant collision queries, playable bounds, biome border extension, and Fog-of-War state. |
| `crates/oracle-sim` | Deterministic 60 Hz fixed-timestep simulation (Link movement, corner-nudging, combat, warps, entities). Headless-testable with no GPU dependency. |
| `crates/oracle-render` | `wgpu` widescreen renderer, per-room tileset/palette atlases, sprite & framed cave rendering, and atmospheric/CRT compositor. |
| `crates/oracle-audio` | Planned 4-channel GBC APU synthesizer + Capcom sound sequencer via `cpal`. |
| `crates/oracle-app` | Desktop launcher (`winit` + `egui` `F1` dev inspector) wiring all crates together. |

## Getting Started

### Prerequisites

- Rust toolchain (`rustup` / `cargo`, Rust 1.85+ / Edition 2024 or current stable)
- Your own legally obtained `.gbc` ROM files placed in the repository root:
  - `Legend of Zelda, The - Oracle of Seasons (USA, Australia).gbc` (`AZ7E`, 1 MiB)
  - `Legend of Zelda, The - Oracle of Ages (USA, Australia).gbc` (`AZ8E`, 1 MiB)

### Build & Run

```bash
# Run the desktop application
cargo run -p oracle-app --release

# Run all workspace unit & ROM integrity tests
cargo test --workspace

# Run Clippy lints
cargo clippy --workspace --all-targets -- -D warnings

# Inspect ROM headers, banks, or disassemble SM83 code
cargo run -p oracle-rom --bin oracle-inspect -- --help
```

### Controls (Current Build)

- **Arrow Keys / WASD:** Move Link (or pan camera in Free-Cam mode); push into cliff ledges to leap off
- **Z / J / Space:** Slot A equipped item (Wooden Sword by default; Bombs, Power Bracelet, Seed Satchel, Roc's Feather, etc.)
- **X / K:** Slot B equipped item (Wooden Shield by default; any quick-equipped item from the Inventory Subscreen)
- **Tab:** Switch active game (Oracle of Seasons / Oracle of Ages)
- **F1:** Toggle `egui` Dev Inspector (warps, groups, seasons/eras, visual toggles, collision & entity spawn overlays)
- **F2:** Toggle Playable Link / Free-Cam Explorer mode
- **M / Esc:** Toggle Interactive ROM Inventory & Equipment Subscreen (assign A/B slots & active Mystical Seed)

## Roadmap Status

See [docs/ROADMAP.md](docs/ROADMAP.md) for the full session-sized track roadmap and [docs/ROM_SPEC.md](docs/ROM_SPEC.md) for verified SM83 ROM addresses across both `AZ7E` and `AZ8E`.

- [x] **Foundation (Completed):** Cargo workspace (`unsafe_code = "forbid"`), SHA-256 ROM verification, `oracle-inspect` CLI (`info`, `banks`, `hex`, `disasm`, `dump-bank`, `ptrs`, `dump-map`, `objects`, `room`, `tileset`), all 4,096 room layouts/tilesets/palettes/animations/warps/objects/stats/drops/metasprites, clash-free true-widescreen `wgpu` renderer + compositor + ROM HUD + framed cave PiP overlays, 60 Hz multi-room `WorldSim`, Wooden Sword/Shield combat, and vertical-slice enemy AI.
- [x] **Track A — Bit-Exact Core Link & Interactive World State *(Completed — 108 passing tests)*:** Exact `wWarpTransition` spawn choreography, exact directional shield/push/jump/pit-fall/drowning animations & physics, authentic GBC `OBJ[5]`/`OBJ[2]` hit-flash palette cycling, `$F6`/`$F7` enemy spawn audit, smooth 16 px sliding pushable blocks, floor switches, torches with dynamic lights, chests, locked doors & keyblocks, `wRoomFlags`/`wGlobalFlags`, checksummed binary `SaveSlot` serialization, and F1 Overworld/Dungeon Mechanics Sandboxes.
- [x] **Track B — Dialogue, Menus & Oracle Script Bytecode VM *(Completed — 116 passing tests)*:** Compressed text/dictionary decoder, Bank `1C` ROM font & widescreen dialogue boxes, Oracle Script VM (NPCs, shops, cutscenes), and interactive ROM Inventory & Equipment Subscreen.
- [ ] **Track C — Playable Vertical Slice (Opening → Dungeon 1):**
  - [x] **Session C1 *(Completed)*:** SM83-exact Bombs (fuse, `07:6220` bounce, `07:543C` `tile_base=0x0C` explosion), Power Bracelet (grab/lift/`Anim 0x16` throw/shatter), Seed Satchel (all 5 Mystical Seeds + `07:4E4A` VRAM Bank 1 bursts), Roc's Feather, and A/B quick-equip HUD/subscreen wiring.
  - [x] **Differential Oracle & Coverage Ledger *(Completed — 129 passing tests)*:** Exact Bank `00` HRAM RNG (`OracleRng`), `ParityMode` + exact Bank `05` corner-nudge (`05:5C88`/`05:5D00`), PyBoy WRAM/OAM differential test suite (`diff_oracle.rs`) verified across both `AZ7E` and `AZ8E`, and ROM-generated `docs/coverage.toml` (`oracle-inspect coverage --status`).
  - [ ] **Session C2:** Full playable **Gnarled Root Dungeon (Seasons D1)** and **Spirit's Grave (Ages D1)** (rooms, puzzles, mini-bosses, bosses, Essences).
- [ ] **Track D — Native Audio Engine (`oracle-audio`):** 4-channel GBC APU synthesizer + Capcom music/SFX bytecode sequencer via `cpal`.
- [ ] **Track E — Campaign Content Expansion:** Remaining items, enemies, bosses, Subrosia/Past/Underwater, and Dungeons 2–8.
- [ ] **Track F — Native Linked Game, Secrets, Modding & Visual Polish:** Direct save-slot linking Seasons ↔ Ages, classic password codec, Twinrova/Ganon finale, and HD-retro polish.
