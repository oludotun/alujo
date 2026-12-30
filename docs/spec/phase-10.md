# Phase 10: After 1.0

**Outcome:** the features that need a stable base, or a special audience, added one at a time.
**Features:** AR-9, AR-12, MI-12, MI-13, SE-7, MX-12, MX-15, IN-11, FX-8, PL-9, IO-5, IO-6, IO-7, AI-17, UX-9, UX-10

Unlike earlier phases, this is a list of **independent projects**, each with its own gate and release. The order below is a proposal; user demand after 1.0 should decide. Specifications here are less detailed on purpose, because formats, models and laws will have changed. Each project starts by updating its section.

| Order | Project | Features | Why here |
|---|---|---|---|
| 1 | ARA 2 and pitch editing | PL-9, AR-9 | Most requested by vocal producers; Live 13 is adding ARA |
| 2 | Project import from Live and FL Studio | IO-5 | Lowers the cost of switching |
| 3 | Spectral tools | AR-12, FX-8, IN-11 | Share one spectral engine |
| 4 | Collaboration and remote | UX-9, SE-7 | Builds on the operation log |
| 5 | Singing voice | AI-17 | Completes the full rebuild |
| 6 | Film and immersive audio | IO-6, IO-7, MX-12 | One audience, shared tests |
| 7 | Notation and MIDI 2.0 | MI-13, MI-12 | – |
| 8 | Web and tablet | UX-10 | Largest unknown |
| 9 | CV output | MX-15 | Small; can be done at any time |

## Designs

### 1. ARA 2 (PL-9) and note-level pitch editing (AR-9)

- **ARA:** the host provides document, musical context (tempo, chords), region sequences, and random access to audio. The phase 3 `ClipReader` supplies the audio.
- Our plugins run in another process, but ARA expects direct calls. The ARA host part therefore lives **in the plugin host process**, with a copy of the needed project data kept current from committed batches. Audio is read through shared memory in 1-second pages.
- All parts of one ARA document must be in the same process, so grouping per plugin type is forced for ARA plugins.
- ARA state is archived per document and stored as an asset.
- **Pitch editor:** single-voice first. Detect notes and pitch curve; edit centre, drift, vibrato, formant, timing and level per note. Data is stored as a `PitchEdit` list on audio content, rendered by the phase 3 and 7 pitch code. Chords in polyphonic audio are a separate research item.

### 2. Live and FL import (IO-5)

- `.als` is compressed XML. `.flp` is an undocumented binary event format, so rely on published open research and check its licence. Do not decompile the products.
- Imported: tempo, tracks, clips, notes, warp markers, automation, routing, and plugin state for VST3. Native devices are mapped to ours only where the result can be measured; otherwise a placeholder shows the original settings.
- Loss report as in phase 9. Test with files made for this purpose in several versions.

### 3. Spectral tools

- **Shared engine:** short-time spectrum with exact reconstruction, on our FFT.
- **AR-12 Repair:** spectrogram view, box, lasso, brush and harmonic selection; attenuate, fill from surroundings, denoise with learned profile, remove clicks and hum. Edits are a list on the content, so nothing is destroyed.
- **FX-8 Effects:** freeze, blur, spectral gate, spectral delay, resonator, morph.
- **IN-11 Additive synth:** up to 512 partials per voice, resynthesis from audio, partial-level envelopes, seeded drift.

### 4. Collaboration (UX-9) and remote (SE-7)

- The log already has authors, conflicts and rebase. One peer or a small self-hosted server decides the order of batches. Others apply their own changes at once and rebase if the order differs.
- Assets transfer by hash. Presence shows cursors, selection and who is playing. Each person has their own transport, or follows someone.
- End-to-end encryption between invited users. Roles use phase 5 permission levels. Offline work becomes a branch and is merged later.
- **Remote:** a web page served by the engine on the local network after pairing by QR code: transport, mixer, clip launch, macros, recording control.

### 5. Singing (AI-17)

- Input: notes, lyrics, language, and curves for pitch, energy, breath and timing. Output is stored audio with an origin record and watermark (level D4).
- **Voices only with documented consent and pay.** The manifest carries the agreement's reference and permitted uses. No tool to clone a voice from a recording is included.
- First languages: English and one more chosen by available voice partners. Yoruba is a goal worth pursuing: it is tonal, so melody and word tones must be handled together with native speakers.
- With phase 8, state D can then include vocals sung by a different, licensed voice.

### 6. Film and immersive audio

- **IO-7 Video:** a decoding process using system codecs, one video track, frame-accurate locate, thumbnails, timecode display, export with new audio.
- **IO-6 AAF:** import and export of clips, fades, volume automation and timecode. Test against Pro Tools.
- **MX-12 Surround and Atmos:** the kernel already supports 64 channels. Add layouts up to 7.1.4, object panner, beds and objects, ADM BWF import and export, and a binaural monitor of our own. Dolby's renderer and branding need a licence, so check terms before promising "Atmos" by name.

### 7. Notation (MI-13) and MIDI 2.0 (MI-12)

- **Notation:** a view of the same notes, with separate display quantisation, voices, clefs, slurs, dynamics, lyrics and chord symbols. MusicXML import and export; PDF export with an openly licensed music font. Not a full engraving program.
- **MIDI 2.0:** Windows MIDI Services, CoreMIDI and ALSA. 16-bit velocity, 32-bit controllers, per-note controllers, device discovery, property exchange. The model already stores velocities as `f64` and per-note curves, so no format change is needed.

### 8. Web and tablet (UX-10)

- The model, operations and DSP crates compile to WebAssembly. Its basic float operations follow IEEE 754, so the same hashes are plausible; the first task tests this. Relaxed SIMD stays off.
- Web: audio in an AudioWorklet with shared memory. No third-party plugins; frozen audio plays instead.
- Tablet: iPad first, with a touch layout. App-store terms may conflict with the GPL, so this needs contributor agreement or the permissive crates with a separate UI. **Settle this legally before writing code.**

### 9. CV output (MX-15)

Modulators, notes and clock sent to DC-coupled outputs, with calibration of 1 V per octave by measuring a connected oscillator. Protect speakers: CV channels must be marked, and are never sent to the master.

## Tasks

| Task | What | Features | Needs | kLines | Done when |
|---|---|---|---|---|---|
| P10-01 | ARA host in plugin host process, data copy, paged audio | PL-9 | – | 5.0 | Two ARA plugins from different makers edit, save, reopen and render |
| P10-02 | Pitch editor, single voice | AR-9 | – | 5.0 | Unedited notes null with the source; blind test against one established tool |
| P10-03 | Live set import | IO-5 | – | 4.0 | 30 test sets: notes, tempo and clips all correct; every loss reported |
| P10-04 | FL Studio project import | IO-5 | P10-03 | 4.0 | 30 test projects with the same standard |
| P10-05 | Spectral engine and repair editor | AR-12 | – | 5.0 | Untouched regions stay bit-exact |
| P10-06 | Spectral effects | FX-8 | P10-05 | 2.5 | Phase 7 device rules met |
| P10-07 | Additive synth | IN-11 | P10-05 | 3.5 | Phase 7 device rules met |
| P10-08 | Collaboration: ordering, transfer, presence, encryption, server | UX-9 | – | 6.5 | 4 users, 200 ms delay, 10% loss: all copies reach one hash |
| P10-09 | Web remote with pairing | SE-7 | – | 2.5 | Control delay below 50 ms on local Wi-Fi; unpaired devices are refused |
| P10-10 | Singing: editor, worker, origin and consent checks | AI-17 | – | 5.0 | Lyrics understood by 90% of listeners; replay without the model |
| P10-11 | Voice partners, contracts, recording (person) | AI-17 | – | 0 | Consent and payment documented for every voice |
| P10-12 | Video track | IO-7 | – | 4.0 | Picture and sound within one frame over 2 hours |
| P10-13 | AAF import and export | IO-6 | – | 4.0 | Round trip with Pro Tools keeps positions sample-exact |
| P10-14 | Surround, objects, ADM, binaural monitor | MX-12 | – | 6.0 | ADM files pass an outside validator |
| P10-15 | Notation view, MusicXML, PDF | MI-13 | – | 8.0 | 50 MusicXML test files import; musicians can read the printed parts |
| P10-16 | MIDI 2.0 on three platforms | MI-12 | – | 3.0 | High-resolution round trip with two devices |
| P10-17 | WebAssembly build and hash test | UX-10 | – | 2.0 | Phase 0 test piece gives the native hash, or the difference is explained |
| P10-18 | Web version | UX-10 | P10-17 | 8.0 | 20-track project plays in two browsers on the reference machine |
| P10-19 | Licence decision for app stores (person) | UX-10 | – | 0 | Written legal advice |
| P10-20 | iPad version | UX-10 | P10-17, P10-19 | 10.0 | Usability test with 5 producers |
| P10-21 | CV output with calibration | MX-15 | – | 2.0 | Tuning within 2 cents over 5 octaves |

## Gate for each project

1. Its "Done when" checks pass.
2. All golden hashes and the compatibility corpus are unchanged.
3. New project data has a format version and migration.
4. Its features are available through operations, CLI and MCP.
5. It works with a screen reader, or its limits are documented.
