//! A log of the writes and interrupts that shape a frame's picture, for the
//! debugger: VDC register writes (except VRAM data), VCE and SuperGrafx
//! priority writes, VDC status flags as they are raised, and interrupts the
//! CPU takes. Each entry records where the beam was: the scanline, master
//! cycles into it, and the line the change is drawn on (that line if it
//! came before the line's registers were sampled, otherwise the next).
//!
//! Off unless enabled with [`crate::System::set_trace`]; it is not part of
//! save states.

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A byte written to a VDC register (`chip` 0, or 1 for the
    /// SuperGrafx's second VDC); `value` is the register afterwards.
    VdcRegister {
        chip: u8,
        reg: u8,
        value: u16,
        high: bool,
    },
    /// The VCE control register (dot clock, grayscale).
    VceControl { value: u8 },
    /// A byte of a VCE colour; `value` is the colour afterwards.
    VceColour { index: u16, value: u16 },
    /// A SuperGrafx priority controller register.
    Vpc { reg: u8, value: u8 },
    /// VDC status flags raised (see [`crate::vdc::status`]).
    VdcFlags { chip: u8, flags: u8 },
    /// The CPU entered an interrupt handler through `vector`.
    Interrupt { vector: u16 },
}

/// An event and where the beam was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Scanline (0 = start of vertical sync).
    pub line: u32,
    /// Master cycles into the line (for writes, at the start of the
    /// instruction that made them).
    pub position: u32,
    /// The line drawn with this change in place.
    pub drawn_on: u32,
    /// The instruction that made the change, for writes and interrupts.
    pub pc: Option<u16>,
    pub event: Event,
}

/// Entries kept per frame; a frame that writes more (a palette upload,
/// say) keeps its first ones.
pub const MAX_ENTRIES: usize = 20_000;

/// The log of the last complete frame and the one under way.
#[derive(Clone, Debug, Default)]
pub struct Trace {
    current: Vec<Entry>,
    last: Vec<Entry>,
    /// Whether the frames were cut short at [`MAX_ENTRIES`].
    current_full: bool,
    last_full: bool,
}

impl Trace {
    pub(crate) fn push(&mut self, entry: Entry) {
        if self.current.len() < MAX_ENTRIES {
            self.current.push(entry);
        } else {
            self.current_full = true;
        }
    }

    pub(crate) fn end_frame(&mut self) {
        self.last = std::mem::take(&mut self.current);
        self.last_full = std::mem::take(&mut self.current_full);
    }

    /// The last complete frame, and whether it was cut short.
    pub fn last_frame(&self) -> (&[Entry], bool) {
        (&self.last, self.last_full)
    }

    /// The frame under way so far, and whether it was cut short.
    pub fn this_frame(&self) -> (&[Entry], bool) {
        (&self.current, self.current_full)
    }
}
