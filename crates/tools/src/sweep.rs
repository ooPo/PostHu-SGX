//! Compatibility sweep: runs every card image in a directory headless and
//! classifies how far it gets.
//!
//! Each unique image (by CRC-32) runs for a fixed number of frames with Run
//! and button I pressed periodically to get past title screens. Results:
//!
//! - **crash**: the emulator panicked.
//! - **runaway**: the CPU spent many frames executing from the I/O page,
//!   unmapped memory or blank ($FF-filled) ROM, so the game went off the rails.
//! - **blank**: no frame ever showed more than one colour.
//! - **ok**: none of the above. Flags add detail: `static` (the picture did
//!   not change during the last 10 seconds) and `silent` (no audio at all).
//!
//! The report goes to `<out>/sweep.md` and `<out>/sweep.csv`, with contact
//! sheets of every image's last frame in `<out>/sheet_NNN.png`.

use crate::sheet;
use posthu_core::joypad::buttons;
use posthu_core::png;
use posthu_core::{Cartridge, Frame, Model, System};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Frames at the end of the run checked for a static picture (10 s).
const STATIC_WINDOW: u64 = 600;
/// Frames with the CPU in bad memory before an image counts as runaway.
const RUNAWAY_FRAMES: u64 = 30;
const SHEET_CELLS: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Status {
    Crash,
    Runaway,
    Blank,
    Ok,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Crash => "crash",
            Status::Runaway => "runaway",
            Status::Blank => "blank",
            Status::Ok => "ok",
        }
    }
}

struct Outcome {
    path: PathBuf,
    crc: u32,
    copies: usize,
    model: Model,
    status: Status,
    detail: String,
    is_static: bool,
    silent: bool,
    frame: Option<Frame>,
}

/// Run and I presses on alternating beats, held for 6 frames each.
fn scripted_buttons(frame: u64) -> u16 {
    if frame < 240 || frame % 150 >= 6 {
        return 0;
    }
    if (frame / 150).is_multiple_of(2) {
        buttons::RUN
    } else {
        buttons::I
    }
}

/// Whether the CPU is somewhere a working game never executes from.
fn pc_in_bad_memory(system: &System) -> bool {
    let cpu = system.cpu();
    let bank = (cpu.physical(cpu.pc) >> 13) as u8;
    let unmapped = matches!(bank, 0x80..=0xF7 | 0xFC..=0xFF);
    let pc = cpu.pc;
    let blank_rom = system.peek_logical(pc) == 0xFF
        && system.peek_logical(pc.wrapping_add(1)) == 0xFF
        && system.peek_logical(pc.wrapping_add(2)) == 0xFF;
    unmapped || blank_rom
}

fn run_one(cart: Cartridge, frames: u64) -> (Status, String, bool, bool, Frame) {
    let mut system = System::new(cart);
    let mut audio = Vec::new();
    let mut energy = 0.0f64;
    let mut colourful = 0u64;
    let mut runaway = 0u64;
    let mut recent = HashSet::new();
    let mut first_runaway = None;

    for n in 0..frames {
        system.set_pad(0, scripted_buttons(n));
        system.run_frame();

        audio.clear();
        system.drain_audio(&mut audio);
        energy += audio.iter().map(|s| f64::from(s * s)).sum::<f64>();

        let pixels = system.frame().pixels();
        if pixels.iter().any(|&p| p != pixels[0]) {
            colourful += 1;
        }
        if n >= frames.saturating_sub(STATIC_WINDOW) {
            recent.insert(system.frame().hash());
        }
        if pc_in_bad_memory(&system) {
            runaway += 1;
            first_runaway.get_or_insert((
                n,
                system.cpu().pc,
                system.cpu().physical(system.cpu().pc),
            ));
        }
    }

    let (status, detail) = if runaway >= RUNAWAY_FRAMES {
        let (n, pc, phys) = first_runaway.unwrap_or_default();
        (
            Status::Runaway,
            format!("from frame {n}: PC ${pc:04X} (physical ${phys:06X})"),
        )
    } else if colourful == 0 {
        (Status::Blank, String::new())
    } else {
        (Status::Ok, String::new())
    };
    let is_static = status == Status::Ok && recent.len() == 1;
    let silent = energy < 1e-3;
    (status, detail, is_static, silent, system.frame().clone())
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, out)?;
        } else if matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("pce" | "sgx")
        ) {
            out.push(path);
        }
    }
    Ok(())
}

pub fn sweep(dir: &Path, out: &Path, frames: u64) -> Result<(), String> {
    let mut paths = Vec::new();
    collect(dir, &mut paths).map_err(|e| format!("{}: {e}", dir.display()))?;
    paths.sort();

    // Deduplicate by CRC, keeping the first path (sorted) of each image.
    let mut unique: BTreeMap<u32, (PathBuf, usize)> = BTreeMap::new();
    let mut load_errors = Vec::new();
    for path in &paths {
        match Cartridge::load(path) {
            Ok(cart) => unique.entry(cart.crc32()).or_insert((path.clone(), 0)).1 += 1,
            Err(e) => load_errors.push(format!("{}: {e}", path.display())),
        }
    }
    let mut work: Vec<(u32, PathBuf, usize)> = unique
        .into_iter()
        .map(|(crc, (p, n))| (crc, p, n))
        .collect();
    work.sort_by(|a, b| a.1.cmp(&b.1));
    eprintln!(
        "{} images, {} unique; {frames} frames each",
        paths.len(),
        work.len()
    );

    // Panics are reported per image rather than printed.
    std::panic::set_hook(Box::new(|_| {}));
    let queue = Mutex::new(work.into_iter().enumerate().collect::<Vec<_>>());
    let results = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let Some((index, (crc, path, copies))) = queue.lock().unwrap().pop() else {
                        break;
                    };
                    let cart = match Cartridge::load(&path) {
                        Ok(c) => c,
                        Err(_) => continue,
                    };
                    let model = cart.model();
                    let outcome = match catch_unwind(AssertUnwindSafe(|| run_one(cart, frames))) {
                        Ok((status, detail, is_static, silent, frame)) => Outcome {
                            path,
                            crc,
                            copies,
                            model,
                            status,
                            detail,
                            is_static,
                            silent,
                            frame: Some(frame),
                        },
                        Err(payload) => {
                            let msg = payload
                                .downcast_ref::<String>()
                                .cloned()
                                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                                .unwrap_or_default();
                            Outcome {
                                path,
                                crc,
                                copies,
                                model,
                                status: Status::Crash,
                                detail: msg,
                                is_static: false,
                                silent: false,
                                frame: None,
                            }
                        }
                    };
                    let mut results = results.lock().unwrap();
                    results.push((index, outcome));
                    if results.len() % 50 == 0 {
                        eprintln!("  {} done", results.len());
                    }
                }
            });
        }
    });
    let _ = std::panic::take_hook();
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(i, _)| *i);
    let results: Vec<Outcome> = results.into_iter().map(|(_, o)| o).collect();

    write_report(dir, out, frames, &results, &load_errors)
}

fn display_name(dir: &Path, path: &Path) -> String {
    path.strip_prefix(dir).unwrap_or(path).display().to_string()
}

fn write_report(
    dir: &Path,
    out: &Path,
    frames: u64,
    results: &[Outcome],
    load_errors: &[String],
) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;

    // Contact sheets in result order; remember where each image landed.
    let blank = Frame::new(256, 240);
    let mut location = Vec::new();
    for (page, chunk) in results.chunks(SHEET_CELLS).enumerate() {
        let frames: Vec<&Frame> = chunk
            .iter()
            .map(|o| o.frame.as_ref().unwrap_or(&blank))
            .collect();
        let (w, h, pixels) = sheet::tile(&frames);
        let name = format!("sheet_{page:03}.png");
        std::fs::write(out.join(&name), png::encode(w, h, &pixels)).map_err(|e| e.to_string())?;
        for cell in 1..=chunk.len() {
            location.push(format!("{name} #{cell}"));
        }
    }

    let mut counts: BTreeMap<Status, usize> = BTreeMap::new();
    for o in results {
        *counts.entry(o.status).or_default() += 1;
    }
    let flagged = |f: fn(&Outcome) -> bool| results.iter().filter(|o| f(o)).count();

    let mut md = String::new();
    let _ = writeln!(md, "# Compatibility sweep\n");
    let _ = writeln!(
        md,
        "{} unique images from `{}`, {frames} frames each.\n",
        results.len(),
        dir.display()
    );
    let _ = writeln!(md, "| Status | Count |\n|---|---|");
    for (status, n) in &counts {
        let _ = writeln!(md, "| {} | {n} |", status.name());
    }
    let _ = writeln!(
        md,
        "| ok but static (last 10 s unchanged) | {} |",
        flagged(|o| o.status == Status::Ok && o.is_static)
    );
    let _ = writeln!(
        md,
        "| ok but silent | {} |",
        flagged(|o| o.status == Status::Ok && o.silent)
    );
    if !load_errors.is_empty() {
        let _ = writeln!(md, "\nFailed to load:\n");
        for e in load_errors {
            let _ = writeln!(md, "- {e}");
        }
    }

    let _ = writeln!(
        md,
        "\n## Problems\n\n| Status | Image | CRC | Detail | Sheet |\n|---|---|---|---|---|"
    );
    let mut ordered: Vec<(usize, &Outcome)> = results.iter().enumerate().collect();
    ordered.sort_by_key(|(_, o)| o.status);
    for (i, o) in &ordered {
        if o.status != Status::Ok {
            let _ = writeln!(
                md,
                "| {} | {} | {:08x} | {} | {} |",
                o.status.name(),
                display_name(dir, &o.path),
                o.crc,
                o.detail.replace('|', "/"),
                location[*i]
            );
        }
    }
    let _ = writeln!(md, "\n## Flags\n\n| Flags | Image | Sheet |\n|---|---|---|");
    for (i, o) in results.iter().enumerate() {
        if o.status == Status::Ok && (o.is_static || o.silent) {
            let flags = [(o.is_static, "static"), (o.silent, "silent")]
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, n)| *n)
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(
                md,
                "| {flags} | {} | {} |",
                display_name(dir, &o.path),
                location[i]
            );
        }
    }
    std::fs::write(out.join("sweep.md"), md).map_err(|e| e.to_string())?;

    let mut csv = String::from("status,static,silent,model,crc32,copies,sheet,path,detail\n");
    for (i, o) in results.iter().enumerate() {
        let _ = writeln!(
            csv,
            "{},{},{},{},{:08x},{},{},\"{}\",\"{}\"",
            o.status.name(),
            o.is_static,
            o.silent,
            o.model,
            o.crc,
            o.copies,
            location[i],
            display_name(dir, &o.path).replace('"', "'"),
            o.detail.replace('"', "'")
        );
    }
    std::fs::write(out.join("sweep.csv"), csv).map_err(|e| e.to_string())?;

    for (status, n) in &counts {
        println!("{:>8}: {n}", status.name());
    }
    println!("report: {}", out.join("sweep.md").display());
    Ok(())
}
