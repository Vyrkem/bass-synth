//! The engine behind a few C functions, for the firmwares.

#![no_std]

extern crate alloc;

use alloc::boxed::Box;
use core::alloc::{GlobalAlloc, Layout};
use core::ffi::{c_char, c_void};

use bass_engine::effects::{ChorusSettings, CompressorSettings, DistortionSettings, EqSettings, ReverbSettings};
use bass_engine::presets::PRESETS;
use bass_engine::synth::{BassSynth, Settings};

unsafe extern "C" {
    fn k_aligned_alloc(align: usize, size: usize) -> *mut c_void;
    fn k_free(ptr: *mut c_void);
    fn bass_panic() -> !;
}

struct ZephyrHeap;

// SAFETY: left to the heap of Zephyr, which honours the alignment. It wants at
// least the alignment of a pointer.
unsafe impl GlobalAlloc for ZephyrHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { k_aligned_alloc(layout.align().max(4), layout.size()).cast() }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, _: Layout) {
        unsafe { k_free(ptr.cast()) }
    }
}

#[global_allocator]
static HEAP: ZephyrHeap = ZephyrHeap;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { bass_panic() }
}

pub struct Bass {
    synth: BassSynth,
    settings: Settings,
}

/// The factory presets, then the heaviest of them with every effect on.
#[unsafe(no_mangle)]
pub extern "C" fn bass_count() -> usize {
    PRESETS.len() + 1
}

/// Copies the name, cut to `len - 1` bytes.
///
/// # Safety
/// `out` must have room for `len` bytes, at least one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bass_name(index: usize, out: *mut c_char, len: usize) {
    let name = PRESETS.get(index).map_or("Neuro + all FX", |preset| preset.name);
    let used = name.len().min(len - 1);
    unsafe {
        core::ptr::copy_nonoverlapping(name.as_ptr().cast(), out, used);
        *out.add(used) = 0;
    }
}

/// Compensates for the loudness differences between presets.
#[unsafe(no_mangle)]
pub extern "C" fn bass_level(index: usize) -> f32 {
    PRESETS.get(index).map_or(0.376, |preset| preset.synth_level)
}

#[unsafe(no_mangle)]
pub extern "C" fn bass_new(index: usize, sample_rate: f32) -> *mut Bass {
    let settings = match PRESETS.get(index) {
        Some(preset) => preset.settings,
        None => {
            let neuro = PRESETS.iter().find(|p| p.name == "Neuro Reese").unwrap_or(&PRESETS[0]);
            let s = neuro.settings;
            Settings {
                distortion: DistortionSettings { on: true, ..s.distortion },
                compressor: CompressorSettings { on: true, ..s.compressor },
                eq: EqSettings { on: true, ..s.eq },
                chorus: ChorusSettings { on: true, ..s.chorus },
                reverb: ReverbSettings { on: true, ..s.reverb },
                ..s
            }
        }
    };
    Box::into_raw(Box::new(Bass { synth: BassSynth::new(sample_rate), settings }))
}

/// # Safety
/// `bass` comes from `bass_new`; `input` holds `len` samples, `out` twice as many.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bass_process(bass: *mut Bass, input: *const f32, out: *mut f32, len: usize) {
    let bass = unsafe { &mut *bass };
    let input = unsafe { core::slice::from_raw_parts(input, len) };
    let out = unsafe { core::slice::from_raw_parts_mut(out, 2 * len) };
    for (&x, frame) in input.iter().zip(out.chunks_exact_mut(2)) {
        frame.copy_from_slice(&bass.synth.process(x, &bass.settings));
    }
}

/// Note being played, in hundredths of a semitone; -1 if none.
///
/// # Safety
/// `bass` comes from `bass_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bass_note(bass: *const Bass) -> i32 {
    unsafe { &*bass }.synth.playing_note().map_or(-1, |note| (note * 100.0) as i32)
}

/// # Safety
/// `bass` comes from `bass_new`, and is not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn bass_free(bass: *mut Bass) {
    drop(unsafe { Box::from_raw(bass) });
}
