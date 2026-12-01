//! `sgxtool`: command-line utilities that run the core without a window.
//!
//!   sgxtool info <file>...         show what the loader makes of each image
//!   sgxtool scan <dir>             load every image under a directory, summarise
//!   sgxtool run <file> [frames]    run headless, print the final frame hash
//!   sgxtool trace <file> [count]   print each CPU instruction as it executes

use sgx_core::cpu::disassemble;
use sgx_core::{Cartridge, Model, System};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage:
  sgxtool info <file>...
  sgxtool scan <dir>
  sgxtool run <file> [frames]
  sgxtool trace <file> [count]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("info") if args.len() > 1 => info(&args[1..]),
        Some("scan") if args.len() == 2 => scan(Path::new(&args[1])),
        Some(cmd @ ("run" | "trace")) if (2..=3).contains(&args.len()) => {
            match args.get(2).map(|n| n.parse::<u64>()).transpose() {
                Ok(n) if cmd == "run" => run(Path::new(&args[1]), n.unwrap_or(60)),
                Ok(n) => trace(Path::new(&args[1]), n.unwrap_or(100)),
                Err(_) => Err(format!("count must be a number, got {:?}", args[2])),
            }
        }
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
        "{:<10}  {:>5} KiB  {:>3} banks  crc32 {:08x}{}",
        cart.model().to_string(),
        cart.rom().len() / 1024,
        cart.bank_count(),
        cart.crc32(),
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
    let cart = Cartridge::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("{}", describe(&cart));
    let mut system = System::new(cart);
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

fn trace(path: &Path, count: u64) -> Result<(), String> {
    let cart = Cartridge::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut system = System::new(cart);
    for _ in 0..count {
        let cpu = system.cpu();
        let insn = disassemble(cpu.pc, |a| system.peek_logical(a));
        let bytes: Vec<String> = insn.bytes.iter().map(|b| format!("{b:02X}")).collect();
        let mpr: Vec<String> = cpu.mpr.iter().map(|m| format!("{m:02X}")).collect();
        println!(
            "{:04X}  {:<20} {:<28} A:{:02X} X:{:02X} Y:{:02X} S:{:02X} P:{:02X} MPR:{} {}",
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
        );
        system.step_instruction();
    }
    Ok(())
}
