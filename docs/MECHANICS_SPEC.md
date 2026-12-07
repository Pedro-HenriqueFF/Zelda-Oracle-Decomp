# Zelda: Oracle of Seasons & Ages — Complete Bit-by-Bit Mechanics Checklist

> **Purpose:** Exhaustive, incremental checklist of every original GBC mechanic in *Oracle of Seasons* (`AZ7E`) and *Oracle of Ages* (`AZ8E`), specifying exact original behavior so we can implement and verify every system bit-by-bit without approximations.
>
> **Authoritative Weighted Progress Tracker:** See `docs/coverage.toml` (`cargo run -p oracle-rom --bin oracle-inspect -- coverage --status`) for the machine-readable, ROM-generated parity ledger distinguishing `todo`, `implemented`, and `trace-verified` (PyBoy differential) status.
>
> Status Legend: `[x]` Implemented & real-ROM verified | `[~]` Partially implemented | `[ ]` Not yet implemented

---

## 1. Link Core Movement, Physics & Collisions
- [x] **8-Direction Walk & Diagonal Speed:** 1.0 px/tick cardinal (`256` subpx), `~0.707` px/tick diagonal (`181` subpx), 8×8 feet hitbox (`x-4..+3, y-2..+5`), facing preserved on diagonals.
- [x] **Exact `$DB00` Quadrant & 2px-Strip Collision (`00:14FE..00:1559`):** Separate Link (`00:1523`, `0x10` walkable) and Enemy (`00:1507`, `0x10` solid) tables + corner-nudging.
- [x] **One-Way Cliff Ledge Jump (`05:4717`, `05:6DF0`, `05:5A3B`):** Bank `05` per-`collision_type` ledge table (`05:7C9A` S / `05:7D09` A), `v0 = +$180`, gravity `$20`, 24-tick arc, 3-frame `Anim 0x18` front-flip (`1A:4C00..4CA0`), ground shadow OAM.
- [x] **Pit Suction & Falling (`05:5DD9`, `05:4EDC`):** Walk speed halved (`$CCAC = $80`), 4-phase center pull, 36-tick 3-frame Bank `1A` fall (`1A:4100/4140/4160`), ½ heart damage, 60-tick invuln, respawn on `last_safe_pos`.
- [x] **Deep-Water Drowning (`05:436A`, `05:57D9`, `06:5C40`):** Walkable without Flippers -> 28-tick 2-frame splash (`1A:4F40/4F60`), ½ heart damage, 60-tick invuln, respawn on last safe dry tile.
- [x] **Tall Grass (`0x05`: `0xF8`/`0xF9`) & Shallow Water (`0x06`: `0xD0`):** Distinct foot rustle (tall grass) vs wading ripples (shallow water).
- [ ] **Ice Physics (`0x04`):** Momentum/sliding acceleration & deceleration on ice tiles.
- [ ] **Conveyor Belts (`0x12..0x15`):** Directional push on Link & ground enemies.
- [ ] **Ladders & Side-Scrolling 2D Dungeon Sections:** Gravity-based side-view physics, ladder climbing, side-scrolling jumps, Thwomps/spikes.
- [ ] **Swimming & Diving (Zora's Flippers / Mermaid Suit):** Swim speed, A-button boost, B-button dive underwater, diving to underwater maps (Ages).
- [x] **Pushing Against Walls / Pushable Blocks:** Bank `06` pushing sprites (`0x64..0x67` / `0x90..0x93`) when pressing against solid walls/blocks, 16-tick push delay before pushable blocks (`0x18..=0x1D`) slide smoothly 16 px.
- [ ] **Grabbing & Pulling Levers / Statues:** Grab pose, pull-back physics, wall/switch lever extension.
- [ ] **Sword Clink & Hollow Bombable Wall Feedback:** Wall poke clink vs. hollow sound on bombable cracked walls.
- [ ] **Screen-Edge Knockback & Transition Rules:** Exact GBC boundary clamping during knockback vs. room scroll transitions.

## 2. Warps, Room Transitions & World Flow
- [x] **Warp Sources & Destinations (`04:7457`/`04:6D4E` S, `04:759E`/`04:6F5B` A):** `Tile`, `AnyDoorTile` (Bank `01` doorway table), and `RoomEdge` (`04:4722` 4-bit quadrant mask).
- [x] **Warp Arrival Choreography (`05:49DF`/`05:4AC3` S, `05:4A26`/`05:4B0A` A):** `Instant`, `WalkIn` (16 px), `StairsEmerge`, `DropIn`, `WalkOut`, exact `05:4B19` entrance sentinels.
- [ ] **Screen Fade / Iris / Gale Seed / Harp of Ages Warp Effects:** Authentic fade-to-white/black transitions & time-portal/whirlwind animations.
- [ ] **Season Switching (Seasons — Rod of Seasons + Tree Stumps):** Climb stump, swing Rod of Seasons, play seasonal transition animation, reload room tileset/palettes/objects/collisions for Spring/Summer/Autumn/Winter.
- [ ] **Time Travel (Ages — Harp of Ages):** Tune of Echoes (time portals), Tune of Currents (Past -> Present), Tune of Ages (Past <-> Present) with solid-tile safety check.

## 3. Link Equipment & Items
- [x] **Wooden Sword (L1):** 17-tick 4-phase swing (`3+3+8+3`), 2-pose body + 3 px lunge, 8-orientation Bank `1A` blade, Bank `07` hitboxes & tile probes, cutting bushes/grass/flowers.
- [ ] **Sword Spin Attack & Charge:** Hold sword button -> charge sparkle -> 360° spin attack (2× damage) + Sword Beams at full hearts (L2 Noble / L3 Master Sword).
- [x] **Wooden Shield (L1):** Passive (`06:5871`) & raised (`06:5889`) Bank `06` sprites for all 4 directions, front-hemisphere projectile deflection (`SFX 0x58`) & enemy bump.
- [ ] **Iron Shield (L2) & Mirror Shield (L3):** Deflect stronger projectiles / reflect beams.
- [x] **Bombs & Bombchus (Bombs Complete):** Auto-lift (`07:5386`), `116`-tick fuse countdown (`79 + 1` steady/init + `36` flash, PyBoy tick-by-tick verified), throw (`07:61A0` `±1 px` offset) with `07:4C1B` wall probe + `07:6220`/`07:6270` ground bounce, `35`-tick explosion (`tile_base = 0x0C`, `oamFlags = 0x0A`), `±20` px blast radius breaking cracked walls/blocks (`0x0010`), hurting Link & enemies (`SFX 0x6F`). *(Bombchus remain for Track E.)*
- [x] **Power Bracelet (L1) & Power Glove (L2):** Grab (`12` ticks, `0x0001`), lift (pots, bushes, rocks, bombs), walk while carrying (`1A:4040`/`4180`/`41C0`/`5140`), throw (`384` subpx/tick) & shatter with authentic Bank `3F` drops.
- [x] **Seed Satchel (All 5 Seeds):**
  - Ember Seed (burn saplings `0x1000`, light torches `0x08 -> 0x09`, fire damage)
  - Scent Seed (attract enemies for 300 ticks with 60-tick blink, `07:4E4A`)
  - Pegasus Seed (480-tick 1.5× speed boost + dust puffs)
  - Gale Seed (50-tick whirlwind blowing away/damaging enemies, `07:4E4A`)
  - Mystery Seed (random roll among Ember/Scent/Pegasus/Gale)
- [x] **Roc's Feather (L1):** Jump over 1–2 tile pits (`v0=$1E0`, gravity `$20`, 30-tick arc, airborne hazard immunity). *(Roc's Cape mid-air glide remains for Track E.)*
- [ ] **Shovel:** Dig dirt/snow tiles (`0x04`/`0x3A`) for hearts/rupees/rings/secrets.
- [ ] **Boomerang (L1/L2):** Stun enemies, fetch distant pickups, hit switches, L2 steerable flight.
- [ ] **Magnet Gloves (Seasons):** N/S polarity attract/repel metal balls & magnetic blocks.
- [ ] **Switch Hook (Ages):** Swap positions with pots, statues, and enemies across gaps.
- [ ] **Cane of Somaria (Ages):** Conjure pushable block for switches.
- [ ] **Magic Rings & Ring Box:** Appraisal at Vasu, equip 1 ring, apply passive modifiers (Blue/Red/Green/Power/Armor/Swim/etc.).
- [ ] **Gasha Seeds & Gasha Trees:** Plant in `Interaction 0xB6` soft soil spots, grow based on kill counter, slash nut for ring/piece of heart/potion.
- [ ] **Animal Companions (Ricky, Dimitri, Moosh):** Flute summon, riding physics, unique abilities (tornado punch, swim/eat enemies, hover/stomp).

## 4. Interactive World Objects & Persistent Flags
- [x] **Persistent Room Flags (`wRoomFlags[group][room]`):** Exact 4-page `00:09A8` (S) / `00:09CC` (A) layout (`$C700..$CAFF`) tracking opened chests (`bit 5`), unlocked doors (`bits 0..3`), switches/keyblocks (`bit 6`), visited rooms (`bit 4`), and room events (`bit 7`).
- [x] **Treasure Chests:** Closed (`0xF1`) -> open (`0xF0`) tile state (`06:402D`, front-side check `TX_510D`), `ROOMFLAG_BIT_ITEM`, real ROM `chestData` (`15:4F6C` S / `16:5108` A) + `treasureObjectData` (`15:5129` S / `16:5332` A) rewards, Link 1-hand/2-hand item hold-up pose (`1A:4DA0`/`4DE0`), real ROM item-get text banner, and chest SFX (`0x6C`).
- [x] **Locked Doors & Keyblocks:** `0x70..=0x73` & `0x1E` small-key consumption, open tile replacement, `wRoomFlags` persistence, unlock SFX (`0x56`). *(Boss doors & room-clear shutters come in Track C.)*
- [x] **Pushable Blocks & Floor Switches:** `0x18..=0x1D` 16-tick push + 16 px slide, `0x0C` -> `0x0B` floor switch trigger by Link or pushed block + `ROOMFLAG_BIT_KEYBLOCK`.
- [x] **Torches & Braziers:** Unlit (`0x08`) -> lit (`0x09`) ignition + live flickering point light in compositor.
- [x] **Signposts & Cracked Walls/Blocks:** Signposts (`0xF2`, `06:7552` S / `06:7784` A, front-side check `TX_510E`) read real decoded ROM text on A-press; Bombs (`0x0010`) break cracked walls/blocks (`0x30..=0x33`, `0x1F`, `0xE2`). *(Mystery Seed on Owl Statues remains for Track E.)*
- [~] **Save Slots & Linked Game Secrets:** Checksummed binary `SaveSlot` serialization for separate Seasons & Ages campaigns (`wRoomFlags`, `wGlobalFlags`, inventory/position); direct save-slot linking & classic GBC passwords remain for Track F.

## 5. Enemies, Combat, Drops & Bosses
- [x] **Bank `3F` Enemy Stats & Drop Tables:** Exact HP, contact damage, hitbox radii, 64-bit probability masks, 32-entry drop pools, `Part 0x01` pickups.
- [x] **Enemy Death Poof (`Interaction 0x02`):** Authentic smoke puff (`INTERAC_KILLENEMYPUFF`), drop roll, pickup blink & despawn.
- [x] **Vertical-Slice Overworld Enemies:** Octorok (`0x09`), Sword/Pig Moblin (`0x3D`), Arrow/Masked Moblin (`0x0C`/`0x20`), Zol (`0x34`), Gel (`0x43`), Keese (`0x32`), Stalfos (`0x31`).
- [ ] **Remaining Overworld & Dungeon Enemies (~55–65 species):** Darknut, Lynel, Like Like, Wallmaster, Rope, Spiny Beetle, Pols Voice, Wizzrobe, Peahat, Leever, Ghini, River Zora, Water Tektite, Blade Trap, Spark, Podobo, etc.
- [x] **Authentic GBC Hit-Flash Palette Cycling:** Replaced red tint overlay with authentic GBC OBJ palette cycling (`05:4237` Link `OBJ[5]`, `00:2EB2` S / `00:2ED1` A Enemy `OBJ[5]`/`OBJ[2]`, 4-tick cadence).
- [x] **Enemy Spawn Collision Validation:** Audited `$F7` exact-position (`11:5A37` S / `12:572D` A) & `$F6` random-position (`10:607B`/`10:608A`) enemy spawns and pre-loaded streamed chunks so ground monsters never spawn stuck inside walls or cliff tiles.
- [x] **Interactive Mechanics Debug Test Map (F1 Dev Sandbox):** Toggleable Overworld & Dungeon debug sandbox rooms using real ROM tilesets/metatiles (both Seasons & Ages) placing 4-dir cliffs, pits, tall grass, shallow/deep water, cuttable bushes/flowers, pushable blocks, switches, chests, locked doors, torches, and test enemies side-by-side.
- [ ] **Dungeon Mini-Bosses & Bosses (D1–D8 + Onox / Veran / Twinrova / Ganon):** Multi-phase AI, weak-point hitboxes, Heart Container + Essence of Nature/Time pedestals.

## 6. Dialogue, Menus & Oracle Script VM
- [x] **Compressed ROM Text Decoder & Bank `1C` ROM Font:** Capcom dictionary decompression (`3F:4F88`/`3F:5713` S, `3F:4F59`/`3F:56E4` A), control codes (color, newline, pause, choices, player name), and authentic 8×16 Bank `1C` ROM font (`1C:4720`/`4000`/`4600`) for both `AZ7E` and `AZ8E`.
- [x] **Framed Dialogue & Item-Get Boxes:** Pixel-perfect GBC framed box (`160×52` native), typewriter text reveal, button advance/fast-forward, pagination, and choice cursors using only ROM font pixels.
- [x] **Oracle Script Bytecode VM:** Disassembled Bank `0B` (S) / Bank `0C` (A) opcode interpreter (`showtext`, `checkflag`/`setflag` for room & global flags, `checktext`, `giveitem`, `spawninteraction`/`spawnenemy`, `setspeed`/`move`, `delay`, `waitforbutton`, `jump`/`call`/`ret`, `lockinput`/`unlockinput`), NPC script pointer tables (`08:594A` S, `08:7F53`/`09:562A` A), and live Horon/Lynna NPC dialogue & shop purchase flow (`08:4C93`/`08:4CCE` S, `09:44BA`/`09:44F7` A).
- [x] **Inventory / Equipment / Map / Save Subscreens:** Interactive framed `InventorySubscreen` using authentic `Interaction 0x60` ROM item icons and Bank `1C` ROM font (zero system/TTF fonts) displaying equipment, 8 Essences, Dungeon Map/Compass/Boss Key, Rupees/Keys, and A/B quick-equip slot assignment with authentic swap behavior.

## 7. Audio Engine (`oracle-audio`)
- [ ] **4-Channel GBC APU Synthesizer:** 2 Pulse (duty/envelope/sweep), 1 Wave (4-bit RAM), 1 Noise (LFSR), outputting via `cpal`.
- [ ] **Capcom Sound Driver Bytecode Sequencer:** Direct ROM music & SFX playback wired to `SimEvent::PlaySfx` and room BGM transitions.

## 8. Dungeon Gimmicks, Overworld Systems & Campaign Flow
- [ ] **Dungeon Puzzle Gimmicks:** Minecarts & track switches, color-changing floor tiles (red/yellow/blue), crumbling/cracked floors, rotating turnstiles (Ages), color-cube puzzles (Ages D6), bridge-spawning levers, trampolines (Seasons), moving platforms, Blade/Spike traps, lava/magma hazards, underwater currents & whirlpools (Ages).
- [ ] **Campaign & Overworld Systems:** 12-step Trading Sequences (Seasons & Ages), Maple encounters & item scrambles, Subrosian Ore Chunks & Market, Vasu's Ring Appraisal & Red/Blue/Green Snake Linked Secrets, Syrup's Potion Shop, Heart Pieces & Fairy Fountains, Maku Tree & Essence pedestals, Gale Seed fast-travel map.
- [ ] **Minigames:** Subrosian Dance Hall, Goron Dance / Shooting Gallery / Big Bang / Target Carts, Lynna Shooting Gallery, Wild Tokay Museum, Chest Game.
- [ ] **Enemy Status Effects:** Stun (Boomerang/Switch Hook), burn (Ember Seed), gale-blow (Gale Seed), scent lure (Scent Seed), mystery-seed transformations, heavy-enemy shield recoil.
- [ ] **Game Flow Screens:** Title Screen, File Select (3 slots + Linked Game/Secret entry), Game Over screen, Credits & Linked Finale.

## 9. Known Simplifications & SM83 Bit-Exact Audit Backlog
> Items below work and pass E2E tests today, but still use clean approximations that must be audited instruction-for-instruction against `AZ7E` and `AZ8E` before claiming 100% 1:1 parity:
- [x] **Bank `3F` Enemy ID-to-Species Audit (`oracle-sim/src/behaviors/mod.rs`):** Audited & corrected enemy IDs against both ROMs (`0x0B` = Leever, `0x12` = Gibdo, `0x1B` = Spiny Beetle, `0x31` = Stalfos, `0x34` = Zol `sub0=Green`/`sub1=Red`, `0x3D` = Sword/Pig Moblin, `0x43` = Gel) and ported Bank `00` `hRng1`/`hRng2` (`$FF94/$FF95`) RNG. *(Remaining: exact Bank `0C`/`0D` per-species state timers.)*
- [x] **ROM Chest Contents Table (`chestData`):** Implemented disassembled per-room `chestData` (`15:4F6C` S / `16:5108` A) + `treasureObjectData` (`15:5129` S / `16:5332` A) in both ROMs, plus Link's 1-hand/2-hand item hold-up pose (`1A:4DA0`/`4DE0`) and real ROM item-get text banner (Session B1).
- [x] **Interactive Tile Torch Parity:** Torch (`0x08 -> 0x09`) ignition switched from temporary sword-strike hook to authentic Ember Seeds (`0x20`). *(Push-slide Link lock & room puzzle scripts remain for Session C2.)*
- [~] **Link & Pickup Micro-Physics Audit:** Replaced hardcoded `160` subpx corner-nudge with exact Bank `05` (`05:5C88`/`05:5D00` S, `05:5D97`/`05:5E0F` A) 8-point wall probe + full-speed corner-nudge; shield-walk speed (`3/4`) and Fairy (`Part 0x01, subid 0x00`) wandering flight curve remain to be audited against Bank `05` / `Part 0x01` in both ROMs.
