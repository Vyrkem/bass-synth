//! Renders a WAV file through the synth with the default settings (no dry).
//! Usage: cargo run --release --bin render -- bass.wav synth.wav

use std::error::Error;

use bass_synth::synth::{BassSynth, Settings};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        return Err("usage: render <input.wav> <output.wav>".into());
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
            channels: 1,
            sample_rate: spec.sample_rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    let mut synth = BassSynth::new(spec.sample_rate as f32);
    let settings = Settings::default();
    for frame in samples.chunks(spec.channels as usize) {
        let mono = frame.iter().sum::<f32>() / frame.len() as f32;
        writer.write_sample(synth.process(mono, &settings))?;
    }
    writer.finalize()?;
    Ok(())
}
