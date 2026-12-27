//! What a microcontroller relies on. Unlike the unit tests, this one uses the
//! maths of libm when run without `std`:
//!
//! cargo test --release -p bass-engine --no-default-features --test embedded

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use bass_engine::effects::{ChorusSettings, CompressorSettings, DistortionSettings, EqSettings, ReverbSettings};
use bass_engine::synth::{BassSynth, Settings};

static CALLS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);

struct Counting;

// SAFETY: everything is left to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Ordering::Relaxed);
        BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// A single test: another one running along would allocate too.
#[test]
fn plays_in_tune_without_allocating() {
    const SR: f32 = 48_000.0;
    const FREQ: f32 = 41.2;
    let d = Settings::DEFAULT;
    let settings = Settings {
        distortion: DistortionSettings { on: true, ..d.distortion },
        compressor: CompressorSettings { on: true, ..d.compressor },
        eq: EqSettings { on: true, ..d.eq },
        chorus: ChorusSettings { on: true, ..d.chorus },
        reverb: ReverbSettings { on: true, ..d.reverb },
        ..d
    };

    let before = BYTES.load(Ordering::Relaxed);
    let mut synth = BassSynth::new(SR);
    let heap = BYTES.load(Ordering::Relaxed) - before;
    println!("RAM: {heap} bytes of heap, {} for the struct", size_of::<BassSynth>());

    let calls = CALLS.load(Ordering::Relaxed);
    let mut loudest = 0.0f32;
    for i in 0..24_000 {
        let t = i as f32 / SR;
        let x: f32 = (1..=6)
            .map(|h| (std::f32::consts::TAU * (FREQ * h as f32 * t).fract()).sin() / h as f32)
            .sum();
        for y in synth.process(0.3 * x * (-2.0 * t).exp(), &settings) {
            assert!(y.is_finite());
            loudest = loudest.max(y.abs());
        }
    }
    assert_eq!(CALLS.load(Ordering::Relaxed), calls, "allocated while playing");
    assert!(loudest > 0.01, "silent");
    let expected = 69.0 + 12.0 * (FREQ / 440.0).log2();
    let note = synth.playing_note().expect("no note");
    assert!((note - expected).abs() < 0.2, "played {note} instead of {expected}");
}
