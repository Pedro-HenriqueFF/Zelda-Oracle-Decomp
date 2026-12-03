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

### Controls (Current Prototype)

- **Arrow Keys / WASD:** Move Link (or pan camera in Free-Cam mode)
- **Z / J / Space:** Wooden Sword swing
- **Tab:** Switch active game (Oracle of Seasons / Oracle of Ages)
- **F1:** Toggle `egui` Dev Inspector (warps, groups, seasons/eras, visual toggles)
- **F2:** Toggle Playable Link / Free-Cam Explorer mode
- **M / Esc:** Toggle framed pause/map menu overlay

## Roadmap Status

- [x] **Phase 0:** Cargo workspace, SHA-256 ROM verification, SM83 disassembler & `oracle-inspect` CLI
- [x] **Phase 1:** Clean-room Capcom decompressors, tileset/metatile/room parsers, and true-widescreen `wgpu` World Explorer for both games
- [x] **Phase 2:** Playable Link physics (`$DB00` quadrant collision + corner nudging), warps, ROM-asset HUD & minimaps, framed cave overlays, and atmospheric/CRT compositor scaffold
- [ ] **Phase 3:** Room Object Spawn parser (`oracle-rom`), core `Entity`/`WorldSim` architecture, enemy & pickup sprites, interactive tiles, combat, and multi-room simulation
- [ ] **Phase 4:** Compressed dialogue/text tables, Oracle Script bytecode VM, and Dungeon 1 vertical slices in both games
- [ ] **Phase 5:** 4-channel GBC APU synthesizer & Capcom sound sequencer (`oracle-audio`)
- [ ] **Phase 6:** Native Linked Game & Secrets system, modding API, and visual polish pass
