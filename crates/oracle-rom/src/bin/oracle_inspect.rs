//! Built-in ROM forensics & Sharp SM83 disassembler CLI (`oracle-inspect`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use oracle_rom::{chests, coverage, enemies, objects, sm83, text, ui_assets, warps, world_data};
use oracle_rom::{BankAddr, GameId, OracleRom, RomSet, BANK_SIZE};

fn print_usage() {
    println!("oracle-inspect — Unified Zelda Oracle ROM Forensics & SM83 Disassembler");
    println!();
    println!("USAGE:");
    println!("  oracle-inspect info [--dir <path>]");
    println!("  oracle-inspect banks --game <seasons|ages> [--dir <path>]");
    println!("  oracle-inspect hex --game <seasons|ages> --addr <BB:AAAA> [--len <hex_or_dec>] [--dir <path>]");
    println!("  oracle-inspect disasm --game <seasons|ages> --addr <BB:AAAA> [--count <n>] [--dir <path>]");
    println!("  oracle-inspect dump-bank --game <seasons|ages> --bank <hex> --out <file.asm> [--dir <path>]");
    println!("  oracle-inspect ptrs --game <seasons|ages> --addr <BB:AAAA> [--count <n>] [--stride <2|3>] [--dir <path>]");
    println!("  oracle-inspect dump-map --game <seasons|ages> --group <0..5> [--season <0..3>] [--room <hex>] --out <file.png> [--dir <path>]");
    println!("  oracle-inspect objects --game <seasons|ages> --group <0..7> --room <hex> [--dir <path>]");
    println!("  oracle-inspect find-enemy --id <hex> [--subid <hex>] [--game <seasons|ages|both>] [--limit <n>] [--dir <path>]");
    println!("  oracle-inspect enemy-brief --id <hex> [--subid <hex>] [--count <n>] [--limit <n>] [--dir <path>]");
    println!("  oracle-inspect scaffold-scenario --name <name> --id <hex> [--subid <hex>] [--out <path|->] [--force] [--dir <path>]");
    println!("  oracle-inspect room --game <seasons|ages> --group <0..5> --room <hex> [--season <0..3>] [--dir <path>]");
    println!("  oracle-inspect text --game <seasons|ages> --group <hex> --index <hex> [--dir <path>]");
    println!("  oracle-inspect font --game <seasons|ages> --out <file.png> [--dir <path>]");
    println!("  oracle-inspect coverage --init [--force] [--out <docs/coverage.toml>] [--dir <path>] [--status]");
    println!("  oracle-inspect coverage --set <category>.<id> <todo|implemented|blocked> [--notes \"...\"] [--file <docs/coverage.toml>] [--status]");
    println!("  oracle-inspect coverage --sync [--scenarios <tests/scenarios>] [--file <docs/coverage.toml>] [--status]");
    println!("  oracle-inspect coverage --check [--scenarios <tests/scenarios>] [--file <docs/coverage.toml>]");
    println!("  oracle-inspect coverage --status [--file <docs/coverage.toml>]");
}

fn parse_num(s: &str) -> Result<usize, String> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        usize::from_str_radix(hex, 16).map_err(|_| format!("invalid hex number: {s}"))
    } else if s.chars().all(|c| c.is_ascii_digit()) {
        s.parse::<usize>().map_err(|_| format!("invalid number: {s}"))
    } else {
        usize::from_str_radix(s, 16).map_err(|_| format!("invalid number: {s}"))
    }
}

fn get_flag(args: &[String], name: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].clone())
}

fn load_game(args: &[String]) -> Result<OracleRom, String> {
    let dir = get_flag(args, "--dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let roms = RomSet::discover(&dir).map_err(|e| e.to_string())?;
    let game_str = get_flag(args, "--game").ok_or("missing required flag --game <seasons|ages>")?;
    let game = GameId::parse_cli(&game_str)
        .ok_or_else(|| format!("unknown --game {game_str:?} (use seasons or ages)"))?;
    roms.get(game)
        .cloned()
        .ok_or_else(|| format!("{} ROM not found in {}", game.display_name(), dir.display()))
}

fn cmd_info(args: &[String]) -> Result<(), String> {
    let dir = get_flag(args, "--dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let roms = RomSet::discover(&dir).map_err(|e| e.to_string())?;

    for rom in roms.iter() {
        let h = rom.header();
        println!("=== {} ===", rom.game_id().display_name());
        println!("  File:            {}", rom.path().display());
        println!("  Title / Code:    {:?} ({})", h.title, h.game_code);
        println!("  CGB Flag:        0x{:02X} | Cart: 0x{:02X} | Rev: {}", h.cgb_flag, h.cartridge_type, h.mask_rom_version);
        println!("  Size:            {} bytes ({} x 16 KiB banks)", rom.bytes().len(), rom.bank_count());
        println!(
            "  Checksums:       header=0x{:02X} ({}) | global=0x{:04X} ({})",
            h.header_checksum,
            if h.header_checksum_valid { "OK" } else { "BAD" },
            h.global_checksum,
            if h.global_checksum_valid { "OK" } else { "BAD" }
        );
        println!(
            "  SHA-256:         {} ({})",
            rom.sha256_hex(),
            if rom.is_known_clean_dump() {
                "Verified Clean US/AU Dump"
            } else {
                "Custom / Modified"
            }
        );
        println!();
    }
    Ok(())
}

fn cmd_banks(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    println!("=== {} Bank Occupancy (64 x 16 KiB) ===", rom.game_id());
    for stats in rom.scan_banks() {
        let pct = (stats.used_bytes as f64 / BANK_SIZE as f64) * 100.0;
        let bar_filled = ((pct / 100.0) * 20.0).round() as usize;
        let bar: String = "#".repeat(bar_filled) + &".".repeat(20 - bar_filled);
        println!(
            "  Bank {:02x} [{bar}] {:5}/{BANK_SIZE} ({:5.1}%)  free={:5} (pad 0x{:02x})",
            stats.bank, stats.used_bytes, pct, stats.trailing_padding_bytes, stats.padding_byte
        );
    }
    Ok(())
}

fn cmd_hex(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let addr_str = get_flag(args, "--addr").ok_or("missing required flag --addr <BB:AAAA>")?;
    let addr = BankAddr::parse(&addr_str).map_err(|e| e.to_string())?;
    let len = match get_flag(args, "--len") {
        Some(s) => parse_num(&s)?,
        None => 128,
    };
    let data = rom.slice(addr, len).map_err(|e| e.to_string())?;

    for (row_idx, chunk) in data.chunks(16).enumerate() {
        let row_addr = addr.offset((row_idx * 16) as u16);
        print!("{row_addr}  ");
        for i in 0..16 {
            if let Some(b) = chunk.get(i) {
                print!("{b:02x} ");
            } else {
                print!("   ");
            }
            if i == 7 {
                print!(" ");
            }
        }
        print!(" |");
        for &b in chunk {
            let ch = if (0x20..=0x7E).contains(&b) {
                b as char
            } else {
                '.'
            };
            print!("{ch}");
        }
        println!("|");
    }
    Ok(())
}

fn cmd_disasm(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let addr_str = get_flag(args, "--addr").ok_or("missing required flag --addr <BB:AAAA>")?;
    let addr = BankAddr::parse(&addr_str).map_err(|e| e.to_string())?;
    let count = match get_flag(args, "--count") {
        Some(s) => parse_num(&s)?,
        None => 32,
    };
    let slice = rom.slice_to_bank_end(addr).map_err(|e| e.to_string())?;
    let insns = sm83::disassemble_range(addr, slice, count);

    for insn in insns {
        let hex_bytes: String = insn
            .bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ");
        println!("  {}  {:<9}  {}", insn.addr, hex_bytes, insn.text);
    }
    Ok(())
}

fn cmd_dump_bank(args: &[String]) -> Result<(), String> {
    use std::fmt::Write as _;
    let rom = load_game(args)?;
    let bank_str = get_flag(args, "--bank").ok_or("missing required flag --bank <hex>")?;
    let bank = parse_num(&bank_str)?;
    if bank >= rom.bank_count() {
        return Err(format!("bank 0x{bank:02X} out of range"));
    }
    let out = get_flag(args, "--out").ok_or("missing required flag --out <file.asm>")?;
    let start_cpu = if bank == 0 { 0x0000 } else { 0x4000 };
    let addr = BankAddr::new(bank as u8, start_cpu);
    let slice = rom.slice_to_bank_end(addr).map_err(|e| e.to_string())?;
    let insns = sm83::disassemble_range(addr, slice, BANK_SIZE);

    let mut text = String::with_capacity(insns.len() * 36);
    let _ = writeln!(text, "; {} Bank 0x{:02X} Full SM83 Disassembly", rom.game_id(), bank);
    for insn in insns {
        let hex_bytes: String = insn
            .bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ");
        let _ = writeln!(text, "  {}  {:<9}  {}", insn.addr, hex_bytes, insn.text);
    }
    let out_path = PathBuf::from(&out);
    if let Some(parent) = out_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&out_path, text).map_err(|e| format!("write {}: {e}", out_path.display()))?;
    println!("Wrote {} ({} bytes)", out_path.display(), slice.len());
    Ok(())
}

fn cmd_ptrs(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let addr_str = get_flag(args, "--addr").ok_or("missing required flag --addr <BB:AAAA>")?;
    let addr = BankAddr::parse(&addr_str).map_err(|e| e.to_string())?;
    let count = match get_flag(args, "--count") {
        Some(s) => parse_num(&s)?,
        None => 16,
    };
    let stride = match get_flag(args, "--stride") {
        Some(s) => parse_num(&s)?,
        None => 2,
    };
    if stride != 2 && stride != 3 {
        return Err("--stride must be 2 (16-bit ptr) or 3 (bank + 16-bit ptr)".into());
    }

    let data = rom.slice(addr, count * stride).map_err(|e| e.to_string())?;
    for i in 0..count {
        let entry_addr = addr.offset((i * stride) as u16);
        let chunk = &data[i * stride..(i + 1) * stride];
        if stride == 2 {
            let ptr = u16::from_le_bytes([chunk[0], chunk[1]]);
            println!("  [{i:02x}] {entry_addr} -> ${ptr:04x}");
        } else {
            let bank = chunk[0];
            let ptr = u16::from_le_bytes([chunk[1], chunk[2]]);
            println!("  [{i:02x}] {entry_addr} -> {bank:02x}:{ptr:04x}");
        }
    }
    Ok(())
}

/// Minimal pure-Rust RGBA8 PNG encoder (uncompressed DEFLATE blocks, zero external crates).
fn write_png_rgba(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn adler32(data: &[u8]) -> u32 {
        let (mut s1, mut s2) = (1u32, 0u32);
        for &b in data {
            s1 = (s1 + u32::from(b)) % 65521;
            s2 = (s2 + s1) % 65521;
        }
        (s2 << 16) | s1
    }

    fn push_chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(tag);
        out.extend_from_slice(payload);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let row_bytes = (width as usize) * 4;
    let mut raw_scanlines = Vec::with_capacity((row_bytes + 1) * (height as usize));
    for y in 0..height as usize {
        raw_scanlines.push(0u8); // PNG filter type 0 (None)
        raw_scanlines.extend_from_slice(&rgba[y * row_bytes..(y + 1) * row_bytes]);
    }

    // Wrap raw_scanlines in a valid zlib stream using uncompressed DEFLATE blocks (max 65535 bytes each).
    let mut zlib = Vec::with_capacity(raw_scanlines.len() + 64);
    zlib.push(0x78); // CMF: DEFLATE, 32K window
    zlib.push(0x01); // FLG: FCHECK passes for 0x7801
    let chunks: Vec<&[u8]> = raw_scanlines.chunks(65_535).collect();
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_last = idx + 1 == chunks.len();
        zlib.push(u8::from(is_last)); // BFINAL + BTYPE=00 (stored)
        let len = chunk.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    zlib.extend_from_slice(&adler32(&raw_scanlines).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    fs::write(path, png).map_err(|e| e.to_string())
}

fn cmd_dump_map(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let group = get_flag(args, "--group")
        .ok_or_else(|| "missing --group <0..5>".to_string())
        .and_then(|s| parse_num(&s))? as u8;
    let season = match get_flag(args, "--season") {
        Some(s) => parse_num(&s)? as u8,
        None => 0,
    };
    let out_path = PathBuf::from(get_flag(args, "--out").ok_or("missing --out <file.png>")?);

    let (w, h, rgba) = if let Some(room_str) = get_flag(args, "--room") {
        let room_id = parse_num(&room_str)? as u8;
        let raw_ts = world_data::load_room_tileset_id(&rom, group, room_id)
            .map_err(|e| e.to_string())?;
        let ts = world_data::load_tileset(&rom, raw_ts, season).map_err(|e| e.to_string())?;
        let layout = world_data::load_room_layout(&rom, ts.header.layout_group, room_id)
            .map_err(|e| e.to_string())?;
        println!(
            "Rendering {} group={group} room=0x{room_id:02x} ts=0x{raw_ts:02x} (main_gfx=0x{:02x}, pal=0x{:02x}, lg={})...",
            rom.game_id(),
            ts.header.main_gfx,
            ts.header.palette_header,
            ts.header.layout_group
        );
        world_data::render_room_rgba(&ts, &layout)
    } else {
        println!(
            "Rendering {} full 16x16 group={group} season={season}...",
            rom.game_id()
        );
        world_data::render_group_atlas_rgba(&rom, group, season).map_err(|e| e.to_string())?
    };

    write_png_rgba(&out_path, w, h, &rgba)?;
    println!("Wrote {} ({w}x{h})", out_path.display());
    Ok(())
}

fn cmd_dump_ui(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let out_dir = PathBuf::from(get_flag(args, "--out").unwrap_or_else(|| "dumps".to_string()));
    let tag = rom.game_id().short_name();

    let map0 = ui_assets::load_ingame_minimap(&rom, false).map_err(|e| e.to_string())?;
    write_png_rgba(
        &out_dir.join(format!("minimap_{tag}_0.png")),
        map0.width,
        map0.height,
        &map0.rgba,
    )?;
    let map1 = ui_assets::load_ingame_minimap(&rom, true).map_err(|e| e.to_string())?;
    write_png_rgba(
        &out_dir.join(format!("minimap_{tag}_1.png")),
        map1.width,
        map1.height,
        &map1.rgba,
    )?;
    let (w, h, sheet8) =
        ui_assets::render_vram0_sheet(&rom, 0x08, 0xFF, 0).map_err(|e| e.to_string())?;
    write_png_rgba(&out_dir.join(format!("gfx08_{tag}.png")), w, h, &sheet8)?;

    let (w1, h1, sheet8_b1) =
        ui_assets::render_vram_bank_sheet(&rom, 0x08, 0xFF, 0, 1).map_err(|e| e.to_string())?;
    write_png_rgba(&out_dir.join(format!("gfx08_b1_{tag}.png")), w1, h1, &sheet8_b1)?;

    let (w83, h83, sheet83_b1) =
        ui_assets::render_vram_bank_sheet(&rom, 0x83, 0xFF, 0, 1).map_err(|e| e.to_string())?;
    write_png_rgba(&out_dir.join(format!("gfx83_b1_{tag}.png")), w83, h83, &sheet83_b1)?;

    // Also render all 8 frames of Interaction 0x00 (cut-bush leaves) side-by-side at 4x scale
    let seq = oracle_rom::metasprites::load_object_sprite_sequence(
        &rom,
        oracle_rom::objects::ObjectKind::Interaction,
        0x00,
        0x00,
        0x00,
        oracle_rom::sprites::Facing::Down,
    )
    .map_err(|e| e.to_string())?;
    if !seq.frames.is_empty() {
        let cell = 40u32;
        let scale = 4u32;
        let out_w = (seq.frames.len() as u32) * cell * scale;
        let out_h = cell * scale;
        let mut rgba = vec![0u8; (out_w * out_h * 4) as usize];
        // Light cream backdrop so green leaves & black outlines stand out clearly
        for px in rgba.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[248, 240, 168, 255]);
        }
        for (i, frame) in seq.frames.iter().enumerate() {
            let cx = (i as i32) * (cell as i32) + (cell as i32) / 2;
            let cy = (cell as i32) / 2;
            for y in 0..frame.height {
                for x in 0..frame.width {
                    let src = ((y * frame.width + x) * 4) as usize;
                    if frame.rgba[src + 3] == 0 {
                        continue;
                    }
                    let bx = cx - frame.origin_x + (x as i32);
                    let by = cy - frame.origin_y + (y as i32);
                    if bx < 0 || by < 0 || bx >= ((seq.frames.len() as u32) * cell) as i32 || by >= cell as i32 {
                        continue;
                    }
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let dx = (bx as u32) * scale + sx;
                            let dy = (by as u32) * scale + sy;
                            let dst = ((dy * out_w + dx) * 4) as usize;
                            rgba[dst..dst + 4].copy_from_slice(&frame.rgba[src..src + 4]);
                        }
                    }
                }
            }
        }
        write_png_rgba(&out_dir.join(format!("bush_leaves_{tag}.png")), out_w, out_h, &rgba)?;
    }

    // Also render Link's 4-direction x 4-phase Wooden Sword swing contact sheet at 4x scale
    let link_spr = oracle_rom::sprites::LinkSprites::load_from_rom(&rom, 0)
        .map_err(|e| e.to_string())?;
    let dirs = [
        oracle_rom::sprites::Facing::Up,
        oracle_rom::sprites::Facing::Right,
        oracle_rom::sprites::Facing::Down,
        oracle_rom::sprites::Facing::Left,
    ];
    let sample_timers: [u8; 4] = [17, 14, 11, 3];
    let cell = 56u32;
    let scale = 4u32;
    let sw_w = 4 * cell * scale;
    let sw_h = 4 * cell * scale;
    let mut sw_rgba = vec![0u8; (sw_w * sw_h * 4) as usize];
    for px in sw_rgba.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[240, 232, 168, 255]);
    }
    let blit_16 = |dst_buf: &mut [u8], spr: &[u8; 16 * 16 * 4], ox: i32, oy: i32| {
        for y in 0..16i32 {
            for x in 0..16i32 {
                let s = ((y * 16 + x) * 4) as usize;
                if spr[s + 3] == 0 {
                    continue;
                }
                let bx = ox + x;
                let by = oy + y;
                if bx < 0 || by < 0 || bx >= (4 * cell) as i32 || by >= (4 * cell) as i32 {
                    continue;
                }
                for sy in 0..scale {
                    for sx in 0..scale {
                        let dx = (bx as u32) * scale + sx;
                        let dy = (by as u32) * scale + sy;
                        let d = ((dy * sw_w + dx) * 4) as usize;
                        dst_buf[d..d + 4].copy_from_slice(&spr[s..s + 4]);
                    }
                }
            }
        }
    };
    for (r, &facing) in dirs.iter().enumerate() {
        for (c, &timer) in sample_timers.iter().enumerate() {
            let cx = (c as i32) * (cell as i32) + (cell as i32) / 2;
            let cy = (r as i32) * (cell as i32) + (cell as i32) / 2;
            if let Some(vis) = oracle_rom::sprites::LinkSprites::sword_swing_visual(facing, timer) {
                let body = if vis.use_windup_pose {
                    link_spr.swing_windup_rgba(facing)
                } else {
                    link_spr.swing_pose_rgba(facing)
                };
                let sword = &link_spr.sword_blades[vis.blade_idx];
                let bx = cx + vis.body_dx as i32 - 8;
                let by = cy + vis.body_dy as i32 - 8;
                let sx = cx + vis.sword_dx as i32 - 8;
                let sy = cy + vis.sword_dy as i32 - 8;
                if vis.sword_behind {
                    blit_16(&mut sw_rgba, sword, sx, sy);
                    blit_16(&mut sw_rgba, body, bx, by);
                } else {
                    blit_16(&mut sw_rgba, body, bx, by);
                    blit_16(&mut sw_rgba, sword, sx, sy);
                }
            }
        }
    }
    write_png_rgba(&out_dir.join(format!("link_sword_anim_{tag}.png")), sw_w, sw_h, &sw_rgba)?;

    let (wb0, hb0, sheetb0) =
        ui_assets::render_vram0_sheet(&rom, 0xB0, 0xFF, 0).map_err(|e| e.to_string())?;
    write_png_rgba(&out_dir.join(format!("gfxb0_{tag}.png")), wb0, hb0, &sheetb0)?;

    let (wa0, ha0, sheeta0) =
        ui_assets::render_vram0_sheet(&rom, 0xA0, 0xFF, 0).map_err(|e| e.to_string())?;
    write_png_rgba(&out_dir.join(format!("gfxa0_{tag}.png")), wa0, ha0, &sheeta0)?;

    println!("Dumped UI sheets & minimaps for {tag} into {}", out_dir.display());
    Ok(())
}

fn cmd_objects(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let group: u8 = get_flag(args, "--group")
        .ok_or("missing --group <0..7>")?
        .parse()
        .map_err(|_| "invalid --group (expected 0..7)")?;
    let room_str = get_flag(args, "--room").ok_or("missing --room <hex>")?;
    let room_id =
        u8::from_str_radix(room_str.trim_start_matches("0x").trim_start_matches("0X"), 16)
            .map_err(|_| format!("invalid --room {room_str:?}"))?;

    let list = objects::load_room_objects(&rom, group, room_id).map_err(|e| e.to_string())?;
    println!(
        "=== {} Group {group} Room 0x{room_id:02X} ({} — {} spawns) ===",
        rom.game_id(),
        list.stream_addr,
        list.spawns.len()
    );
    for (idx, s) in list.spawns.iter().enumerate() {
        let pos = match s.position {
            objects::ObjectPosition::None => "pos=none".to_string(),
            objects::ObjectPosition::Exact { x, y } => format!("pos=({x:3},{y:3}) [0x{x:02X},0x{y:02X}]"),
            objects::ObjectPosition::Random { count } => format!("pos=random(x{count})"),
        };
        let extra = match s.var03 {
            Some(v) => format!(" var03=0x{v:02X}"),
            None => String::new(),
        };
        println!(
            "  [{idx:02}] op=${:02X} {:?} id=0x{:02X} sub=0x{:02X}{extra} {pos} cond=0x{:02X} phase={:?} flags=0x{:02X}",
            s.source_opcode, s.kind, s.id, s.subid, s.condition_mask, s.event_phase, s.flags.raw
        );
    }
    Ok(())
}

fn cmd_room(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let group: u8 = get_flag(args, "--group")
        .ok_or("missing --group <0..5>")?
        .parse()
        .map_err(|_| "invalid --group (expected 0..5)")?;
    let season: u8 = match get_flag(args, "--season") {
        Some(s) => s.parse().map_err(|_| "invalid --season (expected 0..3)")?,
        None => 0,
    };
    let room_str = get_flag(args, "--room").ok_or("missing --room <hex>")?;
    let room_id =
        u8::from_str_radix(room_str.trim_start_matches("0x").trim_start_matches("0X"), 16)
            .map_err(|_| format!("invalid --room {room_str:?}"))?;

    let raw_ts = world_data::load_room_tileset_id(&rom, group, room_id).map_err(|e| e.to_string())?;
    let ts = world_data::load_tileset(&rom, raw_ts, season).map_err(|e| e.to_string())?;
    let layout = world_data::load_room_layout(&rom, ts.header.layout_group, room_id)
        .map_err(|e| e.to_string())?;
    let room_warps = warps::load_room_warps(&rom, group, room_id).map_err(|e| e.to_string())?;

    println!(
        "=== {} Group {group} Room 0x{room_id:02X} (ts=0x{:02X} col_type={} layout_grp={} {}x{}) ===",
        rom.game_id(),
        ts.header.raw_id,
        ts.header.collision_type,
        ts.header.layout_group,
        layout.width,
        layout.height
    );
    println!("Metatiles (tid:col):");
    for r in 0..layout.height {
        print!("  r{r:X}: ");
        for c in 0..layout.width {
            let tid = layout.get(c, r);
            let col = ts.metatiles[usize::from(tid)].collision;
            print!("{tid:02X}:{col:02X} ");
        }
        println!();
    }
    println!("Warps ({}):", room_warps.len());
    for (i, w) in room_warps.iter().enumerate() {
        println!(
            "  [{i}] {:?} -> g{} r{:02X} col=0x{:X} row=0x{:X} trans=0x{:02X}",
            w.trigger, w.dest_group, w.dest_room, w.dest_col, w.dest_row, w.transition
        );
    }
    Ok(())
}

fn cmd_tileset(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let group = get_flag(args, "--group")
        .ok_or_else(|| "missing --group <0..5>".to_string())
        .and_then(|s| parse_num(&s))? as u8;
    let room_id = get_flag(args, "--room")
        .ok_or_else(|| "missing --room <hex>".to_string())
        .and_then(|s| parse_num(&s))? as u8;
    let season = match get_flag(args, "--season") {
        Some(s) => parse_num(&s)? as u8,
        None => 0,
    };
    let out_path = PathBuf::from(get_flag(args, "--out").ok_or("missing --out <file.png>")?);
    let raw_ts =
        world_data::load_room_tileset_id(&rom, group, room_id).map_err(|e| e.to_string())?;
    let ts = world_data::load_tileset(&rom, raw_ts, season).map_err(|e| e.to_string())?;
    let layout = world_data::RoomLayout {
        width: 16,
        height: 16,
        tiles: (0..=255u8).collect(),
    };
    let (w, h, rgba) = world_data::render_room_rgba(&ts, &layout);
    write_png_rgba(&out_path, w, h, &rgba)?;
    println!(
        "Wrote {} ({w}x{h}, ts=0x{raw_ts:02X}, col_type={})",
        out_path.display(),
        ts.header.collision_type
    );
    Ok(())
}

fn cmd_text(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let group = get_flag(args, "--group")
        .ok_or_else(|| "missing --group <hex>".to_string())
        .and_then(|s| parse_num(&s))? as u8;
    let index = get_flag(args, "--index")
        .ok_or_else(|| "missing --index <hex>".to_string())
        .and_then(|s| parse_num(&s))? as u8;
    let decoded = text::decode_text(&rom, group, index, &text::TextSubstitutions::default())
        .map_err(|e| e.to_string())?;
    println!(
        "=== {} TX_{:02X}{:02X} (choices={}) ===",
        rom.game_id(),
        group,
        index,
        decoded.choice_count
    );
    println!("{}", decoded.plain_text);
    Ok(())
}

fn cmd_font(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let out_path = PathBuf::from(get_flag(args, "--out").ok_or("missing --out <file.png>")?);
    let font = text::RomFont::load_from_rom(&rom).map_err(|e| e.to_string())?;
    let (w, h, rgba) = font.render_ascii_contact_sheet();
    write_png_rgba(&out_path, w, h, &rgba)?;
    println!("Wrote {} ROM font contact sheet to {} ({w}x{h})", rom.game_id(), out_path.display());
    Ok(())
}

fn cmd_chests_and_signs(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let group = get_flag(args, "--group")
        .map(|s| parse_num(&s))
        .transpose()?
        .unwrap_or(0) as u8;
    let subs = text::TextSubstitutions::default();
    let signs = chests::load_group_signposts(&rom, group).map_err(|e| e.to_string())?;
    println!("=== {} Group {group} Signposts ({}) ===", rom.game_id(), signs.len());
    for s in signs.iter().take(6) {
        let dec = text::decode_text(&rom, s.text_group, s.text_index, &subs).map_err(|e| e.to_string())?;
        println!(
            "  r{:02X} tile=0x{:02X} TX_{:02X}{:02X}: {:?}",
            s.room_id, s.tile_pos, s.text_group, s.text_index, dec.plain_text
        );
    }
    let ch = chests::load_group_chests(&rom, group).map_err(|e| e.to_string())?;
    println!("=== {} Group {group} Chests ({}) ===", rom.game_id(), ch.len());
    for c in ch.iter().take(8) {
        let info = chests::lookup_treasure_object(&rom, c.treasure_id, c.treasure_subid)
            .map_err(|e| e.to_string())?;
        let txt = match info.text_index {
            Some(ti) => text::decode_text(&rom, chests::TREASURE_TEXT_GROUP, ti, &subs)
                .map(|d| d.plain_text)
                .unwrap_or_default(),
            None => String::new(),
        };
        println!(
            "  r{:02X} tile=0x{:02X} treasure=0x{:02X}:0x{:02X} param=0x{:02X} cm={} gfx=0x{:02X} text={:?}",
            c.room_id, c.tile_pos, c.treasure_id, c.treasure_subid, info.param, info.collect_mode, info.gfx_index, txt
        );
    }
    Ok(())
}

fn cmd_inventory_bg(args: &[String]) -> Result<(), String> {
    let rom = load_game(args)?;
    let submenu = get_flag(args, "--submenu")
        .map(|s| parse_num(&s))
        .transpose()?
        .unwrap_or(0) as u8;
    let out = get_flag(args, "--out").ok_or("missing required flag --out <file.png>")?;
    let (w, h, mut rgba) =
        oracle_rom::ui_assets::load_authentic_inventory_bg(&rom, submenu).map_err(|e| e.to_string())?;
    // For submenu 0 visual verification, overlay decoded 3F:6D63/6D87 icons for Sword (0x05),
    // Shield (0x01), Bombs (0x03), and Feather (0x17) at exact 02:5B0B grid coordinates!
    if submenu == 0 {
        for (i, tid) in [0x05u8, 0x01, 0x03, 0x17].iter().enumerate() {
            if let Some(cell) = oracle_rom::ui_assets::decode_inventory_item_cell_24x16(&rom, *tid, 1) {
                let ox = 24 + i * 32;
                let oy = 8;
                for y in 0..16 {
                    for x in 0..24 {
                        let s = (y * 24 + x) * 4;
                        if cell[s + 3] > 0 {
                            let d = (((oy + y) * w as usize) + (ox + x)) * 4;
                            rgba[d..d + 4].copy_from_slice(&cell[s..s + 4]);
                        }
                    }
                }
            }
        }
        if let Some((cl, cr)) = oracle_rom::ui_assets::decode_inventory_cursor_8x16(&rom) {
            for (ox, spr) in [(16usize, &cl), (48usize, &cr)] {
                for y in 0..16 {
                    for x in 0..8 {
                        let s = (y * 8 + x) * 4;
                        if spr[s + 3] > 0 {
                            let d = (((8 + y) * w as usize) + (ox + x)) * 4;
                            rgba[d..d + 4].copy_from_slice(&spr[s..s + 4]);
                        }
                    }
                }
            }
        }
    }
    write_png_rgba(&PathBuf::from(out), w, h, &rgba)?;
    Ok(())
}

fn cmd_coverage(args: &[String]) -> Result<(), String> {
    let has_init = args.iter().any(|a| a == "--init");
    let has_force = args.iter().any(|a| a == "--force");
    let has_status = args.iter().any(|a| a == "--status");
    let has_sync = args.iter().any(|a| a == "--sync");
    let has_check = args.iter().any(|a| a == "--check");
    let set_pos = args.iter().position(|a| a == "--set");

    if !has_init && !has_status && !has_sync && !has_check && set_pos.is_none() {
        return Err("specify --init, --set <category>.<id> <status>, --sync, --check, or --status".into());
    }

    if has_init {
        let dir = get_flag(args, "--dir")
            .map(PathBuf::from)
            .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let roms = RomSet::discover(&dir).map_err(|e| e.to_string())?;
        let seasons = roms.seasons.as_ref().ok_or("Seasons (AZ7E) ROM not found")?;
        let ages = roms.ages.as_ref().ok_or("Ages (AZ8E) ROM not found")?;
        let mut toml = coverage::generate_coverage_toml(seasons, ages).map_err(|e| e.to_string())?;
        let out_path = PathBuf::from(
            get_flag(args, "--out").unwrap_or_else(|| "docs/coverage.toml".to_string()),
        );
        if !has_force && out_path.exists() {
            let existing_raw = fs::read_to_string(&out_path)
                .map_err(|e| format!("read {}: {e}", out_path.display()))?;
            let existing = coverage::parse_coverage_toml(&existing_raw)?;
            let mut ledger = coverage::parse_coverage_toml(&toml)?;
            ledger.merge_existing(&existing);
            toml = ledger.to_toml();
        }
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        fs::write(&out_path, &toml).map_err(|e| e.to_string())?;
        println!("Wrote {}", out_path.display());
        if has_status {
            let ledger = coverage::parse_coverage_toml(&toml)?;
            print!("{}", coverage::format_coverage_dashboard(&ledger));
        }
        return Ok(());
    }

    if let Some(pos) = set_pos {
        let key = args
            .get(pos + 1)
            .ok_or("missing <category>.<id> after --set")?;
        let status_str = args
            .get(pos + 2)
            .ok_or("missing <todo|implemented|blocked> after --set <category>.<id>")?;
        let (category, id) = key
            .split_once('.')
            .ok_or_else(|| format!("invalid --set key {key:?}: expected <category>.<id>"))?;
        let status = coverage::CoverageStatus::parse(status_str)?;
        if status == coverage::CoverageStatus::TraceVerified {
            return Err(
                "manual `--set ... trace-verified` is disabled: add a dual-ROM scenario in tests/scenarios/ and run `oracle-inspect coverage --sync` or `cargo run -p xtask -- verify`"
                    .into(),
            );
        }
        let notes = get_flag(args, "--notes");
        let file_path = PathBuf::from(
            get_flag(args, "--file").unwrap_or_else(|| "docs/coverage.toml".to_string()),
        );
        let raw = fs::read_to_string(&file_path)
            .map_err(|e| format!("read {}: {e}", file_path.display()))?;
        let mut ledger = coverage::parse_coverage_toml(&raw)?;
        ledger.set_entry(category, id, status, notes.as_deref())?;
        fs::write(&file_path, ledger.to_toml()).map_err(|e| e.to_string())?;
        println!("Updated {category}.{id} -> {}", status.as_str());
        if has_status {
            print!("{}", coverage::format_coverage_dashboard(&ledger));
        }
        return Ok(());
    }

    let file_path = PathBuf::from(
        get_flag(args, "--file").unwrap_or_else(|| "docs/coverage.toml".to_string()),
    );
    let scenarios_dir = PathBuf::from(
        get_flag(args, "--scenarios").unwrap_or_else(|| "tests/scenarios".to_string()),
    );

    if has_sync {
        let raw = fs::read_to_string(&file_path)
            .map_err(|e| format!("read {}: {e}", file_path.display()))?;
        let mut ledger = coverage::parse_coverage_toml(&raw)?;
        let scenarios = coverage::load_scenario_covers(&scenarios_dir)?;
        let report = ledger.sync_from_scenarios(&scenarios);
        if !report.invalid_covers.is_empty() {
            return Err(format!("invalid scenario covers: {:?}", report.invalid_covers));
        }
        if !report.placeholder_addrs.is_empty() {
            return Err(format!("placeholder addresses remain: {:?}", report.placeholder_addrs));
        }
        fs::write(&file_path, ledger.to_toml()).map_err(|e| e.to_string())?;
        println!(
            "Synced {} (promoted: {}, downgraded_stale: {})",
            file_path.display(),
            report.promoted.len(),
            report.stale_trace_verified.len()
        );
        if has_status {
            print!("{}", coverage::format_coverage_dashboard(&ledger));
        }
        return Ok(());
    }

    if has_check {
        let raw = fs::read_to_string(&file_path)
            .map_err(|e| format!("read {}: {e}", file_path.display()))?;
        let ledger = coverage::parse_coverage_toml(&raw)?;
        let scenarios = coverage::load_scenario_covers(&scenarios_dir)?;
        let report = ledger.check_against_scenarios(&scenarios);
        if !report.is_consistent() {
            return Err(format!(
                "coverage consistency check failed: stale={:?}, unpromoted={:?}, invalid_covers={:?}, placeholders={:?}",
                report.stale_trace_verified,
                report.unpromoted_covered,
                report.invalid_covers,
                report.placeholder_addrs
            ));
        }
        println!("Coverage ledger {} is consistent with {} scenario(s).", file_path.display(), scenarios.len());
        return Ok(());
    }

    let raw = fs::read_to_string(&file_path)
        .map_err(|e| format!("read {}: {e}", file_path.display()))?;
    let ledger = coverage::parse_coverage_toml(&raw)?;
    print!("{}", coverage::format_coverage_dashboard(&ledger));
    Ok(())
}

fn cmd_find_enemy(args: &[String]) -> Result<(), String> {
    let dir = get_flag(args, "--dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let id_str = get_flag(args, "--id").ok_or("missing required flag --id <hex>")?;
    let target_id = u8::try_from(parse_num(&id_str)?)
        .map_err(|_| format!("--id out of 0..=0xFF range: {id_str}"))?;
    let subid_filter = match get_flag(args, "--subid") {
        Some(s) => Some(
            u8::try_from(parse_num(&s)?)
                .map_err(|_| format!("--subid out of 0..=0xFF range: {s}"))?,
        ),
        None => None,
    };
    let limit = match get_flag(args, "--limit") {
        Some(s) => parse_num(&s)?,
        None => 32,
    };
    let game_flag = get_flag(args, "--game").unwrap_or_else(|| "both".to_string());
    let games: Vec<GameId> = match game_flag.to_ascii_lowercase().as_str() {
        "both" => vec![GameId::Seasons, GameId::Ages],
        other => {
            let g = GameId::parse_cli(other)
                .ok_or_else(|| format!("unknown --game {other:?} (use seasons, ages, or both)"))?;
            vec![g]
        }
    };

    let roms = RomSet::discover(&dir).map_err(|e| e.to_string())?;
    for game in games {
        let rom = roms
            .get(game)
            .ok_or_else(|| format!("{} ROM not found in {}", game.display_name(), dir.display()))?;
        println!("=== {} (enemy 0x{:02X}) ===", rom.game_id().display_name(), target_id);
        let mut total_matches = 0usize;
        let mut matching_rooms = 0usize;
        let mut printed = 0usize;

        for group in 0u8..=7 {
            for room in 0x00u8..=0xFF {
                let Ok(list) = objects::load_room_objects(rom, group, room) else {
                    continue;
                };
                let mut room_has_match = false;
                for s in &list.spawns {
                    if s.kind == objects::ObjectKind::Enemy
                        && s.id == target_id
                        && subid_filter.is_none_or(|sub| s.subid == sub)
                    {
                        total_matches += 1;
                        room_has_match = true;
                        if limit == 0 || printed < limit {
                            println!(
                                "  g{group} r0x{room:02X}  id=0x{:02X} sub=0x{:02X}  op=0x{:02X}  pos={:?}  cond=0x{:02X}  phase={:?}  total_spawns={}",
                                s.id,
                                s.subid,
                                s.source_opcode,
                                s.position,
                                s.condition_mask,
                                s.event_phase,
                                list.spawns.len()
                            );
                            printed += 1;
                        }
                    }
                }
                if room_has_match {
                    matching_rooms += 1;
                }
            }
        }
        println!(
            "  Summary: {total_matches} spawn(s) across {matching_rooms} room(s){}",
            if limit > 0 && total_matches > printed {
                format!(" (showing first {printed}; pass --limit 0 for all)")
            } else {
                String::new()
            }
        );
        println!();
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct EnemyRoomCandidate {
    group: u8,
    room: u8,
    subid: u8,
    opcode: u8,
    position: objects::ObjectPosition,
    condition_mask: u8,
    event_phase: objects::EventPhase,
    total_spawns: usize,
}

fn find_enemy_rooms(
    rom: &OracleRom,
    target_id: u8,
    subid_filter: Option<u8>,
) -> Vec<EnemyRoomCandidate> {
    let mut out = Vec::new();
    for group in 0u8..=7 {
        for room in 0x00u8..=0xFF {
            let Ok(list) = objects::load_room_objects(rom, group, room) else {
                continue;
            };
            for s in &list.spawns {
                if s.kind == objects::ObjectKind::Enemy
                    && s.id == target_id
                    && subid_filter.is_none_or(|sub| s.subid == sub)
                {
                    out.push(EnemyRoomCandidate {
                        group,
                        room,
                        subid: s.subid,
                        opcode: s.source_opcode,
                        position: s.position,
                        condition_mask: s.condition_mask,
                        event_phase: s.event_phase,
                        total_spawns: list.spawns.len(),
                    });
                }
            }
        }
    }
    // Prefer unconditional spawns (`condition_mask == 0` -> sort key 0), non-intro groups (`group != 0` -> 0),
    // and uncluttered rooms (`total_spawns` ascending).
    out.sort_by_key(|c| {
        (
            u8::from(c.condition_mask != 0),
            u8::from(c.group == 0),
            c.total_spawns,
            c.group,
            c.room,
        )
    });
    out
}

fn cmd_enemy_brief(args: &[String]) -> Result<(), String> {
    let dir = get_flag(args, "--dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let id_str = get_flag(args, "--id").ok_or("missing required flag --id <hex>")?;
    let target_id = u8::try_from(parse_num(&id_str)?)
        .map_err(|_| format!("--id out of 0..=0xFF range: {id_str}"))?;
    let subid_filter = match get_flag(args, "--subid") {
        Some(s) => Some(
            u8::try_from(parse_num(&s)?)
                .map_err(|_| format!("--subid out of 0..=0xFF range: {s}"))?,
        ),
        None => None,
    };
    let count = match get_flag(args, "--count") {
        Some(s) => parse_num(&s)?,
        None => 60,
    };
    let limit = match get_flag(args, "--limit") {
        Some(s) => parse_num(&s)?,
        None => 8,
    };

    let roms = RomSet::discover(&dir).map_err(|e| e.to_string())?;
    let stat_subid = subid_filter.unwrap_or(0);

    for game in [GameId::Seasons, GameId::Ages] {
        let rom = roms
            .get(game)
            .ok_or_else(|| format!("{} ROM not found in {}", game.display_name(), dir.display()))?;
        let stats = enemies::lookup_enemy_stats(rom, target_id, stat_subid)
            .map_err(|e| e.to_string())?;
        let entry = coverage::resolve_enemy_code_addr(rom, target_id).map_err(|e| e.to_string())?;
        let rooms = find_enemy_rooms(rom, target_id, subid_filter);

        println!("=== {} (enemy 0x{:02X}, subid 0x{:02X}) ===", rom.game_id().display_name(), target_id, stat_subid);
        println!(
            "  Entry: {}  |  Stats: hp={} dmg={}q rx={} ry={} gfx=0x{:02X} coll={} oam_flags=0x{:02X} tile_base=0x{:02X}",
            entry,
            stats.health,
            stats.contact_damage_quarter_hearts,
            stats.collision_radius_x,
            stats.collision_radius_y,
            stats.gfx_id,
            stats.collision_mode,
            stats.oam_flags,
            stats.oam_tile_base
        );
        println!("  Spawns ({} total, showing up to {}):", rooms.len(), limit);
        for c in rooms.iter().take(limit) {
            println!(
                "    g{} r0x{:02X}  sub=0x{:02X} op=0x{:02X} pos={:?} cond=0x{:02X} phase={:?} total_spawns={}",
                c.group, c.room, c.subid, c.opcode, c.position, c.condition_mask, c.event_phase, c.total_spawns
            );
        }
        println!("  Disassembly ({count} insns from {entry}):");
        let slice = rom.slice_to_bank_end(entry).map_err(|e| e.to_string())?;
        for insn in sm83::disassemble_range(entry, slice, count) {
            let hex_bytes: String = insn
                .bytes
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join(" ");
            println!("    {}  {:<9}  {}", insn.addr, hex_bytes, insn.text);
        }
        println!();
    }
    Ok(())
}

fn format_scenario_game_block(
    game_key: &str,
    target_id: u8,
    cand: &EnemyRoomCandidate,
) -> String {
    let (wx, wy) = match cand.position {
        objects::ObjectPosition::Exact { x, y } => {
            // Place Link 24px away on the horizontal axis, clamped inside room bounds.
            let lx = if i32::from(x) >= 48 {
                i32::from(x) - 24
            } else {
                i32::from(x) + 24
            };
            (lx, i32::from(y))
        }
        objects::ObjectPosition::Random { .. } | objects::ObjectPosition::None => (80, 64),
    };
    format!(
        "  \"{game_key}\": {{\n\
         \x20   \"warp\": {{\n\
         \x20     \"group\": {},\n\
         \x20     \"room\": \"0x{:02X}\",\n\
         \x20     \"x\": {wx},\n\
         \x20     \"y\": {wy},\n\
         \x20     \"settle_frames\": 2\n\
         \x20   }},\n\
         \x20   \"inject\": {{\n\
         \x20     \"link_facing\": 2,\n\
         \x20     \"clear_interactions\": true,\n\
         \x20     \"keep_enemy_ids\": [{target_id}],\n\
         \x20     \"settle_frames\": 20,\n\
         \x20     \"rng\": [47, 91]\n\
         \x20   }},\n\
         \x20   \"inputs\": [\n\
         \x20     {{ \"frames\": 240, \"buttons\": [] }}\n\
         \x20   ]\n\
         \x20 }}",
        cand.group, cand.room
    )
}

fn cmd_scaffold_scenario(args: &[String]) -> Result<(), String> {
    let dir = get_flag(args, "--dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let name = get_flag(args, "--name").ok_or("missing required flag --name <scenario_name>")?;
    let id_str = get_flag(args, "--id").ok_or("missing required flag --id <hex>")?;
    let target_id = u8::try_from(parse_num(&id_str)?)
        .map_err(|_| format!("--id out of 0..=0xFF range: {id_str}"))?;
    let subid_filter = match get_flag(args, "--subid") {
        Some(s) => Some(
            u8::try_from(parse_num(&s)?)
                .map_err(|_| format!("--subid out of 0..=0xFF range: {s}"))?,
        ),
        None => None,
    };
    let force = args.iter().any(|a| a == "--force");
    let out_flag = get_flag(args, "--out");

    let roms = RomSet::discover(&dir).map_err(|e| e.to_string())?;
    let mut game_blocks = Vec::new();
    for (game, key) in [(GameId::Seasons, "seasons"), (GameId::Ages, "ages")] {
        let rom = roms
            .get(game)
            .ok_or_else(|| format!("{} ROM not found in {}", game.display_name(), dir.display()))?;
        let rooms = find_enemy_rooms(rom, target_id, subid_filter);
        if let Some(best) = rooms.first() {
            game_blocks.push(format_scenario_game_block(key, target_id, best));
        } else {
            eprintln!(
                "warning: no room in {} spawns enemy 0x{:02X}; omitting \"{key}\" block",
                rom.game_id().display_name(),
                target_id
            );
        }
    }
    if game_blocks.is_empty() {
        return Err(format!(
            "no room in Seasons or Ages spawns enemy 0x{target_id:02X}"
        ));
    }

    let json = format!(
        "{{\n\
         \x20 \"name\": \"{name}\",\n\
         \x20 \"covers\": [\n\
         \x20   \"enemies.0x{target_id:02X}\"\n\
         \x20 ],\n\
         {},\n\
         \x20 \"diff\": {{\n\
         \x20   \"check_rng\": \"exact\",\n\
         \x20   \"min_rng_transitions\": 4,\n\
         \x20   \"check_enemies\": [{target_id}],\n\
         \x20   \"unmapped_allowlist\": [\n\
         \x20     \"anim_counter\",\n\
         \x20     \"anim_param\",\n\
         \x20     \"invincibility\",\n\
         \x20     \"knockback\",\n\
         \x20     \"oam_flags\",\n\
         \x20     \"oam_tile_base\",\n\
         \x20     \"var03\",\n\
         \x20     \"state2\",\n\
         \x20     \"counter2\",\n\
         \x20     \"vars_30_3f_other\"\n\
         \x20   ]\n\
         \x20 }}\n\
         }}\n",
        game_blocks.join(",\n")
    );

    if out_flag.as_deref() == Some("-") {
        print!("{json}");
        return Ok(());
    }

    let out_path = match out_flag {
        Some(p) => PathBuf::from(p),
        None => dir.join("tests").join("scenarios").join(format!("{name}.json")),
    };
    if out_path.exists() && !force {
        return Err(format!(
            "refusing to overwrite existing {} (pass --force to overwrite)",
            out_path.display()
        ));
    }
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    fs::write(&out_path, &json)
        .map_err(|e| format!("failed to write {}: {e}", out_path.display()))?;
    println!("Wrote {}", out_path.display());
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let Some(cmd) = args.get(1).map(String::as_str) else {
        print_usage();
        return ExitCode::SUCCESS;
    };

    let result = match cmd {
        "info" => cmd_info(&args[2..]),
        "banks" => cmd_banks(&args[2..]),
        "hex" => cmd_hex(&args[2..]),
        "disasm" => cmd_disasm(&args[2..]),
        "dump-bank" => cmd_dump_bank(&args[2..]),
        "ptrs" => cmd_ptrs(&args[2..]),
        "dump-map" => cmd_dump_map(&args[2..]),
        "dump-ui" => cmd_dump_ui(&args[2..]),
        "objects" => cmd_objects(&args[2..]),
        "find-enemy" => cmd_find_enemy(&args[2..]),
        "enemy-brief" => cmd_enemy_brief(&args[2..]),
        "scaffold-scenario" => cmd_scaffold_scenario(&args[2..]),
        "room" => cmd_room(&args[2..]),
        "tileset" => cmd_tileset(&args[2..]),
        "text" => cmd_text(&args[2..]),
        "font" => cmd_font(&args[2..]),
        "chests" => cmd_chests_and_signs(&args[2..]),
        "inventory-bg" => cmd_inventory_bg(&args[2..]),
        "coverage" => cmd_coverage(&args[2..]),
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown subcommand: {other:?}")),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}
