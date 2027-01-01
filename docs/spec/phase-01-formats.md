# Headless import and MIDI reference

Use `alujo import song/ file --json`. The report gives the new track, clip and asset IDs, region count and a tally of ignored input by name or identifier. The project keeps imported files in `originals/` and decoded stereo float WAVs in `assets/`, indexed by the hash of PCM at the project rate. Repeated imports reuse matching PCM. A rejected import leaves the project model unchanged. Content-addressed files may remain for later cleanup.

WAV, RF64, AIFF, FLAC, MP3 and Ogg/Vorbis audio imports create an audio track and clip at tick zero. Alujo includes [native codecs](../results/phase1/codecs.md) for compressed imports and FLAC export. Sampler banks create instrument tracks without clips. To audition one, create a note clip on a returned track. Keep samples you have permission to use and record their licences before distributing the project.

## Sharing and collecting audio

Imports always put a playable WAV in the project's own `assets/` folder. On filesystems supporting hard links, projects on the cache volume can share storage for identical PCM. Each cache hit is checked against the expected sample rate, frame count and PCM hash. Cache misses publish a completed WAV. A bad cache entry, a different volume, missing permissions or unavailable hard links leave a private project file. The user's source files and the preserved copies in `originals/` are never linked into the cache.

Treat hashed WAVs as immutable. An external program that edits a shared file in place can affect several projects. Deleting a cache entry only removes its directory entry. Each project remains playable after the cache is removed or the project folder is copied to another computer.

| Platform | Default cache location |
| --- | --- |
| Windows | `%LOCALAPPDATA%\alujo\pcm-v1` |
| macOS | `~/Library/Caches/alujo/pcm-v1` |
| Linux | `$XDG_CACHE_HOME/alujo/pcm-v1` or `~/.cache/alujo/pcm-v1` |

Set `ALUJO_CACHE_DIR` to an absolute directory on the same volume as your projects to override the default. Alujo uses the `pcm-v1` subdirectory. Set it to `off` to disable sharing for new imports. Existing hard links remain in place until collected. The cache stores decoded audio only. Imports still decode and resample the source to establish its identity.

Run `alujo collect song/ --json` before modifying files independently or archiving a project. The command verifies retained originals, plugin state and frozen audio referenced anywhere in the journal, including undo and redo. It copies each referenced WAV to a private file in the project. It checks the staged copy before replacing the local directory entry. A missing WAV can be restored from the cache. A changed local WAV, a missing original or a failed hash check produces an error. Restore changed or missing originals from backup. Collection is atomic per WAV, so an interrupted run can leave some files already detached. Run it again to finish.

The result counts `assets`, unique `originals`, WAVs `restored` from cache, and WAV `bytes` copied. The project revision and hash stay unchanged. Collection leaves unreferenced files alone.

## Checking a backup

Close the project. Keep an independent file manifest and copy the entire directory, including the journal, originals and recording folders. Run `alujo check-backup song/ --json` on a restored copy before opening it. This read-only command checks the journal chain, replays all revisions, compares an existing snapshot to its revision and verifies referenced media by digest. It checks finalized version 2 raw takes, including archived and unplaced takes. Missing, incomplete or damaged inputs and unverifiable legacy takes need investigation on a separate copy.

Compare the returned revision, project hash, journal checksum, snapshot revision, media counts, raw take count and recordings hash with the source. Review `stale_prints` before rendering and investigate any `stopped_takes` flagged by the writer. The command never repairs files. An independent manifest is still needed to detect an entire unregistered take folder missing from the backup. See [restore checks and limits](../results/phase3/portability-fixes.md).

`alujo replay song/ --json` also checks historical project media. It can recover a torn journal or rebuild the snapshot, and it does not check raw recording folders. Receipt verification remains specific to an export.

## Note text

Use the [F6 grammar](foundations.md#note-text). Pitches span C-1 through G9 with sharps and flats. The printer normalizes flats to sharps. A tie requires every pitch in the tied chord to continue in the next event, which may add new notes. Continued notes retain their attack velocity. A parse error identifies the bar. Use JSON for expression, independent overlapping note lengths or velocities, and durations outside the grammar. Text takes a fixed bar size, so split a passage at meter changes.

## Standard MIDI Files

Import accepts [SMF](https://www.loc.gov/preservation/digital/formats/fdd/fdd000119.shtml) format 0 or 1 with PPQ timing. Each track/channel containing notes or controllers becomes an instrument track. Channel 10 uses drums. Supported data include notes and releases, controller points, track names, tempo, time signatures, major/minor key signatures and markers. Present conductor maps replace their project counterparts. Source ticks round to 15,360 PPQ. Repeated keys pair with note-offs in first-in order. The report counts unsupported events such as program changes, pitch bend, pressure and SysEx. Format 2 and SMPTE division are rejected.

Use `alujo export song/ -o performance.mid` with a new filename. One sounding MIDI part uses format 0. Multiple parts use format 1 with a conductor track. Export expands clip loops, offsets and transposition. It samples linear tempo ramps every sixteenth of a quarter note. MIDI cannot reproduce the project mix, rendered samples, note expression or effect chains. Note chances are exported as written notes. Other scales use a major key signature. Controller points are stored and exported, with CC1 available to the sampler at note onset.

## SFZ

The [SFZ opcode reference](https://sfzformat.com/misc/all_opcodes/) defines the units and spellings. Use a UTF-8 definition with local samples under its directory. Absolute paths, traversal and symlinks to external files are rejected. Includes and macros are ignored. Global, master, group and region settings inherit in that order. The control header can provide a default sample directory.

| Function | Supported opcodes |
| --- | --- |
| File and placement | `default_path`, `sample`, `offset`, `end` |
| Pitch | `key`, `lokey`, `hikey`, `pitch_keycenter`, `pitch_keytrack`, `transpose`, `tune` |
| Layers and sequencing | `lovel`, `hivel`, `seq_length`, `seq_position` |
| Level and filtering | `volume`, `pan`, `cutoff` |
| Amplitude | `ampeg_attack`, `ampeg_decay`, `ampeg_sustain`, `ampeg_release` |
| Looping | `loop_mode`, `loop_start`, `loop_end` |

Use contiguous one-based sequence positions for each key/velocity range. The reader checks positions against the declared sequence length. Playback cycles through the highest matching position. Sparse groups and independent sequence counters are unsupported. Loop modes are `no_loop`, `loop_continuous` and `loop_sustain`. Explicit end points are inclusive and converted to exclusive frame indices before resampling. Embedded WAV loop metadata is ignored.

## SoundFont 2

The [SoundFont specification](https://www.polyphone.io/doc/files/sf_specifications_v2.04.pdf) defines the preset, instrument and sample tables. Each playable preset creates a sampler track labelled with its bank and program. The reader resolves global and local zones, intersects key and velocity ranges, adds preset offsets, and reads embedded 16-bit PCM or 24-bit PCM with a low-byte plane. Left and right sample zones get corresponding default pans. ROM and compressed banks are unsupported.

Supported generator IDs are 0–4, 8, 12, 17, 34, 36–38, 41, 43–45, 48, 50–54 and 56–58. These cover routing to instruments and samples, bounds and loops, key and velocity selection, amplitude envelope, attenuation, tuning, pan, filter cutoff and exclusive class. Linear velocity and modulation wheel sources can target attenuation and coarse or fine tuning. Amount sources, non-linear transforms and other modulation destinations are reported as ignored. Native envelopes, filters and velocity response determine the sound. Exact playback equivalence with other SoundFont engines has not been established.

## Test coverage

Run `cargo test --locked -p alujo-formats --lib formats`. The [generated fixtures](../../crates/formats/src/formats/fixtures.rs) cover both MIDI formats, malformed inputs, deduplication, resampling and sampler playback at key and velocity boundaries. The SFZ test checks relative level across round-robin positions and sustain release. The SF2 test uses opposite-polarity sample data to identify which velocity layer actually played. These checks use synthetic fixtures and do not establish compatibility with arbitrary third-party banks.


The cache tests inject private scratch directories. They check sharing between two projects, independent storage after collection, recovery from a missing WAV, refusal to replace changed data, fallback when the cache is unavailable, and rendering after relocation without the source or cache. The Windows release CLI also replayed two temporary projects at the same revision and project hash after collection, recovery of a deleted fixture WAV, removal of the source and cache, and relocation of one project.
