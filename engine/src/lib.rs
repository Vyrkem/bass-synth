//! The sound engine of Bass Synth, without anything of a plugin or an
//! operating system: it also builds for microcontrollers, without `std`.
//!
//! The constructors allocate, so an allocator is needed; nothing else does.

#![cfg_attr(not(any(test, feature = "std")), no_std)]

extern crate alloc;

pub mod dsp;
pub mod effects;
pub mod midi;
pub mod modulation;
pub mod neck;
pub mod presets;
pub mod scale;
pub mod synth;
