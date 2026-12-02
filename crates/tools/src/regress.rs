//! Regression check: records what every image in a collection shows and
//! plays, then reports which images differ after a change.
//!
//! `record` runs each unique image (as the sweep does, with the same
//! scripted Run and I presses) and, every [`INTERVAL`] frames, keeps a hash
//! of the picture, a hash of the audio since the last checkpoint, and the
//! picture itself (run-length coded). `check` runs the images again and
//! compares: for each image that differs it reports the first checkpoint
//! where the picture or the audio changed, and draws the old picture, the
//! new one and the changed pixels side by side on contact sheets.
//!
//! The baseline holds pictures of the games, so keep it out of git (the
//! `reports/` directory is ignored).
//!
//! Baseline layout:
//!
//! - `baseline.tsv`: `frames` and `interval` lines, then one line per
//!   checkpoint: media, image key, frame number, picture hash, audio hash,
//!   path; or media, key, `crash`, message, path for an image that panicked.
//! - `frames/<media>-<key>.bin`: the checkpoint pictures in order, each as
//!   width, height and run count (u32 little-endian), then runs of
//!   (count, pixel); the whole file zlib-compressed.

use crate::sheet;
use crate::sweep::{Image, panic_message, run_all, scripted_buttons, unique_images};
use posthu_core::{Frame, System, png};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

/// Frames between checkpoints (10 seconds).
pub const INTERVAL: u64 = 600;
/// Default run length (one minute).
pub const DEFAULT_FRAMES: u64 = 3600;
/// Changed images per contact sheet (old, new and difference on each row).
const ROWS_PER_SHEET: usize = 6;

struct Checkpoint {
    frame: u64,
    video: u64,
    audio: u64,
    picture: Frame,
}

/// What one run of an image produced.
enum Run {
    Checkpoints(Vec<Checkpoint>),
    Crash(String),
}

/// 64-bit FNV-1a over bytes, continuing from `h`.
fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

fn run_image(mut system: System, frames: u64) -> Vec<Checkpoint> {
    let mut checkpoints = Vec::new();
    let mut audio = Vec::new();
    let mut audio_hash = FNV_START;
    for n in 0..frames {
        system.set_pad(0, scripted_buttons(n));
        system.run_frame();
        audio.clear();
        system.drain_audio(&mut audio);
        for s in &audio {
            audio_hash = fnv(audio_hash, &s.to_le_bytes());
        }
        if (n + 1) % INTERVAL == 0 || n + 1 == frames {
            let picture = system.frame().clone();
            checkpoints.push(Checkpoint {
                frame: n + 1,
                video: picture.hash(),
                audio: audio_hash,
                picture,
            });
            audio_hash = FNV_START;
        }
    }
    checkpoints
}

fn run_images(images: Vec<Image>, frames: u64) -> (Vec<(Image, Run)>, Vec<String>) {
    let mut errors = Vec::new();
    let mut runs = Vec::new();
    let results = run_all(images, |_, system| {
        system.map(
            |system| match catch_unwind(AssertUnwindSafe(|| run_image(system, frames))) {
                Ok(c) => Run::Checkpoints(c),
                Err(p) => Run::Crash(panic_message(&*p)),
            },
        )
    });
    for (image, result) in results {
        match result {
            Ok(run) => runs.push((image, run)),
            Err(e) => errors.push(e),
        }
    }
    (runs, errors)
}

fn media(image: &Image) -> &'static str {
    if image.disc { "cd" } else { "card" }
}

fn id(image: &Image) -> String {
    format!("{}-{:08x}", media(image), image.key)
}

fn name(dir: &Path, path: &Path) -> String {
    path.strip_prefix(dir).unwrap_or(path).display().to_string()
}

// --- picture storage --------------------------------------------------------

fn encode_pictures(pictures: &[&Frame]) -> Vec<u8> {
    let mut out = Vec::new();
    for f in pictures {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for &p in f.pixels() {
            match runs.last_mut() {
                Some((count, pixel)) if *pixel == p => *count += 1,
                _ => runs.push((1, p)),
            }
        }
        for v in [f.width() as u32, f.height() as u32, runs.len() as u32] {
            out.extend(v.to_le_bytes());
        }
        for (count, pixel) in runs {
            out.extend(count.to_le_bytes());
            out.extend(pixel.to_le_bytes());
        }
    }
    out
}

fn compress(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(data)
        .and_then(|()| z.finish())
        .expect("compressing in memory")
}

fn decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

fn decode_pictures(data: &[u8]) -> Result<Vec<Frame>, String> {
    let mut words = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c));
    let mut next = || words.next().ok_or("truncated picture file");
    let mut pictures = Vec::new();
    while let Ok(width) = next() {
        let (height, runs) = (next()?, next()?);
        let mut frame = Frame::new(width as usize, height as usize);
        let mut at = 0;
        for _ in 0..runs {
            let (count, pixel) = (next()? as usize, next()?);
            let end = (at + count).min(frame.pixels().len());
            frame.pixels_mut()[at..end].fill(pixel);
            at = end;
        }
        pictures.push(frame);
    }
    Ok(pictures)
}

// --- record -----------------------------------------------------------------

pub fn record(dir: &Path, baseline: &Path, frames: u64) -> Result<(), String> {
    let (images, mut errors) = unique_images(dir)?;
    eprintln!("{frames} frames each, a checkpoint every {INTERVAL}");
    let (runs, load_errors) = run_images(images, frames);
    errors.extend(load_errors);

    let pictures_dir = baseline.join("frames");
    let _ = std::fs::remove_dir_all(&pictures_dir);
    std::fs::create_dir_all(&pictures_dir).map_err(|e| format!("{}: {e}", baseline.display()))?;
    let mut tsv =
        format!("# posthu-tool regress baseline\nframes\t{frames}\ninterval\t{INTERVAL}\n");
    let mut crashes = 0;
    for (image, run) in &runs {
        let path = name(dir, &image.path);
        match run {
            Run::Checkpoints(checkpoints) => {
                for c in checkpoints {
                    let _ = writeln!(
                        tsv,
                        "{}\t{:08x}\t{}\t{:016x}\t{:016x}\t{path}",
                        media(image),
                        image.key,
                        c.frame,
                        c.video,
                        c.audio
                    );
                }
                let pictures: Vec<&Frame> = checkpoints.iter().map(|c| &c.picture).collect();
                let file = pictures_dir.join(format!("{}.bin", id(image)));
                std::fs::write(&file, compress(&encode_pictures(&pictures)))
                    .map_err(|e| format!("{}: {e}", file.display()))?;
            }
            Run::Crash(msg) => {
                crashes += 1;
                let msg = msg.replace(['\t', '\n'], " ");
                let _ = writeln!(
                    tsv,
                    "{}\t{:08x}\tcrash\t{msg}\t{path}",
                    media(image),
                    image.key
                );
            }
        }
    }
    let file = baseline.join("baseline.tsv");
    std::fs::write(&file, tsv).map_err(|e| format!("{}: {e}", file.display()))?;
    for e in &errors {
        eprintln!("failed to load: {e}");
    }
    println!(
        "recorded {} images ({crashes} crashed) in {}",
        runs.len(),
        baseline.display()
    );
    Ok(())
}

// --- check ------------------------------------------------------------------

/// One image's entry in a baseline.
#[derive(Default)]
struct Recorded {
    path: String,
    /// (frame, picture hash, audio hash) per checkpoint.
    checkpoints: Vec<(u64, u64, u64)>,
    crash: Option<String>,
}

struct Baseline {
    frames: u64,
    images: BTreeMap<String, Recorded>,
}

fn parse_hex(s: &str) -> Result<u64, String> {
    u64::from_str_radix(s, 16).map_err(|e| format!("bad hash {s:?}: {e}"))
}

fn load_baseline(baseline: &Path) -> Result<Baseline, String> {
    let file = baseline.join("baseline.tsv");
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut frames = None;
    let mut images: BTreeMap<String, Recorded> = BTreeMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["frames", n] => frames = n.parse().ok(),
            ["interval", _] => {}
            [media, key, "crash", msg, path] => {
                let r = images.entry(format!("{media}-{key}")).or_default();
                r.path = path.to_string();
                r.crash = Some(msg.to_string());
            }
            [media, key, frame, video, audio, path] => {
                let r = images.entry(format!("{media}-{key}")).or_default();
                r.path = path.to_string();
                r.checkpoints.push((
                    frame.parse().map_err(|_| format!("bad line: {line}"))?,
                    parse_hex(video)?,
                    parse_hex(audio)?,
                ));
            }
            _ => return Err(format!("{}: bad line: {line}", file.display())),
        }
    }
    Ok(Baseline {
        frames: frames.ok_or_else(|| format!("{}: no frames line", file.display()))?,
        images,
    })
}

/// How an image differs from its baseline.
struct Change {
    path: String,
    what: String,
    /// Old picture, new picture and changed pixels, if the picture changed.
    pictures: Option<[Frame; 3]>,
    changed_pixels: usize,
}

/// The new picture dimmed, with changed pixels in red (all red if the
/// dimensions differ).
fn difference(old: &Frame, new: &Frame) -> (Frame, usize) {
    let mut diff = Frame::new(new.width(), new.height());
    if (old.width(), old.height()) != (new.width(), new.height()) {
        diff.pixels_mut().fill(0xFF_0000);
        return (diff, new.pixels().len());
    }
    let mut changed = 0;
    for ((d, &o), &n) in diff
        .pixels_mut()
        .iter_mut()
        .zip(old.pixels())
        .zip(new.pixels())
    {
        *d = if o == n {
            (n >> 2) & 0x3F_3F3F
        } else {
            changed += 1;
            0xFF_0000
        };
    }
    (diff, changed)
}

fn compare(
    baseline_dir: &Path,
    recorded: &Recorded,
    image: &Image,
    run: &Run,
    path: String,
) -> Result<Option<Change>, String> {
    let checkpoints = match (run, &recorded.crash) {
        (Run::Crash(new), Some(old)) if new == old => return Ok(None),
        (Run::Crash(new), _) => {
            return Ok(Some(Change {
                path,
                what: format!("crashes now: {new}"),
                pictures: None,
                changed_pixels: 0,
            }));
        }
        (Run::Checkpoints(_), Some(old)) => {
            return Ok(Some(Change {
                path,
                what: format!("no longer crashes (was: {old})"),
                pictures: None,
                changed_pixels: 0,
            }));
        }
        (Run::Checkpoints(c), None) => c,
    };
    let video = checkpoints
        .iter()
        .zip(&recorded.checkpoints)
        .position(|(new, &(_, v, _))| new.video != v);
    let audio = checkpoints
        .iter()
        .zip(&recorded.checkpoints)
        .position(|(new, &(_, _, a))| new.audio != a);
    let seconds = |i: usize| checkpoints[i].frame / 60;
    if video.is_none() && audio.is_none() {
        return Ok(None);
    }
    let mut what = Vec::new();
    let (pictures, changed_pixels) = match video {
        Some(i) => {
            let file = baseline_dir
                .join("frames")
                .join(format!("{}.bin", id(image)));
            let data = std::fs::read(&file)
                .map_err(|e| e.to_string())
                .and_then(|d| decompress(&d))
                .map_err(|e| format!("{}: {e}", file.display()))?;
            let old = decode_pictures(&data)?
                .into_iter()
                .nth(i)
                .ok_or_else(|| format!("{}: checkpoint {i} missing", file.display()))?;
            let new = checkpoints[i].picture.clone();
            let (diff, changed) = difference(&old, &new);
            what.push(format!("picture from {} s ({changed} pixels)", seconds(i)));
            (Some([old, new, diff]), changed)
        }
        None => (None, 0),
    };
    if let Some(i) = audio {
        what.push(format!("audio from {} s", seconds(i)));
    }
    Ok(Some(Change {
        path,
        what: what.join("; "),
        pictures,
        changed_pixels,
    }))
}

/// Runs the images in `dir` again and reports differences from `baseline`
/// in `out`. With `filters`, only images whose path contains one of them
/// are run. Fails if anything changed.
pub fn check(
    dir: &Path,
    baseline_dir: &Path,
    out: &Path,
    filters: &[String],
) -> Result<(), String> {
    let baseline = load_baseline(baseline_dir)?;
    let (images, mut errors) = unique_images(dir)?;
    let lower: Vec<String> = filters.iter().map(|f| f.to_lowercase()).collect();
    let wanted = |path: &Path| {
        let p = path.to_string_lossy().to_lowercase();
        lower.is_empty() || lower.iter().any(|f| p.contains(f))
    };
    let images: Vec<Image> = images.into_iter().filter(|i| wanted(&i.path)).collect();
    eprintln!(
        "checking {} images, {} frames each",
        images.len(),
        baseline.frames
    );
    let (runs, load_errors) = run_images(images, baseline.frames);
    errors.extend(load_errors);

    let mut changes = Vec::new();
    let mut added = Vec::new();
    let mut seen = BTreeSet::new();
    for (image, run) in &runs {
        let path = name(dir, &image.path);
        seen.insert(id(image));
        match baseline.images.get(&id(image)) {
            None => added.push(path),
            Some(recorded) => {
                if let Some(change) = compare(baseline_dir, recorded, image, run, path)? {
                    changes.push(change);
                }
            }
        }
    }
    let missing: Vec<&str> = baseline
        .images
        .iter()
        .filter(|(k, r)| !seen.contains(*k) && (filters.is_empty() || wanted(Path::new(&r.path))))
        .map(|(_, r)| r.path.as_str())
        .collect();

    // Biggest picture changes first, then by path.
    changes.sort_by(|a, b| {
        b.changed_pixels
            .cmp(&a.changed_pixels)
            .then_with(|| a.path.cmp(&b.path))
    });
    write_check_report(out, runs.len(), &changes, &added, &missing, &errors)?;
    if changes.is_empty() && added.is_empty() && missing.is_empty() {
        println!("{} images: no changes", runs.len());
        Ok(())
    } else {
        Err(format!(
            "{} of {} images changed, {} new, {} missing; report: {}",
            changes.len(),
            runs.len(),
            added.len(),
            missing.len(),
            out.join("regress.md").display()
        ))
    }
}

fn write_check_report(
    out: &Path,
    checked: usize,
    changes: &[Change],
    added: &[String],
    missing: &[&str],
    errors: &[String],
) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    // Contact sheets: one row per image whose picture changed.
    let with_pictures: Vec<&Change> = changes.iter().filter(|c| c.pictures.is_some()).collect();
    let mut location = BTreeMap::new();
    for (page, chunk) in with_pictures.chunks(ROWS_PER_SHEET).enumerate() {
        let frames: Vec<&Frame> = chunk
            .iter()
            .flat_map(|c| c.pictures.as_ref().unwrap().iter())
            .collect();
        let (w, h, pixels) = sheet::tile_columns(&frames, 3);
        let file = format!("changes_{page:03}.png");
        std::fs::write(out.join(&file), png::encode(w, h, &pixels)).map_err(|e| e.to_string())?;
        for (row, c) in chunk.iter().enumerate() {
            location.insert(c.path.clone(), format!("{file} row {}", row + 1));
        }
    }

    let mut md = String::from("# Regression check\n\n");
    let _ = writeln!(
        md,
        "{checked} images checked: {} changed, {} new, {} missing.\n",
        changes.len(),
        added.len(),
        missing.len()
    );
    if !changes.is_empty() {
        let _ = writeln!(
            md,
            "Sheets show the old picture, the new one, and the changed pixels in red.\n"
        );
        let _ = writeln!(md, "| Image | Change | Sheet |\n|---|---|---|");
        for c in changes {
            let _ = writeln!(
                md,
                "| {} | {} | {} |",
                c.path.replace('|', "/"),
                c.what.replace('|', "/"),
                location.get(&c.path).map_or("", String::as_str)
            );
        }
    }
    for (title, list) in [
        (
            "New images",
            added.iter().map(String::as_str).collect::<Vec<_>>(),
        ),
        ("Missing images", missing.to_vec()),
    ] {
        if !list.is_empty() {
            let _ = writeln!(md, "\n## {title}\n");
            for p in list {
                let _ = writeln!(md, "- {p}");
            }
        }
    }
    if !errors.is_empty() {
        let _ = writeln!(md, "\n## Failed to load\n");
        for e in errors {
            let _ = writeln!(md, "- {e}");
        }
    }
    std::fs::write(out.join("regress.md"), md).map_err(|e| e.to_string())?;

    for c in changes.iter().take(40) {
        println!("  {}: {}", c.path, c.what);
    }
    if changes.len() > 40 {
        println!("  ... and {} more", changes.len() - 40);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_round_trip() {
        let mut a = Frame::new(4, 2);
        a.pixels_mut().copy_from_slice(&[1, 1, 1, 2, 3, 3, 0, 0]);
        let b = Frame::new(3, 1);
        let stored = compress(&encode_pictures(&[&a, &b]));
        let back = decode_pictures(&decompress(&stored).unwrap()).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].pixels(), a.pixels());
        assert_eq!((back[1].width(), back[1].height()), (3, 1));
    }

    #[test]
    fn difference_marks_changed_pixels() {
        let mut a = Frame::new(2, 1);
        a.pixels_mut().copy_from_slice(&[0xFF_FFFF, 0x10_2030]);
        let mut b = a.clone();
        b.pixels_mut()[1] = 0;
        let (diff, changed) = difference(&a, &b);
        assert_eq!(changed, 1);
        assert_eq!(diff.pixels(), &[0x3F_3F3F, 0xFF_0000]);
    }
}
