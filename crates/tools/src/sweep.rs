//! Compatibility sweep: runs every card and CD image in a directory headless
//! and classifies how far it gets.
//!
//! Each unique image runs for a fixed number of frames with Run and button
//! I pressed periodically to get past title screens. Cards are told apart
//! by CRC-32; discs (`.cue`/`.chd`) by their track layout and first data
//! sectors, so the same disc in both formats runs once. Discs run with the
//! System Card from `POSTHU_BIOS` (`POSTHU_BIOS_US` for discs tagged USA)
//! and an Arcade Card. Results:
//!
//! - **crash**: the emulator panicked.
//! - **runaway**: the CPU spent many frames executing from the I/O page,
//!   unmapped memory or blank ($FF-filled) ROM, so the game went off the rails.
//! - **no boot** (discs): the game loaded under 128 KiB from the disc in
//!   the whole run: the System Card refused it, or the game stopped at its
//!   own "wrong System Card" / "needs an Arcade Card" screen.
//! - **blank**: no frame ever showed more than one colour.
//! - **ok**: none of the above. Flags add detail: `static` (the picture did
//!   not change during the last 10 seconds) and `silent` (no audio at all).
//!
//! The report goes to `<out>/sweep.md` and `<out>/sweep.csv`, with contact
//! sheets of every image's last frame in `<out>/sheet_NNN.png`.

use crate::sheet;
use posthu_core::disc::{Disc, TrackKind};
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
/// Data sectors (128 KiB) a disc must deliver over the run to count as
/// booted. A System Card that rejects the disc reads under 10; the
/// "wrong System Card" and "needs an Arcade Card" screens games show
/// themselves read under 50; every game that ran in testing read over 200.
const BOOT_SECTORS: u64 = 64;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Status {
    Crash,
    Runaway,
    NoBoot,
    Blank,
    Ok,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Status::Crash => "crash",
            Status::Runaway => "runaway",
            Status::NoBoot => "no boot",
            Status::Blank => "blank",
            Status::Ok => "ok",
        }
    }
}

struct Outcome {
    path: PathBuf,
    /// CRC-32 of a card, or the disc key ([`disc_key`]).
    crc: u32,
    copies: usize,
    model: Model,
    disc: bool,
    status: Status,
    detail: String,
    is_static: bool,
    silent: bool,
    frame: Option<Frame>,
}

/// Run and I presses on alternating beats, held for 6 frames each.
pub(crate) fn scripted_buttons(frame: u64) -> u16 {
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
    let cd_ram = system.bus().cd.is_some() && matches!(bank, 0x80..=0x87);
    let unmapped = matches!(bank, 0x80..=0xF7 | 0xFC..=0xFF) && !cd_ram;
    let pc = cpu.pc;
    let blank_rom = system.peek_logical(pc) == 0xFF
        && system.peek_logical(pc.wrapping_add(1)) == 0xFF
        && system.peek_logical(pc.wrapping_add(2)) == 0xFF;
    unmapped || blank_rom
}

fn run_one(mut system: System, frames: u64) -> (Status, String, bool, bool, Frame) {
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

    let sectors = system.bus().cd.as_ref().map(|cd| cd.sectors_read());
    let (status, detail) = if runaway >= RUNAWAY_FRAMES {
        let (n, pc, phys) = first_runaway.unwrap_or_default();
        (
            Status::Runaway,
            format!("from frame {n}: PC ${pc:04X} (physical ${phys:06X})"),
        )
    } else if let Some(n) = sectors.filter(|&n| n < BOOT_SECTORS) {
        (Status::NoBoot, format!("{n} sectors read"))
    } else if colourful == 0 {
        (Status::Blank, String::new())
    } else {
        (Status::Ok, String::new())
    };
    // Discs: how much the game loaded, a hint for odd results.
    let detail = match sectors {
        Some(n) if detail.is_empty() => format!("{n} sectors read"),
        _ => detail,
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
        ) || posthu_core::disc::is_disc_image(&path)
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Identifies a disc whatever its format: a CRC-32 of the track layout and
/// the first 16 sectors of the first data track.
fn disc_key(path: &Path) -> Result<u32, String> {
    let mut disc = Disc::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut data = Vec::new();
    data.extend(disc.leadout().to_le_bytes());
    for t in disc.tracks() {
        data.push(t.number);
        data.push(u8::from(t.kind == TrackKind::Data));
        data.extend(t.start.to_le_bytes());
        data.extend(t.end.to_le_bytes());
    }
    let first_data = disc
        .tracks()
        .iter()
        .find(|t| t.kind == TrackKind::Data)
        .map(|t| t.start);
    if let Some(start) = first_data {
        let mut sector = [0u8; posthu_core::disc::DATA_SECTOR];
        for lba in start..start + 16 {
            disc.read_data(lba, &mut sector)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            data.extend_from_slice(&sector);
        }
    }
    Ok(posthu_core::cart::crc32(&data))
}

/// What one image is, for deduplication and loading.
fn image_key(path: &Path) -> Result<(u32, bool), String> {
    if posthu_core::disc::is_disc_image(path) {
        Ok((disc_key(path)?, true))
    } else {
        let cart = Cartridge::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok((cart.crc32(), false))
    }
}

/// The machine for an image: cards as they are, discs through the tools'
/// usual loader (System Card by region, Arcade Card).
pub(crate) fn load(path: &Path, disc: bool) -> Result<System, String> {
    if disc {
        crate::load_system(path)
    } else {
        let cart = Cartridge::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(System::new(cart))
    }
}

/// One unique image of a collection.
pub(crate) struct Image {
    /// CRC-32 of a card, or the disc key ([`disc_key`]).
    pub key: u32,
    pub disc: bool,
    pub path: PathBuf,
    /// How many files in the collection are this image.
    pub copies: usize,
}

/// Finds every card and disc image under `dir`, one per unique image
/// (sorted by path), and the images that failed to load.
pub(crate) fn unique_images(dir: &Path) -> Result<(Vec<Image>, Vec<String>), String> {
    let mut paths = Vec::new();
    collect(dir, &mut paths).map_err(|e| format!("{}: {e}", dir.display()))?;
    paths.sort();

    // Deduplicate, keeping the first path (sorted) of each image. A disc
    // in both formats prefers the .chd, which is one file.
    let mut unique: BTreeMap<(bool, u32), (PathBuf, usize)> = BTreeMap::new();
    let mut load_errors = Vec::new();
    for path in &paths {
        match image_key(path) {
            Ok((key, disc)) => {
                let entry = unique.entry((disc, key)).or_insert((path.clone(), 0));
                entry.1 += 1;
                let is_chd =
                    |p: &Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("chd"));
                if is_chd(path) && !is_chd(&entry.0) {
                    entry.0 = path.clone();
                }
            }
            Err(e) => load_errors.push(e),
        }
    }
    let mut images: Vec<Image> = unique
        .into_iter()
        .map(|((disc, key), (path, copies))| Image {
            key,
            disc,
            path,
            copies,
        })
        .collect();
    images.sort_by(|a, b| a.path.cmp(&b.path));
    let discs = images.iter().filter(|i| i.disc).count();
    eprintln!(
        "{} images, {} unique ({} cards, {discs} discs)",
        paths.len(),
        images.len(),
        images.len() - discs
    );
    Ok((images, load_errors))
}

/// The message of a caught panic.
pub(crate) fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

/// Runs `job` on every image across all cores, returning the results in
/// the images' order. Loading errors are collected; panics inside `job`
/// are caught and passed to it as `Err` with the panic message, without
/// being printed.
pub(crate) fn run_all<T: Send>(
    images: Vec<Image>,
    job: impl Fn(&Image, Result<System, String>) -> T + Sync,
) -> Vec<(Image, T)> {
    std::panic::set_hook(Box::new(|_| {}));
    let total = images.len();
    let queue = Mutex::new(images.into_iter().enumerate().collect::<Vec<_>>());
    let results = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let Some((index, image)) = queue.lock().unwrap().pop() else {
                        break;
                    };
                    let system = load(&image.path, image.disc);
                    let result = job(&image, system);
                    let mut results = results.lock().unwrap();
                    results.push((index, image, result));
                    if results.len() % 50 == 0 {
                        eprintln!("  {} of {total} done", results.len());
                    }
                }
            });
        }
    });
    let _ = std::panic::take_hook();
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(i, ..)| *i);
    results
        .into_iter()
        .map(|(_, image, r)| (image, r))
        .collect()
}

pub fn sweep(dir: &Path, out: &Path, frames: u64) -> Result<(), String> {
    let (images, mut load_errors) = unique_images(dir)?;
    eprintln!("{frames} frames each");
    let results = run_all(images, |_, system| {
        system.map(|system| {
            let model = system.model();
            let run = catch_unwind(AssertUnwindSafe(|| run_one(system, frames)))
                .map_err(|p| panic_message(&*p));
            (model, run)
        })
    });
    let mut outcomes = Vec::new();
    for (image, result) in results {
        let Image {
            key: crc,
            disc,
            path,
            copies,
        } = image;
        let (model, run) = match result {
            Ok(r) => r,
            Err(e) => {
                load_errors.push(e);
                continue;
            }
        };
        outcomes.push(match run {
            Ok((status, detail, is_static, silent, frame)) => Outcome {
                path,
                crc,
                copies,
                model,
                disc,
                status,
                detail,
                is_static,
                silent,
                frame: Some(frame),
            },
            Err(msg) => Outcome {
                path,
                crc,
                copies,
                model,
                disc,
                status: Status::Crash,
                detail: msg,
                is_static: false,
                silent: false,
                frame: None,
            },
        });
    }
    write_report(dir, out, frames, &outcomes, &load_errors)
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
    let discs = results.iter().filter(|o| o.disc).count();
    let _ = writeln!(
        md,
        "{} unique images ({} cards, {discs} discs) from `{}`, {frames} frames each.\n",
        results.len(),
        results.len() - discs,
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

    let mut csv = String::from("status,static,silent,model,media,crc32,copies,sheet,path,detail\n");
    for (i, o) in results.iter().enumerate() {
        let _ = writeln!(
            csv,
            "{},{},{},{},{},{:08x},{},{},\"{}\",\"{}\"",
            o.status.name(),
            o.is_static,
            o.silent,
            o.model,
            if o.disc { "cd" } else { "card" },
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
