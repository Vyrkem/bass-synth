//! DSP building blocks. Nothing here allocates outside of the constructors.

#[cfg(not(any(test, feature = "std")))]
use num_traits::Float;

mod envelope;
mod filter;
mod oscillator;
mod tracker;

pub use envelope::EnvelopeFollower;
pub use filter::{EqBand, FilterMode, Svf, SvfCoeffs};
pub use oscillator::{MAX_UNISON, Shape, UnisonOscillator};
pub use tracker::{PitchTracker, Strings, Tracking};

/// One-pole smoothing coefficient for a given time constant.
pub fn one_pole_coeff(time_s: f32, sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (time_s * sample_rate)).exp()
}

/// The same for a cutoff frequency.
pub fn one_pole_coeff_hz(cutoff_hz: f32, sample_rate: f32) -> f32 {
    one_pole_coeff(1.0 / (core::f32::consts::TAU * cutoff_hz), sample_rate)
}
