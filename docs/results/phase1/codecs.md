# Native codec checks

Alujo imports MP3, native FLAC and Ogg/Vorbis with Symphonia 0.6.1. It exports stereo FLAC at 16 or 24 bits with flacenc 0.5.1. The installed CLI and normal tests run without FFmpeg. An independent comparison uses FFmpeg only in optional tests.

## What is verified

Imports store the decoded, resampled audio as stereo float32 WAV. The PCM hash identifies that asset. Rendering and replay read the stored samples. The identity guarantee starts with those samples. Different MP3 and Vorbis decoders can differ slightly in rounding or the amount of padding removed.

FLAC uses the same seeded triangular dither and quantizer as integer WAV. Encoding writes one 4,096-frame block at a time and finalizes the sample count and FLAC checksum before replacing the destination. At rates above 96 kHz, the encoder emits frames that inherit the sample rate from STREAMINFO. Alujo checks the rate code of every such frame and writes the requested 20-bit rate into STREAMINFO. This accommodates the rate limit of flacenc's stream constructor without resampling.

On Windows x64, all 12 native audio tests passed with the test process's PATH limited to System32. The end-to-end test imported both lossy fixtures, checked the stored WAV hashes, verified a FLAC master and two stems against a fresh render, and rejected a damaged master.

All three optional comparisons passed with FFmpeg 8.1.1. At both 48 and 192 kHz, 16- and 24-bit FLAC reproduced the exact quantized samples in both directions. FFmpeg decoded the native exports and Alujo decoded independently encoded FLAC. Native tests also cover signed extremes, a one-sample signal, a partial final block, a truncated stream and a bad FLAC checksum.

| Input test signal | Alujo frames | FFmpeg frames | Maximum absolute difference | RMS difference |
| --- | ---: | ---: | ---: | ---: |
| 44.1 kHz mono MP3 | 8,820 | 8,820 | 0.000000231 | −144.50 dBFS |
| 48 kHz stereo Ogg/Vorbis | 12,000 | 11,872 | 0.000000075 | −158.39 dBFS |

The table compares overlapping frames starting at zero. FFmpeg emitted 128 fewer tail frames on the 250 ms Vorbis signal. Alujo returned the full duration. These figures compare decoders on the same encoded data. They do not measure lossy encoding quality.

## Boundaries

- Local files must fit within 512 MiB. Decoded stereo PCM has a separate 512 MiB limit. Both the declared frame count, when present, and the running decoded count are checked. These limits cover data size, not total process memory.
- Only mono and stereo are supported at 8–384 kHz. Mono is duplicated. Sample rate and channel count must remain stable. Ogg support is for Vorbis. A chained stream requiring decoder reset is rejected.
- The decoder verifies FLAC's embedded checksum when available. Lossy formats have no equivalent end-to-end PCM checksum.
- Symphonia and its selected component crates are MPL-2.0. The licence exceptions in `deny.toml` name those packages individually. flacenc is Apache-2.0. The source versions are pinned in the workspace and the separate loudness oracle lockfile.

## Reproduce

```sh
cargo test --locked -p alujo-analysis --lib audio::
cargo test --locked -p alujo-analysis --lib audio:: -- --ignored --nocapture
cargo deny --locked --all-features check
```

The second command requires FFmpeg with FLAC, libmp3lame and libvorbis. The small fixtures under `crates/analysis/src/audio/fixtures` are synthetic calibration signals. To generate equivalent inputs in an empty directory, run the following commands.

```sh
ffmpeg -f lavfi -i 'sine=frequency=997:sample_rate=44100:duration=0.20' -map_metadata -1 -c:a libmp3lame -b:a 96k -bitexact mono.mp3
ffmpeg -f lavfi -i 'aevalsrc=0.2*sin(2*PI*997*t)|0.1*cos(2*PI*619*t):s=48000:d=0.25' -map_metadata -1 -c:a libvorbis -q:a 4 -bitexact stereo.ogg
```
