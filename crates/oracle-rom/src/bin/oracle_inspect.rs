//! Built-in ROM forensics & Sharp SM83 disassembler CLI (`oracle-inspect`).

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use oracle_rom::sm83;
use oracle_rom::{BankAddr, GameId, OracleRom, RomSet, BANK_SIZE};

fn print_usage() {
    println!("oracle-inspect — Unified Zelda Oracle ROM Forensics & SM83 Disassembler");
    println!();
    println!("USAGE:");
    println!("  oracle-inspect info [--dir <path>]");
    println!("  oracle-inspect banks --game <seasons|ages> [--dir <path>]");
    println!("  oracle-inspect hex --game <seasons|ages> --addr <BB:AAAA> [--len <hex_or_dec>] [--dir <path>]");
    println!("  oracle-inspect disasm --game <seasons|ages> --addr <BB:AAAA> [--count <n>] [--dir <path>]");
    println!("  oracle-inspect ptrs --game <seasons|ages> --addr <BB:AAAA> [--count <n>] [--stride <2|3>] [--dir <path>]");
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
        "ptrs" => cmd_ptrs(&args[2..]),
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
