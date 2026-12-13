# Unified Zelda Oracle Engine — Agent & Developer Guide

## Mission
Clean-room, **bit-exact** native PC engine written in **Rust** hosting both *The Legend of Zelda: Oracle of Ages* (`AZ8E`) and *The Legend of Zelda: Oracle of Seasons* (`AZ7E`) inside a single application:
- **Bit-Exact Base Mechanics:** Every base-game physics rule, animation frame, hitbox, warp transition, script opcode, enemy AI, and drop rate must match the original GBC ROMs (`AZ7E` & `AZ8E`) 1:1.
- **Authentic Dual-Game Flow:** Each game keeps its own separate campaign, progression, and save slots, with the original **Linked Game & Secrets** system implemented natively (direct save linking + classic password compatibility).
- **True Widescreen & Living World:** Arbitrary aspect ratios (16:9, 21:9, etc.) with per-room tileset & palette isolation, continuous world coordinates, active multi-room simulation, seamless border extension past map edges, and Fog-of-War for unexplored areas.
- **Modern Visual & UX Enhancements:** Toggleable multi-pass `wgpu` compositor (dynamic lighting + day/night cycle, water reflections, drifting cloud shadows, corner-anchored ROM HUD, framed cave/house/menu overlays, optional CRT filter) layered cleanly on top of bit-exact gameplay.

## Hard Rules
1. **No Copyrighted Assets in Git:** Never commit `.gbc` ROM files or extracted raw tiles/music/text. All game assets are read directly from the user's local `.gbc` ROMs at runtime.
2. **SM83-First, Zero-Approximation Discipline:**
   - Before implementing **any** base-game mechanic, **disassemble the exact SM83 routine in both `AZ7E` and `AZ8E`** using `oracle-inspect` (and check `docs/ROM_SPEC.md` first so already-verified addresses are never re-derived).
   - **Pre-Disassembled Bank Dumps & Headless GBC Oracle:** Core engine banks (`00`, `05`, `06`, `07`, `3F`) can be dumped to git-ignored `dumps/asm/{seasons,ages}_bankXX.asm` via `oracle-inspect dump-bank` for fast full-bank searching (`grep`/read), and versioned `tools/gbc_oracle.py` (pinned in `tools/requirements.txt`) captures ground-truth `160×144` GBC frames, warped room states, & WRAM/OAM traces (`$D000`, `$FE00`) for side-by-side verification.
   - **Never guess metatile, sprite, or table IDs:** always verify metatile IDs against real rooms (`oracle-inspect room`), Bank `05`/`06` tables, and visually inspect decoded tileset sheets (`oracle-inspect tileset --game <seasons|ages> --group <g> --room <r> --out <scratch.png>`) in **both** `AZ7E` and `AZ8E` before referencing any tile ID in code or tests.
   - **Zero-Synthetic-UI Rule:** Never hand-draw UI shapes, cursors, badges, or placeholder text (`draw_corner_cursor`, synthetic `"SAVE"`, etc.) whenever the ROM has a tilemap, tile, or OAM sprite for it — always disassemble the Bank `02`/`06` draw routine first and decode the authentic ROM tiles & palettes (`$8000` vs `$8800` VRAM addressing verified).
   - **Mandatory Full-Composite Visual Gate:** Before reporting any UI, menu, HUD, or sprite change as complete, dump and visually inspect the **final composite rendered PNG** (with all items, badges, text, and cursors drawn together, not just backgrounds) to `target/visual_gate/` (or `ORACLE_VISUAL_OUT`) for **both** `AZ7E` and `AZ8E` using `read_file` to catch mismatches before the user ever launches the app.
   - **Differential WRAM/OAM Verification:** Verify base-game mechanics against PyBoy traces (`tools/gbc_oracle.py`) using `WorldSim` in `ParityMode` for both `AZ7E` and `AZ8E` before marking any entry `trace-verified`.
   - Never substitute placeholder physics, animations, or hardcoded nudges when the real GBC ROM specifies exact tables/states.
   - External community specs may be consulted only to confirm tricky compression/bytecode formats—never copy third-party code verbatim.
3. **Respect Crate Boundaries:**
   - `crates/oracle-rom`: Pure ROM loading, SHA-256 verification, decompression, data parsers, and SM83 inspection tools. **Zero** GPU, windowing, or audio dependencies.
   - `crates/oracle-world`: World/room chunk grid, streaming window, collision queries, room boundary policies (`Seamless`, `SoftClamp`, `Portal`), and save/link state.
   - `crates/oracle-sim`: Deterministic 60 Hz fixed-timestep simulation (Link physics, entities, items, combat, Oracle Script VM). Must remain **headless-testable** with no GPU dependency.
   - `crates/oracle-render`: `wgpu` widescreen renderer, per-room palette/tileset atlases, HUD, and debug overlays.
   - `crates/oracle-audio`: 4-channel GBC APU synthesizer + Capcom sound sequencer outputting via `cpal`.
   - `crates/oracle-app`: Desktop launcher (`winit` + `egui` F1 dev inspector) wiring everything together.
4. **Always Test Against Real Data from Both ROMs:**
   - Every parser or simulation change must be verified with automated tests loading **actual rooms/tables** from **both** Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`)—do not rely solely on synthetic mocks.
5. **Coverage Ledger & Documentation Discipline:**
   - Maintain `docs/coverage.toml` via `oracle-inspect coverage --status`, `oracle-inspect coverage --set <category>.<id> <todo|implemented|blocked> [--notes "..."]`, and `oracle-inspect coverage --sync` (note: `--init` preserves existing statuses/notes unless `--force` is passed). **`trace-verified` is computed solely from passing dual-ROM scenarios in `tests/scenarios/*.json`** and enforced by `cargo run -p xtask -- verify` (manual `--set ... trace-verified` is rejected).
   - Record every newly verified SM83 routine, table address, and invariant in `docs/ROM_SPEC.md`.
   - Keep `docs/ROADMAP.md` and `README.md` current after every completed session/milestone.
6. **Autonomy & Reviewer Hygiene (Unattended Runs):**
   - Follow `.agents/skills/unattended-port/SKILL.md` for unattended `/goal` runs on `auto/<scope>` branches: one atomic, `xtask verify`-clean commit per item/mechanic, 3-strike `blocked` status on stubborn failures, and morning run logs in `docs/run_logs/`.
   - Before merging or completing a milestone, run an independent adversarial review verifying SM83 citations against actual ROM bytes, both ROMs, visual gates (`target/visual_gate/`), and zero placeholder physics.
7. **Multi-Session & Token-Efficiency Hygiene:**
   - **Strict 1-Milestone Sessions:** Scope each conversation to **one focused session milestone** (1–2 enemies or ~10–15 turns / ~100k–150k tokens), then start a fresh session or run `/compact`. Batch 2–3 similar simple enemies into one focused session instead of repeating full workspace discovery.
   - **Pre-Scoped Prompts & Lean ROM Reads:** Check `docs/ROM_SPEC.md` first before disassembling, read only targeted line ranges of `dumps/asm/*.asm` (never whole banks), and batch ROM inspection lookups.
   - **Fast Iteration, Single Final Gate:** Use quiet targeted checks (`cargo test -p oracle-sim -q` or `cargo test -p oracle-sim --test diff_oracle <filter> -q`) while iterating, and run `cargo run -p xtask -- verify` **once** at the end before committing. Do not regenerate PyBoy traces unless a scenario or `tools/gbc_oracle.py` changed.
   - **Visual-Gate Subagent Isolation:** In sessions past ~100k–150k tokens (or bulk visual audits), never load `.png` screenshots directly into the main session; delegate `target/visual_gate/*.png` inspection to a short `research` subagent (`Model: "flash"`) returning text-only findings so images don't bloat prompt history or break cache.
   - **Model-Tiering / Execution Split:** Reserve stronger models for SM83 disassembly, state-machine design, and `diff_oracle` desync debugging; delegate well-specified, compiler/test-verified edits, unit tests, and boilerplate to faster/cheaper execution models.

## Key Reference Docs
- `docs/ROM_SPEC.md` — Verified SM83 routines, ROM table addresses, and hardware invariants for both `AZ7E` and `AZ8E`.
- `docs/ROADMAP.md` — Track-based, session-sized decompilation roadmap (Tracks A–F).
- `docs/coverage.toml` — Machine-readable ROM-generated coverage ledger (`oracle-inspect coverage --status`).

## Verification Commands
- `cargo run -p xtask -- verify` — Single verification gate: ensures PyBoy traces exist/up-to-date, runs `cargo clippy --workspace --all-targets -- -D warnings`, runs `cargo test --workspace -q` with `ORACLE_REQUIRE_TRACES=1`, and checks computed `docs/coverage.toml` consistency.
- `cargo test --workspace -q` — Runs all unit & real-ROM E2E tests (quiet output).
- `cargo clippy --workspace --all-targets -- -D warnings` — Ensures clean, warning-free idiomatic Rust.
- `cargo run -p oracle-rom --bin oracle-inspect -- --help` — Runs the built-in ROM forensics & SM83 disassembler CLI.
