//! CHD images: any file either opens or gives an error, and every sector
//! of a disc that opens can be asked for.
#![no_main]

use libfuzzer_sys::fuzz_target;
use posthu_core::disc::{DATA_SECTOR, Disc, RAW_SECTOR};

fuzz_target!(
    init: {
        // libfuzzer-sys aborts on any panic, before the core can catch the
        // `chd` crate's (see `shielded` in chd_image.rs). With the default
        // hook back, a panic the core doesn't catch still reaches
        // libFuzzer and counts as a crash.
        let _ = std::panic::take_hook();
    },
    |data: &[u8]| {
    let Ok(mut disc) = Disc::from_chd_bytes(data.to_vec()) else {
        return;
    };
    let mut lbas = vec![0, disc.leadout().saturating_sub(1), disc.leadout(), u32::MAX];
    for t in disc.tracks() {
        lbas.extend([t.start.saturating_sub(1), t.start, t.end.saturating_sub(1), t.end]);
    }
    for lba in lbas {
        let _ = disc.track_at(lba);
        let _ = disc.read_data(lba, &mut [0; DATA_SECTOR]);
        let _ = disc.read_raw(lba, &mut [0; RAW_SECTOR]);
    }
    }
);
