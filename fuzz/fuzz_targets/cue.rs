//! Cue sheets: any sheet either opens or gives an error, and every sector
//! of a disc that opens can be asked for.
#![no_main]

use libfuzzer_sys::fuzz_target;
use posthu_core::disc::{DATA_SECTOR, Disc, RAW_SECTOR};

fuzz_target!(|data: &[u8]| {
    // The sheet, a zero byte, then the contents of the track files, which
    // the sheet can name as a.bin and b.bin.
    let (sheet, files) = match data.iter().position(|&b| b == 0) {
        Some(i) => (&data[..i], &data[i + 1..]),
        None => (data, &[][..]),
    };
    let Ok(sheet) = std::str::from_utf8(sheet) else {
        return;
    };
    let (a, b) = files.split_at(files.len() / 2);
    let Ok(mut disc) = Disc::from_memory(sheet, vec![("a.bin", a.to_vec()), ("b.bin", b.to_vec())])
    else {
        return;
    };
    read_everywhere(&mut disc);
});

/// Reads around every track boundary, the lead-out and past it.
fn read_everywhere(disc: &mut Disc) {
    let mut lbas = vec![
        0,
        disc.leadout().saturating_sub(1),
        disc.leadout(),
        u32::MAX,
    ];
    for t in disc.tracks() {
        lbas.extend([
            t.start.saturating_sub(1),
            t.start,
            t.end.saturating_sub(1),
            t.end,
        ]);
    }
    for lba in lbas {
        let _ = disc.track_at(lba);
        let _ = disc.read_data(lba, &mut [0; DATA_SECTOR]);
        let _ = disc.read_raw(lba, &mut [0; RAW_SECTOR]);
    }
}
