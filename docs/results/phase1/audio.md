# Phase 1 audio validation

On 30 December 2026 the Windows release build passed 15 audio tests, including three optional FFmpeg tests. [Tests](../../../crates/analysis/src/audio/checks.rs) and [resampler checks](../../../crates/analysis/src/audio.rs) run from the repository root.

```sh
cargo test --locked --release -p alujo-analysis --lib audio:: -- --include-ignored
cargo run --locked --release --manifest-path tests/audio-reference/Cargo.toml
```

The first command needs FFmpeg with FLAC, MP3 and Ogg Vorbis support on PATH. This run used FFmpeg 8.1.1. Omit `-- --include-ignored` to run the 12 native tests alone.

## Meter results

The [test-only runner](../../../tests/audio-reference/src/main.rs) compares integrated loudness against [ebur128 0.1.11](https://docs.rs/ebur128/0.1.11/ebur128/). Its dependencies are outside the product workspace. Each run generates five stereo signals at 44.1, 48 and 96 kHz and four more at 48 kHz. The maximum absolute integrated loudness difference across those 19 comparisons was below 0.000001 LU. See the [full measurements](audio-reference.tsv).

- The four stepped tone sequences follow [EBU Tech 3342, Table 1](https://tech.ebu.ch/docs/tech/tech3342.pdf). Both implementations reported ranges of 10, 5, 20 and 15 LU respectively.
- A separate short gating stress signal produced different loudness ranges. At 48 kHz, Alujo measured 8.74605 LU and the reference measured 4.76939 LU. Alujo samples three-second windows every 100 ms per [Tech 3342 §3.1](https://tech.ebu.ch/docs/tech/tech3342.pdf). [The reference implementation](https://docs.rs/ebur128/0.1.11/src/ebur128/ebur128.rs.html) advances one second between these windows. Integrated loudness agreed on that stimulus.
- **P1-06 remains open for the official test files.** Access to the [EBU archive](https://tech.ebu.ch/publications/ebu_loudness_test_set) returned HTTP 403 in this environment. The synthetic tests establish no official compliance. To compare locally available mono or stereo files, append `-- path/to/first.wav path/to/second.wav` to the runner command. It checks the integrated delta against 0.1 LU and prints the separate range values. Mono input is duplicated into stereo.

The [meter](../../../crates/analysis/src/audio/meter.rs) applies stereo K weighting and integrated gating per [ITU-R BS.1770](https://www.itu.int/rec/R-REC-BS.1770/en). Reports include the maximum 400 ms and 3 s readings, loudness range, sample peak and a four-phase interpolated peak estimate. A tapered quarter-rate test signal had a sample peak near −3.01 dBFS and an interpolated peak within 0.1 dB of 0 dBTP. A signal without any accepted 400 ms block reports `gated_blocks=0` and a finite display floor of −160 LUFS.

The loudness loop matched a −14 LUFS target within 0.2 LU on a generated alignment tone. It allows four correction passes, limits gain above the original peak headroom to 6 dB and reports `target_met=false` for an unattainable target. The true-peak check applies before quantization. Check the separate decoded-output measurements on the export receipt for final values.

## Formats and analysis

- Native readers handle 8/16/24/32-bit PCM WAV and AIFF, float32/64 WAV and RF64. Inputs must be mono or stereo at 8–384 kHz, at most 512 MiB on disk and at most 512 MiB of decoded stereo float32. See [native compressed audio checks](codecs.md) for MP3, Ogg/Vorbis and FLAC. Export supports 16/24-bit WAV, RF64, AIFF and FLAC, plus float32 WAV and RF64.
- Integer export uses seeded triangular dither when reducing precision. Already aligned input preserves the integer grid. Independent FFmpeg decoding of the test WAV, RF64 and AIFF files reproduced the exact 24-bit PCM. FLAC checks covered both integer depths. Lossy format checks used generated tones and tested rate, approximate duration and loudness.
- A complex 4,096-point tone test checked the forward spectrum and inverse transform below −120 dB error. A downsampling test checked attenuation of an 18 kHz tone at 24 kHz output, and impulse and DC checks exercised conversion from 44.1 to 48 kHz.
- Analysis uses 4,096-frame Hann windows with 50% overlap. It reports third-octave energy, a fitted tilt, side-energy width by band, correlation and mono loss. The pairwise masking heuristic locates the strongest energy overlap in 24 Bark bands. Tests found planted clipping, opposite polarity and a coincident pair of tracks. A masking finding suggests a passage to audition.
