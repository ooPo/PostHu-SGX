//! Tests for HuC6280 behaviour that the 65C02 vectors do not cover.

use super::*;

/// Full 2 MiB physical space, with recorded writes to the I/O page.
struct TestBus {
    mem: Vec<u8>,
    irq: u8,
    io_writes: Vec<(u32, u8)>,
}

impl TestBus {
    fn new() -> Self {
        Self {
            mem: vec![0; 0x20_0000],
            irq: 0,
            io_writes: Vec::new(),
        }
    }
}

impl Bus for TestBus {
    fn read(&mut self, addr: u32) -> u8 {
        self.mem[addr as usize]
    }
    fn write(&mut self, addr: u32, value: u8) {
        if addr >= IO_PAGE {
            self.io_writes.push((addr, value));
        }
        self.mem[addr as usize] = value;
    }
    fn irq_lines(&mut self) -> u8 {
        self.irq
    }
}

/// Physical address of work RAM (bank $F8), where the zero page lives.
const RAM: usize = 0xF8 << 13;
const ZP: usize = RAM;
const STACK: usize = RAM + 0x100;

/// A CPU in fast mode with ROM bank 0 at $E000, RAM at $2000, and `code`
/// placed at $E000. Vectors point at the handlers below.
fn setup(code: &[u8]) -> (Cpu, TestBus) {
    let mut bus = TestBus::new();
    let rom = |logical: u16| usize::from(logical - 0xE000);
    bus.mem[rom(0xE000)..rom(0xE000) + code.len()].copy_from_slice(code);
    for (vector, handler) in [
        (0xFFFE, 0xE000u16),
        (0xFFFA, 0xF100),
        (0xFFF8, 0xF200),
        (0xFFF6, 0xF300),
    ] {
        let [lo, hi] = handler.to_le_bytes();
        bus.mem[rom(vector)] = lo;
        bus.mem[rom(vector) + 1] = hi;
    }
    let mut cpu = Cpu::new();
    cpu.mpr = [0xFF, 0xF8, 0, 0, 0, 0, 0, 0];
    cpu.reset(&mut bus);
    cpu.high_speed = true;
    (cpu, bus)
}

fn run(cpu: &mut Cpu, bus: &mut TestBus, instructions: usize) -> u32 {
    (0..instructions).map(|_| cpu.step(bus)).sum()
}

#[test]
fn reset_reads_vector_through_bank_zero() {
    let (cpu, _) = setup(&[]);
    assert_eq!(cpu.pc, 0xE000);
    assert_eq!(cpu.mpr[7], 0);
    assert!(cpu.p & flags::I != 0);
}

#[test]
fn reset_starts_in_slow_mode() {
    let mut bus = TestBus::new();
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    assert!(!cpu.high_speed());
}

#[test]
fn zero_page_and_stack_are_at_2000() {
    // LDA #$42; STA $10; PHA
    let (mut cpu, mut bus) = setup(&[0xA9, 0x42, 0x85, 0x10, 0x48]);
    cpu.s = 0xFF;
    run(&mut cpu, &mut bus, 3);
    assert_eq!(bus.mem[ZP + 0x10], 0x42);
    assert_eq!(bus.mem[STACK + 0xFF], 0x42);
}

#[test]
fn tam_and_tma() {
    // LDA #$33; TAM #$06 (MPR1, MPR2); CLA; TMA #$04
    let (mut cpu, mut bus) = setup(&[0xA9, 0x33, 0x53, 0x06, 0x62, 0x43, 0x04]);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.mpr[1], 0x33);
    assert_eq!(cpu.mpr[2], 0x33);
    assert_eq!(cpu.mpr[3], 0x00);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.a, 0x33);
}

#[test]
fn mpr_translation() {
    let mut cpu = Cpu::new();
    cpu.mpr[2] = 0x12;
    assert_eq!(cpu.physical(0x4567), (0x12 << 13) | 0x0567);
}

#[test]
fn swaps_and_clears() {
    // LDA #1; LDX #2; LDY #3; SAX; SAY; SXY
    let (mut cpu, mut bus) = setup(&[0xA9, 1, 0xA2, 2, 0xA0, 3, 0x22, 0x42, 0x02]);
    run(&mut cpu, &mut bus, 4);
    assert_eq!((cpu.a, cpu.x, cpu.y), (2, 1, 3));
    run(&mut cpu, &mut bus, 1);
    assert_eq!((cpu.a, cpu.x, cpu.y), (3, 1, 2));
    run(&mut cpu, &mut bus, 1);
    assert_eq!((cpu.a, cpu.x, cpu.y), (3, 2, 1));

    // CLA; CLX; CLY leave flags alone.
    let (mut cpu, mut bus) = setup(&[0xA9, 0x80, 0x62, 0x82, 0xC2]);
    run(&mut cpu, &mut bus, 4);
    assert_eq!((cpu.a, cpu.x, cpu.y), (0, 0, 0));
    assert!(cpu.p & flags::N != 0, "CLA must not change N");
}

#[test]
fn t_flag_redirects_alu_to_zero_page_x() {
    // LDX #$05; LDA #$0F; SET; ORA #$F0
    let (mut cpu, mut bus) = setup(&[0xA2, 0x05, 0xA9, 0x0F, 0xF4, 0x09, 0xF0]);
    bus.mem[ZP + 5] = 0x01;
    run(&mut cpu, &mut bus, 3);
    let cycles = cpu.step(&mut bus);
    assert_eq!(bus.mem[ZP + 5], 0xF1, "result goes to zp[X]");
    assert_eq!(cpu.a, 0x0F, "A is untouched");
    assert!(cpu.p & flags::N != 0);
    assert_eq!(cycles, (2 + 3) * 3, "T mode adds 3 cycles");
    assert_eq!(cpu.p & flags::T, 0, "T clears after one instruction");
}

#[test]
fn t_flag_with_adc() {
    // LDX #$00; CLC; SET; ADC #$01
    let (mut cpu, mut bus) = setup(&[0xA2, 0x00, 0x18, 0xF4, 0x69, 0x01]);
    bus.mem[ZP] = 0xFF;
    run(&mut cpu, &mut bus, 4);
    assert_eq!(bus.mem[ZP], 0x00);
    assert!(cpu.p & flags::C != 0);
    assert!(cpu.p & flags::Z != 0);
}

#[test]
fn t_flag_does_not_affect_lda_and_lapses() {
    // SET; LDA #$12; ORA #$01
    let (mut cpu, mut bus) = setup(&[0xF4, 0xA9, 0x12, 0x09, 0x01]);
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.a, 0x13);
    assert_eq!(bus.mem[ZP], 0);
}

#[test]
fn st0_st1_st2_write_vdc_ports() {
    let (mut cpu, mut bus) = setup(&[0x03, 0x05, 0x13, 0x34, 0x23, 0x12]);
    cpu.mpr[0] = 0x00; // ST0-2 ignore the MPRs
    run(&mut cpu, &mut bus, 3);
    assert_eq!(
        bus.io_writes,
        vec![(0x1F_E000, 0x05), (0x1F_E002, 0x34), (0x1F_E003, 0x12)]
    );
}

#[test]
fn video_access_costs_a_wait_cycle_at_high_speed() {
    // ST0 #$05; LDA $0000 (VDC, MPR0 = I/O page); LDA $0800 (PSG); CSL; ST0 #$05
    let (mut cpu, mut bus) = setup(&[
        0x03, 0x05, 0xAD, 0x00, 0x00, 0xAD, 0x00, 0x08, 0x54, 0x03, 0x05,
    ]);
    assert_eq!(cpu.step(&mut bus), (4 + 1) * 3, "ST0: 4 cycles + 1 wait");
    assert_eq!(
        cpu.step(&mut bus),
        (5 + 1) * 3,
        "LDA abs from the VDC waits"
    );
    assert_eq!(cpu.step(&mut bus), 5 * 3, "PSG access does not wait");
    cpu.step(&mut bus);
    assert_eq!(cpu.step(&mut bus), 4 * 12, "no wait at low speed");
}

#[test]
fn bsr_and_rts() {
    // E000: BSR +2 -> E004; E002: LDA #1 (skipped until return); E004: RTS
    let (mut cpu, mut bus) = setup(&[0x44, 0x02, 0xA9, 0x01, 0x60]);
    cpu.s = 0xFF;
    run(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.pc, 0xE004);
    assert_eq!(bus.mem[STACK + 0xFF], 0xE0);
    assert_eq!(bus.mem[STACK + 0xFE], 0x01);
    run(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.pc, 0xE002);
}

#[test]
fn brk_uses_irq2_vector_and_pushes_b() {
    // SED; BRK
    let (mut cpu, mut bus) = setup(&[0xF8, 0x00, 0xEA]);
    cpu.s = 0xFF;
    cpu.p &= !flags::I;
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.pc, 0xF300);
    assert_eq!(bus.mem[STACK + 0xFF], 0xE0);
    assert_eq!(
        bus.mem[STACK + 0xFE],
        0x03,
        "return address skips the signature byte"
    );
    assert!(bus.mem[STACK + 0xFD] & flags::B != 0);
    assert!(cpu.p & flags::I != 0);
    assert_eq!(cpu.p & flags::D, 0, "BRK clears D");
}

fn block_test(opcode: u8, src: u16, dst: u16, len: u16) -> (Cpu, TestBus, u32) {
    let [sl, sh] = src.to_le_bytes();
    let [dl, dh] = dst.to_le_bytes();
    let [ll, lh] = len.to_le_bytes();
    // LDA #$AA; LDX #$BB; LDY #$CC; <block op>
    let code = [
        0xA9, 0xAA, 0xA2, 0xBB, 0xA0, 0xCC, opcode, sl, sh, dl, dh, ll, lh,
    ];
    let (mut cpu, mut bus) = setup(&code);
    cpu.mpr[2] = 0xF9; // $4000-$5FFF -> second RAM bank
    for i in 0..16 {
        bus.mem[RAM + 0x300 + i] = 0x10 + i as u8; // source at logical $2300
    }
    run(&mut cpu, &mut bus, 3);
    let s_before = cpu.s;
    let cycles = cpu.step(&mut bus);
    assert_eq!(
        (cpu.a, cpu.x, cpu.y),
        (0xAA, 0xBB, 0xCC),
        "registers restored"
    );
    assert_eq!(cpu.s, s_before, "stack balanced");
    (cpu, bus, cycles)
}

const DST: usize = 0xF9 << 13;

#[test]
fn tii_copies_forward() {
    let (_, bus, cycles) = block_test(0x73, 0x2300, 0x4000, 4);
    assert_eq!(&bus.mem[DST..DST + 4], &[0x10, 0x11, 0x12, 0x13]);
    assert_eq!(cycles, (17 + 6 * 4) * 3);
}

#[test]
fn tdd_copies_backward() {
    let (_, bus, _) = block_test(0xC3, 0x2303, 0x4003, 4);
    assert_eq!(&bus.mem[DST..DST + 4], &[0x10, 0x11, 0x12, 0x13]);
}

#[test]
fn tin_writes_one_address() {
    let (_, bus, _) = block_test(0xD3, 0x2300, 0x4000, 3);
    assert_eq!(&bus.mem[DST..DST + 2], &[0x12, 0x00]);
}

#[test]
fn tia_alternates_destination() {
    let (_, bus, _) = block_test(0xE3, 0x2300, 0x4000, 5);
    assert_eq!(&bus.mem[DST..DST + 3], &[0x14, 0x13, 0x00]);
}

#[test]
fn tai_alternates_source() {
    let (_, bus, _) = block_test(0xF3, 0x2300, 0x4000, 5);
    assert_eq!(&bus.mem[DST..DST + 5], &[0x10, 0x11, 0x10, 0x11, 0x10]);
}

#[test]
fn tst_sets_flags_from_memory_and_mask() {
    // TST #$01, $10
    let (mut cpu, mut bus) = setup(&[0x83, 0x01, 0x10]);
    bus.mem[ZP + 0x10] = 0xC2;
    run(&mut cpu, &mut bus, 1);
    assert!(cpu.p & flags::Z != 0);
    assert!(cpu.p & flags::N != 0);
    assert!(cpu.p & flags::V != 0);
}

#[test]
fn tsb_and_trb_set_n_and_v_from_memory() {
    // LDA #$80; TSB $10 (memory $40): N from memory (0) despite LDA's N=1.
    let (mut cpu, mut bus) = setup(&[0xA9, 0x80, 0x04, 0x10, 0x04, 0x10, 0xA9, 0x01, 0x14, 0x10]);
    bus.mem[ZP + 0x10] = 0x40;
    run(&mut cpu, &mut bus, 2);
    assert_eq!(bus.mem[ZP + 0x10], 0xC0);
    assert_eq!(cpu.p & flags::N, 0, "N = old bit 7");
    assert!(cpu.p & flags::V != 0, "V = old bit 6");
    assert!(cpu.p & flags::Z != 0, "Z = (A & old) == 0");
    // Second TSB sees the lock bit already set.
    run(&mut cpu, &mut bus, 1);
    assert!(cpu.p & flags::N != 0);
    // TRB #$01 on $C0.
    run(&mut cpu, &mut bus, 2);
    assert_eq!(bus.mem[ZP + 0x10], 0xC0);
    assert!(cpu.p & flags::N != 0 && cpu.p & flags::V != 0);
}

#[test]
fn speed_switch_changes_master_cycles() {
    // CSL; NOP; CSH; NOP
    let (mut cpu, mut bus) = setup(&[0x54, 0xEA, 0xD4, 0xEA]);
    cpu.step(&mut bus);
    assert_eq!(cpu.step(&mut bus), 2 * 12);
    cpu.step(&mut bus);
    assert_eq!(cpu.step(&mut bus), 2 * 3);
}

/// Writes the timer and IRQ-controller registers through the I/O page.
fn io_write(cpu: &mut Cpu, bus: &mut TestBus, offset: u32, value: u8) {
    cpu.write_physical(bus, IO_PAGE | offset, value);
}

fn io_read(cpu: &mut Cpu, bus: &mut TestBus, offset: u32) -> u8 {
    cpu.read_physical(bus, IO_PAGE | offset)
}

#[test]
fn timer_underflow_raises_interrupt() {
    // CLI; then a loop of NOPs.
    let mut code = vec![0x58];
    code.extend([0xEA; 64]);
    code.extend([0x80, 0xBE]); // BRA back
    let (mut cpu, mut bus) = setup(&code);
    io_write(&mut cpu, &mut bus, 0x0C00, 2); // reload 2 -> period 3 ticks
    io_write(&mut cpu, &mut bus, 0x0C01, 1);
    assert_eq!(io_read(&mut cpu, &mut bus, 0x0C00) & 0x7F, 2);

    let period = 3 * MASTER_PER_TIMER_TICK;
    let mut elapsed = 0;
    while cpu.pc < 0xF000 {
        elapsed += cpu.step(&mut bus);
        assert!(elapsed <= period + 64, "timer interrupt not taken");
    }
    assert_eq!(cpu.pc, 0xF100);
    assert!(elapsed >= period);
    assert_eq!(io_read(&mut cpu, &mut bus, 0x1403) & TIQ, TIQ);

    io_write(&mut cpu, &mut bus, 0x1403, 0); // acknowledge
    assert_eq!(io_read(&mut cpu, &mut bus, 0x1403) & TIQ, 0);
}

#[test]
fn timer_read_on_the_borrow_cycle_sees_the_wrap() {
    // SEI; loop: LDA $0C00; BEQ loop; then a NOP to land on.
    // MPR0 = $FF, so $0C00 is the timer.
    let (mut cpu, mut bus) = setup(&[0x78, 0xAD, 0x00, 0x0C, 0xF0, 0xFB, 0xEA]);
    io_write(&mut cpu, &mut bus, 0x0C00, 0); // reload 0: the counter idles at 0
    io_write(&mut cpu, &mut bus, 0x0C01, 1);
    let mut steps = 0;
    while cpu.pc != 0xE006 {
        cpu.step(&mut bus);
        steps += 1;
        assert!(steps < 10_000, "a read never caught the borrow");
    }
    // The borrow passes through $7F before the reload lands.
    assert_eq!(cpu.a, 0x7F);
    // An ordinary read mid-count sees the counter.
    io_write(&mut cpu, &mut bus, 0x0C01, 0);
    io_write(&mut cpu, &mut bus, 0x0C00, 5);
    io_write(&mut cpu, &mut bus, 0x0C01, 1);
    assert_eq!(io_read(&mut cpu, &mut bus, 0x0C00) & 0x7F, 5);
}

#[test]
fn irq1_from_bus_and_masking() {
    // CLI; NOP; NOP
    let (mut cpu, mut bus) = setup(&[0x58, 0xEA, 0xEA]);
    io_write(&mut cpu, &mut bus, 0x1402, IRQ1); // disable IRQ1
    bus.irq = IRQ1;
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.pc, 0xE002, "masked IRQ1 is ignored");
    assert_eq!(
        io_read(&mut cpu, &mut bus, 0x1403) & IRQ1,
        IRQ1,
        "but still visible as requested"
    );

    io_write(&mut cpu, &mut bus, 0x1402, 0);
    cpu.s = 0xFF;
    run(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.pc, 0xF200);
    assert_eq!(
        bus.mem[STACK + 0xFD] & flags::B,
        0,
        "hardware interrupts push B clear"
    );
}

#[test]
fn cli_delays_interrupts_by_one_instruction() {
    // CLI; LDA #$42; NOP
    let (mut cpu, mut bus) = setup(&[0x58, 0xA9, 0x42, 0xEA]);
    bus.irq = IRQ1;
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.a, 0x42, "the instruction after CLI runs first");
    run(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.pc, 0xF200);
}

#[test]
fn sei_still_allows_one_pending_interrupt() {
    // CLI; NOP; SEI; NOP; NOP. An IRQ raised just after SEI is still taken,
    // because SEI's poll ran with I clear.
    let (mut cpu, mut bus) = setup(&[0x58, 0xEA, 0x78, 0xEA, 0xEA]);
    run(&mut cpu, &mut bus, 3);
    bus.irq = IRQ1;
    run(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.pc, 0xF200);
}

#[test]
fn rti_runs_one_instruction_before_a_pending_interrupt() {
    // Handler at $F200 is RTI and does not acknowledge, so IRQ1 stays
    // pending; each return still lets one instruction of the main code run.
    let (mut cpu, mut bus) = setup(&[0x58, 0xEA, 0xE8, 0xE8, 0xE8]);
    bus.mem[0xF200 - 0xE000] = 0x40;
    run(&mut cpu, &mut bus, 2);
    bus.irq = IRQ1;
    run(&mut cpu, &mut bus, 2); // enter handler, RTI
    assert_eq!(cpu.pc, 0xE002);
    run(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.x, 1, "INX ran before the interrupt was taken again");
    run(&mut cpu, &mut bus, 1);
    assert_eq!(cpu.pc, 0xF200);
}

#[test]
fn irq2_vector() {
    let (mut cpu, mut bus) = setup(&[0x58, 0xEA]);
    bus.irq = IRQ2;
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.pc, 0xF300);
}

#[test]
fn psg_area_reads_return_io_buffer() {
    let (mut cpu, mut bus) = setup(&[]);
    io_write(&mut cpu, &mut bus, 0x0800, 0x5A);
    assert_eq!(io_read(&mut cpu, &mut bus, 0x0801), 0x5A);
}

#[test]
fn decimal_adc_takes_extra_cycle() {
    // SED; CLC; LDA #$19; ADC #$01
    let (mut cpu, mut bus) = setup(&[0xF8, 0x18, 0xA9, 0x19, 0x69, 0x01]);
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.step(&mut bus), 3 * 3);
    assert_eq!(cpu.a, 0x20);
}
