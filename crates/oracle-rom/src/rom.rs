//! Game Boy Color ROM loading, header validation, MBC5 bank addressing, and auto-discovery
//! for The Legend of Zelda: Oracle of Ages (AZ8E) and Oracle of Seasons (AZ7E).

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::sha256;

/// Size of a single Game Boy / MBC5 ROM bank (16 KiB).
pub const BANK_SIZE: usize = 0x4000;

/// Expected size of both Oracle of Ages and Oracle of Seasons US/AU ROMs (1 MiB = 64 banks).
pub const EXPECTED_ROM_SIZE: usize = 64 * BANK_SIZE;

/// Verified SHA-256 of clean No-Intro "Legend of Zelda, The - Oracle of Ages (USA, Australia).gbc".
pub const KNOWN_SHA256_AGES_US: &str =
    "0b56b78a9e45452e98c33edd111234931f1e034dc097f6f23082eb8db6055474";

/// Verified SHA-256 of clean No-Intro "Legend of Zelda, The - Oracle of Seasons (USA, Australia).gbc".
pub const KNOWN_SHA256_SEASONS_US: &str =
    "862a51368fb30539279d336b3fe193b43876d2cb15c87a36f5da517804ab3971";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameId {
    Seasons,
    Ages,
}

impl GameId {
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Seasons => "Oracle of Seasons",
            Self::Ages => "Oracle of Ages",
        }
    }

    pub const fn short_name(self) -> &'static str {
        match self {
            Self::Seasons => "seasons",
            Self::Ages => "ages",
        }
    }

    pub const fn expected_game_code(self) -> &'static str {
        match self {
            Self::Seasons => "AZ7E",
            Self::Ages => "AZ8E",
        }
    }

    pub fn parse_cli(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "seasons" | "oos" | "az7e" | "s" => Some(Self::Seasons),
            "ages" | "ooa" | "az8e" | "a" => Some(Self::Ages),
            _ => None,
        }
    }
}

impl fmt::Display for GameId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// An MBC5 bank-qualified Game Boy CPU address (`BB:AAAA`).
///
/// - Bank `0x00` maps to CPU `0x0000..=0x3FFF`.
/// - Banks `0x01..=0x3F` map to CPU `0x4000..=0x7FFF`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BankAddr {
    bank: u8,
    addr: u16,
}

impl BankAddr {
    pub const fn new(bank: u8, addr: u16) -> Self {
        Self { bank, addr }
    }

    pub const fn bank(self) -> u8 {
        self.bank
    }

    pub const fn cpu_addr(self) -> u16 {
        self.addr
    }

    /// Converts a raw file offset in the 1 MiB ROM into a canonical `BB:AAAA` address.
    pub const fn from_file_offset(offset: usize) -> Option<Self> {
        if offset >= EXPECTED_ROM_SIZE {
            return None;
        }
        let bank = (offset / BANK_SIZE) as u8;
        let in_bank = (offset % BANK_SIZE) as u16;
        let addr = if bank == 0 { in_bank } else { 0x4000 + in_bank };
        Some(Self { bank, addr })
    }

    /// Converts this `BB:AAAA` address into a flat file offset in the ROM.
    pub const fn to_file_offset(self) -> Option<usize> {
        if self.bank == 0 {
            if self.addr < 0x4000 {
                Some(self.addr as usize)
            } else {
                None
            }
        } else if self.addr >= 0x4000 && self.addr < 0x8000 {
            Some((self.bank as usize) * BANK_SIZE + (self.addr - 0x4000) as usize)
        } else {
            None
        }
    }

    /// Advances the CPU address within the current bank.
    pub const fn offset(self, delta: u16) -> Self {
        Self {
            bank: self.bank,
            addr: self.addr.wrapping_add(delta),
        }
    }

    /// Parses `"BB:AAAA"` (hex) or a raw hex file offset like `"0x10400"`.
    pub fn parse(input: &str) -> Result<Self, RomError> {
        let trimmed = input.trim();
        if let Some((bank_str, addr_str)) = trimmed.split_once(':') {
            let bank = u8::from_str_radix(bank_str.trim_start_matches("0x"), 16)
                .map_err(|_| RomError::InvalidAddress(trimmed.to_string()))?;
            let addr = u16::from_str_radix(addr_str.trim_start_matches("0x"), 16)
                .map_err(|_| RomError::InvalidAddress(trimmed.to_string()))?;
            let ba = Self::new(bank, addr);
            if ba.to_file_offset().is_none() {
                return Err(RomError::InvalidAddress(trimmed.to_string()));
            }
            Ok(ba)
        } else {
            let clean = trimmed
                .strip_prefix("0x")
                .or_else(|| trimmed.strip_prefix("0X"))
                .unwrap_or(trimmed);
            let offset = usize::from_str_radix(clean, 16)
                .map_err(|_| RomError::InvalidAddress(trimmed.to_string()))?;
            Self::from_file_offset(offset)
                .ok_or_else(|| RomError::InvalidAddress(trimmed.to_string()))
        }
    }
}

impl fmt::Display for BankAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02x}:{:04x}", self.bank, self.addr)
    }
}

/// Parsed Game Boy Color cartridge header (`0x0134..=0x014F`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RomHeader {
    pub title: String,
    pub game_code: String,
    pub cgb_flag: u8,
    pub cartridge_type: u8,
    pub rom_size_code: u8,
    pub ram_size_code: u8,
    pub mask_rom_version: u8,
    pub header_checksum: u8,
    pub header_checksum_valid: bool,
    pub global_checksum: u16,
    pub global_checksum_valid: bool,
}

#[derive(Debug)]
pub enum RomError {
    Io { path: PathBuf, source: std::io::Error },
    TooSmall { path: PathBuf, len: usize },
    InvalidRomSize { path: PathBuf, len: usize },
    UnsupportedGame { path: PathBuf, title: String, game_code: String },
    InvalidHeaderChecksum { path: PathBuf, expected: u8, actual: u8 },
    NoOracleRomsFound { dir: PathBuf },
    InvalidAddress(String),
    InvalidFormat(String),
    OutOfBounds { addr: BankAddr, len: usize },
}

impl fmt::Display for RomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "failed to read {}: {source}", path.display()),
            Self::TooSmall { path, len } => {
                write!(f, "{} is too small to be a GBC ROM ({len} bytes)", path.display())
            }
            Self::InvalidRomSize { path, len } => write!(
                f,
                "{} has unexpected ROM size {len} bytes (expected {EXPECTED_ROM_SIZE})",
                path.display()
            ),
            Self::UnsupportedGame { path, title, game_code } => write!(
                f,
                "{} is not Oracle of Seasons (AZ7E) or Oracle of Ages (AZ8E): title={title:?}, code={game_code:?}",
                path.display()
            ),
            Self::InvalidHeaderChecksum { path, expected, actual } => write!(
                f,
                "{} failed GBC header checksum (header=0x{expected:02x}, computed=0x{actual:02x})",
                path.display()
            ),
            Self::NoOracleRomsFound { dir } => {
                write!(f, "no Oracle of Ages/Seasons .gbc ROMs found in {}", dir.display())
            }
            Self::InvalidAddress(s) => write!(f, "invalid bank:addr or file offset: {s:?}"),
            Self::InvalidFormat(s) => write!(f, "invalid ROM data format: {s}"),
            Self::OutOfBounds { addr, len } => {
                write!(f, "read of {len} bytes at {addr} exceeds bank/ROM bounds")
            }
        }
    }
}

impl std::error::Error for RomError {}

/// Occupancy summary for a single 16 KiB ROM bank (useful for reverse engineering).
#[derive(Debug, Clone, Copy)]
pub struct BankStats {
    pub bank: u8,
    pub used_bytes: usize,
    pub trailing_padding_bytes: usize,
    pub padding_byte: u8,
}

/// A validated, in-memory Oracle of Ages or Oracle of Seasons GBC ROM.
#[derive(Debug, Clone)]
pub struct OracleRom {
    path: PathBuf,
    game_id: GameId,
    header: RomHeader,
    sha256_hex: String,
    bytes: Vec<u8>,
}

impl OracleRom {
    /// Loads and validates a `.gbc` ROM from disk.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, RomError> {
        let path = path.as_ref().to_path_buf();
        let bytes = fs::read(&path).map_err(|source| RomError::Io {
            path: path.clone(),
            source,
        })?;
        Self::from_bytes(path, bytes)
    }

    /// Validates an already-loaded ROM byte buffer.
    pub fn from_bytes(path: PathBuf, bytes: Vec<u8>) -> Result<Self, RomError> {
        if bytes.len() < 0x150 {
            return Err(RomError::TooSmall {
                path,
                len: bytes.len(),
            });
        }
        if bytes.len() != EXPECTED_ROM_SIZE {
            return Err(RomError::InvalidRomSize {
                path,
                len: bytes.len(),
            });
        }

        let title = String::from_utf8_lossy(&bytes[0x134..0x13F])
            .trim_end_matches('\0')
            .to_string();
        let game_code = String::from_utf8_lossy(&bytes[0x13F..0x143])
            .trim_end_matches('\0')
            .to_string();

        let game_id = match game_code.as_str() {
            "AZ7E" => GameId::Seasons,
            "AZ8E" => GameId::Ages,
            _ => {
                return Err(RomError::UnsupportedGame {
                    path,
                    title,
                    game_code,
                })
            }
        };

        let header_checksum = bytes[0x14D];
        let computed_header_checksum = compute_header_checksum(&bytes);
        if header_checksum != computed_header_checksum {
            return Err(RomError::InvalidHeaderChecksum {
                path,
                expected: header_checksum,
                actual: computed_header_checksum,
            });
        }

        let global_checksum = u16::from_be_bytes([bytes[0x14E], bytes[0x14F]]);
        let computed_global_checksum = compute_global_checksum(&bytes);

        let header = RomHeader {
            title,
            game_code,
            cgb_flag: bytes[0x143],
            cartridge_type: bytes[0x147],
            rom_size_code: bytes[0x148],
            ram_size_code: bytes[0x149],
            mask_rom_version: bytes[0x14C],
            header_checksum,
            header_checksum_valid: true,
            global_checksum,
            global_checksum_valid: global_checksum == computed_global_checksum,
        };

        let sha256_hex = sha256::digest_hex(&bytes);

        Ok(Self {
            path,
            game_id,
            header,
            sha256_hex,
            bytes,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn game_id(&self) -> GameId {
        self.game_id
    }

    pub fn header(&self) -> &RomHeader {
        &self.header
    }

    pub fn sha256_hex(&self) -> &str {
        &self.sha256_hex
    }

    pub fn is_known_clean_dump(&self) -> bool {
        match self.game_id {
            GameId::Seasons => self.sha256_hex == KNOWN_SHA256_SEASONS_US,
            GameId::Ages => self.sha256_hex == KNOWN_SHA256_AGES_US,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn bank_count(&self) -> usize {
        self.bytes.len() / BANK_SIZE
    }

    /// Returns the full 16 KiB slice for bank `bank` (`0x00..=0x3F`).
    pub fn bank(&self, bank: u8) -> Option<&[u8]> {
        let start = (bank as usize).checked_mul(BANK_SIZE)?;
        let end = start.checked_add(BANK_SIZE)?;
        self.bytes.get(start..end)
    }

    /// Reads a contiguous slice starting at `addr` without crossing the end of the bank.
    pub fn slice(&self, addr: BankAddr, len: usize) -> Result<&[u8], RomError> {
        let start = addr
            .to_file_offset()
            .ok_or(RomError::OutOfBounds { addr, len })?;
        let bank_end = (addr.bank() as usize + 1) * BANK_SIZE;
        let end = start
            .checked_add(len)
            .ok_or(RomError::OutOfBounds { addr, len })?;
        if end > bank_end || end > self.bytes.len() {
            return Err(RomError::OutOfBounds { addr, len });
        }
        Ok(&self.bytes[start..end])
    }

    /// Returns all remaining bytes in the same bank from `addr` through the end of the bank.
    pub fn slice_to_bank_end(&self, addr: BankAddr) -> Result<&[u8], RomError> {
        let start = addr
            .to_file_offset()
            .ok_or(RomError::OutOfBounds { addr, len: 1 })?;
        let bank_end = (addr.bank() as usize + 1) * BANK_SIZE;
        if start >= bank_end || bank_end > self.bytes.len() {
            return Err(RomError::OutOfBounds { addr, len: 1 });
        }
        Ok(&self.bytes[start..bank_end])
    }

    pub fn read_u8(&self, addr: BankAddr) -> Result<u8, RomError> {
        Ok(self.slice(addr, 1)?[0])
    }

    pub fn read_u16_le(&self, addr: BankAddr) -> Result<u16, RomError> {
        let b = self.slice(addr, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    /// Computes free/padding occupancy statistics for every 16 KiB bank in the ROM.
    pub fn scan_banks(&self) -> Vec<BankStats> {
        (0..self.bank_count() as u8)
            .map(|bank| {
                let data = self.bank(bank).unwrap();
                let pad = *data.last().unwrap_or(&0xFF);
                let trailing = if pad == 0xFF || pad == 0x00 {
                    data.iter().rev().take_while(|&&b| b == pad).count()
                } else {
                    0
                };
                BankStats {
                    bank,
                    used_bytes: BANK_SIZE - trailing,
                    trailing_padding_bytes: trailing,
                    padding_byte: pad,
                }
            })
            .collect()
    }
}

/// Holds one or both validated Oracle ROMs discovered in a directory.
#[derive(Debug, Clone, Default)]
pub struct RomSet {
    pub seasons: Option<OracleRom>,
    pub ages: Option<OracleRom>,
}

impl RomSet {
    /// Scans `dir` (non-recursively) for `.gbc` files and loads valid Oracle of Seasons / Ages ROMs.
    pub fn discover(dir: impl AsRef<Path>) -> Result<Self, RomError> {
        let dir = dir.as_ref().to_path_buf();
        let entries = fs::read_dir(&dir).map_err(|source| RomError::Io {
            path: dir.clone(),
            source,
        })?;

        let mut set = Self::default();
        for entry in entries.flatten() {
            let path = entry.path();
            let is_gbc = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("gbc"));
            if !is_gbc {
                continue;
            }
            if let Ok(rom) = OracleRom::load(&path) {
                match rom.game_id() {
                    GameId::Seasons if set.seasons.is_none() => set.seasons = Some(rom),
                    GameId::Ages if set.ages.is_none() => set.ages = Some(rom),
                    _ => {}
                }
            }
        }

        if set.seasons.is_none() && set.ages.is_none() {
            return Err(RomError::NoOracleRomsFound { dir });
        }
        Ok(set)
    }

    pub fn get(&self, game: GameId) -> Option<&OracleRom> {
        match game {
            GameId::Seasons => self.seasons.as_ref(),
            GameId::Ages => self.ages.as_ref(),
        }
    }

    pub fn has_both(&self) -> bool {
        self.seasons.is_some() && self.ages.is_some()
    }

    pub fn iter(&self) -> impl Iterator<Item = &OracleRom> {
        self.seasons.iter().chain(self.ages.iter())
    }
}

/// Computes the standard Game Boy header checksum over bytes `0x0134..=0x014C`.
pub fn compute_header_checksum(rom: &[u8]) -> u8 {
    let mut x: u8 = 0;
    for &b in &rom[0x0134..=0x014C] {
        x = x.wrapping_sub(b).wrapping_sub(1);
    }
    x
}

/// Computes the standard 16-bit global checksum (sum of all bytes excluding `0x014E..=0x014F`).
pub fn compute_global_checksum(rom: &[u8]) -> u16 {
    let mut sum: u16 = 0;
    for (i, &b) in rom.iter().enumerate() {
        if i != 0x014E && i != 0x014F {
            sum = sum.wrapping_add(u16::from(b));
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bank_addr_conversions() {
        let b0 = BankAddr::parse("00:0150").unwrap();
        assert_eq!(b0.to_file_offset(), Some(0x0150));
        assert_eq!(BankAddr::from_file_offset(0x0150), Some(b0));

        let b4 = BankAddr::parse("04:412a").unwrap();
        assert_eq!(b4.to_file_offset(), Some(0x1012A));
        assert_eq!(BankAddr::from_file_offset(0x1012A), Some(b4));
        assert_eq!(b4.to_string(), "04:412a");

        // Invalid bank/address pairings must be rejected.
        assert!(BankAddr::parse("00:4000").is_err());
        assert!(BankAddr::parse("01:0100").is_err());
    }
}
