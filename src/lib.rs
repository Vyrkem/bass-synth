//! Bass Synth — play a mono synth with a bass guitar (CLAP + VST3).
//!
//! bass ─┬─ pitch tracker ─── osc A (FM by B), B, sub, noise ─ drive ─ filter ─ VCA ─┬─ mix
//!       │   (distortion sits between filter and VCA, chorus after the VCA)
//!       ├─ envelope follower ─ modulation matrix (with 2 LFOs) ─┴───────┴───────┘   │
//!       ├─ dry level ───────────────────────────────────────────────────────────────┘
//!       ├─ untouched ─────────────────────────────────────────────────────────── "Dry" out
//!       └─ note converter ─────────────────────────────────────────────────────── MIDI out
//!
//! Everything runs on the audio thread, without allocation or locking.

pub mod dsp;
pub mod effects;
pub mod midi;
pub mod modulation;
mod params;
pub mod presets;
pub mod synth;
mod ui;
mod user_presets;

use std::sync::Arc;

use nih_plug::prelude::*;

use crate::params::{SynthParams, SynthStatus};
use crate::midi::{BEND_RANGE_SEMITONES, Event, MidiConverter};
use crate::synth::{BassSynth, CONTROL_INTERVAL};

struct BassSynthPlugin {
    params: Arc<SynthParams>,
    status: Arc<SynthStatus>,
    synth: BassSynth,
    midi: MidiConverter,
    sample_rate: f32,
}

impl Default for BassSynthPlugin {
    fn default() -> Self {
        Self {
            params: Arc::default(),
            status: Arc::default(),
            synth: BassSynth::new(48_000.0),
            midi: MidiConverter::new(48_000.0),
            sample_rate: 48_000.0,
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

    // Notes and pitch bends, for the "MIDI out" mode.
    const MIDI_OUTPUT: MidiConfig = MidiConfig::MidiCCs;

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
        self.sample_rate = buffer_config.sample_rate;
        self.midi.reset(self.sample_rate);
        true
    }

    fn reset(&mut self) {
        self.synth.reset();
        self.midi.reset(self.sample_rate);
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        // Untouched bass on the separate output, before the mix overwrites it.
        // Not affected by the "Dry level" knob, which only sets the main mix.
        if let Some(dry_out) = aux.outputs.first_mut() {
            for (dst, src) in dry_out.as_slice().iter_mut().zip(buffer.as_slice_immutable()) {
                dst.copy_from_slice(src);
            }
        }

        let tempo = context.transport().tempo.unwrap_or(120.0) as f32;
        let bends = self.params.midi_bend.value();
        let midi_shift = 12.0 * self.params.midi_octave.value() as f32;
        let mut settings = self.params.next_settings(0, tempo);
        for (i, mut frame) in buffer.iter_samples().enumerate() {
            if i % CONTROL_INTERVAL == 0 {
                settings = self.params.next_settings(CONTROL_INTERVAL as u32, tempo);
            }

            let input = frame.iter_mut().map(|s| *s).sum::<f32>() / frame.len() as f32;
            let mut wet = self.synth.process(input, &settings);
            if frame.len() == 1 {
                wet[0] = 0.5 * (wet[0] + wet[1]);
            }
            let wet_level = self.params.synth_level.smoothed.next();
            let dry_level = self.params.dry_level.smoothed.next();
            for (sample, wet) in frame.into_iter().zip(wet) {
                *sample = *sample * dry_level + wet * wet_level;
            }

            let note = self
                .synth
                .playing_note()
                .filter(|_| self.params.midi_out.value())
                .map(|note| note + midi_shift);
            let repeated = self.synth.repeated();
            self.midi.process(note, repeated, self.synth.level(), bends, |event| {
                context.send_event(note_event(event, i as u32));
            });
        }

        self.status.publish(&self.synth);
        ProcessStatus::Normal
    }
}

fn note_event(event: Event, timing: u32) -> NoteEvent<()> {
    match event {
        Event::On { note, velocity } => {
            NoteEvent::NoteOn { timing, voice_id: None, channel: 0, note, velocity }
        }
        Event::Off { note } => {
            NoteEvent::NoteOff { timing, voice_id: None, channel: 0, note, velocity: 0.0 }
        }
        // nih-plug expects 0..=1, with 0.5 for no bend.
        Event::Bend(semitones) => NoteEvent::MidiPitchBend {
            timing,
            channel: 0,
            value: (0.5 + 0.5 * semitones / BEND_RANGE_SEMITONES).clamp(0.0, 1.0),
        },
    }
}

/// Runs the plugin in its own window. Needs the `standalone` feature.
#[cfg(feature = "standalone")]
pub fn run_standalone() {
    nih_export_standalone::<BassSynthPlugin>();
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
