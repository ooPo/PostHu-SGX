//! Card images: any image either loads and runs, or gives an error. The
//! image's bytes are the program, so this exercises the CPU and chips too.
#![no_main]

use libfuzzer_sys::fuzz_target;
use posthu_core::{Cartridge, Model, System};

fuzz_target!(|data: &[u8]| {
    let Some((&first, image)) = data.split_first() else {
        return;
    };
    let model = if first & 1 == 0 {
        Model::PcEngine
    } else {
        Model::SuperGrafx
    };
    let Ok(card) = Cartridge::from_bytes(image.to_vec(), model) else {
        return;
    };
    let mut system = System::new(card);
    for _ in 0..2 {
        system.run_frame();
    }
});
