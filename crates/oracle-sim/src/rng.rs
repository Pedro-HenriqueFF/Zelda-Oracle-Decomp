//! Exact Bank `00` Sharp SM83 RNG (`getRandomNumber`, `00:041A`/`00:042F` S, `00:043E`/`00:0453` A).
//!
//! Hardware state lives in HRAM `$FF94` (`hRng1` / low byte) and `$FF95` (`hRng2` / high byte),
//! initialized at boot (`00:0161..00:0168`) to `lo = 0x37, hi = 0x0D` (`0x0D37`).
//! On each call:
//! ```asm
//!   ldh a, ($ff94)  ; old_lo
//!   ld l, a; ld c, a
//!   ldh a, ($ff95)  ; old_hi
//!   ld h, a; ld b, a
//!   add hl, hl      ; 2 * HL
//!   add hl, bc      ; 3 * HL (mod 65536)
//!   ld a, h
//!   ldh ($ff95), a  ; new_hi = (3 * HL) >> 8
//!   add a, c        ; new_lo = new_hi + old_lo (mod 256)
//!   ldh ($ff94), a
//! ```

/// Bit-exact 16-bit HRAM RNG state (`$FF94` = `lo`, `$FF95` = `hi`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OracleRng {
    /// HRAM `$FF94` (`hRng1`, boot default `0x37`).
    pub lo: u8,
    /// HRAM `$FF95` (`hRng2`, boot default `0x0D`).
    pub hi: u8,
}

impl Default for OracleRng {
    fn default() -> Self {
        Self::boot_default()
    }
}

impl OracleRng {
    /// Boot-initialized RNG state (`00:0161..00:0168`: `$FF94 = $37`, `$FF95 = $0D`).
    pub const fn boot_default() -> Self {
        Self { lo: 0x37, hi: 0x0D }
    }

    /// Constructs an RNG directly from captured GBC HRAM `($FF94, $FF95)` bytes.
    pub const fn from_hram(lo: u8, hi: u8) -> Self {
        Self { lo, hi }
    }

    /// Seeds the 16-bit RNG from a `u64` seed (falling back to boot default if both bytes are 0).
    pub const fn from_seed_u64(seed: u64) -> Self {
        let lo = (seed & 0xFF) as u8;
        let hi = ((seed >> 8) & 0xFF) as u8;
        if lo == 0 && hi == 0 {
            Self::boot_default()
        } else {
            Self { lo, hi }
        }
    }

    /// Advances the RNG by one `getRandomNumber` call and returns `(new_lo, new_hi, prod_lo)`,
    /// matching SM83 registers `(A, H, L)` after `3 * HL` (`00:042F` S / `00:0453` A).
    pub fn next_byte_with_hl(&mut self) -> (u8, u8, u8) {
        let old_lo = self.lo;
        let hl = u16::from_le_bytes([old_lo, self.hi]);
        let prod = hl.wrapping_mul(3);
        let prod_lo = (prod & 0xFF) as u8;
        let new_hi = (prod >> 8) as u8;
        let new_lo = new_hi.wrapping_add(old_lo);
        self.hi = new_hi;
        self.lo = new_lo;
        (new_lo, new_hi, prod_lo)
    }

    /// Advances the RNG by one `getRandomNumber` call and returns the new `$FF94` (`A`) byte.
    pub fn next_byte(&mut self) -> u8 {
        self.next_byte_with_hl().0
    }

    /// Advances twice and returns a 16-bit little-endian value.
    pub fn next_u16(&mut self) -> u16 {
        let b0 = self.next_byte();
        let b1 = self.next_byte();
        u16::from_le_bytes([b0, b1])
    }
}

#[cfg(test)]
mod tests {
    use super::OracleRng;

    #[test]
    fn boot_default_matches_sm83_sequence() {
        let mut rng = OracleRng::boot_default();
        assert_eq!((rng.lo, rng.hi), (0x37, 0x0D));
        // 0x0D37 * 3 = 0x27A5 -> new_hi = 0x27, new_lo = 0x27 + 0x37 = 0x5E
        assert_eq!(rng.next_byte(), 0x5E);
        assert_eq!((rng.lo, rng.hi), (0x5E, 0x27));
        // 0x275E * 3 = 0x761A -> new_hi = 0x76, new_lo = 0x76 + 0x5E = 0xD4
        assert_eq!(rng.next_byte(), 0xD4);
        assert_eq!((rng.lo, rng.hi), (0xD4, 0x76));
        // 0x76D4 * 3 = 0x1647C & 0xFFFF = 0x647C -> new_hi = 0x64, new_lo = 0x64 + 0xD4 = 0x38
        assert_eq!(rng.next_byte(), 0x38);
        assert_eq!((rng.lo, rng.hi), (0x38, 0x64));

        // Verify exact (A, H, L) tuple on boot default: 0x0D37 * 3 = 0x27A5
        let mut rng2 = OracleRng::boot_default();
        assert_eq!(rng2.next_byte_with_hl(), (0x5E, 0x27, 0xA5));
    }
}
