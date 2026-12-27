# Bass Synth

Play a mono synth with a bass guitar. An audio plugin (CLAP and VST3) that
follows the note you play, down to the low B of a 5-string, and drives two
oscillators, a filter, effects and a modulation matrix. It can also send what
you play to other instruments as MIDI.

It is an effect, not an instrument: put it on the track of your bass, before
any other effect.

## Install

There are no prebuilt binaries. You need [Rust](https://rustup.rs). On Linux,
building also needs the development packages of X11, XCB and OpenGL.

```sh
cargo build --release
cp --remove-destination target/release/libbass_synth.so ~/.clap/bass-synth.clap
```

Then rescan the plugins in your DAW. The plugin is developed on Linux with
Bitwig Studio; other systems and hosts are untested.

To try it without a DAW:

```sh
cargo run --release --features standalone
```

To apply a preset to a recording of your bass:

```sh
cargo run --release --bin render -- in.wav out.wav "Reese"
```

## First settings

1. Play hard and turn **Sensitivity** until the input meter comes close to the
   right without staying there.
2. Stop playing. If a note is still shown, raise **Gate**.
3. In the GLOBAL tab, choose how many strings your bass has. With 4, nothing
   below a drop D is taken for a note.
4. Pick a preset.

The tracker follows one note at a time, like an octaver pedal: mute each string
before the next one. In the GLOBAL tab, **Tolerant** forgives more, **Fast**
answers sooner. A **Scale** corrects wrong notes. Expect 25 to 60 ms before a note is found, low notes being the
slowest.

## Sound

- **OSC**: two oscillators with unison, FM from B to A, sub, noise, filter.
- **FX**: three-band distortion that leaves the lows clean, compressor,
  three-band EQ, chorus, reverb, in this order.
- **Modulation**: envelope follower, ADSR, two LFOs and the note. Drag a source
  onto a knob, or right-click the knob.
- **Presets**: **Save** keeps yours as JSON files, on Linux in
  `~/.local/share/bass-synth/presets/`.

### Two sounds on one neck

In the GLOBAL tab, **Split** cuts the neck in two parts. Each one plays the
current sound, a preset, or the dry bass:

- synth on the low notes and dry bass on the high ones, or the reverse;
- two presets, for example a sub below and a lead above.

To use a sound of your own, save it as a preset first. The project keeps a copy:
choose the preset again if you change it. One note plays at a time, so the two
parts take turns. The attack of each note is always heard dry when a part is
dry, since the note is not known yet.

The second output, **Dry**, carries the untouched bass.

## MIDI

In the MIDI tab, turn on **MIDI out** and route the notes of the plugin to
another instrument. In Bitwig, add a Note Receiver before that instrument and
choose the bass track as its source.

- **Split**, the same as in the GLOBAL tab, sends the low and high notes to two channels, each with its octave,
  to play two instruments. The note decides, not the string: the same note
  played on two strings goes to the same channel.
- **Bends** sends slides as pitch bend. Set the other instrument to the same
  **Range**.
- **Velocity** at zero makes every note equally loud.

## Code

The engine (`dsp`, `synth`, `neck`, `modulation`, `effects`, `midi`, `presets`,
`scale`) does not depend on the plugin framework, [nih-plug](https://github.com/robbert-vdh/nih-plug).
It neither allocates nor locks on the audio thread.
It is a crate of its own, `engine/`, which also builds without `std` for
microcontrollers:

```sh
cargo build --release -p bass-engine --no-default-features --target thumbv7em-none-eabihf
```

| To change | Look at |
|---|---|
| When a note starts, ends or repeats | `engine/src/dsp/tracker/mod.rs`, constants at the top |
| How the pitch is measured (YIN) | `engine/src/dsp/tracker/yin.rs` |
| Waveforms, filter, envelope follower | `engine/src/dsp/` |
| The order of the sound chain | `voice` in `engine/src/synth.rs` |
| Effects, one file each | `engine/src/effects/` |
| LFOs, ADSR, modulation destinations | `engine/src/modulation.rs` |
| The sound of each part of the neck | `engine/src/neck.rs` |
| Notes sent as MIDI | `engine/src/midi.rs` |
| Factory presets | `engine/src/presets.rs` |
| Knobs: range, default value, name | `src/params.rs` |
| The window | `src/ui/` |

The tests play synthetic strings through the whole synth: run them after every
change to the tracker.

```sh
cargo test --release --workspace
# The same maths as on a microcontroller:
cargo test --release -p bass-engine --no-default-features --test embedded
```

## License

GPL-3.0-or-later. The VST3 bindings used by nih-plug are GPLv3.

The hardware in `hardware/` (schematics and enclosure) is under
[CERN-OHL-S-2.0](hardware/LICENSE). It has not been built or tested yet.
