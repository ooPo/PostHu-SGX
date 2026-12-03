//! CHD (MAME "Compressed Hunks of Data") CD images, through the `chd` crate.
//!
//! A CD CHD stores each frame as 2448 bytes (the 2352-byte sector followed
//! by 96 bytes of subcode), several frames to a compressed hunk. The track
//! list is metadata (`CHT2`, or the older `CHTR`) such as
//!
//! ```text
//! TRACK:2 TYPE:MODE1_RAW SUBTYPE:NONE FRAMES:6872 PREGAP:225 PGTYPE:VMODE1_RAW ...
//! ```
//!
//! `FRAMES` counts the frames stored for the track. A `PGTYPE` starting with
//! `V` means its pregap is among them; otherwise the pregap is not stored
//! and plays as silence. Each track's frames start on a multiple of four
//! within the file. Audio samples are stored big-endian.

use crate::disc::{DiscError, RAW_SECTOR, TrackKind};
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::Path;

/// Where a CHD is read from: a file, or memory (tests and fuzzing).
pub(crate) trait ChdSource: Read + Seek {}
impl<T: Read + Seek> ChdSource for T {}

/// Tracks start on a multiple of this many frames inside the file.
const TRACK_PADDING: u32 = 4;

/// The most a CD image can hold: 99 minutes of 2448-byte frames. A header
/// claiming more is damaged, and would have the `chd` crate try to
/// allocate it.
const MAX_LOGICAL_BYTES: u64 = 99 * 60 * 75 * 2448;
/// Hunks are a few frames each (8 in images chdman makes).
const MAX_HUNK_BYTES: u32 = 1 << 20;

/// Runs `f`, turning a panic in the `chd` crate into an error: a damaged
/// file can make it divide by zero reading an old header, or index out of
/// bounds decoding (found by fuzzing).
fn shielded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err("damaged CHD data".to_string()))
}

pub(crate) struct ChdTrack {
    pub number: u8,
    pub kind: TrackKind,
    /// Frames stored in the file for this track.
    pub frames: u32,
    /// Pregap length, and whether those frames are stored in the file.
    pub pregap: u32,
    pub pregap_stored: bool,
    /// The track's first frame within the file.
    pub first_frame: u32,
}

pub(crate) struct ChdReader {
    chd: chd::Chd<Box<dyn ChdSource>>,
    hunk: Vec<u8>,
    compressed: Vec<u8>,
    cached_hunk: Option<u32>,
    frames_per_hunk: u32,
    unit_bytes: usize,
}

fn tag(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

/// Parses one `KEY:value KEY:value ...` track entry.
fn parse_track(text: &str) -> Option<ChdTrack> {
    let field = |key: &str| {
        text.split_whitespace()
            .find_map(|w| w.strip_prefix(key).and_then(|v| v.strip_prefix(':')))
            .map(|v| v.trim_end_matches('\0'))
    };
    let number = field("TRACK")?.parse().ok()?;
    let kind = match field("TYPE")? {
        "AUDIO" => TrackKind::Audio,
        _ => TrackKind::Data,
    };
    let frames = field("FRAMES")?.parse().ok()?;
    let pregap = field("PREGAP").and_then(|v| v.parse().ok()).unwrap_or(0);
    let pregap_stored = field("PGTYPE").is_some_and(|v| v.starts_with('V'));
    Some(ChdTrack {
        number,
        kind,
        frames,
        pregap,
        pregap_stored,
        first_frame: 0,
    })
}

fn err(path: &Path, e: impl std::fmt::Display) -> DiscError {
    DiscError::Io(path.to_path_buf(), std::io::Error::other(e.to_string()))
}

impl ChdReader {
    pub fn open(path: &Path) -> Result<(Self, Vec<ChdTrack>), DiscError> {
        let file = File::open(path).map_err(|e| DiscError::Io(path.to_path_buf(), e))?;
        Self::from_source(Box::new(BufReader::new(file)), path)
    }

    /// A CHD held in memory; `name` appears in errors.
    pub fn from_bytes(bytes: Vec<u8>, name: &Path) -> Result<(Self, Vec<ChdTrack>), DiscError> {
        Self::from_source(Box::new(Cursor::new(bytes)), name)
    }

    fn from_source(
        mut source: Box<dyn ChdSource>,
        path: &Path,
    ) -> Result<(Self, Vec<ChdTrack>), DiscError> {
        // Check the sizes the header claims before the crate allocates
        // anything for them.
        let header = shielded(|| {
            chd::header::Header::try_read_header(&mut source).map_err(|e| e.to_string())
        })
        .map_err(|e| err(path, e))?;
        // A CD image's hunks hold whole frames (2448 bytes in images chdman
        // makes), so a disc has at most a few hundred thousand of them.
        let (unit_bytes, hunk_bytes) = (header.unit_bytes(), header.hunk_size());
        if header.logical_bytes() > MAX_LOGICAL_BYTES
            || (unit_bytes as usize) < RAW_SECTOR
            || hunk_bytes < unit_bytes
            || hunk_bytes > MAX_HUNK_BYTES
            || !hunk_bytes.is_multiple_of(unit_bytes)
            || u64::from(header.hunk_count()) > MAX_LOGICAL_BYTES / u64::from(hunk_bytes) + 1
        {
            return Err(err(path, "not a CD image"));
        }
        source
            .seek(std::io::SeekFrom::Start(0))
            .map_err(|e| DiscError::Io(path.to_path_buf(), e))?;
        let (chd, metadata) = shielded(|| {
            let mut chd = chd::Chd::open(source, None).map_err(|e| e.to_string())?;
            let metadata: Vec<chd::metadata::Metadata> = chd
                .metadata_refs()
                .try_into()
                .map_err(|e: chd::Error| e.to_string())?;
            Ok((chd, metadata))
        })
        .map_err(|e| err(path, e))?;
        let mut tracks: Vec<ChdTrack> = metadata
            .iter()
            .filter(|m| m.metatag == tag(b"CHT2") || m.metatag == tag(b"CHTR"))
            .filter_map(|m| parse_track(&String::from_utf8_lossy(&m.value)))
            .collect();
        if tracks.is_empty() {
            return Err(DiscError::NoTracks);
        }
        tracks.sort_by_key(|t| t.number);
        let mut frame = 0;
        for t in &mut tracks {
            t.first_frame = frame;
            frame += t.frames.div_ceil(TRACK_PADDING) * TRACK_PADDING;
        }

        // Sizes checked above.
        let frames_per_hunk = hunk_bytes / unit_bytes;
        let unit_bytes = unit_bytes as usize;
        let hunk = chd.get_hunksized_buffer();
        let reader = Self {
            chd,
            hunk,
            compressed: Vec::new(),
            cached_hunk: None,
            frames_per_hunk,
            unit_bytes,
        };
        Ok((reader, tracks))
    }

    /// Copies `out.len()` bytes from `offset` within frame `frame`.
    /// `big_endian_audio` byte-swaps each 16-bit sample into the
    /// little-endian order `.bin` files use.
    pub fn read(
        &mut self,
        frame: u32,
        offset: usize,
        out: &mut [u8],
        big_endian_audio: bool,
    ) -> std::io::Result<()> {
        let hunk = frame / self.frames_per_hunk;
        if self.cached_hunk != Some(hunk) {
            self.cached_hunk = None;
            let (chd, compressed, out) = (&mut self.chd, &mut self.compressed, &mut self.hunk);
            shielded(|| {
                let mut h = chd.hunk(hunk).map_err(|e| e.to_string())?;
                h.read_hunk_in(compressed, out).map_err(|e| e.to_string())
            })
            .map_err(std::io::Error::other)?;
            self.cached_hunk = Some(hunk);
        }
        let start = (frame % self.frames_per_hunk) as usize * self.unit_bytes + offset;
        out.copy_from_slice(&self.hunk[start..start + out.len()]);
        if big_endian_audio {
            for pair in out.as_chunks_mut::<2>().0 {
                pair.swap(0, 1);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CHD v5 header (124 bytes, big-endian) with nothing after it.
    fn header(logical_bytes: u64, hunk_bytes: u32, unit_bytes: u32) -> Vec<u8> {
        let mut h = Vec::new();
        h.extend(b"MComprHD");
        h.extend(124u32.to_be_bytes());
        h.extend(5u32.to_be_bytes());
        h.extend([0; 16]); // no compression
        h.extend(logical_bytes.to_be_bytes());
        h.extend(124u64.to_be_bytes()); // map offset
        h.extend(0u64.to_be_bytes()); // no metadata
        h.extend(hunk_bytes.to_be_bytes());
        h.extend(unit_bytes.to_be_bytes());
        h.extend([0; 60]); // checksums
        h
    }

    fn open(bytes: Vec<u8>) -> String {
        match ChdReader::from_bytes(bytes, Path::new("x.chd")) {
            Ok(_) => "opened".into(),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn sizes_no_cd_has_are_refused_before_opening() {
        // Each of these had the chd crate allocate gigabytes or spend
        // minutes decoding (found by fuzzing).
        let frame = 2448;
        for (logical, hunk, unit) in [
            (1 << 40, 8 * frame, frame), // a terabyte
            (1 << 20, 1, 1),             // a hunk per byte
            (1 << 20, 4 << 20, frame),   // 4 MiB hunks
            (1 << 20, 8 * frame + 1, frame),
        ] {
            let e = open(header(logical, hunk, unit));
            assert!(e.contains("not a CD image"), "{logical} {hunk} {unit}: {e}");
        }
        // Plausible sizes get as far as the (missing) map.
        let e = open(header(100 * u64::from(frame), 8 * frame, frame));
        assert!(!e.contains("not a CD image"), "{e}");
    }

    #[test]
    fn a_panic_in_the_chd_crate_is_an_error() {
        // Found by fuzzing: a version 4 header whose sizes make the crate
        // divide by zero while reading it.
        const DAMAGED: [u8; 125] = [
            0x4D, 0x43, 0x6F, 0x6D, 0x70, 0x72, 0x48, 0x44, 0x00, 0x00, 0x00, 0x6C, 0x00, 0x00,
            0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x61, 0x76, 0x68, 0x75, 0x63, 0x64, 0x66, 0x6C,
            0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x53, 0xB6, 0x4D, 0x43, 0x6F, 0x6D, 0x70,
            0x72, 0x48, 0x44, 0x00, 0x00, 0x00, 0x7D, 0x00, 0x00, 0x00, 0x00, 0x05, 0x63, 0x64,
            0x6C, 0x7A, 0x63, 0x64, 0x00, 0x00, 0x3D, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x73, 0x73, 0x00, 0x00, 0x00, 0x00,
            0x7A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7C, 0x00, 0x00, 0x00, 0x05, 0x7A, 0x63, 0x64,
            0x7A, 0x6C, 0x63, 0x64, 0x66, 0x6C, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xB8,
        ];
        let e = open(DAMAGED.to_vec());
        assert!(e.contains("damaged CHD data"), "{e}");
    }

    #[test]
    fn parses_cht2_entries() {
        let t = parse_track(
            "TRACK:2 TYPE:MODE1_RAW SUBTYPE:NONE FRAMES:6872 PREGAP:225 PGTYPE:VMODE1_RAW PGSUB:NONE POSTGAP:0\0",
        )
        .unwrap();
        assert_eq!(
            (t.number, t.kind, t.frames, t.pregap, t.pregap_stored),
            (2, TrackKind::Data, 6872, 225, true)
        );
        let t = parse_track("TRACK:1 TYPE:AUDIO SUBTYPE:NONE FRAMES:3365 PREGAP:0 PGTYPE:MODE1 PGSUB:NONE POSTGAP:0").unwrap();
        assert_eq!((t.kind, t.pregap_stored), (TrackKind::Audio, false));
        let old = parse_track("TRACK:3 TYPE:AUDIO SUBTYPE:NONE FRAMES:100").unwrap();
        assert_eq!(
            (old.frames, old.pregap),
            (100, 0),
            "CHTR entries have no pregap fields"
        );
    }
}
