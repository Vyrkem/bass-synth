use std::f32::consts::TAU;

use super::*;

const SR: f32 = 48_000.0;

fn sine(freq: f32, i: usize) -> f32 {
    0.5 * (TAU * (freq as f64 * i as f64 / SR as f64).fract() as f32).sin()
}

/// Amplitude of `freq` in the second half of one second of signal.
fn amplitude(signal: &[f32], freq: f32) -> f32 {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, x) in signal.iter().enumerate().skip(24_000) {
        let angle = TAU * (freq as f64 * i as f64 / SR as f64).fract() as f32;
        re += x * angle.cos();
        im += x * angle.sin();
    }
    2.0 * (re * re + im * im).sqrt() / 24_000.0
}

fn distort(freq: f32, mode: DistortionMode, amount: f32) -> Vec<f32> {
    let mut distortion = Distortion::new(SR);
    (0..48_000)
        .map(|i| distortion.process([sine(freq, i); 2], mode, amount, amount)[0])
        .collect()
}

#[test]
fn bands_add_up_to_a_flat_response() {
    for freq in [40.0, 150.0, 600.0, 2000.0, 8000.0] {
        let level = amplitude(&distort(freq, DistortionMode::Soft, 0.0), freq);
        assert!((level - 0.5).abs() < 0.01, "{freq} Hz: {level}");
    }
}

#[test]
fn distorts_the_mids_but_not_the_lows() {
    for mode in [DistortionMode::Soft, DistortionMode::Hard, DistortionMode::Fold] {
        let low = distort(40.0, mode, 0.5);
        assert!((amplitude(&low, 40.0) - 0.5).abs() < 0.05, "{mode:?}");
        assert!(amplitude(&low, 120.0) < 0.02, "{mode:?}");
        let mid = distort(600.0, mode, 0.5);
        assert!(amplitude(&mid, 1800.0) > 0.05, "{mode:?}");
    }
}

#[test]
fn chorus_widens_the_mids_only_and_dies_out() {
    let settings = ChorusSettings { on: true, rate_hz: 0.8, depth: 1.0, mix: 1.0 };
    let side = |freq: f32| {
        let mut chorus = Chorus::new(SR);
        let mut side = 0.0f32;
        for i in 0..48_000 {
            let [l, r] = chorus.process([sine(freq, i); 2], &settings, 1.0);
            side = side.max((l - r).abs());
        }
        for _ in 0..4800 {
            chorus.process([0.0; 2], &settings, 1.0);
        }
        let tail = chorus.process([0.0; 2], &settings, 1.0);
        assert!(tail.iter().all(|y| y.abs() < 1e-3), "{tail:?}");
        side
    };
    assert!(side(800.0) > 0.2);
    assert!(side(41.2) < 0.1);
}

#[test]
fn compressor_follows_its_curve() {
    let settings = CompressorSettings {
        on: true,
        threshold_db: -20.0,
        ratio: 4.0,
        attack_s: 0.001,
        release_s: 0.2,
        makeup_db: 0.0,
    };
    assert_eq!(settings.gain_db(-40.0), 0.0);
    // 20 dB over the threshold come out as 5.
    assert!((settings.gain_db(0.0) + 15.0).abs() < 1e-3);

    let run = |level: f32, s: &CompressorSettings| {
        let mut compressor = Compressor::new(SR);
        let signal: Vec<f32> =
            (0..48_000).map(|i| compressor.process([level * sine(200.0, i); 2], s)[0]).collect();
        amplitude(&signal, 200.0) / (0.5 * level)
    };
    // Peaks at -46 dB, then at -6 dB.
    assert!((run(0.01, &settings) - 1.0).abs() < 0.01);
    let gain_db = 20.0 * run(1.0, &settings).log10();
    assert!((gain_db + 10.5).abs() < 1.5, "{gain_db} dB");
    let louder = CompressorSettings { makeup_db: 6.0, ..settings };
    assert!((run(0.01, &louder) - 1.995).abs() < 0.02);
}

#[test]
fn compressor_keeps_the_stereo_image_and_lets_go() {
    let settings = CompressorSettings {
        on: true,
        threshold_db: -30.0,
        ratio: 10.0,
        attack_s: 0.0,
        release_s: 0.05,
        makeup_db: 0.0,
    };
    let mut compressor = Compressor::new(SR);
    for i in 0..48_000 {
        let x = sine(200.0, i);
        let [l, r] = compressor.process([x, 0.5 * x], &settings);
        assert!((r - 0.5 * l).abs() < 1e-6);
    }
    assert!(compressor.reduction_db() < -10.0);
    for _ in 0..24_000 {
        compressor.process([0.0; 2], &settings);
    }
    assert!(compressor.reduction_db() > -0.1);
}

const EQ: EqSettings = EqSettings {
    on: true,
    low_hz: 100.0,
    low_db: 6.0,
    mid_hz: 700.0,
    mid_db: -9.0,
    mid_q: 1.0,
    high_hz: 4000.0,
    high_db: 12.0,
};

fn equalize(freq: f32, s: &EqSettings) -> f32 {
    let mut eq = Eq::new(SR);
    eq.configure(s);
    let signal: Vec<f32> =
        (0..48_000).map(|i| eq.process([sine(freq, i); 2], s)[1]).collect();
    20.0 * (amplitude(&signal, freq) / 0.5).log10()
}

#[test]
fn eq_boosts_and_cuts_as_displayed() {
    for freq in [30.0, 100.0, 300.0, 700.0, 1500.0, 4000.0, 15_000.0] {
        let (heard, shown) = (equalize(freq, &EQ), EQ.response(SR)(freq));
        assert!((heard - shown).abs() < 0.1, "{freq} Hz: {heard} dB, shown {shown}");
    }
    let only_mid = EqSettings { low_db: 0.0, high_db: 0.0, ..EQ };
    assert!((equalize(700.0, &only_mid) + 9.0).abs() < 0.1);
    let only_low = EqSettings { mid_db: 0.0, high_db: 0.0, ..EQ };
    assert!((equalize(20.0, &only_low) - 6.0).abs() < 0.3);
    let only_high = EqSettings { mid_db: 0.0, low_db: 0.0, ..EQ };
    assert!((equalize(18_000.0, &only_high) - 12.0).abs() < 0.3);
    let flat = EqSettings { low_db: 0.0, mid_db: 0.0, high_db: 0.0, ..EQ };
    assert!(equalize(700.0, &flat).abs() < 0.01);
}

/// Level of the reverb alone after each tenth of second, fed with 50 ms of noise.
fn reverb_tail(sr: f32, settings: &ReverbSettings) -> Vec<f32> {
    let mut reverb = Reverb::new(sr);
    reverb.configure(settings);
    let mut noise = crate::modulation::Noise::new(1);
    let tenth = (sr / 10.0) as usize;
    (0..40)
        .map(|block| {
            let mut energy = 0.0;
            for i in 0..tenth {
                let x = if block == 0 && i < tenth / 2 { 0.5 * noise.next() } else { 0.0 };
                let [l, r] = reverb.process([x; 2], settings, 1.0);
                assert!(l.is_finite() && l.abs() < 4.0);
                energy += l * l + r * r;
            }
            (energy / tenth as f32).sqrt()
        })
        .collect()
}

#[test]
fn reverb_decays_in_the_time_asked() {
    for sr in [44_100.0, 96_000.0] {
        for decay_s in [0.5, 2.0, 5.0] {
            let settings = ReverbSettings {
                on: true,
                decay_s,
                damp_hz: 16_000.0,
                low_cut_hz: 20.0,
                mix: 1.0,
            };
            let tail = reverb_tail(sr, &settings);
            let blocks = (decay_s * 5.0) as usize;
            let fall = 20.0 * (tail[2 + blocks.min(30)] / tail[2]).log10();
            let expected = -60.0 * blocks.min(30) as f32 / 10.0 / decay_s;
            println!("{sr} Hz, {decay_s} s: {fall:.1} dB, expected {expected:.1}");
            // The damping shortens the tail a little.
            assert!(fall < 0.75 * expected && fall > 1.8 * expected);
        }
    }
}

#[test]
fn reverb_spares_the_lows_and_is_silent_once_off() {
    let settings =
        ReverbSettings { on: true, decay_s: 1.0, damp_hz: 5000.0, low_cut_hz: 250.0, mix: 1.0 };
    let wet = |freq: f32| {
        let mut reverb = Reverb::new(SR);
        reverb.configure(&settings);
        for i in 0..48_000 {
            // Fades out: a sudden stop would be a click, full of highs.
            let fade = ((48_000 - i) as f32 / 9600.0).min(1.0);
            reverb.process([fade * sine(freq, i); 2], &settings, 1.0);
        }
        (0..4800).map(|_| reverb.process([0.0; 2], &settings, 1.0)[0].abs()).fold(0.0, f32::max)
    };
    let (low, mid) = (wet(41.2), wet(800.0));
    assert!(low < 0.1 * mid, "{low} {mid}");

    let mut reverb = Reverb::new(SR);
    let off = ReverbSettings { on: false, ..settings };
    reverb.process([1.0; 2], &settings, 1.0);
    assert_eq!(reverb.process([0.25; 2], &off, 1.0), [0.25; 2]);
    for _ in 0..9600 {
        assert_eq!(reverb.process([0.0; 2], &settings, 1.0), [0.0; 2]);
    }
}
