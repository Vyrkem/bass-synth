//! DSP building blocks. Nothing here allocates outside of the constructors.

mod envelope;
mod filter;
mod oscillator;
mod tracker;

pub use envelope::EnvelopeFollower;
pub use filter::{FilterMode, Svf, SvfCoeffs};
pub use oscillator::{MAX_UNISON, Shape, UnisonOscillator};
pub use tracker::{PitchTracker, Tracking};
