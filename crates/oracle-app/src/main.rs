//! Native PC launcher for the Unified Zelda Oracle Engine (Oracle of Ages + Oracle of Seasons).
//! In Phase 0 this verifies the local ROM set; in Phase 1 it opens the wgpu + egui widescreen window.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use oracle_rom::RomSet;

fn main() -> ExitCode {
    let search_dir = env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    println!("Unified Zelda Oracle Engine (Phase 0 Bootstrap)");
    println!("Scanning for GBC ROMs in: {}", search_dir.display());

    match RomSet::discover(&search_dir) {
        Ok(roms) => {
            for rom in roms.iter() {
                let h = rom.header();
                println!(
                    "  [OK] {:<17} | code={} | rev={} | {} KB ({} banks) | sha256={}... | known={}",
                    rom.game_id().display_name(),
                    h.game_code,
                    h.mask_rom_version,
                    rom.bytes().len() / 1024,
                    rom.bank_count(),
                    &rom.sha256_hex()[..16],
                    if rom.is_known_clean_dump() { "yes" } else { "custom" }
                );
            }
            if !roms.has_both() {
                eprintln!("Warning: only one Oracle ROM was found; place both Ages and Seasons .gbc files in the folder for full dual-game & Link support.");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Error loading ROMs: {err}");
            ExitCode::FAILURE
        }
    }
}
