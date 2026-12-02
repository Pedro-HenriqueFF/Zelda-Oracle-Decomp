---
name: rom-forensics
description: >-
  How to inspect, verify, hexdump, scan pointer tables, and disassemble Sharp SM83
  banks in the local Oracle of Ages (AZ8E) and Oracle of Seasons (AZ7E) GBC ROMs
  using the workspace's oracle-inspect CLI.
---

# ROM Forensics Workflow (`oracle-inspect`)

Use this skill whenever reverse-engineering a data table, compression routine, metatile format, script opcode, or bank layout directly from the local `.gbc` ROMs.

## ROM Addressing Refresher (MBC5 — 64 × 16 KB Banks)
- **Bank 0 (`0x00`)**: Mapped to CPU `0x0000..=0x3FFF` (file offset `0x00000..=0x03FFF`).
- **Bank `N` (`0x01..=0x3F`)**: Mapped to CPU `0x4000..=0x7FFF` (file offset `N * 0x4000 + (addr - 0x4000)`).
- Always record offsets in **`BB:AAAA`** notation (e.g., `04:412A` = Bank `0x04`, CPU address `0x412A`, file offset `0x1012A`).

## Common Commands

```powershell
# Auto-discover and verify both ROMs in the workspace root
cargo run -p oracle-rom --bin oracle-inspect -- info

# Hexdump bytes from a bank:address (default 128 bytes)
cargo run -p oracle-rom --bin oracle-inspect -- hex --game seasons --addr 00:0100 --len 80

# Disassemble Sharp SM83 instructions starting at bank:address
cargo run -p oracle-rom --bin oracle-inspect -- disasm --game ages --addr 00:0150 --count 40

# Dump a table of 16-bit little-endian pointers or 3-byte (bank + ptr) entries
cargo run -p oracle-rom --bin oracle-inspect -- ptrs --game seasons --addr 04:4000 --count 16 --stride 2
```

## Best Practices
- **Compare Ages vs. Seasons side-by-side:** Because both games share Capcom/Flagship's core engine, checking the same routine in `ages` and `seasons` quickly distinguishes shared engine code from game-specific data pointers.
- **Turn discoveries into tests:** Once a bank table or format is confirmed, immediately add a parser struct and an automated test in `crates/oracle-rom` covering **both** `AZ8E` and `AZ7E`.
