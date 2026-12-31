# Signalsmith Stretch comparison

31 December 2026 · Phase 3 development check

**Full** uses a [Rust port](../../../crates/analysis/src/audio/warp/signalsmith.rs) of the stereo processing path in [Signalsmith Stretch tag 1.4.0](https://github.com/Signalsmith-Audio/signalsmith-stretch/tree/a670068d9aeb64913331d5cc29337b19a457a7df) with the modified STFT window from [Linear tag 0.6.4](https://github.com/Signalsmith-Audio/linear/tree/de55e6a50ffcf6f8f43f649692d94691c7025151). The Stretch header's internal version array still says 1.3.2. The comparison uses the tagged source. Both MIT notices ship with the preview and are in [notices](../../../crates/analysis/notices).

The port runs during preparation. It carries phase and stereo state across warp markers, maps spectral peaks for pitch and estimates formant envelopes. It uses Alujo's FFT and arithmetic, power-of-two windows, a quarter-window hop and deterministic Philox randomness at large expansion ratios. At unity duration with unchanged pitch and formants, Alujo copies the input exactly. Attack protection is optional and was disabled for comparison. The C++ headers and executable are development inputs only.

## Measured on Windows x64

The [comparison program](../../../crates/analysis/examples/compare_stretch.rs) sent identical one-second stereo float32 signals at 48 kHz to the Rust renderer and [C++ reference](../../../tools/signalsmith_reference.cpp). The signal contains a swept sinusoid, a steady tone and short noise bursts. The reference used double precision, 4,096 frames per window, a 1,024-frame hop and latency compensation. Duration means output length as a percentage of input length.

Spectral error is the Euclidean norm of the difference of the two magnitude spectrograms divided by the reference magnitude norm. Both channels use a 2,048-point Hann window with a 512-frame hop. Residual is the energy of the PCM difference relative to reference energy in dB. Values rounded to zero or near the numerical floor do not establish identical samples.

| Duration | Pitch cents | Formant cents | Preserve | Relative spectral error | PCM residual dB |
| ---: | ---: | ---: | --- | ---: | ---: |
| 80% | 0 | 0 | off | 0.000000000 | −211.988 |
| 90% | 0 | 0 | off | 0.000023768 | −90.315 |
| 100% | 0 | 0 | off | 0.001068952 | −58.388 |
| 110% | 0 | 0 | off | 0.000000000 | −332.865 |
| 125% | 0 | 0 | off | 0.000000001 | −178.843 |
| 110% | +300 | 0 | off | 0.000000000 | −332.828 |
| 110% | +300 | 0 | on | 0.000000000 | −191.882 |
| 110% | 0 | −200 | off | 0.000000000 | −193.065 |

All eight cases passed the local regression threshold of 0.01 on this fixture. That threshold is specific to this test. A separate 48 kHz stress signal of ten isolated single-sample impulses, 4,800 frames apart starting at frame 2,400 with opposite polarity across channels, produced **0.036246** spectral error at +300 cents and **0.035605** with formant preservation. PCM residuals were +2.583 and +2.584 dB. The five time-only cases rounded to zero spectral error on that signal. Pitch shifting such attacks remains a listening priority. No preference test has been conducted.

## Reproduce

From the repo root in a Visual Studio x64 developer PowerShell, use a new output directory for each run. The unmodified upstream files in the table go under `target/ss-ref`. Verify the downloads with `Get-FileHash`.

| Relative path and source | SHA-256 |
| --- | --- |
| [signalsmith-stretch.h](https://raw.githubusercontent.com/Signalsmith-Audio/signalsmith-stretch/a670068d9aeb64913331d5cc29337b19a457a7df/signalsmith-stretch.h) | `1188667959AC19DD40C0A6ABBCE694E44705615EC4F0E8DB8AF0F1CFB4C5DEA7` |
| [signalsmith-linear/fft.h](https://raw.githubusercontent.com/Signalsmith-Audio/linear/de55e6a50ffcf6f8f43f649692d94691c7025151/fft.h) | `FB55F69AC14CDBAC66B9C76053069FF63BC36D18AF20D8C028B9ACC0AAD6516A` |
| [signalsmith-linear/stft.h](https://raw.githubusercontent.com/Signalsmith-Audio/linear/de55e6a50ffcf6f8f43f649692d94691c7025151/stft.h) | `7422FF5DDC2A017DC0587DCCE99CE5BA30A2414BC2996081F6B00D56905D9B8C` |

```powershell
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target/phase3-build'
Push-Location target/ss-ref
cl /nologo /std:c++17 /EHsc /O2 /fp:strict /I. ../../tools/signalsmith_reference.cpp /Fe:ref.exe
Pop-Location
cargo run --locked --release -p alujo-analysis --example compare_stretch -- target/ss-ref/ref.exe target/ss-ref/measurement
cargo test --locked -p alujo-kernel --features project warp
```

For listening tests, supply a local 48 kHz WAV with at least 4,096 frames. Use a fresh directory per source and listener.

```powershell
cargo run --locked --release -p alujo-analysis --example compare_stretch -- target/ss-ref/ref.exe target/ss-ref/trial1 input.wav
python tools/blind_stretch.py target/ss-ref/trial1
```

Give the listener only the `listener` folder. Keep playback gain identical across sides. Record A, B or tie and comments before opening `key.csv`. Report preferences for the five duration cases separately from pitch and formant trials. The software check verified pair generation with synthetic impulses. Human preference, real performances and a four-platform render are still open.
