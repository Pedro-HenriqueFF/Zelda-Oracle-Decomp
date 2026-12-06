# Zelda: Oracle of Seasons & Ages — Complete Bit-by-Bit Mechanics Checklist

> **Purpose:** Exhaustive, incremental checklist of every original GBC mechanic in *Oracle of Seasons* (`AZ7E`) and *Oracle of Ages* (`AZ8E`), specifying exact original behavior so we can implement and verify every system bit-by-bit without approximations.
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
- [ ] **Pushing Against Walls / Pushable Blocks:** Push animation (`Anim 0x05`/`0x06`) when pressing against solid walls/blocks, 16-tick push delay before block slides 16 px.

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
- [ ] **Bombs & Bombchus:** Fuse countdown, lift/throw, blast radius breaking cracked walls/blocks, hurting Link & enemies.
- [ ] **Power Bracelet (L1) & Power Glove (L2):** Grab, lift (pots, bushes, rocks, signs, heavy statues), walk while carrying, throw & shatter with drops.
- [ ] **Seed Satchel, Slingshot (Seasons) & Seed Shooter (Ages):** All 5 seeds:
  - Ember Seed (burn saplings, light torches, fire damage)
  - Scent Seed (attract enemies, high damage)
  - Pegasus Seed (temporary speed boost)
  - Gale Seed (warp to visited Mystical Seed Trees / blow away enemies)
  - Mystery Seed (random effect / wake owls / Gasha effects)
- [ ] **Roc's Feather & Roc's Cape:** Jump over 1–2 tile pits (`v0=$180`, gravity `$20`), Cape mid-air glide (`Anim 0x19`, gravity `$0A`).
- [ ] **Shovel:** Dig dirt/snow tiles (`0x04`/`0x3A`) for hearts/rupees/rings/secrets.
- [ ] **Boomerang (L1/L2):** Stun enemies, fetch distant pickups, hit switches, L2 steerable flight.
- [ ] **Magnet Gloves (Seasons):** N/S polarity attract/repel metal balls & magnetic blocks.
- [ ] **Switch Hook (Ages):** Swap positions with pots, statues, and enemies across gaps.
- [ ] **Cane of Somaria (Ages):** Conjure pushable block for switches.
- [ ] **Magic Rings & Ring Box:** Appraisal at Vasu, equip 1 ring, apply passive modifiers (Blue/Red/Green/Power/Armor/Swim/etc.).
- [ ] **Gasha Seeds & Gasha Trees:** Plant in `Interaction 0xB6` soft soil spots, grow based on kill counter, slash nut for ring/piece of heart/potion.
- [ ] **Animal Companions (Ricky, Dimitri, Moosh):** Flute summon, riding physics, unique abilities (tornado punch, swim/eat enemies, hover/stomp).

## 4. Interactive World Objects & Persistent Flags
- [ ] **Persistent Room Flags (`wRoomFlags[group][room]`):** Track opened chests, unlocked doors, bombed walls, defeated mini-bosses, cleared puzzles, visited rooms.
- [ ] **Treasure Chests:** Closed/open tile state, open animation, item hold-up pose, text banner, grant item/rupee/key/ring.
- [ ] **Locked Doors, Boss Doors & Shutter Doors:** Key consumption, boss key check, room-clear / switch-triggered shutters.
- [ ] **Pushable Blocks, Floor Switches & Lever/Crystal Switches:** Hold-down vs toggle switches, red/blue raised blocks, puzzle solve chime & chest/bridge spawn.
- [ ] **Torches & Braziers:** Unlit/lit state, Ember Seed / Sword beam ignition, timed torch puzzles.
- [ ] **Signposts, Owl Statues & Cracked Walls/Blocks:** Read on A-press, Mystery Seed on owls, Bomb on cracked tiles.
- [ ] **Save Slots & Linked Game Secrets:** 3 separate save slots per game, direct save-slot linking Seasons <-> Ages, classic GBC password encoder/decoder.

## 5. Enemies, Combat, Drops & Bosses
- [x] **Bank `3F` Enemy Stats & Drop Tables:** Exact HP, contact damage, hitbox radii, 64-bit probability masks, 32-entry drop pools, `Part 0x01` pickups.
- [x] **Enemy Death Poof (`Interaction 0x02`):** Authentic smoke puff (`INTERAC_KILLENEMYPUFF`), drop roll, pickup blink & despawn.
- [x] **Vertical-Slice Overworld Enemies:** Octorok (`0x09`), Pig/Sword Moblin (`0x0B`), Arrow/Masked Moblin (`0x0C`/`0x20`), Red/Green Zol (`0x12`), Gel (`0x31`), Keese (`0x32`), Stalfos (`0x1B`).
- [ ] **Remaining Overworld & Dungeon Enemies (~55–65 species):** Darknut, Lynel, Like Like, Wallmaster, Rope, Spiny Beetle, Pols Voice, Wizzrobe, Peahat, Leever, Ghini, River Zora, Water Tektite, Blade Trap, Spark, Podobo, etc.
- [ ] **Authentic GBC Hit-Flash Palette Cycling:** Replace red tint overlay with authentic GBC OBJ palette cycling (`OBJ[0..7]` / `$D01C` `oamFlags`) when Link or enemies take contact damage.
- [ ] **Enemy Spawn Collision Validation:** Audit `$F7` exact-position vs `$F6` random-position enemy spawns (e.g. Leevers / coastal cliff walls) so monsters never spawn stuck inside walls or cliff tiles.
- [ ] **Interactive Mechanics Debug Test Map (F1 Dev Sandbox):** Built-in toggleable debug room containing every terrain/interaction type side-by-side (cliff ledges in all 4 dirs, pit rows, tall grass, shallow water, deep water, breakable bushes/grass, pushable blocks, switches, chests, doors, and enemies) for fast visual verification.
- [ ] **Dungeon Mini-Bosses & Bosses (D1–D8 + Onox / Veran / Twinrova / Ganon):** Multi-phase AI, weak-point hitboxes, Heart Container + Essence of Nature/Time pedestals.

## 6. Dialogue, Menus & Oracle Script VM
- [ ] **Compressed ROM Text Decoder & 8×8 Font:** Capcom Huffman/dictionary decompression for both `AZ7E` and `AZ8E`, text control codes (color, pauses, choices, player name).
- [ ] **Framed Dialogue & Item-Get Boxes:** Typewriter text reveal, button advance, yes/no & shop choice cursors.
- [ ] **Oracle Script Bytecode VM:** Full opcode interpreter (`showtext`, `checkflag`, `setflag`, `giveitem`, `spawn`, NPC movement, cutscene locks, shop purchases).
- [ ] **Inventory / Equipment / Map / Save Subscreens:** Assign items to A/B slots, view Essences, Rings, Dungeon Map & Compass.

## 7. Audio Engine (`oracle-audio`)
- [ ] **4-Channel GBC APU Synthesizer:** 2 Pulse (duty/envelope/sweep), 1 Wave (4-bit RAM), 1 Noise (LFSR), outputting via `cpal`.
- [ ] **Capcom Sound Driver Bytecode Sequencer:** Direct ROM music & SFX playback wired to `SimEvent::PlaySfx` and room BGM transitions.
