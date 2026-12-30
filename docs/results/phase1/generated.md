# Generated-song and inspection checks

Run `cargo run --release -p alujo-studio --example validate_songs` from the repository root. Append `-- --quick` for the 8 kHz smoke run. The executable fails on a failed check or a library lookup taking 50 ms or more.

These are local Windows results on the development ZBook. The reference laptop remains open.

## P1-16 overview size

The fixture expands a level-five project to 30 active tracks, 12 bars and three sections. It checks that every track row carries an ID, activity map and level. It also checks for tempo, key, form, revision and the warnings field.

The compact overview JSON contained **1,274 UTF-8 bytes**. This bounds the ordinary byte-pair encoding token count at 1,274 because each token consumes at least one byte. The bound applies to the overview text for this fixture. It excludes transport framing, long identifiers, large warning lists and tools' own schema text.

## P1-17 library search

During the 48 kHz run the release benchmark timed 100 calls per query to `inspect::library`, including construction of the result. The 10,000 entries consist of 40 built-in synth presets, five drum kits and 9,955 synthetic sample records. The sample role and articulation matches sit in the last two records. Each query checks the result count and, for hits, the returned data.

| Query | Purpose | Median (ms) | p95 (ms) | Maximum (ms) |
| --- | --- | ---: | ---: | ---: |
| CONTRABASS | Case-insensitive role in name and tags | 1.418 | 2.131 | 2.599 |
| sul ponticello | Tag only | 1.555 | 1.857 | 2.067 |
| synth bass | Built-in preset | 1.778 | 2.035 | 2.268 |
| absent | Full scan with no match | 1.543 | 1.970 | 2.354 |

These measurements cover the in-memory lookup. Loading a project, decoding sample data and round trips over MCP are outside the timed region.

## P1-18 generated songs

The checker uses seeds 0 through 999. Each difficulty has 200 projects, with 3, 4, 6, 10 and 16 tracks respectively. Each project has three bars in 4/4 at 120 BPM, one bar per section. The run uses four workers, each rendering one song at a time with a serial graph.

- The checker reads the answer JSON. It derives chord roots and qualities from keyboard intervals and compares them with bass roots and fifths. It checks the opening and closing tonic, scale membership, section boundaries, drum counts, note grid and instrument assignments. It also checks the supplied notes, mix, devices, clips and hash against the project.
- Each render returns a master and all dry and processed tracks. The checker rejects nonfinite samples, empty signals and incorrect frame counts. It compares the first nonzero sample of each dry track with the first written note, allowing 10 ms for the attack. It rejects masters reaching full scale.
- For tracks without inserts the checker independently reconstructs gain and pan and compares every output sample within 0.000001. For levels 1–4 the sample sum of all processed tracks must reproduce the master exactly after rounding to float32. Level five uses a nonlinear master limiter, so this summation test stops at level four.

Both runs passed all 1,000 seeds. Each processed 58,144 pitched notes, 7,800 dry tracks and 7,800 processed tracks. Generation and rendering returned no errors and the note inspector reported zero findings. The in-memory renderer has no separate warning channel.

| Rate | Peak absolute sample | Time (s) | Master digest |
| --- | ---: | ---: | --- |
| 48 kHz | 0.471968 | 76.43 | `bd1887ceeff9205d0820cee054e1facd66fbaa668bc0163a99a14983e396d727` |
| 8 kHz | 0.449205 | 12.54 | `2369cc8eecac0a1de845da75bb4b23fd84ae4a9f391974b927171847d00307d7` |

The digest is BLAKE3 over the raw PCM hash bytes of the 1,000 masters in seed order. This exercise checks generation, answer consistency, note diagnostics and offline rendering in memory. It does not run 1,000 CLI exports, validate perceived musical quality or infer all note pitches from audio.
