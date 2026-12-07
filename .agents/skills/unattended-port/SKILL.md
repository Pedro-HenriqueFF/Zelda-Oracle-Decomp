---
name: unattended-port
description: >-
  Unattended /goal orchestrator and independent adversarial reviewer workflow for
  SM83-exact porting of Zelda Oracle of Seasons (AZ7E) and Oracle of Ages (AZ8E)
  using the self-enforcing differential loop (`xtask verify`, `gbc_oracle.py`, and
  computed `docs/coverage.toml`).
---

# Unattended Port & Adversarial Reviewer Skill

Use this skill for unattended `/goal` or overnight porting runs on `auto/<scope>` branches.

---

## 1. Branch & Safety Rules
1. Always work on a dedicated branch `auto/<scope>` (never force-push, never commit `.gbc`, `.state`, `dumps/`, or `.venv/`).
2. Make **one atomic, `clippy`- and test-clean commit per ported item/mechanic/enemy**.
3. Never merge into `main` or `git push` unless the user explicitly requested it.
4. Never manually set `trace-verified` in `docs/coverage.toml` — `trace-verified` is computed solely by `oracle-inspect coverage --sync` from passing dual-ROM scenarios in `tests/scenarios/*.json`.
5. **Protected-Files Gate Guard:** On `auto/*` branches, `cargo run -p xtask -- verify` enforces a hard git diff guard against `main` blocking any edits to `xtask/`, `crates/oracle-sim/tests/diff_oracle.rs`, `crates/oracle-rom/src/coverage.rs`, `tools/gbc_oracle.py`, or any **pre-existing** `tests/scenarios/*.json`. Adding **new** scenario JSON files is allowed.

---

## 2. Ledger Selection Rule
1. Run `cargo run -p oracle-rom --bin oracle-inspect -- coverage --status`.
2. Inspect `docs/coverage.toml` and select the **lowest-dependency `todo` entry** (skipping any `blocked` entry) in priority order:
   - Core mechanics / shared helpers (`mechanics`)
   - Projectiles / parts (`parts`) required by enemies or items
   - Enemies (`enemies`) / Items (`items`)
   - Interactions (`interactions`) / Script opcodes (`script_opcodes`)
   - Dungeons (`dungeons`) / Audio (`audio`) / Game flow (`game_flow`)
3. Never pick an item whose prerequisites (e.g. a spawned `Part` or shared `ecom_*` helper) are still `todo` unless porting both together in a clean, bounded scope.

---

## 3. Worker Loop (Per Ledger Entry)
Execute these 8 steps in exact order for each selected entry:

1. **Disassemble Both ROMs (`AZ7E` + `AZ8E`):**
   - Look up `seasons_addr` and `ages_addr` in `docs/coverage.toml` and check `docs/ROM_SPEC.md` first.
   - Disassemble both routines via `oracle-inspect disasm --game seasons ...` and `--game ages ...` (or inspect `dumps/asm/{seasons,ages}_bankXX.asm`).
   - Record every state, timer, speed, hitbox, collision probe, RNG call, and side-effect table.
2. **Document Verified Facts in `docs/ROM_SPEC.md`:**
   - Append the verified `BB:AAAA` addresses, tables, and invariants for both `AZ7E` and `AZ8E`.
3. **Port SM83-Exact Behavior in Rust:**
   - Implement in `crates/oracle-sim` (and `crates/oracle-rom` / `crates/oracle-render` if new ROM tables or metasprite/UI decoding are needed).
   - Zero heuristic/approximated physics, zero `unsafe`, zero placeholder constants.
4. **Author Declarative Dual-ROM Scenario (`tests/scenarios/<name>.json`):**
   - Specify `covers: ["<category>.<id>", ...]`, both `seasons` and `ages` (`warp` + `inject` + `inputs`), `diff` checks (`check_rng`, `check_enemies`, `check_parts`, `check_link_pos`, etc.), and explicit `unmapped_allowlist`.
   - Choose a real room in both `AZ7E` and `AZ8E` where the target entity/mechanic is active.
5. **Sync Ledger & Run Single Verification Gate:**
   - `cargo run -p oracle-rom --bin oracle-inspect -- coverage --sync`
   - `cargo run -p xtask -- verify --regenerate-traces`
6. **Mandatory Full-Composite Visual Gate (if sprites, metasprites, HUD, or UI changed):**
   - Render the full composite PNG to `target/visual_gate/` for **both** `AZ7E` and `AZ8E` and inspect both PNGs with `read_file`.
7. **Per-Item Fresh Adversarial Review (Before Commit):**
   - Launch a fresh read-only `research` subagent on the uncommitted diff to spot-check 1–2 cited `BB:AAAA` addresses against actual `oracle-inspect disasm` output in both ROMs, confirm the scenario actually exercises the declared `covers`, confirm zero placeholder physics/synthetic UI, and confirm zero gate tampering (`xtask` / `diff_oracle.rs` / `coverage.rs` / `gbc_oracle.py` / existing scenarios untouched).
   - Fix any reviewer finding before committing.
8. **Atomic Commit:**
   - Verify `git status --short` contains no ROMs/dumps/states, then commit on `auto/<scope>` with a clear message citing the `BB:AAAA` addresses, scenario name, and reviewer verdict.

---

## 4. 3-Strike Retry, `blocked` Protocol & Stop Conditions
If `cargo run -p xtask -- verify` fails on a scenario or unit test:
- **Attempt 1–2:** Re-read the SM83 disassembly and PyBoy trace diff; fix the exact instruction-level mismatch.
- **Attempt 3 (3-Strike Limit):** If a third attempt still fails or reveals an external blocker (missing subsystem dependency, undocumented hardware/interrupt side effect, or ROM bank parser gap):
  1. Mark the entry `blocked` with a concise, actionable failure note:
     `cargo run -p oracle-rom --bin oracle-inspect -- coverage --set <category>.<id> blocked --notes "Blocked after 3 attempts: <exact frame & field mismatch or missing dependency>"`
  2. Revert any partial broken code on that entry, verify `cargo run -p xtask -- verify` passes for all remaining scenarios, and move on to the next `todo` item.
- **Stop Conditions (Halt & Write Run Log):**
  - **Consecutive-Blocked Circuit Breaker:** Stop immediately and write `docs/run_logs/YYYY-MM-DD_<scope>.md` if **3 consecutive items** are marked `blocked` (indicates a shared subsystem or infrastructure gap).
  - **Scope / Item Budget:** Respect any explicit scope or item limit given for the run and stop cleanly once all in-scope `todo` items are resolved or `blocked`.

---

## 5. Independent Adversarial Reviewer Checklist
Every item is reviewed **before commit** by a fresh read-only subagent, and again before merging `auto/<scope>`:
- [ ] **Gate Integrity:** No protected files (`xtask/`, `diff_oracle.rs`, `coverage.rs`, `gbc_oracle.py`, or pre-existing `tests/scenarios/*.json`) were modified on `auto/*`.
- [ ] **ROM Byte Spot-Check:** Every newly cited `BB:AAAA` address in `docs/ROM_SPEC.md` and code comments matches actual `oracle-inspect disasm` / `hex` output in **both** `AZ7E` and `AZ8E`.
- [ ] **Dual-ROM Scenario Coverage:** Every `trace-verified` entry is backed by a passing scenario in `tests/scenarios/*.json` covering both `seasons` and `ages` with non-trivial liveness assertions.
- [ ] **Zero Placeholder Physics or Synthetic UI:** No heuristic timers, approximate speeds, or hand-drawn UI shapes exist in the diff.
- [ ] **Visual Gate:** If any sprite/UI code changed, `target/visual_gate/` PNGs for both ROMs were inspected via `read_file`.
- [ ] **Single Gate Green:** `cargo run -p xtask -- verify` exits `0` cleanly (traces, `clippy -D warnings`, `cargo test --workspace -q` with `ORACLE_REQUIRE_TRACES=1`, and computed coverage check).

---

## 6. Morning Run-Log Format (`docs/run_logs/YYYY-MM-DD_<scope>.md`)
Write a concise summary at the end of an unattended run:
```markdown
# Unattended Port Run — YYYY-MM-DD (<scope>)
- **Branch:** `auto/<scope>`
- **Stop Reason:** `<scope complete | 3 consecutive blocked | budget reached>`
- **Gate:** `cargo run -p xtask -- verify` -> PASS / FAIL
- **Promoted to `trace-verified`:** `<cat>.<id>` (commits `<sha>`, scenario `tests/scenarios/<name>.json`, reviewer: PASS)
- **Marked `blocked`:** `<cat>.<id>` — `<reason>`
- **Coverage Delta:** `<old%>` -> `<new%>` (`<N>` trace-verified)
- **Next Recommended `todo`:** `<cat>.<id>`
```
