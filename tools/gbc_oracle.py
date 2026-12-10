#!/usr/bin/env python3
"""Headless GBC Reference Oracle using PyBoy for ground-truth 160x144 screenshots and WRAM/OAM traces."""

import argparse
import json
from pathlib import Path
from pyboy import PyBoy

BUTTONS = ("a", "b", "up", "down", "left", "right", "start", "select")

GAME_WRAM = {
    "seasons": {
        "rom": "Legend of Zelda, The - Oracle of Seasons (USA, Australia).gbc",
        "active_group": 0xCC49,
        "active_room": 0xCC4C,
        "inv_b": 0xC680,
        "inv_a": 0xC681,
        "link_health": 0xC6A2,
        "link_max_health": 0xC6A3,
        "num_bombs": 0xC6AA,
        "link_in_air": 0xCC77,
        "warp_dest_group": 0xCC63,
        "warp_dest_room": 0xCC64,
        "warp_transition": 0xCC65,
        "warp_dest_pos": 0xCC66,
        "warp_transition2": 0xCC67,
        "fade_counter": 0xC4AB,
        "disabled_objects": 0xCCA4,
        "scroll_mode": 0xCD00,
        "text_active": 0xCBA0,
    },
    "ages": {
        "rom": "Legend of Zelda, The - Oracle of Ages (USA, Australia).gbc",
        "active_group": 0xCC2D,
        "active_room": 0xCC30,
        "inv_b": 0xC688,
        "inv_a": 0xC689,
        "link_health": 0xC6AA,
        "link_max_health": 0xC6AB,
        "num_bombs": 0xC6B0,
        "link_in_air": 0xCC5C,
        "warp_dest_group": 0xCC47,
        "warp_dest_room": 0xCC48,
        "warp_transition": 0xCC49,
        "warp_dest_pos": 0xCC4A,
        "warp_transition2": 0xCC4B,
        "fade_counter": 0xC4AB,
        "disabled_objects": 0xCC8A,
        "scroll_mode": 0xCD00,
        "text_active": 0xCBA0,
    },
}


def parse_int(val: int | str) -> int:
    if isinstance(val, int):
        return val
    s = str(val).strip()
    return int(s, 0)


def bcd_to_int(val: int) -> int:
    return ((val >> 4) & 0x0F) * 10 + (val & 0x0F)


def i8(v: int) -> int:
    return v - 256 if v >= 128 else v


def capture(rom_path: str, frames: int, out_path: str) -> None:
    pyboy = PyBoy(rom_path, window="null")
    pyboy.set_emulation_speed(0)
    for _ in range(frames):
        pyboy.tick()
    img = pyboy.screen.image
    Path(out_path).parent.mkdir(parents=True, exist_ok=True)
    img.save(out_path)
    pyboy.stop(save=False)


def dump_trace(rom_path: str, start_frame: int, trace_frames: int, step: int, out_dir: str) -> None:
    pyboy = PyBoy(rom_path, window="null")
    pyboy.set_emulation_speed(0)
    for _ in range(start_frame):
        pyboy.tick()

    out_path = Path(out_dir)
    out_path.mkdir(parents=True, exist_ok=True)
    traces = []

    for f in range(0, trace_frames, step):
        img = pyboy.screen.image
        frame_file = out_path / f"frame_{start_frame + f:05d}.png"
        img.save(frame_file)
        wram_link = [pyboy.memory[1, 0xD000 + i] for i in range(0x40)]
        oam = [pyboy.memory[0xFE00 + i] for i in range(0xA0)]
        traces.append({
            "frame": start_frame + f,
            "image": str(frame_file.name),
            "link_wram_d000": wram_link,
            "oam_fe00": oam,
        })
        for _ in range(step):
            pyboy.tick()

    (out_path / "trace.json").write_text(json.dumps(traces, indent=2), encoding="utf-8")
    pyboy.stop(save=False)


def boot_playable_state(game: str, out_state: Path) -> None:
    cfg = GAME_WRAM[game]
    pb = PyBoy(cfg["rom"], window="null")
    pb.set_emulation_speed(0)

    def tap(btn: str, hold: int = 4, wait: int = 16) -> None:
        pb.button_press(btn)
        for _ in range(hold):
            pb.tick()
        pb.button_release(btn)
        for _ in range(wait):
            pb.tick()

    for _ in range(240):
        pb.tick()

    for step in range(45):
        tap("start" if step % 3 == 0 else "a", 4, 20)
        if pb.memory[1, 0xD000] == 1 and pb.memory[0xCC00] > 0:
            break

    for step in range(300):
        tap("a", 4, 14)
        if step % 10 == 0:
            x0 = pb.memory[1, 0xD00D]
            pb.button_press("right")
            for _ in range(10):
                pb.tick()
            pb.button_release("right")
            pb.tick()
            x1 = pb.memory[1, 0xD00D]
            if x1 > x0 and (x1 - x0) <= 12 and pb.memory[1, 0xD004] == 1:
                for _ in range(10):
                    pb.tick()
                break
    else:
        pb.stop(save=False)
        raise RuntimeError(f"Failed to reach playable state for {game}")

    out_state.parent.mkdir(parents=True, exist_ok=True)
    with open(out_state, "wb") as f:
        pb.save_state(f)
    pb.stop(save=False)


def warp_to_room(
    pb: PyBoy,
    game: str,
    group: int,
    room: int,
    x: int,
    y: int,
    settle_frames: int = 2,
) -> None:
    cfg = GAME_WRAM[game]
    tile_x = (int(x) // 16) & 0x0F
    tile_y = (int(y) // 16) & 0x0F

    pb.memory[cfg["warp_dest_group"]] = (group & 0x07) | 0x80
    pb.memory[cfg["warp_dest_room"]] = room & 0xFF
    pb.memory[cfg["warp_transition"]] = 0x00
    pb.memory[cfg["warp_dest_pos"]] = (tile_y << 4) | tile_x
    pb.memory[cfg["warp_transition2"]] = 0x01

    for f in range(240):
        pb.tick()
        if (
            f >= 15
            and pb.memory[cfg["active_group"]] == (group & 0x07)
            and pb.memory[cfg["active_room"]] == (room & 0xFF)
            and pb.memory[1, 0xD004] == 1
            and (pb.memory[cfg["scroll_mode"]] & 0x0E) == 0
            and pb.memory[cfg["text_active"]] == 0
            and (pb.memory[cfg["disabled_objects"]] & 0x84) == 0
            and pb.memory[cfg["fade_counter"]] == 0
            and pb.memory[1, 0xD006] == 0
        ):
            break
    else:
        raise RuntimeError(
            f"{game}: warp timeout targeting g{group} r0x{room:02X} "
            f"(cur=g{pb.memory[cfg['active_group']]} r0x{pb.memory[cfg['active_room']]:02X}, "
            f"link_state={pb.memory[1, 0xD004]}, scroll=0x{pb.memory[cfg['scroll_mode']]:02X}, "
            f"disabled=0x{pb.memory[cfg['disabled_objects']]:02X}, fade={pb.memory[cfg['fade_counter']]})"
        )

    for _ in range(max(0, int(settle_frames))):
        pb.tick()


def get_or_create_room_state(
    game: str,
    group: int,
    room: int,
    x: int,
    y: int,
    states_dir: Path = Path("dumps/states"),
    settle_frames: int = 2,
    out_state: Path | None = None,
) -> Path:
    base_state = states_dir / f"{game}_overworld.state"
    if not base_state.exists():
        print(f"[gbc_oracle] Booting playable save state for {game} -> {base_state}")
        boot_playable_state(game, base_state)

    target_state = (
        out_state
        if out_state is not None
        else states_dir / f"{game}_g{group}_r{room:02x}_x{x}_y{y}.state"
    )
    if target_state.exists() and out_state is None:
        return target_state

    cfg = GAME_WRAM[game]
    pb = PyBoy(cfg["rom"], window="null")
    pb.set_emulation_speed(0)
    with open(base_state, "rb") as f:
        pb.load_state(f)

    warp_to_room(pb, game, group, room, x, y, settle_frames=settle_frames)

    target_state.parent.mkdir(parents=True, exist_ok=True)
    with open(target_state, "wb") as f:
        pb.save_state(f)
    pb.stop(save=False)
    print(f"[gbc_oracle] Cached warped state -> {target_state}")
    return target_state


def snapshot_object_slot(pb: PyBoy, page: int, base: int, kind: str) -> dict | None:
    addr = (page << 8) | base
    enabled = pb.memory[1, addr + 0x00]
    if enabled == 0:
        return None
    z_sub = pb.memory[1, addr + 0x0E]
    z_int = i8(pb.memory[1, addr + 0x0F])
    sz_lo = pb.memory[1, addr + 0x14]
    sz_hi = pb.memory[1, addr + 0x15]
    speed_z = sz_lo | (sz_hi << 8)
    if speed_z >= 0x8000:
        speed_z -= 0x10000
    return {
        "kind": kind,
        "addr": f"0x{addr:04X}",
        "enabled": enabled,
        "id": pb.memory[1, addr + 0x01],
        "subid": pb.memory[1, addr + 0x02],
        "var03": pb.memory[1, addr + 0x03],
        "state": pb.memory[1, addr + 0x04],
        "state2": pb.memory[1, addr + 0x05],
        "counter1": pb.memory[1, addr + 0x06],
        "counter2": pb.memory[1, addr + 0x07],
        "direction": pb.memory[1, addr + 0x08],
        "angle": pb.memory[1, addr + 0x09],
        "y_sub": pb.memory[1, addr + 0x0A],
        "y": pb.memory[1, addr + 0x0B],
        "x_sub": pb.memory[1, addr + 0x0C],
        "x": pb.memory[1, addr + 0x0D],
        "z_sub": z_sub,
        "z": z_int,
        "z_signed_subpx": (z_int << 8) | z_sub,
        "speed": pb.memory[1, addr + 0x10],
        "speed_z": speed_z,
        "oam_flags": pb.memory[1, addr + 0x1C],
        "oam_tile_base": pb.memory[1, addr + 0x1D],
        "anim_counter": pb.memory[1, addr + 0x20],
        "anim_param": pb.memory[1, addr + 0x21],
        "invincibility": pb.memory[1, addr + 0x2B],
        "knockback": pb.memory[1, addr + 0x2D],
        "vars_30_3f": [pb.memory[1, addr + 0x30 + i] for i in range(0x10)],
    }


def capture_world_snapshot(pb: PyBoy, game: str) -> dict:
    cfg = GAME_WRAM[game]
    link_snap = snapshot_object_slot(pb, 0xD0, 0x00, "link") or {}
    link_snap["adjacent_walls"] = pb.memory[1, 0xD033]
    link_snap["in_air"] = pb.memory[cfg["link_in_air"]]
    link_snap["health"] = pb.memory[cfg["link_health"]]
    link_snap["max_health"] = pb.memory[cfg["link_max_health"]]

    objects = []
    for page in range(0xD2, 0xE0):
        s = snapshot_object_slot(pb, page, 0x00, "item")
        if s is not None:
            objects.append(s)
    for page in range(0xD0, 0xE0):
        for base, kind in ((0x40, "interaction"), (0x80, "enemy"), (0xC0, "part")):
            s = snapshot_object_slot(pb, page, base, kind)
            if s is not None:
                objects.append(s)

    bombs_bcd = pb.memory[cfg["num_bombs"]]
    return {
        "group": pb.memory[cfg["active_group"]],
        "room": pb.memory[cfg["active_room"]],
        "frame_counter": pb.memory[0xCC00],
        "rng": [pb.memory[0xFF94], pb.memory[0xFF95]],
        "inv_b": pb.memory[cfg["inv_b"]],
        "inv_a": pb.memory[cfg["inv_a"]],
        "num_bombs_bcd": bombs_bcd,
        "num_bombs": bcd_to_int(bombs_bcd),
        "link": link_snap,
        "objects": objects,
    }


def apply_injection(pb: PyBoy, game: str, inject: dict, apply_rng: bool = True) -> None:
    cfg = GAME_WRAM[game]
    if inject.get("clear_objects", False):
        # Clear dynamic items ($D200..$DF00), interactions ($D040..$DF40), enemies ($D080..$DF80), parts ($D0C0..$DFC0)
        for page in range(0xD2, 0xE0):
            pb.memory[1, (page << 8) + 0x00] = 0
        for page in range(0xD0, 0xE0):
            pb.memory[1, (page << 8) + 0x40] = 0
            pb.memory[1, (page << 8) + 0x80] = 0
            pb.memory[1, (page << 8) + 0xC0] = 0
    else:
        if inject.get("clear_interactions", False):
            for page in range(0xD0, 0xE0):
                pb.memory[1, (page << 8) + 0x40] = 0
        if "keep_enemy_ids" in inject:
            keep = {parse_int(x) for x in inject["keep_enemy_ids"]}
            for page in range(0xD0, 0xE0):
                addr = (page << 8) + 0x80
                if pb.memory[1, addr] != 0 and pb.memory[1, addr + 1] not in keep:
                    pb.memory[1, addr] = 0

    if "link_x" in inject:
        pb.memory[1, 0xD00C] = 0
        pb.memory[1, 0xD00D] = int(inject["link_x"]) & 0xFF
    if "link_y" in inject:
        pb.memory[1, 0xD00A] = 0
        pb.memory[1, 0xD00B] = int(inject["link_y"]) & 0xFF
    if "link_z" in inject:
        pb.memory[1, 0xD00E] = 0
        pb.memory[1, 0xD00F] = int(inject["link_z"]) & 0xFF
    if "link_facing" in inject:
        pb.memory[1, 0xD008] = int(inject["link_facing"]) & 0x03
    if "inv_b" in inject:
        pb.memory[cfg["inv_b"]] = parse_int(inject["inv_b"]) & 0xFF
    if "inv_a" in inject:
        pb.memory[cfg["inv_a"]] = parse_int(inject["inv_a"]) & 0xFF
    if "bombs_bcd" in inject:
        pb.memory[cfg["num_bombs"]] = parse_int(inject["bombs_bcd"]) & 0xFF
    if "link_health" in inject:
        pb.memory[cfg["link_health"]] = parse_int(inject["link_health"]) & 0xFF
    if "link_max_health" in inject:
        pb.memory[cfg["link_max_health"]] = parse_int(inject["link_max_health"]) & 0xFF
    if apply_rng and "rng" in inject:
        pb.memory[0xFF94] = parse_int(inject["rng"][0]) & 0xFF
        pb.memory[0xFF95] = parse_int(inject["rng"][1]) & 0xFF
    for addr_str, val in inject.get("wram_writes", {}).items():
        pb.memory[parse_int(addr_str)] = parse_int(val) & 0xFF
    for addr_str, val in inject.get("wram1_writes", {}).items():
        pb.memory[1, parse_int(addr_str)] = parse_int(val) & 0xFF


def expand_input_schedule(schedule: list[dict]) -> list[list[str]]:
    """Supports either per-frame list or run-length [{frames: N, buttons: [...]}] items."""
    frames: list[list[str]] = []
    for item in schedule:
        btns = [b.lower() for b in item.get("buttons", [])]
        count = int(item.get("frames", 1))
        for _ in range(count):
            frames.append(btns)
    return frames


def run_scenario(
    game: str,
    state_path: Path,
    inject: dict,
    input_schedule: list[dict],
    out_json: Path,
    keyframes_dir: Path | None = None,
    keyframe_step: int = 8,
    scenario_name: str = "custom",
) -> None:
    cfg = GAME_WRAM[game]
    pb = PyBoy(cfg["rom"], window="null")
    pb.set_emulation_speed(0)

    with open(state_path, "rb") as f:
        pb.load_state(f)

    apply_injection(pb, game, inject, apply_rng=False)
    settle_frames = int(inject.get("settle_frames", 2))
    for _ in range(max(0, settle_frames)):
        pb.tick()

    if "rng" in inject:
        pb.memory[0xFF94] = parse_int(inject["rng"][0]) & 0xFF
        pb.memory[0xFF95] = parse_int(inject["rng"][1]) & 0xFF

    frame_inputs = expand_input_schedule(input_schedule)
    prev_layout = [pb.memory[0xCF00 + i] for i in range(0x100)]
    held: set[str] = set()

    if keyframes_dir is not None:
        keyframes_dir.mkdir(parents=True, exist_ok=True)

    initial_snapshot = capture_world_snapshot(pb, game)
    meta = {
        "scenario": scenario_name,
        "game": game,
        "group": initial_snapshot["group"],
        "room": initial_snapshot["room"],
        "initial_rng": initial_snapshot["rng"],
        "initial_link": {
            "x": initial_snapshot["link"]["x"],
            "y": initial_snapshot["link"]["y"],
            "facing": initial_snapshot["link"]["direction"],
        },
        "inv_b": initial_snapshot["inv_b"],
        "inv_a": initial_snapshot["inv_a"],
        "initial_snapshot": initial_snapshot,
    }

    prev_fc = initial_snapshot["frame_counter"]
    records = []
    for idx, btns in enumerate(frame_inputs):
        desired = set(btns)
        for b in held - desired:
            pb.button_release(b)
        for b in desired - held:
            pb.button_press(b)
        held = desired

        pb.tick()
        # If the GBC game loop lagged past VBlank (e.g., first-time GFX load on
        # projectile spawn), wFrameCounter ($CC00) will not advance on this LCD
        # frame. Tick until wFrameCounter advances (bounded to avoid infinite
        # loops on paused/halted states) so every trace frame maps 1:1 to a
        # 60 Hz game-loop tick.
        lag_ticks = 0
        while (pb.memory[0xCC00] & 0xFF) == prev_fc and lag_ticks < 4:
            pb.tick()
            lag_ticks += 1
        prev_fc = pb.memory[0xCC00] & 0xFF

        snap = capture_world_snapshot(pb, game)
        oam = []
        for oam_idx in range(40):
            oy = pb.memory[0xFE00 + oam_idx * 4]
            ox = pb.memory[0xFE00 + oam_idx * 4 + 1]
            otile = pb.memory[0xFE00 + oam_idx * 4 + 2]
            oflags = pb.memory[0xFE00 + oam_idx * 4 + 3]
            if oy != 0 and oy < 160:
                oam.append({"idx": oam_idx, "y": oy, "x": ox, "tile": otile, "flags": oflags})

        cur_layout = [pb.memory[0xCF00 + i] for i in range(0x100)]
        tilemap_diffs = [
            {"pos": i, "old": prev_layout[i], "new": cur_layout[i]}
            for i in range(0x100)
            if cur_layout[i] != prev_layout[i]
        ]
        prev_layout = cur_layout

        if keyframes_dir is not None and (idx % max(1, keyframe_step) == 0):
            pb.screen.image.save(keyframes_dir / f"{scenario_name}_{game}_{idx:04d}.png")

        records.append({
            "frame": idx,
            "frame_counter": snap["frame_counter"],
            "inputs": sorted(desired),
            "rng": snap["rng"],
            "link": snap["link"],
            "objects": snap["objects"],
            "oam": oam,
            "tilemap_diffs": tilemap_diffs,
        })

    for b in held:
        pb.button_release(b)
    pb.stop(save=False)

    out_json.parent.mkdir(parents=True, exist_ok=True)
    out_json.write_text(json.dumps({"meta": meta, "frames": records}, indent=2), encoding="utf-8")


def run_declarative_scenario(spec_path: Path, states_dir: Path = Path("dumps/states"), traces_dir: Path = Path("dumps/traces")) -> None:
    spec = json.loads(spec_path.read_text(encoding="utf-8"))
    scenario_name = spec.get("name", spec_path.stem)
    for game in ("seasons", "ages"):
        gcfg = spec.get(game)
        if gcfg is None:
            continue
        if "warp" in gcfg:
            w = gcfg["warp"]
            state_file = get_or_create_room_state(
                game=game,
                group=parse_int(w["group"]),
                room=parse_int(w["room"]),
                x=parse_int(w["x"]),
                y=parse_int(w["y"]),
                states_dir=states_dir,
                settle_frames=int(w.get("settle_frames", 2)),
            )
        else:
            state_file = states_dir / f"{game}_overworld.state"
            if not state_file.exists():
                print(f"[gbc_oracle] Booting playable save state for {game} -> {state_file}")
                boot_playable_state(game, state_file)

        inject = gcfg.get("inject", {})
        inputs = gcfg.get("inputs", [])
        out = traces_dir / f"{game}_{scenario_name}.json"
        print(f"[gbc_oracle] Recording {game}_{scenario_name} -> {out}")
        run_scenario(game, state_file, inject, inputs, out, scenario_name=scenario_name)


def run_scenarios_dir(scenarios_dir: Path = Path("tests/scenarios")) -> None:
    specs = sorted(scenarios_dir.glob("*.json"))
    if not specs:
        raise RuntimeError(f"No declarative scenario JSON files found in {scenarios_dir}")
    for spec_path in specs:
        run_declarative_scenario(spec_path)


def generate_standard_traces() -> None:
    run_scenarios_dir(Path("tests/scenarios"))


def main() -> None:
    parser = argparse.ArgumentParser(description="Capture headless GBC screenshot or WRAM/OAM trace via PyBoy.")
    parser.add_argument("--rom", help="Path to local .gbc ROM")
    parser.add_argument("--game", choices=("seasons", "ages"), help="Target game for state/scenario modes")
    parser.add_argument("--frames", type=int, default=180, help="Frames to advance before capture")
    parser.add_argument("--out", help="Output PNG path (single capture mode)")
    parser.add_argument("--trace-frames", type=int, default=0, help="Trace N frames (trace mode)")
    parser.add_argument("--step", type=int, default=4, help="Frame step interval in trace mode")
    parser.add_argument("--out-dir", help="Output directory for trace mode")
    parser.add_argument("--boot-state", help="Boot to playable overworld and save PyBoy state here")
    parser.add_argument("--state", help="Load PyBoy save state for scenario playback")
    parser.add_argument("--inject", help="JSON file with WRAM/HRAM injection settings")
    parser.add_argument("--inputs", help="JSON file with frame-by-frame button schedule")
    parser.add_argument("--scenario-out", help="Output JSON trace path for scenario playback")
    parser.add_argument("--keyframes-dir", help="Optional directory to save PNG keyframes")
    parser.add_argument("--keyframe-step", type=int, default=8, help="Keyframe capture interval")
    parser.add_argument("--warp", nargs=4, metavar=("GROUP", "ROOM", "X", "Y"), help="Warp to (group, room, x, y) from base state")
    parser.add_argument("--settle-frames", type=int, default=2, help="Frames to settle after warp")
    parser.add_argument("--out-state", help="Output .state path when using --warp")
    parser.add_argument("--run-scenario", help="Run a single declarative scenario JSON file")
    parser.add_argument("--run-scenarios", help="Run all declarative scenario JSON files in a directory")
    parser.add_argument("--generate-standard-traces", action="store_true", help="Generate all differential traces from tests/scenarios/")
    args = parser.parse_args()

    if args.generate_standard_traces:
        generate_standard_traces()
    elif args.run_scenario:
        run_declarative_scenario(Path(args.run_scenario))
    elif args.run_scenarios:
        run_scenarios_dir(Path(args.run_scenarios))
    elif args.warp:
        if not args.game:
            parser.error("--warp requires --game <seasons|ages>")
        grp, rm, wx, wy = (parse_int(v) for v in args.warp)
        out_st = Path(args.out_state) if args.out_state else None
        state_path = get_or_create_room_state(
            args.game,
            grp,
            rm,
            wx,
            wy,
            settle_frames=args.settle_frames,
            out_state=out_st,
        )
        if args.inputs and args.scenario_out:
            inject = json.loads(Path(args.inject).read_text(encoding="utf-8")) if args.inject else {}
            schedule = json.loads(Path(args.inputs).read_text(encoding="utf-8"))
            kf_dir = Path(args.keyframes_dir) if args.keyframes_dir else None
            run_scenario(
                args.game,
                state_path,
                inject,
                schedule,
                Path(args.scenario_out),
                keyframes_dir=kf_dir,
                keyframe_step=args.keyframe_step,
            )
    elif args.boot_state:
        if not args.game:
            parser.error("--boot-state requires --game <seasons|ages>")
        boot_playable_state(args.game, Path(args.boot_state))
    elif args.state and args.inputs and args.scenario_out:
        if not args.game:
            parser.error("--state scenario mode requires --game <seasons|ages>")
        inject = json.loads(Path(args.inject).read_text(encoding="utf-8")) if args.inject else {}
        schedule = json.loads(Path(args.inputs).read_text(encoding="utf-8"))
        kf_dir = Path(args.keyframes_dir) if args.keyframes_dir else None
        run_scenario(
            args.game,
            Path(args.state),
            inject,
            schedule,
            Path(args.scenario_out),
            keyframes_dir=kf_dir,
            keyframe_step=args.keyframe_step,
        )
    elif args.trace_frames > 0 and args.out_dir and args.rom:
        dump_trace(args.rom, args.frames, args.trace_frames, args.step, args.out_dir)
    elif args.out and args.rom:
        capture(args.rom, args.frames, args.out)
    else:
        parser.error(
            "Provide --generate-standard-traces, --run-scenario, --run-scenarios, --warp, "
            "--boot-state, --state/--inputs/--scenario-out, --out, or --trace-frames/--out-dir"
        )


if __name__ == "__main__":
    main()
