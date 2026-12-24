//! Renders a WAV file through the synth (no dry), with a preset.
//! Usage: cargo run --release --bin render -- bass.wav synth.wav [preset]

use std::error::Error;

use bass_synth::presets::PRESETS;
use bass_synth::synth::BassSynth;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (input, output, name) = match args.as_slice() {
        [input, output] => (input, output, "Init"),
        [input, output, name] => (input, output, name.as_str()),
        _ => return Err("usage: render <input.wav> <output.wav> [preset]".into()),
    };
    let Some(preset) = PRESETS.iter().find(|p| p.name.eq_ignore_ascii_case(name)) else {
        let names: Vec<_> = PRESETS.iter().map(|p| p.name).collect();
        return Err(format!("unknown preset, expected one of: {}", names.join(", ")).into());
    };

    let mut reader = hound::WavReader::open(input)?;
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };

    let mut writer = hound::WavWriter::create(
        output,
        hound::WavSpec {
            channels: 2,
            sample_rate: spec.sample_rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    let mut synth = BassSynth::new(spec.sample_rate as f32);
    for frame in samples.chunks(spec.channels as usize) {
        let mono = frame.iter().sum::<f32>() / frame.len() as f32;
        for sample in synth.process(mono, &preset.settings) {
            writer.write_sample(sample * preset.synth_level)?;
        }
    }
    writer.finalize()?;
    Ok(())
}
