//! Capcom compressed ROM text decoder and authentic 8×16 Bank `1C` ROM font extractor for
//! Oracle of Seasons (`AZ7E`) and Oracle of Ages (`AZ8E`).
//!
//! Verified directly from SM83 disassembly:
//! - Text lookup (`3F:4F88` S / `3F:4F59` A):
//!   - Pointer table base: `1C:5C00` (S) / `1D:4000` (A)
//!   - Text data base (`group < 0x2C`): `1C + $3382` (S) / `1D + $1ED8` (A)
//!   - Text data base (`group >= 0x2C`): `1F + $07BC` (S) / `21 + $058E` (A)
//! - Control code dispatcher (`3F:5713` S / `3F:56E4` A):
//!   - `0x00`: End of string / pop dictionary stack
//!   - `0x01`: Newline
//!   - `0x02..=0x05 xx`: Expand dictionary group `0..=3`, index `xx`
//!   - `0x06 xx`: Special symbol (`xx < 0x80` -> `1C:4000`) or 2bpp icon (`xx >= 0x80` -> `1C:4600`)
//!   - `0x07 xx`: Jump to text index `xx` in current group
//!   - `0x08`: Pause / wait for button press
//!   - `0x09 xx`: Set text color (`0=White, 1=Red, 2=Orange, 3=Blue, 4=Green`)
//!   - `0x0A xx`: Dynamic string substitution (`0=LinkName, 1=KidName, 2=Secret, 3=Number`)
//!   - `0x0B xx`: Play sound effect `xx`
//!   - `0x0C xx`: Extended command (`0x00..0x07` choice cursor, `0x08..0x0F` speed, `0x10..0x17` wait, `0x20..0x27` box pos)
//!   - `0x0D xx`: Wait `xx` frames
//!   - `0x0E xx`: Set text character sound / speed
//!   - `0x0F xx`: Call subtext (`wTextSubstitutionsGroup`, `xx`)
//! - Font tile expander (`00:18A8` S / `00:18CF` A):
//!   - Main font (`1bpp`, 16 bytes = 8×16 per glyph): `1C:4720 + ch * 16`
//!   - Special symbols (`1bpp`, 16 bytes = 8×16): `1C:4000 + idx * 16`
//!   - 2bpp icons (`2bpp`, 32 bytes = 8×16): `1C:4600 + idx * 32`

use crate::rom::{BankAddr, OracleRom, RomError};
use crate::tables::tables_for;

/// Authentic GBC dialogue text color (`3F:5804` S / `3F:57D5` A).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextColor {
    #[default]
    White = 0,
    Red = 1,
    Orange = 2,
    Blue = 3,
    Green = 4,
}

impl TextColor {
    pub const fn from_code(code: u8) -> Self {
        match code & 0x07 {
            1 => Self::Red,
            2 => Self::Orange,
            3 => Self::Blue,
            4 => Self::Green,
            _ => Self::White,
        }
    }

    /// Authentic GBC dialogue box foreground RGBA8 color.
    pub const fn rgba(self) -> [u8; 4] {
        match self {
            Self::White => [248, 248, 240, 255],
            Self::Red => [248, 88, 72, 255],
            Self::Orange => [248, 184, 56, 255],
            Self::Blue => [88, 176, 248, 255],
            Self::Green => [88, 232, 112, 255],
        }
    }
}

/// One decoded token from a Capcom compressed ROM text string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextToken {
    /// Standard Bank `1C:4720` glyph (`0x10..=0xFF`, ASCII-compatible for `0x20..=0x7E`).
    Char(u8),
    /// Special 1bpp symbol from `1C:4000` (`0x06 xx` with `xx < 0x80`).
    Symbol(u8),
    /// Special 2bpp icon from `1C:4600` (`0x06 xx` with `xx >= 0x80`).
    Icon2bpp(u8),
    /// Line break (`0x01`).
    Newline,
    /// Page / wait-for-button pause (`0x08`).
    Pause,
    /// Foreground color change (`0x09 xx`).
    Color(TextColor),
    /// Selectable choice cursor position (`0x0C 0x00..=0x07`).
    ChoiceOption(u8),
    /// Play sound effect (`0x0B xx`).
    Sfx(u8),
    /// Delay `frames` ticks (`0x0D xx` or `0x0C 0x10..=0x17`).
    WaitFrames(u8),
    /// Box placement hint (`0x0C 0x20..=0x27`: `0`=top, `1`=middle, `2`=bottom).
    BoxPosition(u8),
}

/// Dynamic string substitution context (`0x0A xx` and `0x0F xx`).
#[derive(Debug, Clone)]
pub struct TextSubstitutions {
    pub player_name: String,
    pub kid_name: String,
    pub secret: String,
    pub number: String,
    pub subtext_group: u8,
    pub subtext_slots: [u8; 4],
}

impl Default for TextSubstitutions {
    fn default() -> Self {
        Self {
            player_name: "Link".to_string(),
            kid_name: "Pip".to_string(),
            secret: String::new(),
            number: "0".to_string(),
            subtext_group: 0,
            subtext_slots: [0; 4],
        }
    }
}

/// Fully decompressed ROM text entry (tokens + plain readable UTF-8 string).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    pub group: u8,
    pub index: u8,
    pub tokens: Vec<TextToken>,
    pub plain_text: String,
    pub has_choices: bool,
    pub choice_count: usize,
}

/// Resolves the raw ROM file offset of compressed text `(group, index)` using the exact
/// `3F:4F88` (Seasons) / `3F:4F59` (Ages) pointer table math.
pub fn resolve_text_file_offset(
    rom: &OracleRom,
    group: u8,
    index: u8,
) -> Result<usize, RomError> {
    let spec = tables_for(rom.game_id());
    let tbl_file_base = spec
        .text_table_base
        .to_file_offset()
        .ok_or_else(|| RomError::InvalidFormat("invalid text_table_base".to_string()))?;

    let group_ptr_off = tbl_file_base + usize::from(group) * 2;
    let group_rel = read_u16_le_raw(rom, group_ptr_off)?;

    let entry_ptr_off = tbl_file_base + usize::from(group_rel) + usize::from(index) * 2;
    let text_rel = read_u16_le_raw(rom, entry_ptr_off)?;

    let (base_bank, base_off) = if group < 0x2C {
        spec.text_data_base_low
    } else {
        spec.text_data_base_high
    };
    let data_file_base = usize::from(base_bank) * 0x4000 + usize::from(base_off);
    let final_off = data_file_base + usize::from(text_rel);
    if final_off >= rom.bytes().len() {
        return Err(RomError::InvalidFormat(format!(
            "text ({group:02X}:{index:02X}) resolves out of bounds: 0x{final_off:X}"
        )));
    }
    Ok(final_off)
}

fn read_u16_le_raw(rom: &OracleRom, file_off: usize) -> Result<u16, RomError> {
    let bytes = rom.bytes();
    if file_off + 2 > bytes.len() {
        return Err(RomError::InvalidFormat(format!(
            "text pointer read out of bounds at 0x{file_off:X}"
        )));
    }
    Ok(u16::from_le_bytes([bytes[file_off], bytes[file_off + 1]]))
}

/// Decodes a compressed ROM text string `(group, index)` (logical `TX_GGII` group `0x00..=0x5F`)
/// into tokens and readable UTF-8 text.
///
/// Mirrors `00:1857` / `00:187E` (`raw_group = group + 4`, since raw groups `0..=3` are the
/// dictionary tables) and `3F:5024` / `3F:509A` / `3F:5713` (Seasons) / `3F:4FF5` / `3F:506B` /
/// `3F:56E4` (Ages), recursively expanding dictionary groups `0x00..=0x03` (`0x02..=0x05` opcodes).
pub fn decode_text(
    rom: &OracleRom,
    group: u8,
    index: u8,
    subs: &TextSubstitutions,
) -> Result<DecodedText, RomError> {
    let bytes = rom.bytes();
    let raw_group = group.saturating_add(4);
    let mut cur_group = raw_group;
    let mut pos = resolve_text_file_offset(rom, raw_group, index)?;

    // Mirror `3F:502B..3F:5055` leading header byte check (`0x0C 0x20..0x23` sets box position).
    let mut tokens = Vec::with_capacity(64);
    let mut plain = String::with_capacity(64);
    let mut choice_count = 0usize;

    if pos + 1 < bytes.len() && bytes[pos] == 0x0C && (bytes[pos + 1] & 0xFC) == 0x20 {
        tokens.push(TextToken::BoxPosition(bytes[pos + 1] & 0x07));
        pos += 2;
    }

    // Call stack of `(return_file_offset, return_group)` for dictionary & subtext calls.
    let mut stack: Vec<(usize, u8)> = Vec::with_capacity(8);
    let mut jumps = 0usize;
    let mut steps = 0usize;
    const MAX_STEPS: usize = 4096;

    while pos < bytes.len() && steps < MAX_STEPS {
        steps += 1;
        let b = bytes[pos];
        pos += 1;

        match b {
            0x00 => {
                if let Some((ret_pos, ret_group)) = stack.pop() {
                    pos = ret_pos;
                    cur_group = ret_group;
                } else {
                    break;
                }
            }
            0x01 => {
                tokens.push(TextToken::Newline);
                plain.push('\n');
            }
            0x02..=0x05 => {
                if pos >= bytes.len() {
                    break;
                }
                let dict_idx = bytes[pos];
                pos += 1;
                if stack.len() < 8 {
                    let dict_group = b - 0x02;
                    let target = resolve_text_file_offset(rom, dict_group, dict_idx)?;
                    stack.push((pos, cur_group));
                    pos = target;
                    cur_group = dict_group;
                }
            }
            0x06 => {
                if pos >= bytes.len() {
                    break;
                }
                let sym = bytes[pos];
                pos += 1;
                if sym >= 0x80 {
                    tokens.push(TextToken::Icon2bpp(sym - 0x80));
                } else {
                    tokens.push(TextToken::Symbol(sym));
                }
                // Readable ASCII approximation for plain_text logging.
                match sym {
                    0x00..=0x05 => plain.push('*'),
                    0x10 => plain.push_str("[heart]"),
                    0x12 => plain.push_str("[diamond]"),
                    _ => plain.push(' '),
                }
            }
            0x07 => {
                // Jump to another text index within the same group (`3F:57C0`).
                if pos >= bytes.len() || jumps >= 8 {
                    break;
                }
                jumps += 1;
                let next_idx = bytes[pos];
                pos = resolve_text_file_offset(rom, cur_group, next_idx)?;
            }
            0x08 => {
                // Pause / wait for button (`3F:57CC`), or if at start, stop.
                tokens.push(TextToken::Pause);
                if !plain.ends_with('\n') && !plain.is_empty() {
                    plain.push('\n');
                }
            }
            0x09 => {
                if pos >= bytes.len() {
                    break;
                }
                let color_code = bytes[pos];
                pos += 1;
                if (color_code & 0x80) == 0 {
                    tokens.push(TextToken::Color(TextColor::from_code(color_code)));
                }
            }
            0x0A => {
                if pos >= bytes.len() {
                    break;
                }
                let sub_id = bytes[pos];
                pos += 1;
                let s = match sub_id {
                    0 => subs.player_name.as_str(),
                    1 => subs.kid_name.as_str(),
                    2 => subs.secret.as_str(),
                    3 => subs.number.as_str(),
                    _ => "Link",
                };
                for ch in s.bytes() {
                    tokens.push(TextToken::Char(ch));
                    plain.push(ch as char);
                }
            }
            0x0B => {
                if pos >= bytes.len() {
                    break;
                }
                let sfx = bytes[pos];
                pos += 1;
                tokens.push(TextToken::Sfx(sfx));
            }
            0x0C => {
                if pos >= bytes.len() {
                    break;
                }
                let cmd = bytes[pos];
                pos += 1;
                let kind = cmd >> 3;
                let param = cmd & 0x07;
                match kind {
                    0 => {
                        tokens.push(TextToken::ChoiceOption(param));
                        choice_count += 1;
                    }
                    2 => {
                        tokens.push(TextToken::WaitFrames(param.saturating_mul(15)));
                    }
                    4 => {
                        tokens.push(TextToken::BoxPosition(param));
                    }
                    _ => {}
                }
            }
            0x0D => {
                if pos >= bytes.len() {
                    break;
                }
                let frames = bytes[pos];
                pos += 1;
                tokens.push(TextToken::WaitFrames(frames));
            }
            0x0E => {
                if pos >= bytes.len() {
                    break;
                }
                pos += 1;
            }
            0x0F => {
                if pos >= bytes.len() {
                    break;
                }
                let mut sub_idx = bytes[pos];
                pos += 1;
                if sub_idx >= 0xFC {
                    let slot = usize::from(0xFF - sub_idx);
                    sub_idx = subs.subtext_slots[slot.min(3)];
                }
                if stack.len() < 8 {
                    let sub_raw_group = if subs.subtext_group == 0 {
                        raw_group
                    } else {
                        subs.subtext_group.saturating_add(4)
                    };
                    let target = resolve_text_file_offset(rom, sub_raw_group, sub_idx)?;
                    stack.push((pos, cur_group));
                    pos = target;
                    cur_group = sub_raw_group;
                }
            }
            0x10..=0xFF => {
                tokens.push(TextToken::Char(b));
                plain.push(rom_char_to_unicode(b));
            }
        }
    }

    Ok(DecodedText {
        group,
        index,
        tokens,
        plain_text: plain,
        has_choices: choice_count > 0,
        choice_count,
    })
}

/// Maps a Bank `1C:4720` glyph byte (`0x10..=0xFF`) to a readable Unicode character for logs/tests.
pub const fn rom_char_to_unicode(b: u8) -> char {
    match b {
        0x20..=0x7E => b as char,
        0x10 => '•',
        0x11 => '·',
        0x12 => '♠',
        0x13 => '♦',
        0x14 => '♥',
        0x15 => '♣',
        0x16 => '↑',
        0x17 => '↓',
        0x18 => '←',
        0x19 => '→',
        0x1A => '♪',
        0x1B => '★',
        _ => ' ',
    }
}

/// Authentic ROM dialogue font extracted directly from Bank `1C` (`1C:4720` main 8×16 1bpp glyphs,
/// `1C:4000` special 8×16 1bpp symbols, `1C:4600` 8×16 2bpp icons) — zero system/TTF fonts.
#[derive(Debug, Clone)]
pub struct RomFont {
    /// Main glyphs `0x00..=0xFF`, each 16 bytes = 16 rows × 8 pixels (1bpp, bit 7 = leftmost pixel).
    /// Byte `ch` comes from `1C:4720 + ch * 16` (`00:18A8` S / `00:18CF` A).
    pub glyphs: Vec<[u8; 16]>,
    /// Special 1bpp symbols `0x00..=0x5F` from `1C:4000` (`0x06 xx`, `xx < 0x80`).
    pub symbols: Vec<[u8; 16]>,
    /// Special 2bpp icons `0x00..=0x08` from `1C:4600` (`0x06 xx`, `xx >= 0x80`).
    pub icons_2bpp: Vec<[u8; 32]>,
}

impl RomFont {
    /// Width of each ROM font glyph in pixels.
    pub const GLYPH_W: usize = 8;
    /// Height of each ROM font glyph in pixels (`16` rows, authentic GBC 8×16 tall dialogue font).
    pub const GLYPH_H: usize = 16;

    /// Extracts the authentic dialogue font directly from Bank `1C` of either `AZ7E` or `AZ8E`.
    pub fn load_from_rom(rom: &OracleRom) -> Result<Self, RomError> {
        let mut glyphs = vec![[0u8; 16]; 256];
        for (ch, slot) in glyphs.iter_mut().enumerate() {
            // Bank 1C:4720 + ch * 16 (stop before overflowing Bank 1C at 0x8000).
            let addr = 0x4720u16.saturating_add((ch as u16).saturating_mul(16));
            if addr <= 0x7FF0 {
                let slice = rom.slice(BankAddr::new(0x1C, addr), 16)?;
                slot.copy_from_slice(slice);
            }
        }

        let mut symbols = vec![[0u8; 16]; 0x60];
        for (idx, slot) in symbols.iter_mut().enumerate() {
            let addr = 0x4000u16 + (idx as u16) * 16;
            let slice = rom.slice(BankAddr::new(0x1C, addr), 16)?;
            slot.copy_from_slice(slice);
        }

        let mut icons_2bpp = vec![[0u8; 32]; 9];
        for (idx, slot) in icons_2bpp.iter_mut().enumerate() {
            let addr = 0x4600u16 + (idx as u16) * 32;
            let slice = rom.slice(BankAddr::new(0x1C, addr), 32)?;
            slot.copy_from_slice(slice);
        }

        Ok(Self {
            glyphs,
            symbols,
            icons_2bpp,
        })
    }

    /// Returns whether pixel `(x, y)` (`0..8`, `0..16`) of glyph `ch` is lit (foreground).
    ///
    /// Note: Bank `1C` stores glyphs inverted (`1` = background, `0` = ink stroke), verified in
    /// `00:18E2..00:1921` (`$FF` background, `0` bits draw the bright white/colored letter pixels).
    #[inline]
    pub fn glyph_pixel(&self, ch: u8, x: usize, y: usize) -> bool {
        if x >= 8 || y >= 16 {
            return false;
        }
        let row = self.glyphs[usize::from(ch)][y];
        ((row >> (7 - x)) & 1) == 0
    }

    /// Returns whether pixel `(x, y)` of special symbol `sym` (`1C:4000`) is lit.
    #[inline]
    pub fn symbol_pixel(&self, sym: u8, x: usize, y: usize) -> bool {
        if x >= 8 || y >= 16 || usize::from(sym) >= self.symbols.len() {
            return false;
        }
        let row = self.symbols[usize::from(sym)][y];
        ((row >> (7 - x)) & 1) == 0
    }

    /// Renders a 16×8 contact sheet of ASCII glyphs `0x20..=0x7F` (128×128 RGBA8) for visual inspection.
    pub fn render_ascii_contact_sheet(&self) -> (u32, u32, Vec<u8>) {
        let cols = 16usize;
        let rows = 6usize; // 0x20..=0x7F = 96 glyphs
        let w = (cols * Self::GLYPH_W) as u32;
        let h = (rows * Self::GLYPH_H) as u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        // Fill dark GBC dialogue box background
        for px in rgba.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[16, 16, 24, 255]);
        }
        for i in 0..96usize {
            let ch = (0x20 + i) as u8;
            let tc = i % cols;
            let tr = i / cols;
            for y in 0..Self::GLYPH_H {
                for x in 0..Self::GLYPH_W {
                    if self.glyph_pixel(ch, x, y) {
                        let dst = ((tr * Self::GLYPH_H + y) * (w as usize) + (tc * Self::GLYPH_W + x)) * 4;
                        rgba[dst..dst + 4].copy_from_slice(&[248, 248, 240, 255]);
                    }
                }
            }
        }
        (w, h, rgba)
    }
}
