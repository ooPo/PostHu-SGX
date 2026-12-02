//! Runs the SingleStepTests 65x02 (Rockwell 65C02) vectors against the CPU.
//!
//! The vectors are not in git: fetch them with `scripts/fetch-cpu-tests.sh`.
//! When they are absent this test prints a note and passes. Point
//! `POSTHU_CPU_TESTS` at another directory to override the default location.
//!
//! The vectors model a plain 65C02 with a flat 64 KiB memory, so the CPU is put
//! in a matching layout: identity MPRs, zero page at $0000 and stack at $0100.
//! Only final state is compared; bus-cycle traces and cycle counts differ on
//! the HuC6280 by design.

use super::{Bus, Cpu, flags};
use serde_json::Value;
use std::path::PathBuf;

/// Opcodes that do something different on the HuC6280, so the 65C02 vectors
/// do not apply. These are covered by `cpu::tests` instead.
const HUC6280_SPECIFIC: &[u8] = &[
    0x00, // BRK: different vector
    0x02, 0x22, 0x42, 0x62, 0x82, 0xC2, // SXY SAX SAY CLA CLX CLY
    0x03, 0x13, 0x23, 0x43, 0x53, // ST0 ST1 ST2 TMA TAM
    0x73, 0xC3, 0xD3, 0xE3, 0xF3, // block transfers
    0x83, 0x93, 0xA3, 0xB3, // TST
    0x44, 0x54, 0xD4, 0xF4, // BSR CSL CSH SET
    0x04, 0x0C, 0x14, 0x1C, // TSB TRB: also set N and V on the HuC6280
    0x89, // BIT #imm: also sets N and V on the HuC6280
    // Unused on the HuC6280; multi-byte NOPs on the 65C02.
    0x0B, 0x1B, 0x2B, 0x33, 0x3B, 0x4B, 0x5B, 0x5C, 0x63, 0x6B, 0x7B, 0x8B, 0x9B, 0xAB, 0xBB, 0xCB,
    0xDB, 0xDC, 0xE2, 0xEB, 0xFB, 0xFC,
];

/// On a 65C02, bits 4 and 5 of P always read as 1. On the HuC6280 bit 5 is the
/// T flag and B is not a real register bit, so both are ignored in comparisons.
const P_IGNORED: u8 = flags::B | flags::T;

struct FlatBus {
    mem: Vec<u8>,
}

impl Bus for FlatBus {
    fn read(&mut self, addr: u32) -> u8 {
        self.mem[addr as usize]
    }
    fn write(&mut self, addr: u32, value: u8) {
        self.mem[addr as usize] = value;
    }
    fn irq_lines(&mut self) -> u8 {
        0
    }
}

fn vector_dir() -> PathBuf {
    match std::env::var_os("POSTHU_CPU_TESTS") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/external/65x02/rockwell65c02"),
    }
}

fn reg(state: &Value, name: &str) -> u64 {
    state[name]
        .as_u64()
        .unwrap_or_else(|| panic!("missing register {name}"))
}

fn ram(state: &Value) -> impl Iterator<Item = (usize, u8)> + '_ {
    state["ram"]
        .as_array()
        .expect("ram array")
        .iter()
        .map(|pair| {
            let addr = pair[0].as_u64().expect("address") as usize;
            let value = pair[1].as_u64().expect("value") as u8;
            (addr, value)
        })
}

/// Runs one vector; returns a description of the first mismatch.
fn run_one(test: &Value, opcode: u8, bus: &mut FlatBus) -> Result<(), String> {
    let initial = &test["initial"];
    let expected = &test["final"];

    let mut cpu = Cpu::new();
    cpu.mpr = [0, 1, 2, 3, 4, 5, 6, 7];
    cpu.zp_base = 0x0000;
    cpu.stack_base = 0x0100;
    cpu.high_speed = true;
    cpu.pc = reg(initial, "pc") as u16;
    cpu.s = reg(initial, "s") as u8;
    cpu.a = reg(initial, "a") as u8;
    cpu.x = reg(initial, "x") as u8;
    cpu.y = reg(initial, "y") as u8;
    cpu.p = reg(initial, "p") as u8 & !P_IGNORED;
    for (addr, value) in ram(initial) {
        bus.mem[addr] = value;
    }

    cpu.step(bus);

    let mut errors = Vec::new();
    let mut check = |name: &str, got: u64, want: u64| {
        if got != want {
            errors.push(format!("{name}={got:#x} want {want:#x}"));
        }
    };
    check("pc", u64::from(cpu.pc), reg(expected, "pc"));
    check("s", u64::from(cpu.s), reg(expected, "s"));
    check("a", u64::from(cpu.a), reg(expected, "a"));
    check("x", u64::from(cpu.x), reg(expected, "x"));
    check("y", u64::from(cpu.y), reg(expected, "y"));
    check(
        "p",
        u64::from(cpu.p & !P_IGNORED),
        reg(expected, "p") & u64::from(!P_IGNORED),
    );
    // PHP pushes P, whose bit 5 differs as above.
    let mem_mask = if opcode == 0x08 { !flags::T } else { 0xFF };
    for (addr, want) in ram(expected) {
        let got = bus.mem[addr];
        if got & mem_mask != want & mem_mask {
            errors.push(format!("[{addr:#06x}]={got:#04x} want {want:#04x}"));
        }
    }

    // Leave memory clean for the next test.
    for (addr, _) in ram(initial).chain(ram(expected)) {
        bus.mem[addr] = 0;
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(", "))
    }
}

#[test]
fn rockwell_65c02_vectors() {
    let dir = vector_dir();
    if !dir.is_dir() {
        eprintln!(
            "skipping 65C02 vectors: {} not found (run scripts/fetch-cpu-tests.sh)",
            dir.display()
        );
        return;
    }

    let mut bus = FlatBus {
        mem: vec![0; 0x1_0000],
    };
    let (mut total, mut failed_opcodes) = (0usize, Vec::new());
    for opcode in 0..=255u8 {
        if HUC6280_SPECIFIC.contains(&opcode) {
            continue;
        }
        let path = dir.join(format!("{opcode:02x}.json"));
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let tests: Vec<Value> = serde_json::from_str(&text).expect("valid JSON");

        let mut failures = Vec::new();
        for test in &tests {
            total += 1;
            if let Err(msg) = run_one(test, opcode, &mut bus) {
                failures.push(format!("  {}: {msg}", test["name"].as_str().unwrap_or("?")));
            }
        }
        if !failures.is_empty() {
            eprintln!(
                "opcode {opcode:02X}: {}/{} failed",
                failures.len(),
                tests.len()
            );
            for f in failures.iter().take(3) {
                eprintln!("{f}");
            }
            failed_opcodes.push(opcode);
        }
    }
    eprintln!(
        "65C02 vectors: {total} run, {} opcodes failing",
        failed_opcodes.len()
    );
    assert!(
        failed_opcodes.is_empty(),
        "failing opcodes: {failed_opcodes:02X?}"
    );
}
