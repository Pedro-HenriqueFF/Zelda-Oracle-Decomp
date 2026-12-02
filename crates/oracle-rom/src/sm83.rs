//! Complete Sharp SM83 (Game Boy / Game Boy Color CPU) disassembler covering all 256 base
//! opcodes and all 256 CB-prefixed bit/shift/rotate instructions.

use crate::rom::BankAddr;

/// A single decoded SM83 instruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedInstruction {
    pub addr: BankAddr,
    pub bytes: Vec<u8>,
    pub text: String,
}

const REG8: [&str; 8] = ["b", "c", "d", "e", "h", "l", "(hl)", "a"];
const REG16_RP: [&str; 4] = ["bc", "de", "hl", "sp"];
const REG16_RP2: [&str; 4] = ["bc", "de", "hl", "af"];
const CC: [&str; 4] = ["nz", "z", "nc", "c"];
const ALU: [&str; 8] = ["add a,", "adc a,", "sub", "sbc a,", "and", "xor", "or", "cp"];
const CB_ROT: [&str; 8] = ["rlc", "rrc", "rl", "rr", "sla", "sra", "swap", "srl"];

/// Disassembles one SM83 instruction starting at `addr` using the slice `data` (where `data[0]`
/// is the opcode byte at `addr`). Returns `None` if `data` is empty.
pub fn decode_one(addr: BankAddr, data: &[u8]) -> Option<DecodedInstruction> {
    let op = *data.first()?;
    let read_u8 = |offset: usize| -> Option<u8> { data.get(offset).copied() };
    let read_u16 = |offset: usize| -> Option<u16> {
        let lo = *data.get(offset)?;
        let hi = *data.get(offset + 1)?;
        Some(u16::from_le_bytes([lo, hi]))
    };

    let (len, text) = match op {
        // 0xCB prefixed instructions
        0xCB => {
            let Some(cb) = read_u8(1) else {
                return Some(DecodedInstruction {
                    addr,
                    bytes: vec![op],
                    text: "db $cb ; truncated".into(),
                });
            };
            let x = cb >> 6;
            let y = ((cb >> 3) & 7) as usize;
            let z = (cb & 7) as usize;
            let txt = match x {
                0 => format!("{} {}", CB_ROT[y], REG8[z]),
                1 => format!("bit {y}, {}", REG8[z]),
                2 => format!("res {y}, {}", REG8[z]),
                3 => format!("set {y}, {}", REG8[z]),
                _ => unreachable!(),
            };
            (2, txt)
        }

        // 0x00..=0x3F
        0x00 => (1, "nop".into()),
        0x08 => match read_u16(1) {
            Some(nn) => (3, format!("ld (${nn:04x}), sp")),
            None => (1, "db $08 ; truncated".into()),
        },
        0x10 => match read_u8(1) {
            Some(n) => (2, format!("stop ${n:02x}")),
            None => (1, "stop".into()),
        },
        0x18 => match read_u8(1) {
            Some(e) => {
                let target = addr.cpu_addr().wrapping_add(2).wrapping_add(e as i8 as i16 as u16);
                (2, format!("jr ${target:04x}"))
            }
            None => (1, "db $18 ; truncated".into()),
        },
        0x20 | 0x28 | 0x30 | 0x38 => match read_u8(1) {
            Some(e) => {
                let cond = CC[((op >> 3) & 3) as usize];
                let target = addr.cpu_addr().wrapping_add(2).wrapping_add(e as i8 as i16 as u16);
                (2, format!("jr {cond}, ${target:04x}"))
            }
            None => (1, format!("db ${op:02x} ; truncated")),
        },
        0x01 | 0x11 | 0x21 | 0x31 => match read_u16(1) {
            Some(nn) => (3, format!("ld {}, ${nn:04x}", REG16_RP[((op >> 4) & 3) as usize])),
            None => (1, format!("db ${op:02x} ; truncated")),
        },
        0x09 | 0x19 | 0x29 | 0x39 => (1, format!("add hl, {}", REG16_RP[((op >> 4) & 3) as usize])),
        0x02 => (1, "ld (bc), a".into()),
        0x12 => (1, "ld (de), a".into()),
        0x22 => (1, "ldi (hl), a".into()),
        0x32 => (1, "ldd (hl), a".into()),
        0x0A => (1, "ld a, (bc)".into()),
        0x1A => (1, "ld a, (de)".into()),
        0x2A => (1, "ldi a, (hl)".into()),
        0x3A => (1, "ldd a, (hl)".into()),
        0x03 | 0x13 | 0x23 | 0x33 => (1, format!("inc {}", REG16_RP[((op >> 4) & 3) as usize])),
        0x0B | 0x1B | 0x2B | 0x3B => (1, format!("dec {}", REG16_RP[((op >> 4) & 3) as usize])),
        0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
            (1, format!("inc {}", REG8[((op >> 3) & 7) as usize]))
        }
        0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
            (1, format!("dec {}", REG8[((op >> 3) & 7) as usize]))
        }
        0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x36 | 0x3E => match read_u8(1) {
            Some(n) => (2, format!("ld {}, ${n:02x}", REG8[((op >> 3) & 7) as usize])),
            None => (1, format!("db ${op:02x} ; truncated")),
        },
        0x07 => (1, "rlca".into()),
        0x0F => (1, "rrca".into()),
        0x17 => (1, "rla".into()),
        0x1F => (1, "rra".into()),
        0x27 => (1, "daa".into()),
        0x2F => (1, "cpl".into()),
        0x37 => (1, "scf".into()),
        0x3F => (1, "ccf".into()),

        // 0x40..=0x7F: LD r, r' and HALT
        0x76 => (1, "halt".into()),
        0x40..=0x7F => {
            let dst = REG8[((op >> 3) & 7) as usize];
            let src = REG8[(op & 7) as usize];
            (1, format!("ld {dst}, {src}"))
        }

        // 0x80..=0xBF: ALU A, r
        0x80..=0xBF => {
            let alu = ALU[((op >> 3) & 7) as usize];
            let src = REG8[(op & 7) as usize];
            (1, format!("{alu} {src}"))
        }

        // 0xC0..=0xFF
        0xC0 | 0xC8 | 0xD0 | 0xD8 => (1, format!("ret {}", CC[((op >> 3) & 3) as usize])),
        0xE0 => match read_u8(1) {
            Some(n) => (2, format!("ldh ($ff{n:02x}), a")),
            None => (1, "db $e0 ; truncated".into()),
        },
        0xE8 => match read_u8(1) {
            Some(e) => {
                let s = e as i8;
                if s >= 0 {
                    (2, format!("add sp, +${s:02x}"))
                } else {
                    (2, format!("add sp, -${:02x}", s.unsigned_abs()))
                }
            }
            None => (1, "db $e8 ; truncated".into()),
        },
        0xF0 => match read_u8(1) {
            Some(n) => (2, format!("ldh a, ($ff{n:02x})")),
            None => (1, "db $f0 ; truncated".into()),
        },
        0xF8 => match read_u8(1) {
            Some(e) => {
                let s = e as i8;
                if s >= 0 {
                    (2, format!("ld hl, sp+${s:02x}"))
                } else {
                    (2, format!("ld hl, sp-${:02x}", s.unsigned_abs()))
                }
            }
            None => (1, "db $f8 ; truncated".into()),
        },
        0xC1 | 0xD1 | 0xE1 | 0xF1 => (1, format!("pop {}", REG16_RP2[((op >> 4) & 3) as usize])),
        0xC9 => (1, "ret".into()),
        0xD9 => (1, "reti".into()),
        0xE9 => (1, "jp hl".into()),
        0xF9 => (1, "ld sp, hl".into()),
        0xC2 | 0xCA | 0xD2 | 0xDA => match read_u16(1) {
            Some(nn) => (3, format!("jp {}, ${nn:04x}", CC[((op >> 3) & 3) as usize])),
            None => (1, format!("db ${op:02x} ; truncated")),
        },
        0xE2 => (1, "ld ($ff00+c), a".into()),
        0xEA => match read_u16(1) {
            Some(nn) => (3, format!("ld (${nn:04x}), a")),
            None => (1, "db $ea ; truncated".into()),
        },
        0xF2 => (1, "ld a, ($ff00+c)".into()),
        0xFA => match read_u16(1) {
            Some(nn) => (3, format!("ld a, (${nn:04x})")),
            None => (1, "db $fa ; truncated".into()),
        },
        0xC3 => match read_u16(1) {
            Some(nn) => (3, format!("jp ${nn:04x}")),
            None => (1, "db $c3 ; truncated".into()),
        },
        0xF3 => (1, "di".into()),
        0xFB => (1, "ei".into()),
        0xC4 | 0xCC | 0xD4 | 0xDC => match read_u16(1) {
            Some(nn) => (3, format!("call {}, ${nn:04x}", CC[((op >> 3) & 3) as usize])),
            None => (1, format!("db ${op:02x} ; truncated")),
        },
        0xC5 | 0xD5 | 0xE5 | 0xF5 => (1, format!("push {}", REG16_RP2[((op >> 4) & 3) as usize])),
        0xCD => match read_u16(1) {
            Some(nn) => (3, format!("call ${nn:04x}")),
            None => (1, "db $cd ; truncated".into()),
        },
        0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => match read_u8(1) {
            Some(n) => (2, format!("{} ${n:02x}", ALU[((op >> 3) & 7) as usize])),
            None => (1, format!("db ${op:02x} ; truncated")),
        },
        0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => {
            let vec = op & 0x38;
            (1, format!("rst ${vec:02x}"))
        }

        // Illegal / unused SM83 opcodes
        0xD3 | 0xDB | 0xDD | 0xE3 | 0xE4 | 0xEB | 0xEC | 0xED | 0xF4 | 0xFC | 0xFD => {
            (1, format!("db ${op:02x} ; illegal"))
        }
    };

    Some(DecodedInstruction {
        addr,
        bytes: data[..len].to_vec(),
        text,
    })
}

/// Disassembles `count` consecutive instructions starting at `start` within a single bank slice.
pub fn disassemble_range(start: BankAddr, data: &[u8], count: usize) -> Vec<DecodedInstruction> {
    let mut out = Vec::with_capacity(count);
    let mut offset = 0usize;
    let mut cur_addr = start;

    for _ in 0..count {
        if offset >= data.len() {
            break;
        }
        let Some(insn) = decode_one(cur_addr, &data[offset..]) else {
            break;
        };
        let step = insn.bytes.len();
        out.push(insn);
        offset += step;
        cur_addr = cur_addr.offset(step as u16);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_entry_point_and_cb_opcodes() {
        // Typical GBC entry sequence at 00:0100: nop; jp $0150; bit 7, h; ldh a, ($ff44)
        let bytes = [0x00, 0xC3, 0x50, 0x01, 0xCB, 0x7C, 0xF0, 0x44];
        let insns = disassemble_range(BankAddr::new(0, 0x0100), &bytes, 4);
        assert_eq!(insns.len(), 4);
        assert_eq!(insns[0].text, "nop");
        assert_eq!(insns[1].text, "jp $0150");
        assert_eq!(insns[2].text, "bit 7, h");
        assert_eq!(insns[3].text, "ldh a, ($ff44)");
    }

    #[test]
    fn decodes_signed_relative_jumps() {
        let bytes = [0x20, 0xFE]; // jr nz, -2 (loop to self at 0x0200)
        let insn = decode_one(BankAddr::new(0, 0x0200), &bytes).unwrap();
        assert_eq!(insn.text, "jr nz, $0200");
    }
}
