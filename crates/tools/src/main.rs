//! `posthu-tool`: PostHu-SGX command-line utilities that run the core
//! without a window.
//!
//! ```text
//! posthu-tool info <file>...               what the loader makes of each image
//! posthu-tool scan <dir>                   load every image in a directory
//! posthu-tool run <file> [frames]          run headless, print the frame hash
//! posthu-tool trace <file> [count] [from-frame] [frame:buttons ...]
//!                                          CPU trace with beam position, from
//!                                          a frame, with scripted input
//! posthu-tool shot <file> <frames> <out.png> [frame:buttons ...]
//!                                          screenshot; each input holds buttons
//!                                          (e.g. `120:run`, `300:down+i`) for
//!                                          6 frames from that frame
//! posthu-tool sheet <frames> <out.png> <file>... [frame:buttons ...]
//!                                          contact sheet of many images
//! posthu-tool vdc <file> <frames> [frame:buttons ...]
//!                                          VDC (and VPC) registers
//! posthu-tool dis <file> <addr> [count] [frames]
//!                                          disassemble at a logical address
//! posthu-tool dump <file> <frames> <out-dir> [frame:buttons ...]
//!                                          palette, VRAM tiles/sprites, BG map,
//!                                          sprite table (and CD/ADPCM RAM)
//! posthu-tool wav <file> <frames> <out.wav> [frame:buttons ...]
//!                                          record audio, print levels
//! posthu-tool statecheck <file> <frames>   check a restored state runs identically
//! posthu-tool rewindcheck <file> <frames>  record a rewind buffer, step back through it, report its cost
//! posthu-tool bench <frames> <file>...     emulation speed, and the cost of a
//!                                          state save and load (run-ahead, rewind)
//! posthu-tool sweep <dir> <out-dir> [frames]
//!                                          compatibility report for a collection
//! posthu-tool regress record <dir> <baseline-dir> [frames]
//!                                          record what every image shows and plays
//! posthu-tool regress check <dir> <baseline-dir> <out-dir> [filter ...]
//!                                          rerun and report images that changed
//! ```

mod dump;
mod regress;
mod sheet;
mod sweep;

use posthu_core::colours::Colours;
use posthu_core::cpu::disassemble;
use posthu_core::joypad::buttons;
use posthu_core::png;
use posthu_core::{Cartridge, Model, System};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

/// The System Card for a disc: `POSTHU_BIOS_US` for discs tagged `(USA)`
/// when set, else `POSTHU_BIOS` (as the app's `system_card_us` and
/// `system_card`).
fn system_card_for(disc: &Path) -> Result<PathBuf, String> {
    let name = disc
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_uppercase())
        .unwrap_or_default();
    let us = name.contains("(USA") || name.contains("(U)");
    let card = us
        .then(|| std::env::var_os("POSTHU_BIOS_US"))
        .flatten()
        .or_else(|| std::env::var_os("POSTHU_BIOS"))
        .ok_or("CD images need a System Card: set POSTHU_BIOS (and optionally POSTHU_BIOS_US)")?;
    Ok(PathBuf::from(card))
}

/// Loads a card image, or a CD image (`.cue`/`.chd`) with the System Card
/// from [`system_card_for`].
fn load_system(path: &Path) -> Result<System, String> {
    let system = if posthu_core::disc::is_disc_image(path) {
        System::open_cd(&system_card_for(path)?, path)?
    } else {
        System::new(Cartridge::load(path).map_err(|e| format!("{}: {e}", path.display()))?)
    };
    Ok(configure(system, path))
}

/// Applies options from the environment: `POSTHU_MULTITAP=1` attaches the
/// multitap, `POSTHU_SIX_BUTTON=1` makes the pads 6-button pads (`auto`: for games
/// that support them); CD games
/// get an Arcade Card unless `POSTHU_ARCADE=0`. `POSTHU_COLOURS` picks the
/// colours of images written: `rgb` (the default), `composite`, or a `.pal`
/// file; `POSTHU_JAPANESE_TV=<kelvin>` (such as 8500) shows them as a
/// Japanese TV with that white did.
fn configure(mut system: System, path: &Path) -> System {
    let colours = match std::env::var("POSTHU_COLOURS").as_deref() {
        Err(_) | Ok("rgb") => Colours::rgb(),
        Ok("composite") => Colours::composite(),
        Ok(file) => std::fs::read(file)
            .map_err(|e| e.to_string())
            .and_then(|b| Colours::from_pal(&b))
            .unwrap_or_else(|e| {
                eprintln!("POSTHU_COLOURS: {file}: {e}; using rgb");
                Colours::rgb()
            }),
    };
    let colours = match std::env::var("POSTHU_JAPANESE_TV").map(|v| v.parse::<u32>()) {
        Ok(Ok(kelvin)) if (4000..=25000).contains(&kelvin) => colours.as_japanese_tv(kelvin),
        Ok(_) => {
            eprintln!("POSTHU_JAPANESE_TV: a white in kelvin, 4000-25000; ignored");
            colours
        }
        Err(_) => colours,
    };
    system.set_colours(Arc::new(colours));
    match std::env::var("POSTHU_SIX_BUTTON").as_deref() {
        Ok("1" | "on") => system.set_six_button(true),
        Ok("auto") => system.set_six_button(posthu_core::joypad::six_button_game(
            &path.file_name().unwrap_or_default().to_string_lossy(),
        )),
        _ => {}
    }
    if system.bus().cd.is_some() && std::env::var("POSTHU_ARCADE").map_or(true, |v| v != "0") {
        system.attach_arcade_card();
    }
    if std::env::var("POSTHU_MULTITAP").is_ok_and(|v| v == "1") {
        system.set_multitap(true);
    }
    system
}

const USAGE: &str = "usage:
  posthu-tool info <file>...
  posthu-tool scan <dir>
  posthu-tool run <file> [frames]
  posthu-tool trace <file> [count] [from-frame] [frame:buttons ...]
  posthu-tool shot <file> <frames> <out.png> [frame:buttons ...]
    buttons: i ii select run up down left right (iii-vi with a 6-button pad), joined with +
  posthu-tool sheet <frames> <out.png> <file>... [frame:buttons ...]
  posthu-tool vdc <file> <frames> [frame:buttons ...]
  posthu-tool dis <file> <hex-addr> [count] [frames]
  posthu-tool dump <file> <frames> <out-dir> [frame:buttons ...]
  posthu-tool statecheck <file> <frames>
  posthu-tool rewindcheck <file> <frames>
  posthu-tool bench <frames> <file>...
  posthu-tool sweep <dir> <out-dir> [frames]
  posthu-tool regress record <dir> <baseline-dir> [frames]
  posthu-tool regress check <dir> <baseline-dir> <out-dir> [filter ...]
  posthu-tool wav <file> <frames> <out.wav> [frame:buttons ...]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("--version") => {
            println!("posthu-tool {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("info") if args.len() > 1 => info(&args[1..]),
        Some("scan") if args.len() == 2 => scan(Path::new(&args[1])),
        Some("run") if (2..=3).contains(&args.len()) => {
            match args.get(2).map(|n| n.parse::<u64>()).transpose() {
                Ok(n) => run(Path::new(&args[1]), n.unwrap_or(60)),
                Err(_) => Err(format!("count must be a number, got {:?}", args[2])),
            }
        }
        Some("trace") if args.len() >= 2 => {
            let numbers: Result<Vec<u64>, _> = args[2..]
                .iter()
                .take_while(|a| !a.contains(':'))
                .map(|n| n.parse())
                .collect();
            match numbers {
                Ok(n) => {
                    let inputs = &args[2 + n.len()..];
                    let count = n.first().copied().unwrap_or(100);
                    let skip = n.get(1).copied().unwrap_or(0);
                    trace(Path::new(&args[1]), count, skip, inputs)
                }
                Err(_) => Err(USAGE.to_string()),
            }
        }
        Some("shot") if args.len() >= 4 => match args[2].parse::<u64>() {
            Ok(frames) => shot(Path::new(&args[1]), frames, Path::new(&args[3]), &args[4..]),
            Err(_) => Err(format!("frame count must be a number, got {:?}", args[2])),
        },
        Some("sheet") if args.len() >= 4 => match args[1].parse::<u64>() {
            Ok(frames) => sheet(frames, Path::new(&args[2]), &args[3..]),
            Err(_) => Err(format!("frame count must be a number, got {:?}", args[1])),
        },
        Some("vdc") if args.len() >= 3 => match args[2].parse::<u64>() {
            Ok(frames) => vdc_dump(Path::new(&args[1]), frames, &args[3..]),
            Err(_) => Err(format!("frame count must be a number, got {:?}", args[2])),
        },
        Some("wav") if args.len() >= 4 => match args[2].parse::<u64>() {
            Ok(frames) => wav(Path::new(&args[1]), frames, Path::new(&args[3]), &args[4..]),
            Err(_) => Err(format!("frame count must be a number, got {:?}", args[2])),
        },
        Some("sweep") if (3..=4).contains(&args.len()) => {
            match args.get(3).map(|n| n.parse::<u64>()).transpose() {
                Ok(n) => sweep::sweep(Path::new(&args[1]), Path::new(&args[2]), n.unwrap_or(1800)),
                Err(_) => Err(format!("frame count must be a number, got {:?}", args[3])),
            }
        }
        Some("regress")
            if args.get(1).map(String::as_str) == Some("record")
                && (4..=5).contains(&args.len()) =>
        {
            match args.get(4).map(|n| n.parse::<u64>()).transpose() {
                Ok(n) => regress::record(
                    Path::new(&args[2]),
                    Path::new(&args[3]),
                    n.unwrap_or(regress::DEFAULT_FRAMES),
                ),
                Err(_) => Err(format!("frame count must be a number, got {:?}", args[4])),
            }
        }
        Some("regress") if args.get(1).map(String::as_str) == Some("check") && args.len() >= 5 => {
            regress::check(
                Path::new(&args[2]),
                Path::new(&args[3]),
                Path::new(&args[4]),
                &args[5..],
            )
        }
        Some("dis") if (3..=5).contains(&args.len()) => {
            let addr = u16::from_str_radix(args[2].trim_start_matches('$'), 16);
            let count = args.get(3).map(|n| n.parse::<u64>()).transpose();
            let frames = args.get(4).map(|n| n.parse::<u64>()).transpose();
            match (addr, count, frames) {
                (Ok(a), Ok(c), Ok(f)) => {
                    dis(Path::new(&args[1]), a, c.unwrap_or(32), f.unwrap_or(0))
                }
                _ => Err(USAGE.to_string()),
            }
        }
        Some("statecheck") if args.len() == 3 => match args[2].parse::<u64>() {
            Ok(frames) => state_check(Path::new(&args[1]), frames),
            Err(_) => Err(format!("frame count must be a number, got {:?}", args[2])),
        },
        Some("rewindcheck") if args.len() == 3 => match args[2].parse::<u64>() {
            Ok(frames) => rewind_check(Path::new(&args[1]), frames),
            Err(_) => Err(format!("frame count must be a number, got {:?}", args[2])),
        },
        Some("bench") if args.len() >= 3 => match args[1].parse::<u64>() {
            Ok(frames) if frames > 0 => bench(frames, &args[2..]),
            _ => Err(format!(
                "frame count must be a positive number, got {:?}",
                args[1]
            )),
        },
        Some("dump") if args.len() >= 4 => match args[2].parse::<u64>() {
            Ok(frames) => {
                dump_command(Path::new(&args[1]), frames, Path::new(&args[3]), &args[4..])
            }
            Err(_) => Err(format!("frame count must be a number, got {:?}", args[2])),
        },
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::FAILURE
        }
    }
}

fn describe(cart: &Cartridge) -> String {
    format!(
        "{:<10}  {:<5}  {:>5} KiB  {:>3} banks  crc32 {:08x}{}{}",
        cart.model().to_string(),
        format!("{:?}", cart.region()),
        cart.rom().len() / 1024,
        cart.bank_count(),
        cart.crc32(),
        match cart.hardware() {
            posthu_core::cart::Hardware::None => "",
            posthu_core::cart::Hardware::StreetFighter2 { .. } => "  (Street Fighter II mapper)",
            posthu_core::cart::Hardware::Populous { .. } => "  (Populous card RAM)",
            posthu_core::cart::Hardware::SuperSystemCard { .. } => "  (Super System Card RAM)",
        },
        if cart.had_copier_header() {
            "  (copier header stripped)"
        } else {
            ""
        }
    )
}

fn info(paths: &[String]) -> Result<(), String> {
    let mut failed = false;
    for p in paths {
        match Cartridge::load(Path::new(p)) {
            Ok(cart) => println!("{p}\n  {}", describe(&cart)),
            Err(e) => {
                println!("{p}\n  ERROR: {e}");
                failed = true;
            }
        }
    }
    if failed {
        Err("some images failed to load".into())
    } else {
        Ok(())
    }
}

fn is_card_image(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("pce" | "sgx")
    )
}

fn collect_images(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_images(&path, out)?;
        } else if is_card_image(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn scan(dir: &Path) -> Result<(), String> {
    let mut paths = Vec::new();
    collect_images(dir, &mut paths).map_err(|e| format!("{}: {e}", dir.display()))?;
    paths.sort();

    let (mut pce, mut sgx, mut headers, mut errors) = (0, 0, 0, Vec::new());
    let mut sizes = std::collections::BTreeMap::<usize, usize>::new();
    for path in &paths {
        match Cartridge::load(path) {
            Ok(cart) => {
                match cart.model() {
                    Model::PcEngine => pce += 1,
                    Model::SuperGrafx => sgx += 1,
                }
                headers += usize::from(cart.had_copier_header());
                *sizes.entry(cart.rom().len() / 1024).or_default() += 1;
            }
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }

    println!(
        "{} images: {pce} PC Engine, {sgx} SuperGrafx, {headers} with copier header",
        paths.len()
    );
    println!("ROM sizes (KiB: count):");
    for (kib, n) in &sizes {
        println!("  {kib:>5}: {n}");
    }
    if errors.is_empty() {
        Ok(())
    } else {
        for e in &errors {
            println!("ERROR {e}");
        }
        Err(format!("{} images failed to load", errors.len()))
    }
}

fn run(path: &Path, frames: u64) -> Result<(), String> {
    let mut system = load_system(path)?;
    println!("{}", describe(system.cartridge()));
    for _ in 0..frames {
        system.run_frame();
    }
    let f = system.frame();
    println!(
        "frame {}  {}x{}  hash {:016x}",
        system.frame_count(),
        f.width(),
        f.height(),
        f.hash()
    );
    Ok(())
}

fn trace(path: &Path, count: u64, skip: u64, inputs: &[String]) -> Result<(), String> {
    let inputs = parse_inputs(inputs)?;
    let mut system = load_system(path)?;
    for n in 0..skip {
        system.set_pad(0, held(&inputs, n));
        system.run_frame();
    }
    for _ in 0..count {
        system.set_pad(0, held(&inputs, system.frame_count()));
        let cpu = system.cpu();
        let insn = disassemble(cpu.pc, |a| system.peek_logical(a));
        let bytes: Vec<String> = insn.bytes.iter().map(|b| format!("{b:02X}")).collect();
        let mpr: Vec<String> = cpu.mpr.iter().map(|m| format!("{m:02X}")).collect();
        let (pos, draw_at) = system.line_position();
        println!(
            "{:04X}  {:<20} {:<28} A:{:02X} X:{:02X} Y:{:02X} S:{:02X} P:{:02X} MPR:{} {} L:{:03}@{:04}{}",
            insn.addr,
            bytes.join(" "),
            insn.text,
            cpu.a,
            cpu.x,
            cpu.y,
            cpu.s,
            cpu.p,
            mpr.join(","),
            if cpu.high_speed() { "fast" } else { "slow" },
            system.line(),
            pos,
            if pos < draw_at { " hblank" } else { "" },
        );
        system.step_instruction();
    }
    Ok(())
}

/// Frames each scripted input is held for.
const PRESS_FRAMES: u64 = 6;

fn parse_input(spec: &str) -> Result<(u64, u16), String> {
    let (frame, keys) = spec
        .split_once(':')
        .ok_or_else(|| format!("bad input {spec:?}"))?;
    let frame = frame
        .parse()
        .map_err(|_| format!("bad frame in {spec:?}"))?;
    let mut mask = 0;
    for key in keys.split('+') {
        mask |= match key.to_ascii_lowercase().as_str() {
            "i" => buttons::I,
            "ii" => buttons::II,
            "select" => buttons::SELECT,
            "run" => buttons::RUN,
            "up" => buttons::UP,
            "down" => buttons::DOWN,
            "left" => buttons::LEFT,
            "right" => buttons::RIGHT,
            "iii" => buttons::III,
            "iv" => buttons::IV,
            "v" => buttons::V,
            "vi" => buttons::VI,
            other => return Err(format!("unknown button {other:?}")),
        };
    }
    Ok((frame, mask))
}

fn parse_inputs(specs: &[String]) -> Result<Vec<(u64, u16)>, String> {
    specs.iter().map(|s| parse_input(s)).collect()
}

/// Buttons held at frame `n` by a script of (start frame, buttons) presses.
fn held(inputs: &[(u64, u16)], n: u64) -> u16 {
    inputs
        .iter()
        .filter(|(start, _)| (*start..start + PRESS_FRAMES).contains(&n))
        .fold(0, |m, (_, b)| m | b)
}

fn shot(path: &Path, frames: u64, out: &Path, inputs: &[String]) -> Result<(), String> {
    let inputs = parse_inputs(inputs)?;
    let mut system = load_system(path)?;
    for n in 0..frames {
        system.set_pad(0, held(&inputs, n));
        system.run_frame();
    }
    let f = system.frame();
    std::fs::write(out, png::encode(f.width(), f.height(), f.pixels()))
        .map_err(|e| format!("{}: {e}", out.display()))?;
    println!(
        "{}x{} frame {} -> {}",
        f.width(),
        f.height(),
        system.frame_count(),
        out.display()
    );
    Ok(())
}

/// Contact sheet: each image's last frame, scaled to 256x240, four per row.
fn sheet(frames: u64, out: &Path, args: &[String]) -> Result<(), String> {
    // Arguments of the form frame:buttons are inputs applied to every image.
    let (inputs, paths): (Vec<String>, Vec<String>) =
        args.iter().cloned().partition(|a| parse_input(a).is_ok());
    let inputs = parse_inputs(&inputs)?;
    let mut finals = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        let path = Path::new(p);
        let mut system = load_system(path)?;
        for n in 0..frames {
            system.set_pad(0, held(&inputs, n));
            system.run_frame();
        }
        finals.push(system.frame().clone());
        println!(
            "{:>2}: {}",
            i + 1,
            path.file_name().unwrap_or_default().to_string_lossy()
        );
    }
    let (width, height, pixels) = sheet::tile(&finals.iter().collect::<Vec<_>>());
    std::fs::write(out, png::encode(width, height, &pixels))
        .map_err(|e| format!("{}: {e}", out.display()))
}

fn vdc_dump(path: &Path, frames: u64, inputs: &[String]) -> Result<(), String> {
    let inputs = parse_inputs(inputs)?;
    const NAMES: [&str; 0x14] = [
        "MAWR", "MARR", "VWR", "-", "-", "CR", "RCR", "BXR", "BYR", "MWR", "HSR", "HDR", "VPR",
        "VDW", "VCR", "DCR", "SOUR", "DESR", "LENR", "SATB",
    ];
    let mut system = load_system(path)?;
    for n in 0..frames {
        system.set_pad(0, held(&inputs, n));
        system.run_frame();
    }
    let bus = system.bus();
    let mut vdcs = vec![("VDC1", &bus.vdc)];
    if let Some(sgx) = &bus.sgx {
        vdcs.push(("VDC2", &sgx.vdc2));
    }
    println!(
        "     {}",
        vdcs.iter()
            .map(|(n, _)| format!("{n:>6}"))
            .collect::<String>()
    );
    for (i, name) in NAMES.iter().enumerate() {
        if *name != "-" {
            let values: String = vdcs
                .iter()
                .map(|(_, v)| format!("  {:04X}", v.registers()[i]))
                .collect();
            println!("{i:02X} {name:<5}{values}");
        }
    }
    for (n, vdc) in &vdcs {
        let (start, end) = vdc.display_window();
        println!(
            "{n}: display lines {start}..{end}, width {} px, hblank {} dots",
            vdc.display_width(),
            vdc.hblank_dots(),
        );
    }
    println!("dot clock {:?}", bus.vce.dot_clock());
    if let Some(sgx) = &bus.sgx {
        let r: Vec<String> = (0..6).map(|i| format!("{:02X}", sgx.vpc.read(i))).collect();
        println!(
            "VPC $08-$0D: {}  ST0-2 -> VDC{}",
            r.join(" "),
            1 + u8::from(sgx.vpc.st_to_vdc2())
        );
    }
    Ok(())
}

/// 16-bit stereo PCM WAV file. Its sizes are 32-bit, which limits it to
/// a little over 6 hours of sound.
fn encode_wav(samples: &[f32], rate: u32) -> Result<Vec<u8>, String> {
    let data_len = samples
        .len()
        .checked_mul(2)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n <= u32::MAX - 36)
        .ok_or("too long for a WAV file (about 6 hours at most)")?;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend(b"RIFF");
    out.extend((36 + data_len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(2u16.to_le_bytes()); // stereo
    out.extend(rate.to_le_bytes());
    out.extend((rate * 4).to_le_bytes());
    out.extend(4u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data_len.to_le_bytes());
    for s in samples {
        out.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    Ok(out)
}

fn wav(path: &Path, frames: u64, out: &Path, inputs: &[String]) -> Result<(), String> {
    let inputs = parse_inputs(inputs)?;
    let mut system = load_system(path)?;
    let mut samples = Vec::new();
    for n in 0..frames {
        system.set_pad(0, held(&inputs, n));
        system.run_frame();
        system.drain_audio(&mut samples);
    }
    let rate = posthu_core::psg::SAMPLE_RATE;
    std::fs::write(out, encode_wav(&samples, rate)?)
        .map_err(|e| format!("{}: {e}", out.display()))?;

    // Per-second RMS (dBFS) and overall peak, to see whether sound is present.
    let per_second: Vec<String> = samples
        .chunks(rate as usize * 2)
        .map(|c| {
            let rms = (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt();
            if rms > 0.0 {
                format!("{:.0}", 20.0 * rms.log10())
            } else {
                "-inf".into()
            }
        })
        .collect();
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let clipped = samples.iter().filter(|s| s.abs() >= 0.999).count();
    println!(
        "{:.1} s, {} Hz stereo -> {}\npeak {:.3}, clipped samples {}\nRMS dBFS per second: {}",
        samples.len() as f32 / 2.0 / rate as f32,
        rate,
        out.display(),
        peak,
        clipped,
        per_second.join(" ")
    );
    Ok(())
}

fn dis(path: &Path, mut addr: u16, count: u64, frames: u64) -> Result<(), String> {
    let mut system = load_system(path)?;
    for _ in 0..frames {
        system.run_frame();
    }
    for _ in 0..count {
        let insn = disassemble(addr, |a| system.peek_logical(a));
        let bytes: Vec<String> = insn.bytes.iter().map(|b| format!("{b:02X}")).collect();
        println!("{:04X}  {:<20} {}", insn.addr, bytes.join(" "), insn.text);
        addr = addr.wrapping_add(insn.bytes.len() as u16);
    }
    Ok(())
}

/// Records a state every other frame into a rewind buffer, then steps
/// back through all of it checking each state, and checks that play from
/// the oldest one matches the original run.
fn rewind_check(path: &Path, frames: u64) -> Result<(), String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let hash = |d: &[u8]| {
        let mut h = DefaultHasher::new();
        d.hash(&mut h);
        h.finish()
    };
    let mut system = load_system(path)?;
    let pad = |n: u64| if n % 120 < 6 { buttons::RUN } else { 0 };
    let mut rewind = posthu_core::rewind::Rewind::new(64 << 20);
    let mut recorded = Vec::new(); // (frame, state hash)
    let mut frame_hashes = Vec::new();
    let mut audio = Vec::new();
    let mut push_time = std::time::Duration::ZERO;
    for n in 0..frames {
        if n % 2 == 0 {
            let t = std::time::Instant::now();
            let state = system.save_state();
            recorded.push((n, hash(&state)));
            rewind.push(state);
            push_time += t.elapsed();
        }
        system.set_pad(0, pad(n));
        system.run_frame();
        // Collected every frame, as the app does.
        audio.clear();
        system.drain_audio(&mut audio);
        frame_hashes.push(system.frame().hash());
    }
    let pushes = recorded.len();
    let state_len = system.save_state().len();
    let bytes = rewind.bytes();
    let held = rewind.len() + 1;
    let mut checked = 0;
    let mut oldest = recorded.last().copied();
    let mut it = recorded.iter().rev().skip(1);
    while let Some(state) = rewind.pop() {
        let &(n, h) = it.next().ok_or("more states than recorded")?;
        if hash(state) != h {
            return Err(format!("state for frame {n} differs after stepping back"));
        }
        checked += 1;
        oldest = Some((n, h));
    }
    // Replay from the oldest state reached.
    let (start, _) = oldest.ok_or("nothing recorded")?;
    let mut again = load_system(path)?;
    let mut sys = load_system(path)?;
    for n in 0..start {
        sys.set_pad(0, pad(n));
        sys.run_frame();
        audio.clear();
        sys.drain_audio(&mut audio);
    }
    again
        .load_state(&sys.save_state())
        .map_err(|e| e.to_string())?;
    for n in start..frames {
        again.set_pad(0, pad(n));
        again.run_frame();
        audio.clear();
        again.drain_audio(&mut audio);
        if again.frame().hash() != frame_hashes[n as usize] {
            return Err(format!("replay differs at frame {n}"));
        }
    }
    println!(
        "{held} of {pushes} states held ({:.1} s of play) in {:.1} MB; state {} KB, \
         difference {:.1} KB on average; {:.2} ms per frame recorded; \
         stepped back through {checked} states, all exact",
        held as f64 * 2.0 / FRAME_RATE,
        bytes as f64 / 1e6,
        state_len / 1024,
        (bytes - state_len) as f64 / (held - 1).max(1) as f64 / 1024.0,
        push_time.as_secs_f64() * 1000.0 / pushes as f64,
    );
    Ok(())
}

/// The PC Engine's frame rate: 21.477 MHz master clock / (1365 × 263).
const FRAME_RATE: f64 = 59.826;

/// Times `frames` frames of each image, as the app runs them (audio
/// collected every frame, Run pressed now and then to get past title
/// screens), and a state save and load. Each is the best of three runs
/// from power-on, to steady the numbers; nothing else should be busy.
fn bench(frames: u64, paths: &[String]) -> Result<(), String> {
    use std::time::{Duration, Instant};
    const RUNS: usize = 3;
    let pad = |n: u64| if n % 120 < 6 { buttons::RUN } else { 0 };
    let mut audio = Vec::new();
    let (mut all_frames, mut all_time) = (0u64, Duration::ZERO);
    // A missing or unreadable file is reported before the table starts.
    for path in paths {
        load_system(Path::new(path))?;
    }
    println!(
        "{:>9} {:>8} {:>11}  image",
        "frames/s", "× speed", "state µs"
    );
    for path in paths.iter().map(Path::new) {
        let mut best = Duration::MAX;
        let mut system = None;
        for _ in 0..RUNS {
            let mut s = load_system(path)?;
            let start = Instant::now();
            for n in 0..frames {
                s.set_pad(0, pad(n));
                s.run_frame();
                audio.clear();
                s.drain_audio(&mut audio);
            }
            best = best.min(start.elapsed());
            system = Some(s);
        }
        let mut system = system.expect("RUNS > 0");
        let mut state_time = Duration::MAX;
        for _ in 0..RUNS * 10 {
            let start = Instant::now();
            let state = system.save_state();
            system.load_state(&state).map_err(|e| e.to_string())?;
            state_time = state_time.min(start.elapsed());
        }
        let fps = frames as f64 / best.as_secs_f64();
        println!(
            "{fps:>9.0} {:>7.1}× {:>11.0}  {}",
            fps / FRAME_RATE,
            state_time.as_secs_f64() * 1e6,
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        all_frames += frames;
        all_time += best;
    }
    if paths.len() > 1 {
        let fps = all_frames as f64 / all_time.as_secs_f64();
        println!(
            "{fps:>9.0} {:>7.1}×  {:>10}  all {} images",
            fps / FRAME_RATE,
            "",
            paths.len()
        );
    }
    Ok(())
}

fn state_check(path: &Path, frames: u64) -> Result<(), String> {
    let mut a = load_system(path)?;
    // Press Run now and then so the game gets past its title screen.
    let pad = |n: u64| if n % 120 < 6 { buttons::RUN } else { 0 };
    for n in 0..frames / 2 {
        a.set_pad(0, pad(n));
        a.run_frame();
    }
    let state = a.save_state();
    let mut b = load_system(path)?;
    b.load_state(&state).map_err(|e| e.to_string())?;
    for n in frames / 2..frames {
        a.set_pad(0, pad(n));
        b.set_pad(0, pad(n));
        a.run_frame();
        b.run_frame();
        if a.frame().hash() != b.frame().hash() {
            return Err(format!("frames differ at frame {n}"));
        }
    }
    println!(
        "state of {} bytes; {} frames after loading match",
        state.len(),
        frames - frames / 2
    );
    Ok(())
}

fn dump_command(path: &Path, frames: u64, out: &Path, inputs: &[String]) -> Result<(), String> {
    let inputs = parse_inputs(inputs)?;
    let mut system = load_system(path)?;
    for n in 0..frames {
        system.set_pad(0, held(&inputs, n));
        system.run_frame();
    }
    dump::dump(&system, out)?;
    let f = system.frame();
    std::fs::write(
        out.join("screen.png"),
        png::encode(f.width(), f.height(), f.pixels()),
    )
    .map_err(|e| e.to_string())?;
    println!("wrote {}", out.display());
    Ok(())
}
