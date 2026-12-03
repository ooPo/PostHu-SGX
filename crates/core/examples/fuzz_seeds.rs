//! Writes starting inputs for the fuzz targets in `fuzz/` (see
//! fuzz/README.md), all made from synthetic data:
//!
//!     cargo run -p posthu-core --example fuzz_seeds -- fuzz/corpus

use posthu_core::disc::RAW_SECTOR;
use posthu_core::{Cartridge, Model, System};
use std::path::Path;

/// The fuzzing card: 8 KiB of NOPs (the state target uses the same).
fn card(model: Model) -> Cartridge {
    Cartridge::from_bytes(vec![0xEA; 0x2000], model).unwrap()
}

fn write(dir: &Path, name: &str, bytes: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), bytes).unwrap();
}

/// A state's payload, without the header the state target adds.
fn payload(system: &System) -> Vec<u8> {
    system.save_state()[12..].to_vec()
}

fn main() {
    let out = std::env::args()
        .nth(1)
        .expect("usage: fuzz_seeds <corpus dir>");
    let out = Path::new(&out);

    let states = out.join("state");
    let mut pce = System::new(card(Model::PcEngine));
    pce.run_frame();
    write(&states, "pce", &payload(&pce));
    let mut sgx = System::new(card(Model::SuperGrafx));
    sgx.run_frame();
    write(&states, "sgx", &payload(&sgx));
    let mut cd = System::new(card(Model::PcEngine));
    cd.attach_cd(None);
    cd.attach_arcade_card();
    cd.run_frame();
    write(&states, "cd", &payload(&cd));

    // A model byte, then a program: write the VDC and PSG, then loop.
    let mut rom = vec![0xEA; 0x2000];
    let code = [
        0xA9, 0xFF, 0x53, 0x01, // LDA #$FF; TAM #1 (I/O at $2000)
        0x03, 0x05, 0x13, 0x08, 0x23, 0x00, // VDC CR: vblank interrupt
        0xA9, 0x0F, 0x8D, 0x01, 0x28, // LDA #$0F; STA $2801 (PSG balance)
        0x4C, 0x0F, 0xE0, // JMP $E00F
    ];
    rom[..code.len()].copy_from_slice(&code);
    rom[0x1FFE..].copy_from_slice(&[0x00, 0xE0]); // reset vector $E000
    write(&out.join("card"), "pce", &[[0].as_slice(), &rom].concat());
    write(&out.join("card"), "sgx", &[[1].as_slice(), &rom].concat());

    // Cue sheets, a zero byte, then the files: a.bin and b.bin are the two
    // halves of what follows.
    let half = 2 * RAW_SECTOR;
    let sheets = [
        "FILE \"a.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n\
         FILE \"b.bin\" BINARY\n  TRACK 02 AUDIO\n    PREGAP 00:02:00\n    INDEX 01 00:00:00\n",
        "FILE \"a.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n\
           TRACK 02 MODE1/2352\n    INDEX 00 00:00:01\n    INDEX 01 00:00:02\n",
        "FILE \"a.bin\" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n",
    ];
    for (i, sheet) in sheets.iter().enumerate() {
        let files = vec![0x5A; 2 * half];
        write(
            &out.join("cue"),
            &format!("sheet{i}"),
            &[sheet.as_bytes(), &[0], &files].concat(),
        );
    }
    // For fuzz/make-seeds.sh to turn into a CHD with chdman.
    let dir = out.join("chd-source");
    write(&dir, "disc.cue", sheets[0].as_bytes());
    write(&dir, "a.bin", &vec![0x11; 4 * RAW_SECTOR]);
    write(&dir, "b.bin", &vec![0x22; 4 * RAW_SECTOR]);
}
