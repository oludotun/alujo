# Phase 1 project engine

Call `engine::render(project, root, true)` for the master, post-fader stems and dry inputs to each track's insert chain. Pass `false` for master only. Rendering stops at the maximum end tick of the project, clips and sections. Extend the project length to include effect tails.

## Selected exports

For CLI or MCP export with `tracks`, use the returned output paths. Project-managed selections use `exports/selection-<digest>/` derived from the project hash and export settings. Full exports keep `exports/`. Older files are preserved. Deliver only the listed audio files and their sidecars. A dry stem captures the requested strip before its own inserts, mute and fader, including any routed inputs at that tap. Selecting a group or return includes its feeds in the sound. Only named tracks receive separate stem files.

The renderer respects project mutes and solo routing on the audible path. A selected return keeps the send without the source's parallel main output. Sidechain inputs remain available for detection. A through-master stem further restricts the selection to the stem's path. A frozen plugin print must match the saved project and its routed inputs. If a selected path would require separating a combined plugin print, rendering stops with `E_IN_USE`.

A reused selection folder must contain only the expected files. Unexpected entries stop export with `E_IN_USE` and replay with `E_VERIFY`. Existing files outside the delivery are left alone. For selected exports, `stem_sum_max_error` compares the sum of all delivered non-dry stems with the master. Selecting a bus together with its inputs can produce a nonzero difference. Full exports retain the leaf-track comparison.

CLI MIDI export covers the whole project and rejects `--tracks` and `--range` before writing.

## Partial renders

The default range render starts at the beginning and trims the exact result. For a faster preview use `alujo render DIR --range 7.1.0:8.1.0 --quick` or call `engine::render_quick(project, root, stems, [start_tick, end_tick])`. The end is exclusive. The CLI and MCP report `approximate: true`. A verified export refuses quick mode.

Quick rendering starts four bars before the requested position or at the project start, whichever comes later. It follows meter changes and keeps the within-bar offset where possible. It calculates sampler playback positions, envelope levels and synth phase for held notes at that boundary. It then runs the routing graph with absolute automation times through the requested end plus device latency compensation. It stores only the requested interval, including when rendering stems through the master.

Quick mode still compiles the project events and loads referenced samples. It approximates prior pitch modulation and starts effects and filters with empty memory at the warm-up boundary. Release tails that began before that point can be missing. Use exact mode to compare PCM hashes.

## Scheduling

`Graph::compile` validates the project and compiles clip repeats, tempo positions, track outputs, sends and sidechains. Sends tap after inserts and mute, either before or after the fader. Sidechains use the post-fader signal. The graph rejects cycles. Insert latency is compensated on parallel paths including sidechains, then trimmed from outputs.

`advance` processes one block. `finish_with_workers` accepts 1–24 workers and batches up to 64 blocks per independent node. Workers process each dependency level concurrently, reuse scratch slots after their last consumer and sum inputs in stable track ID order. `finish` uses up to 24 workers from 8,192 frames, bounded by graph width and available parallelism. Offline renders reuse a process-wide Rayon pool for each requested worker count. `transfer_state` copies compatible held voices, filters and delay buffers into preallocated storage when plans reach the same processing frame and rate. Both graphs remain usable during a handover.

## Live output

`engine::Live::prepare(project, root)` compiles the same routing plan as export, prepares the assets, preallocates voices and primes complete latency blocks. It keeps one 64-frame block per scratch slot and allocates no song-length output buffers. `pull(&mut [Stereo])` consumes leftover frames across calls and pads the final fragment with zeros. At four or more independent source tracks the first level runs on persistent workers and the feeder. Each job owns its node and staging block. The feeder publishes in compiled order and runs downstream buses and the master. `Live::set_workers` requests one to eight participants including the feeder, with a default of four subject to available parallelism. The calling host can assign a platform priority in `Monitor::worker_start`. Check `fault_frame()` after a short read. A fault latches until the plan is replaced.

`alujo play DIR` opens the default CPAL output and releases the project lock before playback. The device must support float32 at the project rate with two or more channels. Linux builds need ALSA headers and `--features alujo-cli/playback`. Add `--silent` for muted device testing. The opt-in `--check` mode stores up to 32 million frames of pre-mute output in memory, renders the same revision offline after playback and fails on a PCM hash mismatch. The reported overruns count callbacks whose work exceeded the buffer duration. They cannot detect every driver underrun.

During playback, `Live::patch_mix` updates strip levels, pans and mute without rebuilding a graph. Unautomated strip transitions take five milliseconds. Solo or routing changes require recompilation. `Live::window_at` prepares an edited plan at an absolute sample and chases sounding voices directly. The host aligns it to the retiring reader, copies compatible state and crossfades. Direct chase is approximate, especially for newly added instruments or processors without prior history. It does not replace the four-bar quick preview or the verified export path.

The compiler limits expanded events to 200,000 per track and 500,000 total. It also budgets 32 million loop × note × region combinations, 32 million delay frames, 125 million stored sample frames and 500 million output frames including stems. These limits reduce resource exhaustion risk. Valid renders can still require several GB of RAM.

## Device controls

Numeric parameters live in `Device.params`. Pan runs from −1 to +1. Use 0 and 1 for switches. Track lanes support `gain_db`, `pan` and `pan_right`. The engine evaluates continuous controls every 16 frames and at intervening lane anchors, then interpolates the resulting gain matrices, filter coefficients or other continuous values in sample time. Discrete controls change at the endpoint.

Version 0.2.0 changes the audio of some projects containing automation or tempo-synchronised effects. The multi-worker cutoff sweep fixture now hashes to `0ba26f104a8f48ee467b8b5017c4d4a970e821b28bcdc0710e8eaafe12cd1216` after replacing the synth's 16-frame sample-and-hold with interpolation. The test compares the master, stems and dry tracks across 1, 2, 8 and 24 workers. Keep old receipts with their matching engine when exact reproduction depends on the previous behaviour.

### Synth

The [factory bank](../../crates/devices/src/patches.rs) has 40 voices. The original ten are bass, lead, pad, pluck, keys, organ, bell, brass, string and flute. Legacy bright, dark and soft prefixes still work with these ten. The other 30 have their own oscillator, envelope, filter and modulation settings. Use the MCP `library` tool to discover them. Device parameters override preset defaults.

- The synth supports 16 voices, `mono`, `glide_ms`, `unison` (1–7), `detune` in cents and stereo `width`.
- Oscillator controls are `shape` (0 sine, 1 saw, 2 pulse, 3 triangle), `pulse_width`, `octave`, `semitones`, `cents` and `level`. Prefix with `osc2_` or `sub_` for additional oscillators. Use `noise` and `pink` for the noise source.
- Set `attack_ms`, `decay_ms`, `sustain_db` and `release_ms`. Prefix with `filter_` for the second envelope. Set `cutoff` in Hz, `resonance` as Q, `mode` (0 low-pass, 1 high-pass, 2 band-pass, 3 notch), `slope` (12 or 24), `drive`, `key_follow` and `filter_depth` in octaves.
- Prefix `hz`, `beats`, `phase`, `retrigger`, `shape` (sine, ramp, square, triangle), `depth` and `dest` with `lfo1_` or `lfo2_`. Destinations are 0 pitch in semitones, 1 cutoff in octaves and 2 amplitude. Synced LFO phase follows integrated musical time through tempo steps and ramps, including changes during a held note.
- Active voices sample automation of `cutoff`, `resonance`, `drive`, `gain_db`, `tune` (semitones), `filter_depth` and `noise` every 16 frames. Structural voice settings take effect on new notes.

### Drums and sampler

The studio, electro, room, tape and metal kits use original algorithmic percussion under the repository licence. No third-party recordings are bundled. Use MIDI keys 36 for kick, 38 for snare and 42/46 for closed/open hats. Prefix `tune` (semitones), `decay_ms`, `cutoff`, `drive`, `choke` and `pan` with the pad number, for example `pad36_tune`.

Regions replace generated pads on mapped keys. Sampler and drum regions support key and velocity ranges, tuning in cents, gain, pan, envelope, filter, choke group and bus routing. End and loop end are exclusive frame indices. Use `loop_sustain` to exit the loop on release. Round robin indices start at 1 with 0 for normal layers. Velocity and normalized CC1 are sampled at note onset. Transposition uses a 16-tap windowed sinc interpolator.

### Inserts

All accept `mix` from 0 to 1. Delay and reverb default to 0.25, others to 1. Latency and reverb geometry/decay are fixed during graph compilation. Synced delay reads the tempo at its compensated sample position. A tempo ramp linear in musical beats evolves exponentially in seconds.

| Kind | Controls |
| --- | --- |
| eq | Eight bands with band1_hz, band1_db, band1_q and band1_type through band8. Type 0 selects a bell, 1 a low shelf and 2 a high shelf. Shelf frequency is the half-gain point in dB |
| filter | cutoff, resonance, drive, mode, slope, follow, attack_ms, release_ms |
| compressor | threshold_db, ratio, knee_db, makeup_db, rms, sidechain_hz, attack_ms, release_ms, lookahead_ms (0–10) |
| gate | threshold_db, hysteresis_db, hold_ms, range_db, attack_ms, release_ms, lookahead_ms (0–10) |
| limiter | ceiling_db, release_ms. Sample-peak detection with 5 ms lookahead |
| delay | delay_ms or beats up to 4 seconds, feedback, ping_pong, cutoff, drive, mod_ms, mod_hz |
| reverb | size, decay_s, high_decay_s, mod_ms |
| saturator | curve (0 tanh, 1 clip, 2 rational, 3 sine), drive, tone in Hz. 4× oversampling adds eight frames |
| utility | gain_db, pan, width, polarity, invert_l, invert_r, mono_hz, dc_hz |

Run `cargo test --release -p alujo-studio engine:: -- --nocapture` for the fixture measurements. The static oscillator spectra and single-note loudness span describe those fixtures only. The tests compare master and stems across 1, 2, 8 and 24 workers and pin the full-chain master and five dry drum digests.
