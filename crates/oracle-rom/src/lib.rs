//! Pure-Rust ROM loading, SHA-256 verification, MBC5 bank addressing, and Sharp SM83
//! disassembly tools for The Legend of Zelda: Oracle of Ages (AZ8E) and Oracle of Seasons (AZ7E).

pub mod rom;
pub mod sha256;
pub mod sm83;

pub use rom::{
    BankAddr, BankStats, GameId, OracleRom, RomError, RomHeader, RomSet, BANK_SIZE,
    EXPECTED_ROM_SIZE, KNOWN_SHA256_AGES_US, KNOWN_SHA256_SEASONS_US,
};

#[cfg(test)]
mod integration_tests {
    use std::path::PathBuf;

    use super::*;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    #[test]
    fn verifies_local_oracle_roms_if_present() {
        let root = workspace_root();
        let Ok(roms) = RomSet::discover(&root) else {
            // Allow CI or clean clones without local ROMs to pass unit tests.
            return;
        };

        assert!(
            roms.has_both(),
            "expected both Oracle of Seasons and Oracle of Ages .gbc files in workspace root"
        );

        let seasons = roms.seasons.as_ref().unwrap();
        assert_eq!(seasons.game_id(), GameId::Seasons);
        assert_eq!(seasons.header().game_code, "AZ7E");
        assert!(seasons.header().header_checksum_valid);
        assert!(seasons.header().global_checksum_valid);
        assert!(seasons.is_known_clean_dump());

        let ages = roms.ages.as_ref().unwrap();
        assert_eq!(ages.game_id(), GameId::Ages);
        assert_eq!(ages.header().game_code, "AZ8E");
        assert!(ages.header().header_checksum_valid);
        assert!(ages.header().global_checksum_valid);
        assert!(ages.is_known_clean_dump());

        // Entry point at 00:0100 on Game Boy cartridges begins with `nop; jp $0150`.
        for rom in roms.iter() {
            let entry = BankAddr::new(0, 0x0100);
            let insns = sm83::disassemble_range(entry, rom.slice_to_bank_end(entry).unwrap(), 2);
            assert_eq!(insns[0].text, "nop");
            assert!(insns[1].text.starts_with("jp $"));
        }
    }
}
