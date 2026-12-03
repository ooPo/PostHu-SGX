//! PC Engine / SuperGrafx emulation core.
//!
//! This crate has no platform dependencies: it takes a card image and produces
//! video frames (and, later, audio samples). Frontends and tools sit on top.
//!
//! Written from public hardware documentation only; see `docs/REFERENCES.md`.

pub mod adpcm;
pub mod arcade;
pub mod bram;
pub mod cart;
pub mod cd;
#[cfg(feature = "chd")]
mod chd_image;
pub mod colours;
pub mod cpu;
pub mod disc;
pub mod frame;
pub mod joypad;
pub mod png;
pub mod psg;
pub mod rewind;
mod state_codec;
pub mod system;
pub mod trace;
pub mod vce;
pub mod vdc;
pub mod vpc;

pub use cart::{Cartridge, Model, Region};
pub use frame::Frame;
pub use system::{StateError, System};
