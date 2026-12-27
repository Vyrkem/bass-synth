//! Effects placed after the filter, one per file, in the order of the chain.
//! The distortion comes before the VCA, the others after it.

mod chorus;
mod compressor;
mod distortion;
mod eq;
mod reverb;

pub use chorus::{Chorus, ChorusSettings};
pub use compressor::{Compressor, CompressorSettings};
pub use distortion::{Distortion, DistortionMode, DistortionSettings};
pub use eq::{Eq, EqSettings};
pub use reverb::{Reverb, ReverbSettings};

#[cfg(test)]
mod tests;
