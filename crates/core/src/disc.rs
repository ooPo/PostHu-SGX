//! CD images: `.cue` sheets with their `.bin` (or `.iso`) track files.
//!
//! Addresses are logical block addresses (LBA): LBA 0 is the start of the
//! program area, which is MSF 00:02:00 on a real disc (MSF = LBA + 150).
//! Each track's position on the disc follows from the sizes of the files
//! before it, as in Redump's one-file-per-track layout:
//!
//! ```text
//! FILE "Game (Track 02).bin" BINARY
//!   TRACK 02 MODE1/2352
//!     INDEX 00 00:00:00      <- pregap starts at the beginning of the file
//!     INDEX 01 00:03:00      <- track (LBA it reports) starts 225 sectors in
//! ```
//!
//! Single-file images, with all tracks in one `.bin`, work the same way.

use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Bytes in a raw CD sector, and in a sector's user data (mode 1).
pub const RAW_SECTOR: usize = 2352;
pub const DATA_SECTOR: usize = 2048;
/// Sectors (frames) per second.
pub const SECTORS_PER_SECOND: u32 = 75;
/// MSF 00:02:00, the address of LBA 0.
pub const LBA_TO_MSF_OFFSET: u32 = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    Audio,
    Data,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub number: u8,
    pub kind: TrackKind,
    /// LBA of INDEX 01.
    pub start: u32,
    /// LBA one past the track's last sector (the next track's pregap or
    /// the lead-out).
    pub end: u32,
}

#[derive(Debug)]
pub enum DiscError {
    Io(PathBuf, std::io::Error),
    Cue(usize, String),
    NoTracks,
}

impl fmt::Display for DiscError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DiscError::Io(path, e) => write!(f, "{}: {e}", path.display()),
            DiscError::Cue(line, msg) => write!(f, "cue sheet line {line}: {msg}"),
            DiscError::NoTracks => f.write_str("cue sheet lists no tracks"),
        }
    }
}

impl std::error::Error for DiscError {}

/// Where a file's sectors come from.
enum Source {
    File {
        path: PathBuf,
        handle: Option<File>,
    },
    Memory(Vec<u8>),
    /// Frames of the disc's CHD file, starting at `first_frame`.
    #[cfg(feature = "chd")]
    Chd {
        first_frame: u32,
        audio: bool,
    },
}

struct DiscFile {
    source: Source,
    /// Bytes per sector in the file: 2352 (raw) or 2048 (user data only).
    sector_size: usize,
    /// LBA of the file's first sector.
    start: u32,
    sectors: u32,
}

impl DiscFile {
    fn read(&mut self, sector: u32, offset: usize, out: &mut [u8]) -> std::io::Result<()> {
        let pos = sector as usize * self.sector_size + offset;
        match &mut self.source {
            Source::Memory(data) => {
                let src = data
                    .get(pos..pos + out.len())
                    .ok_or(std::io::ErrorKind::UnexpectedEof)?;
                out.copy_from_slice(src);
                Ok(())
            }
            Source::File { path, handle } => {
                if handle.is_none() {
                    *handle = Some(File::open(&*path)?);
                }
                let f = handle.as_mut().expect("opened above");
                f.seek(SeekFrom::Start(pos as u64))?;
                f.read_exact(out)
            }
            #[cfg(feature = "chd")]
            Source::Chd { .. } => unreachable!("CHD frames are read through Disc::read_sector"),
        }
    }
}

pub struct Disc {
    files: Vec<DiscFile>,
    #[cfg(feature = "chd")]
    chd: Option<crate::chd_image::ChdReader>,
    tracks: Vec<Track>,
    /// LBA of the lead-out (end of the last track).
    leadout: u32,
}

impl fmt::Debug for Disc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Disc")
            .field("tracks", &self.tracks)
            .field("leadout", &self.leadout)
            .finish()
    }
}

/// A track as listed in a cue sheet, before positions are resolved.
struct CueTrack {
    number: u8,
    kind: TrackKind,
    file: usize,
    /// Offset of INDEX 01 within its file, in sectors.
    index1: u32,
    /// Offset of INDEX 00 (start of the pregap), if listed.
    index0: Option<u32>,
}

fn parse_msf(text: &str, line: usize) -> Result<u32, DiscError> {
    let parts: Vec<u32> = text
        .split(':')
        .map(|p| p.parse().unwrap_or(u32::MAX))
        .collect();
    match parts[..] {
        [m, s, f] if s < 60 && f < 75 => Ok((m * 60 + s) * SECTORS_PER_SECOND + f),
        _ => Err(DiscError::Cue(line, format!("bad time `{text}`"))),
    }
}

/// Splits a cue line into words, keeping "quoted strings" whole.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line.trim();
    while !rest.is_empty() {
        if let Some(stripped) = rest.strip_prefix('"') {
            let end = stripped.find('"').unwrap_or(stripped.len());
            out.push(stripped[..end].to_string());
            rest = stripped.get(end + 1..).unwrap_or("").trim_start();
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            out.push(rest[..end].to_string());
            rest = rest[end..].trim_start();
        }
    }
    out
}

impl Disc {
    /// Opens a cue sheet; track files are found next to it.
    /// Opens a disc image: a `.cue` sheet (track files next to it) or, with
    /// the `chd` feature, a `.chd` file.
    pub fn open(path: &Path) -> Result<Self, DiscError> {
        #[cfg(feature = "chd")]
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("chd"))
        {
            return Self::open_chd(path);
        }
        Self::open_cue(path)
    }

    #[cfg(feature = "chd")]
    fn open_chd(path: &Path) -> Result<Self, DiscError> {
        Self::from_chd(crate::chd_image::ChdReader::open(path)?)
    }

    /// Opens a `.chd` image held in memory (for tests and fuzzing).
    #[cfg(feature = "chd")]
    pub fn from_chd_bytes(bytes: Vec<u8>) -> Result<Self, DiscError> {
        Self::from_chd(crate::chd_image::ChdReader::from_bytes(
            bytes,
            Path::new("(memory).chd"),
        )?)
    }

    #[cfg(feature = "chd")]
    fn from_chd(
        (reader, chd_tracks): (crate::chd_image::ChdReader, Vec<crate::chd_image::ChdTrack>),
    ) -> Result<Self, DiscError> {
        let mut files = Vec::new();
        let mut tracks = Vec::new();
        let mut lba = 0;
        for t in &chd_tracks {
            // A pregap that is not stored occupies disc addresses but no frames.
            let (stored_start, index1) = if t.pregap_stored {
                (lba, lba + t.pregap)
            } else {
                (lba + t.pregap, lba + t.pregap)
            };
            files.push(DiscFile {
                source: Source::Chd {
                    first_frame: t.first_frame,
                    audio: t.kind == TrackKind::Audio,
                },
                sector_size: RAW_SECTOR,
                start: stored_start,
                sectors: t.frames,
            });
            let end = stored_start + t.frames;
            tracks.push(Track {
                number: t.number,
                kind: t.kind,
                start: index1,
                end,
            });
            lba = end;
        }
        Ok(Self {
            files,
            chd: Some(reader),
            tracks,
            leadout: lba,
        })
    }

    fn open_cue(cue: &Path) -> Result<Self, DiscError> {
        let text = std::fs::read_to_string(cue).map_err(|e| DiscError::Io(cue.to_path_buf(), e))?;
        let dir = cue.parent().unwrap_or(Path::new("."));
        Self::from_cue(&text, |name| {
            let path = dir.join(name);
            let len = std::fs::metadata(&path)
                .map_err(|e| DiscError::Io(path.clone(), e))?
                .len();
            Ok((Source::File { path, handle: None }, len))
        })
    }

    /// Builds a disc from a cue sheet and in-memory files (for tests).
    pub fn from_memory(cue: &str, files: Vec<(&str, Vec<u8>)>) -> Result<Self, DiscError> {
        let mut files: Vec<(String, Vec<u8>)> =
            files.into_iter().map(|(n, d)| (n.to_string(), d)).collect();
        Self::from_cue(cue, |name| {
            let i = files
                .iter()
                .position(|(n, _)| n == name)
                .ok_or(DiscError::NoTracks)?;
            let data = std::mem::take(&mut files[i].1);
            let len = data.len() as u64;
            Ok((Source::Memory(data), len))
        })
    }

    fn from_cue(
        text: &str,
        mut open: impl FnMut(&str) -> Result<(Source, u64), DiscError>,
    ) -> Result<Self, DiscError> {
        let mut sources: Vec<(Source, u64)> = Vec::new();
        let mut sector_sizes: Vec<usize> = Vec::new();
        let mut cue_tracks: Vec<CueTrack> = Vec::new();

        for (n, raw) in text.lines().enumerate() {
            let line = n + 1;
            let w = words(raw);
            match w.first().map(|s| s.to_ascii_uppercase()).as_deref() {
                Some("FILE") => {
                    let name = w
                        .get(1)
                        .ok_or(DiscError::Cue(line, "FILE without a name".into()))?;
                    sources.push(open(name)?);
                    sector_sizes.push(RAW_SECTOR);
                }
                Some("TRACK") => {
                    let file = sources
                        .len()
                        .checked_sub(1)
                        .ok_or(DiscError::Cue(line, "TRACK before FILE".into()))?;
                    let number = w
                        .get(1)
                        .and_then(|s| s.parse().ok())
                        .ok_or(DiscError::Cue(line, "bad track number".into()))?;
                    let mode = w.get(2).map(|s| s.to_ascii_uppercase()).unwrap_or_default();
                    let (kind, size) = match mode.as_str() {
                        "AUDIO" => (TrackKind::Audio, RAW_SECTOR),
                        "MODE1/2352" | "MODE2/2352" => (TrackKind::Data, RAW_SECTOR),
                        "MODE1/2048" => (TrackKind::Data, DATA_SECTOR),
                        other => {
                            return Err(DiscError::Cue(
                                line,
                                format!("unsupported track mode `{other}`"),
                            ));
                        }
                    };
                    sector_sizes[file] = size;
                    cue_tracks.push(CueTrack {
                        number,
                        kind,
                        file,
                        index1: 0,
                        index0: None,
                    });
                }
                Some("INDEX") => {
                    let track = cue_tracks
                        .last_mut()
                        .ok_or(DiscError::Cue(line, "INDEX before TRACK".into()))?;
                    let index: u8 = w.get(1).and_then(|s| s.parse().ok()).unwrap_or(99);
                    let at = parse_msf(w.get(2).map(String::as_str).unwrap_or(""), line)?;
                    match index {
                        0 => track.index0 = Some(at),
                        1 => track.index1 = at,
                        _ => {}
                    }
                }
                _ => {} // REM, CATALOG, ISRC, PREGAP, ...
            }
        }
        if cue_tracks.is_empty() {
            return Err(DiscError::NoTracks);
        }

        // Lay the files end to end.
        let mut files = Vec::new();
        let mut lba = 0;
        for ((source, len), sector_size) in sources.into_iter().zip(sector_sizes) {
            let sectors = (len / sector_size as u64) as u32;
            files.push(DiscFile {
                source,
                sector_size,
                start: lba,
                sectors,
            });
            lba += sectors;
        }
        let leadout = lba;

        let starts: Vec<u32> = cue_tracks
            .iter()
            .map(|t| files[t.file].start + t.index1)
            .collect();
        let tracks = cue_tracks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                // A track ends where the next one's pregap (or INDEX 01) begins.
                let end = cue_tracks.get(i + 1).map_or(leadout, |next| {
                    files[next.file].start + next.index0.unwrap_or(next.index1)
                });
                Track {
                    number: t.number,
                    kind: t.kind,
                    start: starts[i],
                    end,
                }
            })
            .collect();
        Ok(Self {
            files,
            #[cfg(feature = "chd")]
            chd: None,
            tracks,
            leadout,
        })
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn leadout(&self) -> u32 {
        self.leadout
    }

    /// The track containing `lba` (pregaps count as the following track's).
    pub fn track_at(&self, lba: u32) -> Option<&Track> {
        self.tracks
            .iter()
            .rev()
            .find(|t| lba >= t.start)
            .or(self.tracks.first())
            .filter(|_| lba < self.leadout)
    }

    pub fn track(&self, number: u8) -> Option<&Track> {
        self.tracks.iter().find(|t| t.number == number)
    }

    /// Reads `out.len()` bytes at `offset` within the sector at `lba`.
    /// Addresses inside the disc with no stored data (unstored pregaps)
    /// read as zeros.
    fn read_sector(&mut self, lba: u32, offset: usize, out: &mut [u8]) -> std::io::Result<()> {
        let Some(file) = self
            .files
            .iter_mut()
            .find(|f| lba >= f.start && lba < f.start + f.sectors)
        else {
            if lba < self.leadout {
                out.fill(0);
                return Ok(());
            }
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        };
        let sector = lba - file.start;
        match file.source {
            #[cfg(feature = "chd")]
            Source::Chd { first_frame, audio } => {
                let chd = self.chd.as_mut().expect("CHD sources come with a reader");
                chd.read(first_frame + sector, offset, out, audio)
            }
            _ => {
                if file.sector_size != RAW_SECTOR && offset == 0 && out.len() == RAW_SECTOR {
                    // A 2048-byte data file has no raw sectors (and no audio).
                    out.fill(0);
                    return Ok(());
                }
                file.read(sector, offset, out)
            }
        }
    }

    fn data_offset(&self, lba: u32) -> usize {
        let file = self
            .files
            .iter()
            .find(|f| lba >= f.start && lba < f.start + f.sectors);
        if file.is_some_and(|f| f.sector_size == DATA_SECTOR) {
            0
        } else {
            16
        }
    }

    /// Reads the 2048 bytes of user data of a data sector.
    pub fn read_data(
        &mut self,
        lba: u32,
        out: &mut [u8; DATA_SECTOR],
    ) -> Result<(), std::io::Error> {
        if lba >= self.leadout {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        let offset = self.data_offset(lba);
        self.read_sector(lba, offset, out)
    }

    /// Reads a raw 2352-byte sector: 588 stereo 16-bit samples on audio tracks.
    pub fn read_raw(&mut self, lba: u32, out: &mut [u8; RAW_SECTOR]) -> Result<(), std::io::Error> {
        self.read_sector(lba, 0, out)
    }
}

/// Whether `path` names a disc image this build can open: `.cue`, and
/// `.chd` with the `chd` feature.
pub fn is_disc_image(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    ext.as_deref() == Some("cue") || (cfg!(feature = "chd") && ext.as_deref() == Some("chd"))
}

/// Converts a number (0-99) to binary-coded decimal.
pub fn bcd(n: u32) -> u8 {
    (((n / 10 % 10) << 4) | (n % 10)) as u8
}

pub fn from_bcd(b: u8) -> u32 {
    u32::from(b >> 4) * 10 + u32::from(b & 0x0F)
}

/// LBA to (minutes, seconds, frames), including the 2-second offset.
pub fn lba_to_msf(lba: u32) -> (u32, u32, u32) {
    let f = lba + LBA_TO_MSF_OFFSET;
    (
        f / (60 * SECTORS_PER_SECOND),
        f / SECTORS_PER_SECOND % 60,
        f % SECTORS_PER_SECOND,
    )
}

pub fn msf_to_lba(m: u32, s: u32, f: u32) -> u32 {
    ((m * 60 + s) * SECTORS_PER_SECOND + f).saturating_sub(LBA_TO_MSF_OFFSET)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A raw mode 1 sector whose user data starts with `tag`.
    fn data_sector(tag: u8) -> Vec<u8> {
        let mut s = vec![0; RAW_SECTOR];
        s[0] = 0;
        s[1..11].fill(0xFF);
        s[15] = 1;
        s[16] = tag;
        s
    }

    fn redump_like() -> Disc {
        // Track 1: 10 audio sectors. Track 2: 3-sector pregap, then 4 data
        // sectors. Track 3: 2-sector pregap, then 5 audio sectors.
        let cue = r#"
FILE "t1.bin" BINARY
  TRACK 01 AUDIO
    INDEX 01 00:00:00
FILE "t2.bin" BINARY
  TRACK 02 MODE1/2352
    INDEX 00 00:00:00
    INDEX 01 00:00:03
FILE "t3.bin" BINARY
  TRACK 03 AUDIO
    INDEX 00 00:00:00
    INDEX 01 00:00:02
"#;
        let t1 = vec![0x11; RAW_SECTOR * 10];
        let mut t2 = vec![0; RAW_SECTOR * 3];
        for tag in 0..4 {
            t2.extend(data_sector(0xA0 + tag));
        }
        let t3 = vec![0x33; RAW_SECTOR * 7];
        Disc::from_memory(cue, vec![("t1.bin", t1), ("t2.bin", t2), ("t3.bin", t3)]).unwrap()
    }

    #[test]
    fn lays_out_redump_tracks() {
        let disc = redump_like();
        let t = disc.tracks();
        assert_eq!((t[0].start, t[0].end, t[0].kind), (0, 10, TrackKind::Audio));
        assert_eq!((t[1].start, t[1].end, t[1].kind), (13, 17, TrackKind::Data));
        assert_eq!((t[2].start, t[2].end), (19, 24));
        assert_eq!(disc.leadout(), 24);
        assert_eq!(disc.track_at(14).unwrap().number, 2);
        assert_eq!(disc.track_at(24), None);
    }

    #[test]
    fn reads_user_data_and_raw_audio() {
        let mut disc = redump_like();
        let mut data = [0; DATA_SECTOR];
        disc.read_data(13, &mut data).unwrap();
        assert_eq!(data[0], 0xA0);
        disc.read_data(16, &mut data).unwrap();
        assert_eq!(data[0], 0xA3);
        let mut raw = [0; RAW_SECTOR];
        disc.read_raw(20, &mut raw).unwrap();
        assert!(raw.iter().all(|&b| b == 0x33));
        assert!(disc.read_data(24, &mut data).is_err());
    }

    #[test]
    fn msf_and_bcd() {
        assert_eq!(lba_to_msf(0), (0, 2, 0));
        assert_eq!(lba_to_msf(3590), (0, 49, 65));
        assert_eq!(msf_to_lba(0, 49, 65), 3590);
        assert_eq!(bcd(49), 0x49);
        assert_eq!(from_bcd(0x65), 65);
    }

    #[test]
    fn cue_parsing_errors() {
        assert!(matches!(
            Disc::from_memory("TRACK 01 AUDIO", vec![]),
            Err(DiscError::Cue(1, _))
        ));
        assert!(matches!(
            Disc::from_memory("", vec![]),
            Err(DiscError::NoTracks)
        ));
    }

    /// For every `.chd` in `cdroms/` with a matching `<name>/<name>.cue`,
    /// the CHD must give the same tracks and the same bytes as the cue.
    #[cfg(feature = "chd")]
    #[test]
    fn local_chd_images_match_their_cue_sheets() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cdroms");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            eprintln!("skipping: no {}", dir.display());
            return;
        };
        let mut compared = 0;
        for chd_path in entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "chd"))
        {
            let stem = chd_path.file_stem().unwrap().to_string_lossy().into_owned();
            let cue_path = dir.join(&stem).join(format!("{stem}.cue"));
            if !cue_path.exists() {
                continue;
            }
            let mut chd = Disc::open(&chd_path).unwrap();
            let mut cue = Disc::open(&cue_path).unwrap();
            assert_eq!(chd.tracks(), cue.tracks(), "{stem}: track table");
            assert_eq!(chd.leadout(), cue.leadout(), "{stem}: lead-out");
            let mut lbas: Vec<u32> = (0..cue.leadout()).step_by(53).collect();
            for t in cue.tracks().to_vec() {
                lbas.extend([t.start, t.end - 1]);
            }
            let (mut a, mut b) = ([0u8; RAW_SECTOR], [0u8; RAW_SECTOR]);
            for lba in lbas {
                chd.read_raw(lba, &mut a).unwrap();
                cue.read_raw(lba, &mut b).unwrap();
                assert!(a == b, "{stem}: sector {lba} differs");
            }
            compared += 1;
        }
        eprintln!("compared {compared} CHD images with their cue sheets");
    }

    /// Checks the real discs in `cdroms/` (git-ignored) when present: every
    /// cue sheet opens and its first data track starts with the boot header.
    #[test]
    fn local_discs_have_boot_headers() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cdroms");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            eprintln!("skipping: no {}", dir.display());
            return;
        };
        for entry in entries.flatten() {
            let Ok(files) = std::fs::read_dir(entry.path()) else {
                continue;
            };
            for cue in files
                .flatten()
                .map(|f| f.path())
                .filter(|p| p.extension().is_some_and(|e| e == "cue"))
            {
                let mut disc =
                    Disc::open(&cue).unwrap_or_else(|e| panic!("{}: {e}", cue.display()));
                let data = disc
                    .tracks()
                    .iter()
                    .find(|t| t.kind == TrackKind::Data)
                    .cloned()
                    .expect("data track");
                let mut sector = [0; DATA_SECTOR];
                disc.read_data(data.start + 1, &mut sector).unwrap();
                assert_eq!(
                    &sector[32..55],
                    b"PC Engine CD-ROM SYSTEM",
                    "{}",
                    cue.display()
                );
            }
        }
    }
}
