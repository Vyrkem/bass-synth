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
pub mod neck;
mod params;
pub mod presets;
pub mod scale;
pub mod synth;
mod ui;
mod user_presets;

use std::sync::Arc;

use nih_plug::prelude::*;

use crate::params::{SynthParams, SynthStatus};
use crate::midi::{Event, MidiConverter};
use crate::neck::{NeckSettings, NeckSynth, Patch};
use crate::presets::PRESETS;
use crate::synth::CONTROL_INTERVAL;

struct BassSynthPlugin {
    params: Arc<SynthParams>,
    status: Arc<SynthStatus>,
    synth: NeckSynth,
    /// Presets played by each part of the neck, and their versions.
    patches: [Patch; 2],
    patch_versions: [u32; 2],
    midi: MidiConverter,
    sample_rate: f32,
}

impl Default for BassSynthPlugin {
    fn default() -> Self {
        Self {
            params: Arc::default(),
            status: Arc::default(),
            synth: NeckSynth::new(48_000.0),
            patches: [Patch::from(&PRESETS[0]); 2],
            patch_versions: [0; 2],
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
            // Unnamed: nih-plug gives the output the name of the input, and JACK
            // refuses two ports with the same name.
            main_input: None,
            main_output: None,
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
        self.synth = NeckSynth::new(buffer_config.sample_rate);
        // Also called after a project is loaded.
        self.params.prepare_parts();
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
        let midi_on = self.params.midi.on.value();
        let split = self.params.neck.split_at();
        let midi_settings = self.params.midi.settings(split);
        let parts = &self.params.neck.parts;
        for (i, part) in parts.iter().enumerate() {
            part.update(&mut self.patches[i], &mut self.patch_versions[i]);
        }
        let neck = NeckSettings {
            split,
            sounds: [parts[0].sound.value(), parts[1].sound.value()],
            patches: self.patches,
            tempo,
        };
        for (i, mut frame) in buffer.iter_samples().enumerate() {
            if i % CONTROL_INTERVAL == 0 {
                let settings = self.params.next_settings(CONTROL_INTERVAL as u32, tempo);
                self.synth.configure(&settings, &neck);
            }

            let input = frame.iter_mut().map(|s| *s).sum::<f32>() / frame.len() as f32;
            let wet_level = self.params.synth_level.smoothed.next();
            let mut wet = self.synth.process(input, wet_level);
            if frame.len() == 1 {
                wet[0] = 0.5 * (wet[0] + wet[1]);
            }
            let dry_level = self.params.dry_level.smoothed.next();
            let dry_level = dry_level + (1.0 - dry_level) * self.synth.dry_boost();
            for (sample, wet) in frame.into_iter().zip(wet) {
                *sample = *sample * dry_level + wet;
            }

            let synth = self.synth.main();
            let note = synth.playing_note().filter(|_| midi_on);
            let repeated = synth.repeated();
            self.midi.process(note, repeated, synth.level(), &midi_settings, |event| {
                context.send_event(note_event(event, i as u32));
            });
        }

        self.status.publish(self.synth.main());
        ProcessStatus::Normal
    }
}

fn note_event(event: Event, timing: u32) -> NoteEvent<()> {
    match event {
        Event::On { channel, note, velocity } => {
            NoteEvent::NoteOn { timing, voice_id: None, channel, note, velocity }
        }
        Event::Off { channel, note } => {
            NoteEvent::NoteOff { timing, voice_id: None, channel, note, velocity: 0.0 }
        }
        // nih-plug expects 0..=1, with 0.5 for no bend.
        Event::Bend { channel, amount } => {
            NoteEvent::MidiPitchBend { timing, channel, value: 0.5 + 0.5 * amount }
        }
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
