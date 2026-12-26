//! Envelope follower: the level of the bass over time.

const ENV_ATTACK_S: f32 = 0.001;
const ENV_RELEASE_S: f32 = 0.08;
/// Second stage that removes the ripple left at twice the note frequency.
const ENV_SMOOTH_S: f32 = 0.004;

pub struct EnvelopeFollower {
    attack: f32,
    release: f32,
    smooth: f32,
    peak: f32,
    out: f32,
}

impl EnvelopeFollower {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            attack: one_pole_coeff(ENV_ATTACK_S, sample_rate),
            release: one_pole_coeff(ENV_RELEASE_S, sample_rate),
            smooth: one_pole_coeff(ENV_SMOOTH_S, sample_rate),
            peak: 0.0,
            out: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.peak = 0.0;
        self.out = 0.0;
    }

    pub fn process(&mut self, input: f32) -> f32 {
        let x = input.abs();
        let coeff = if x > self.peak { self.attack } else { self.release };
        self.peak += coeff * (x - self.peak);
        self.out += self.smooth * (self.peak - self.out);
        self.out
    }
}

/// One-pole smoothing coefficient for a given time constant.
fn one_pole_coeff(time_s: f32, sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (time_s * sample_rate)).exp()
}
