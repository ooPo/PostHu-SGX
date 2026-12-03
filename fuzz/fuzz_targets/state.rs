//! Save states: whatever a state file holds, loading it gives an error or
//! a machine that runs.
#![no_main]

use libfuzzer_sys::fuzz_target;
use posthu_core::{Cartridge, Model, System};
use std::sync::OnceLock;

/// The header a state for the fuzzing card carries (magic, version, CRC),
/// so the input reaches the machine's encoding.
fn header() -> &'static [u8] {
    static HEADER: OnceLock<Vec<u8>> = OnceLock::new();
    HEADER.get_or_init(|| system().save_state()[..12].to_vec())
}

fn system() -> System {
    // The same card as the seeds (fuzz/README.md): 8 KiB of NOPs.
    System::new(Cartridge::from_bytes(vec![0xEA; 0x2000], Model::PcEngine).unwrap())
}

fuzz_target!(|payload: &[u8]| {
    let mut system = system();
    let state = [header(), payload].concat();
    if system.load_state(&state).is_ok() {
        system.run_frame();
        let mut audio = Vec::new();
        system.drain_audio(&mut audio);
        system.save_state();
    }
});
