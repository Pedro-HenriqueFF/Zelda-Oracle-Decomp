# Unified Zelda Oracle Engine — Agent & Developer Guide

## Mission
Clean-room native PC engine written in **Rust** hosting both *The Legend of Zelda: Oracle of Ages* (`AZ8E`) and *The Legend of Zelda: Oracle of Seasons* (`AZ7E`) inside a single application:
- **Authentic Dual-Game Flow:** Each game keeps its own separate campaign, progression, and save slots, with the original **Linked Game & Secrets** system implemented natively (direct save linking + classic password compatibility).
- **True Widescreen & Living World:** Arbitrary aspect ratios (16:9, 21:9, etc.) with per-room tileset & palette isolation, continuous world coordinates, active multi-room simulation, seamless border extension past map edges, and Fog-of-War for unexplored areas.
- **Modern Visual & UX Enhancements:** Multi-pass `wgpu` compositor with dynamic lighting + day/night cycle, water reflections, drifting overworld cloud shadows, corner-anchored modern HUD, framed cave/house/menu overlays over the live overworld, and an optional CRT TV post-process filter.

## Hard Rules
1. **No Copyrighted Assets in Git:** Never commit `.gbc` ROM files or extracted raw tiles/music/text. All game assets are read directly from the user's local `.gbc` ROMs at runtime.
2. **Respect Crate Boundaries:**
   - `crates/oracle-rom`: Pure ROM loading, SHA-256 verification, decompression, data parsers, and SM83 inspection tools. **Zero** GPU, windowing, or audio dependencies.
   - `crates/oracle-world`: World/room chunk grid, streaming window, collision queries, room boundary policies (`Seamless`, `SoftClamp`, `Portal`), and save/link state.
   - `crates/oracle-sim`: Deterministic 60 Hz fixed-timestep simulation (Link physics, entities, items, combat, Oracle Script VM). Must remain **headless-testable** with no GPU dependency.
   - `crates/oracle-render`: `wgpu` widescreen renderer, per-room palette/tileset atlases, HUD, and debug overlays.
   - `crates/oracle-audio`: 4-channel GBC APU synthesizer + Capcom sound sequencer outputting via `cpal`.
   - `crates/oracle-app`: Desktop launcher (`winit` + `egui` F1 dev inspector) wiring everything together.
3. **Always Test Both ROMs:** Any parser or engine change must be verified against **both** Oracle of Ages (`AZ8E`) and Oracle of Seasons (`AZ7E`).
4. **Clean-Room Discipline:** Prefer inspecting the two local `.gbc` files directly using our `oracle-inspect` CLI. External community documentation (e.g., ZeldaHacking specs) may be consulted only to confirm tricky compression/bytecode specs—never copy third-party code verbatim.

## Verification Commands
- `cargo test --workspace` — Runs all unit tests (including full-ROM integrity checks when the `.gbc` files are present in the workspace root).
- `cargo clippy --workspace --all-targets` — Ensures clean, warning-free idiomatic Rust.
- `cargo run -p oracle-rom --bin oracle-inspect -- --help` — Runs the built-in ROM forensics & SM83 disassembler CLI.
