//! Bass Synth — play a mono synth with a bass guitar (CLAP + VST3).
//!
//! bass ─┬─ pitch tracker ──── oscillators ─ low-pass ─ VCA ─┬─ out
//!       ├─ envelope follower ────────────────┴──────────┘   │
//!       ├─ dry level ───────────────────────────────────────┘
//!       └─ untouched ───────────────────────────────────────── "Dry" out
//!
//! Everything runs on the audio thread, without allocation or locking.

pub mod dsp;
mod params;
pub mod presets;
pub mod synth;
mod ui;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use nih_plug::prelude::*;

use crate::params::{SynthParams, SynthStatus};
use crate::synth::BassSynth;

struct BassSynthPlugin {
    params: Arc<SynthParams>,
    status: Arc<SynthStatus>,
    synth: BassSynth,
}

impl Default for BassSynthPlugin {
    fn default() -> Self {
        Self {
            params: Arc::default(),
            status: Arc::default(),
            synth: BassSynth::new(48_000.0),
        }
    }
}

const MONO: NonZeroU32 = new_nonzero_u32(1);
const STEREO: NonZeroU32 = new_nonzero_u32(2);

const fn layout(channels: NonZeroU32, dry_out: &'static [NonZeroU32]) -> AudioIOLayout {
    AudioIOLayout {
        main_input_channels: Some(channels),
        main_output_channels: Some(channels),
        aux_input_ports: &[],
        aux_output_ports: dry_out,
        names: PortNames {
            layout: None,
            main_input: Some("Bass"),
            main_output: Some("Mix"),
            aux_inputs: &[],
            aux_outputs: if dry_out.is_empty() { &[] } else { &["Dry"] },
        },
    }
}

impl Plugin for BassSynthPlugin {
    const NAME: &'static str = "Bass Synth";
    const VENDOR: &'static str = "Cedric";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        layout(STEREO, &[STEREO]),
        layout(MONO, &[MONO]),
        // For hosts that refuse effects with several outputs.
        layout(STEREO, &[]),
        layout(MONO, &[]),
    ];

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        ui::create_editor(self.params.clone(), self.status.clone())
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl InitContext<Self>,
    ) -> bool {
        self.synth = BassSynth::new(buffer_config.sample_rate);
        true
    }

    fn reset(&mut self) {
        self.synth.reset();
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        // Untouched bass on the separate output, before the mix overwrites it.
        // Not affected by the "Dry level" knob, which only sets the main mix.
        if let Some(dry_out) = aux.outputs.first_mut() {
            for (dst, src) in dry_out.as_slice().iter_mut().zip(buffer.as_slice_immutable()) {
                dst.copy_from_slice(src);
            }
        }

        for mut frame in buffer.iter_samples() {
            let input = frame.iter_mut().map(|s| *s).sum::<f32>() / frame.len() as f32;
            let settings = self.params.next_settings();
            let wet = self.synth.process(input, &settings) * self.params.synth_level.smoothed.next();
            let dry = self.params.dry_level.smoothed.next();
            for sample in frame {
                *sample = *sample * dry + wet;
            }
        }

        let note = self.synth.playing_note().map_or(i32::MIN, |n| n.round() as i32);
        self.status.midi_note.store(note, Ordering::Relaxed);
        self.status.level.store(self.synth.level(), Ordering::Relaxed);
        ProcessStatus::Normal
    }
}

impl ClapPlugin for BassSynthPlugin {
    const CLAP_ID: &'static str = "com.cedric.bass-synth";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Play a mono synth with a bass guitar");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Stereo,
        ClapFeature::Mono,
    ];
}

impl Vst3Plugin for BassSynthPlugin {
    const VST3_CLASS_ID: [u8; 16] = *b"CedricBassSynth!";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx];
}

nih_export_clap!(BassSynthPlugin);
nih_export_vst3!(BassSynthPlugin);
