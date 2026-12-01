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
use std::io::BufReader;
use std::path::Path;

/// Tracks start on a multiple of this many frames inside the file.
const TRACK_PADDING: u32 = 4;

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
    chd: chd::Chd<BufReader<File>>,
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
        let mut chd = chd::Chd::open(BufReader::new(file), None).map_err(|e| err(path, e))?;
        let metadata: Vec<chd::metadata::Metadata> = chd
            .metadata_refs()
            .try_into()
            .map_err(|e: chd::Error| err(path, e))?;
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

        let header = chd.header();
        let unit_bytes = header.unit_bytes() as usize;
        let hunk_size = header.hunk_size() as usize;
        if unit_bytes < RAW_SECTOR || !hunk_size.is_multiple_of(unit_bytes) {
            return Err(err(path, "not a CD image"));
        }
        let frames_per_hunk = (hunk_size / unit_bytes) as u32;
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
            let mut h = self.chd.hunk(hunk).map_err(std::io::Error::other)?;
            h.read_hunk_in(&mut self.compressed, &mut self.hunk)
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
