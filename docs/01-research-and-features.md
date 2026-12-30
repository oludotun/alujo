# Alujo: research and feature catalogue

Research date: 30 December 2026. Star counts and versions were read that day and will drift.
The build plan is in [02-implementation-plan.md](02-implementation-plan.md).

## 1. What the research changes

1. **The original working name was taken, so the project is now called Alujo.** [OpenStudio](https://github.com/sdevil7th/OpenStudio) is already an open-source DAW (AGPL-3.0, C++/JUCE with a React UI, v0.1.09, Windows/macOS/Linux) that describes itself as local-first with AI tools. "OPENSTUDIO" is also a [registered US trademark](https://uspto.report/TM/85117785) for [building-energy software](https://www.osti.gov/biblio/code-4561), renewed in 2022.
2. **"Open-source DAW with an MCP server" is no longer a differentiator.** Section 3 lists nine recent AI-oriented open-source DAWs. The READMEs of seven of them advertise MCP support, and more exist.
3. **Incumbents are adding assistants, but narrow ones.** FL Studio's Gopher can now act on a project. The Verge found in July 2026 that it [could not draw automation, insert notes in melodic tracks or pick plugin presets](https://www.theverge.com/tech/963052/fl-studio-2026-music-daw-ai-chatbot). Ableton's Extensions SDK has [no transport control, third-party plugin loading or automation curves](https://github.com/ulm0/ableton-live-mcp).
4. **Reproducibility is the opening, and it is partly contested.** Yeban already gates its offline renders on a hash, and MaxDaw's README says the same project always renders the same result. I found no project that covers all four of: identical output across operating systems, third-party plugins, AI-model output, and replay of the whole session. That combination is the position this plan takes.
5. **Rebuilding a finished song is partly solved.** Services already turn a song into stems plus MIDI in a DAW project. Recovering the actual sounds, drum hits and mix as editable devices is still research. Section 5 sets out what is realistic.

## 2. Commercial reference products

| Product | State in December 2026 | What to learn from it |
|---|---|---|
| Ableton Live | [12.4.17](https://www.ableton.com/en/release-notes/live-12/) is current. [Live 13](https://www.ableton.com/en/blog/live-13-is-coming) is in public beta, due early 2027 | Session View, Racks and Macros, warping, MIDI Tools. Live 13 adds a step sequencer, ARA 2, Capture Automation and mixer device slots |
| FL Studio | [2026.2](https://www.image-line.com/fl-studio/release), 1 December 2026 | Channel Rack, patterns, piano roll speed, Patcher. Adds 6-stem separation and 25 effect slots per track |
| Logic Pro | [12.3](https://support.apple.com/guide/logicpro/whats-new-in-logic-pro-12-lgcp022a8b80/mac), Apple only | Session Players that follow a Chord Track, Chord ID, Flashback Capture, Mastering Assistant, Atmos |
| Bitwig Studio | [6](https://www.bitwig.com/stories/on-another-level-bitwig-studio-6-is-out-now-416/) | Modulate anything, automation clips, clip aliases, project key signature, plugin sandboxing |
| REAPER | [7.x](https://www.reaper.fm/?which=7) | Routing depth (128 channels per track), razor edits, swipe comping, FX containers, scripting |
| Cubase | [15](https://www.steinberg.net/cubase/new-features/new-in-15/) | Expression maps, chord tools, scoring, modulators, DAWproject support |
| Pro Tools | [2026.11](https://www.avid.com/resource-center/whats-new-in-pro-tools-202611) | Recording and editing discipline, local stem separation, new Extensions format |
| Suno Studio | [2.0](https://suno.com/blog/studio-2), browser, subscription | Chat-driven generation next to MIDI and automation. No VST or AU support |

## 3. Open-source landscape

Established projects:

| Project | Stars | Licence, stack | Notes |
|---|---|---|---|
| [LMMS](https://github.com/LMMS/lmms) | 10,908 | GPL-2.0, C++ | Pattern workflow |
| [Ardour](https://github.com/Ardour/ardour) | 5,571 | GPL, C++ | Strongest recorder. [9.0](https://ardour.org/news/9.0.html) added clip recording and piano roll windows. ARA was [judged very complex and deferred](https://www.kvraudio.com/forum/viewtopic.php?start=60&t=627719) |
| [Zrythm](https://github.com/zrythm/zrythm) | 3,260 | C++ | 2.0 in pre-release |
| [openDAW](https://github.com/andremichelle/openDAW) | 2,608 | AGPL-3.0, TypeScript and Rust | Browser-based, by choice does not generate music |
| [Tracktion Engine](https://github.com/Tracktion/tracktion_engine) | 1,522 | GPL-3.0 or commercial, C++ | Engine library, needs JUCE |

Recent and closest to this idea:

| Project | Stars | Licence, stack | Overlap |
|---|---|---|---|
| [Nota](https://github.com/nota-daw/nota) | 1,191 | AGPL-3.0, C# | Session, Arrangement and Modular views, local assistant, ACE-Step generation |
| [Synkopa](https://github.com/miskibin/synkopa) | 452 | AGPL-3.0, Rust | FL-style workflow, CLI that agents can drive |
| [MAGDA](https://github.com/Conceptual-Machines/magda-core) | 294 | GPL-3.0, C++/JUCE | Built-in agents, embedded llama.cpp |
| [Suhina](https://github.com/suhina-daw/suhina-daw) | 197 | GPL-3.0, Rust/egui | Live-style workflow. Every action is a command shared by UI, CLI and MCP. Pre-alpha, about 2,700 commits since October |
| [Tsov](https://github.com/luolianst/tsov) | 85 | AGPL-3.0, Python | Chat or MCP arranging |
| [OpenStudio](https://github.com/sdevil7th/OpenStudio) | 55 | AGPL-3.0, C++/JUCE | Local generation, stems, pitch editing |
| [Yeban](https://github.com/gradetwo/yeban) | 9 | GPL-3.0, Rust/Slint | 62 MCP tools and [hash-gated deterministic rendering](https://deepwiki.com/gradetwo/yeban/5.4-render-digests-benchmarks-and-golden-parity). The gate compares runs on the same platform and toolchain (that detail comes from an AI-generated wiki, so confirm it in the code) |
| [MaxDaw](https://github.com/felipemmax/MaxDaw) | 0 | AGPL-3.0, C++/JUCE | Command registry shared by CLI, MCP and GUI, six MCP tools, render analysis, pinned comments. Windows only, created 20 December |
| [unidaw](https://github.com/unihad/unidaw) | 1 | AGPL-3.0, Tracktion Engine | Headless daemon, branching song tree, Linux only |

Treat stars as weak evidence. GitHub's `daw` topic currently contains a cluster of near-identical repositories named after commercial plugins, all with about 710 stars, which looks like manipulation. Do not download from those.

**Conclusion.** An MCP server and a command layer are the entry ticket. The project has to win on trust (reproducible, reviewable, reversible AI work) and on the quality of the human UI.

## 4. Building blocks and their licences

| Need | Candidate | Licence | Verdict |
|---|---|---|---|
| CLAP hosting | [clack-host](https://github.com/prokopyl/clack) 0.2 | MIT or Apache-2.0 | Use |
| VST3 | [VST 3 SDK 3.8](https://www.steinberg.net/press/2025/vst-3-8/) | MIT since October 2025 | Use |
| Combined host | [plughost](https://crates.io/crates/plughost) 0.7 | MIT or Apache-2.0 | Evaluate. Out-of-process already, but three months old and no Intel Mac |
| Audio I/O | [cpal](https://github.com/RustAudio/cpal) | Apache-2.0 | Start here, replace per platform where it falls short |
| ASIO | [ASIO SDK](https://www.steinberg.net/developers/asiosdk-open/) | GPLv3 option | Optional module. A build that includes it is GPLv3 |
| Windows MIDI | [Windows MIDI Services](https://blogs.windows.com/windowsexperience/2026/02/17/making-music-with-midi-just-got-a-real-boost-in-windows-11/) | Built into Windows 11 | Use for MIDI 2.0 later |
| Time-stretch | [signalsmith-stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch) | MIT | Port to Rust with our own maths; the C++ version cannot guarantee identical output across platforms. [Rubber Band](https://github.com/breakfastquay/rubberband) is GPL |
| Exchange format | [DAWproject](https://github.com/bitwig/dawproject) 1.0 | MIT | Use. Bitwig, Cubase and Studio One support it |
| Pitch/ARA | [ARA SDK](https://github.com/Celemony/ARA_SDK) | Apache-2.0 | After 1.0, large task |
| App framework | JUCE 8 | AGPLv3 or commercial | Not used, see plan section 3 |

AI models. **Code licence and weights licence are separate questions.**

| Task | Model | Weights | Verdict |
|---|---|---|---|
| Song and clip generation | [ACE-Step 1.5](https://huggingface.co/ACE-Music/Ace-Step1.5) | MIT, under 4 GB VRAM | Default optional download |
| Short clips and effects | Stable Audio 3 Small/Medium | [Free under US$1M revenue](https://soundgen.ai/ai-music-models) | User opts in and accepts the terms |
| Live jamming | [Magenta RealTime](https://huggingface.co/google/magenta-realtime) v1 | CC-BY-4.0 | Later |
| Stem separation | HTDemucs, BS-RoFormer | **Unclear.** Demucs' author said the weights [are not under MIT](https://github.com/facebookresearch/demucs/issues/327); both were trained on non-commercial MUSDB18 data | Never bundle. User-initiated download with a notice. Look for a clean model |
| Audio to MIDI | [Basic Pitch](https://github.com/spotify/basic-pitch) | Apache-2.0 | Use |
| Many-instrument transcription | [MuScriptor](https://huggingface.co/MuScriptor/muscriptor-large) | CC BY-NC 4.0 (code MIT) | Best open model found. Non-commercial, so user-initiated download only |
| Many-instrument transcription | [YourMT3+](https://github.com/mimbres/YourMT3/issues/22) | Apache-2.0, but the author will not confirm commercial use because of training data | Fallback with the same notice |
| Prompted separation | [SAM Audio](https://github.com/facebookresearch/sam-audio) | SAM License: custom terms, redistribution allowed under the same licence | Evaluate for instruments beyond the usual stems |
| Open-ended separation | [MuS3D](https://github.com/REMUS-Aalto/Mus3D) | CC BY 4.0 on the model page; parts derived from SAM Audio fall under the SAM License | Evaluate. Its paper tests 10-second segments only |
| Drum separation | [LarsNet](https://github.com/polimi-ispl/larsnet) | CC BY-NC 4.0; its training dataset is CC BY 4.0 | Do not bundle. The dataset could train a clean replacement |
| Song sections | [All-In-One](https://github.com/openmirlab/all-in-one-infer) | CC BY-NC-SA 4.0 (code MIT) | Do not bundle |
| Beat tracking | Beat This! | MIT, per a secondary source | Use after checking the weights licence |
| Beat tracking | madmom | Non-commercial model files | Avoid |
| Watermarking | [AudioSeal](https://github.com/facebookresearch/audioseal) | MIT | Use for generated audio |

## 5. Rebuilding a finished song: what is possible

A finished song is a sum of many processed sounds, usually squeezed through a limiter. Different settings can produce the same sound, so the original project **cannot be recovered with certainty**. The realistic goal is an editable project that sounds close and says where it is guessing.

| Part | Today | Evidence |
|---|---|---|
| Tempo, key, chords, sections | Good on steady music, weaker on free tempo | Offered by existing products |
| Main stems (vocals, drums, bass, other) | Good, with audible artefacts | Standard in current DAWs |
| Every instrument on its own | Improving, not reliable | [MuS3D](https://arxiv.org/abs/2609.30912) finds instruments without being told what is there, but still misses or mislabels some |
| Notes from a full mix | **Needs correction** | On its authors' own 372-track test, MuScriptor scores 47.8 out of 100 for notes matched to instruments. It gives no velocity |
| Drum hits and loops | Good where sounds repeat | [Loop extraction research](https://staff.aist.go.jp/m.goto/PAPER/ICASSP2018smith.pdf) uses repetition, but needs correct bar lines |
| Synth patch from audio | Works for known synths, approximate otherwise | [Flow matching on Surge XT and Dexed](https://benhayes.net/synth-jdf/) |
| Effect chain on one sound | Promising | [December 2026 study](https://arxiv.org/abs/2612.27650): estimates chains without the dry signal. Recovering them per stem from a full mix is listed as future work |
| Whole mix | Works when dry tracks are available | [Mixing-graph recovery](https://arxiv.org/html/2509.15948) needs the dry sources as input |

Existing products:

- [Jukeblocks](https://www.jukeblocks.io/recreate/) exports an Ableton or FL Studio project with MIDI tracks on General MIDI sounds, optionally with stems. It calls the transcription a starting point.
- [Doseedo](https://doseedo.com/audio-to-session) writes Logic and Ableton projects with stems, MIDI, chords and a tempo map.
- [Rearmix](https://rearmix.com/en/) adds lyrics, sections, one-shots, loops and a drum kit.
- [Controlla](https://github.com/Controlla-Inc/ai-agent-plugins) publishes agent skills that rebuild a track in FL Studio or Ableton, including matching Serum 2 sounds.

The gap is a rebuild that lives inside the DAW, measures its own accuracy, recovers sounds and mix as native devices, and never loses the original.

**Rights.** In US law, a new recording that only imitates another does not infringe the *sound recording* ([17 U.S.C. § 114(b)](https://uscode.house.gov/us/usc/t17/s114/)), but separated stems still contain the original recording. The *composition* is protected separately in both cases, so releasing a rebuilt song normally needs permission. Other countries differ. This is not legal advice.

## 6. Feature catalogue

"Reference" names a product worth studying for that feature. It is not a list of every product that has it.
"Phase" refers to the plan. Phases 0 to 9 lead to 1.0; phase 10 is after 1.0.

### Transport, time and project

| ID | Feature | Reference | Phase |
|---|---|---|---|
| TP-1 | Play, stop, loop, locate, metronome, count-in | all | 2 |
| TP-2 | Tempo map with ramps, time-signature changes | all | 1 |
| TP-3 | Markers and song sections that can be reordered | Cubase, Logic | 2 |
| TP-4 | Unlimited undo, with history kept in the project | REAPER | 1 |
| TP-5 | Autosave, crash recovery, named versions | all | 2 |
| TP-6 | Templates, collect-and-save, relink missing files | Live | 3 |
| TP-7 | Project key, scale and chord track | Bitwig, Logic | 1 |
| TP-8 | Tuning systems (Scala files) | Live | 7 |
| TP-9 | Ableton Link, MIDI clock, MTC sync | Live | 6 |
| TP-10 | Import tracks from another project | Live, Pro Tools | 9 |

### Arrangement and audio editing

| ID | Feature | Reference | Phase |
|---|---|---|---|
| AR-1 | Audio, instrument, MIDI, group, return and master tracks | all | 2 |
| AR-2 | Non-destructive trim, split, fades, crossfades, gain, reverse | all | 3 |
| AR-3 | Time selection, razor edits, ripple, linked-track editing | REAPER | 3 |
| AR-4 | Take lanes and swipe comping | Logic, REAPER | 3 |
| AR-5 | Warp markers and time-stretch modes | Live | 3 |
| AR-6 | Transient detection, slicing, audio quantise, groove extraction | Live | 3 |
| AR-7 | Linked clips (edit one, all copies change) | Bitwig | 2 |
| AR-8 | Freeze, bounce in place, consolidate, resample | Live | 4 |
| AR-9 | Note-level pitch editing of audio | Logic Flex Pitch | 10 |
| AR-10 | Clip effects | Ardour | 6 |
| AR-11 | Retrospective audio capture | Logic Flashback, FL Audio Logger | 3 |
| AR-12 | Spectral repair and denoise | Cubase, FL Edison | 10 |
| AR-13 | Strip silence, normalise, batch clip processing | Pro Tools | 3 |

### MIDI and composition

| ID | Feature | Reference | Phase |
|---|---|---|---|
| MI-1 | Piano roll with fast draw, paint, slice, resize | FL Studio | 2 |
| MI-2 | Velocity, CC and per-note expression lanes, MPE | Bitwig | 2 |
| MI-3 | Quantise, swing, groove, seeded humanise | Live | 2 |
| MI-4 | Step sequencer with per-lane length, rate and direction | FL Studio, Live 13 | 6 |
| MI-5 | Per-note chance, repeats and conditions | Live, Bitwig | 6 |
| MI-6 | Transform and generator tools (strum, Euclidean, arpeggiate) | Live | 5 |
| MI-7 | Retrospective MIDI capture | Live | 3 |
| MI-8 | MIDI recording, overdub, step input | all | 3 |
| MI-9 | Scale lock, chord stamps, ghost notes | FL Studio | 2 |
| MI-10 | MIDI effects (arpeggiator, chord, scale, echo, random) | Live | 6 |
| MI-11 | Articulation maps | Cubase | 7 |
| MI-12 | MIDI 2.0 | Windows MIDI Services | 10 |
| MI-13 | Notation view and MusicXML | Cubase, Logic | 10 |
| MI-14 | Drum editor and event list | Cubase | 6 |

### Session and live performance

| ID | Feature | Reference | Phase |
|---|---|---|---|
| SE-1 | Clip grid, scenes, launch quantisation and modes | Live | 6 |
| SE-2 | Follow actions | Live | 6 |
| SE-3 | Record a session performance into the arrangement | Live | 6 |
| SE-4 | Looper and clip overdub | Live | 6 |
| SE-5 | MIDI and key mapping with learn | Live | 6 |
| SE-6 | Control-surface scripts and OSC | REAPER, Bitwig | 6 |
| SE-7 | Phone and tablet remote | Logic Remote | 10 |
| SE-8 | Cue mix and crossfader | Live | 6 |

### Mixing, routing and automation

| ID | Feature | Reference | Phase |
|---|---|---|---|
| MX-1 | Mixer with inserts, pan modes, mute, solo, solo-safe | all | 2 |
| MX-2 | Sends, returns, groups, sidechain | all | 2 |
| MX-3 | Automatic delay compensation across the graph | all | 1 |
| MX-4 | Multichannel tracks and any-to-any routing | REAPER | 4 |
| MX-5 | Peak, RMS, LUFS, true peak, correlation and spectrum metering | all | 2 |
| MX-6 | Automation with curves and read, touch, latch, write modes | Pro Tools | 2 |
| MX-7 | Automation clips | Bitwig, FL Studio | 6 |
| MX-8 | Modulators on any parameter (LFO, envelope, follower) | Bitwig | 6 |
| MX-9 | Racks: parallel, multiband, mid-side, macros | Live | 6 |
| MX-10 | Mixer snapshots with level-matched A/B | Cubase | 5 |
| MX-11 | VCA faders | Pro Tools | 9 |
| MX-12 | Surround and Dolby Atmos (ADM) | Logic | 10 |
| MX-13 | Reference-track comparison | mastering tools | 5 |
| MX-14 | Hardware inserts with latency measurement | Live | 9 |
| MX-15 | CV output | Bitwig | 10 |

### Recording

| ID | Feature | Reference | Phase |
|---|---|---|---|
| RE-1 | Multitrack recording up to 32-bit/192 kHz | all | 3 |
| RE-2 | Input monitoring with a low-latency path | Pro Tools | 3 |
| RE-3 | Punch, loop recording, pre-roll | Pro Tools | 3 |
| RE-4 | Round-trip latency calibration | REAPER | 3 |
| RE-5 | Crash-safe recording to disk | REAPER | 3 |

### Built-in instruments

| ID | Feature | Reference | Phase |
|---|---|---|---|
| IN-1 | Subtractive synth | Live Drift | 1 |
| IN-2 | Multisample player with SFZ and SF2 import | Logic Sampler | 1 |
| IN-3 | Drum machine with pads and choke groups | Live Drum Rack | 1 |
| IN-4 | Wavetable synth | Live Wavetable | 7 |
| IN-5 | FM synth | Live Operator, FL Sytrus | 7 |
| IN-6 | Drum synth | Live 13 | 7 |
| IN-7 | Slicer and granular sampler | FL Slicex | 7 |
| IN-8 | Physical-modelling instrument | Live Collision | 7 |
| IN-9 | Openly licensed piano, bass, guitar, strings and drums | Logic library | 7 |
| IN-10 | Modular device builder | Bitwig Grid, FL Patcher | 9 |
| IN-11 | Additive and resynthesis synth | FL Harmor | 10 |

### Built-in effects

| ID | Feature | Reference | Phase |
|---|---|---|---|
| FX-1 | Core set: EQ, filter, compressor, gate, limiter, delay, reverb, saturator, utility | all | 1 |
| FX-2 | Multiband dynamics, transient shaper, de-esser, clipper, bus compressor | Live 13 | 7 |
| FX-3 | Chorus, flanger, phaser, tremolo, frequency shifter | Live | 7 |
| FX-4 | Convolution and hybrid reverb | Live | 7 |
| FX-5 | Pitch correction, pitch shift, vocoder, tuner | FL PitchHiker | 7 |
| FX-6 | Amp and cabinet models (NAM captures) | Suhina, OpenStudio | 7 |
| FX-7 | Beat repeat, stutter, glitch | FL Gross Beat | 7 |
| FX-8 | Spectral effects | Live | 10 |
| FX-9 | Mastering chain: linear-phase EQ, true-peak limiter, dither | Logic | 5 |

### Third-party plugins

| ID | Feature | Reference | Phase |
|---|---|---|---|
| PL-1 | CLAP instruments and effects | Bitwig | 4 |
| PL-2 | VST3 | all but Logic and Pro Tools | 4 |
| PL-3 | Audio Units on macOS | Logic | 4 |
| PL-4 | LV2 on Linux | Ardour | 9 |
| PL-5 | Plugins run outside the main process | Bitwig | 4 |
| PL-6 | Background scan, blocklist, plugin manager | all | 4 |
| PL-7 | Preset browsing across plugins | FL Nebula | 4 |
| PL-8 | Reproducibility test per plugin, with automatic freeze | none found | 4 |
| PL-9 | ARA 2 | Cubase, Live 13 | 10 |

### Browser and content

| ID | Feature | Reference | Phase |
|---|---|---|---|
| BR-1 | Tagged browser, collections, previews in tempo and key | Live | 2 |
| BR-2 | Find similar sounds | Live | 5 |
| BR-3 | Content pack format with licence data per file | none found | 7 |
| BR-4 | Search by description ("warm analogue pad") | Logic for iPad | 5 |

### Import and export

| ID | Feature | Reference | Phase |
|---|---|---|---|
| IO-1 | WAV, AIFF, FLAC, MP3, Ogg import | all | 1 |
| IO-2 | MIDI file import and export | all | 1 |
| IO-3 | Master and stem export with loudness target | all | 1 |
| IO-4 | DAWproject import and export | Bitwig, Cubase | 9 |
| IO-5 | Ableton `.als` and FL `.flp` import | Suhina | 10 |
| IO-6 | AAF for post-production | Pro Tools | 10 |
| IO-7 | Video track | Logic, Cubase | 10 |
| IO-8 | Release metadata (ISRC, BWF, AI disclosure) | none found | 9 |

### AI and automation

| ID | Feature | Reference | Phase |
|---|---|---|---|
| AI-1 | Every feature available as a documented operation, with a CLI | Suhina, MaxDaw | 1 |
| AI-2 | MCP server with a small tool set | several | 1 |
| AI-3 | Compact project overview and structured queries | MaxDaw | 1 |
| AI-4 | Atomic batches, dry runs and readable diffs | partly MaxDaw | 1 |
| AI-5 | Render-and-measure feedback for agents | Yeban, MaxDaw | 1 |
| AI-6 | In-app assistant using the user's own cloud or local model | Nota, MAGDA | 5 |
| AI-7 | Full-song pipeline from brief to master | none complete | 5 |
| AI-8 | Seeded session players for drums, bass, keys and melody | Logic | 5 |
| AI-9 | Branch, compare and merge song versions | unidaw | 5 |
| AI-10 | Stem separation | all major DAWs | 5 |
| AI-11 | Audio to MIDI; tempo, key, chord and beat detection | Logic, Live | 5 |
| AI-12 | Generated audio clips, continuation, inpainting | OpenStudio, Suno | 5 |
| AI-13 | Mix and mastering assistant that explains its measurements | Logic | 5 |
| AI-14 | Origin record for every clip, plus watermark and disclosure | none found | 5 |
| AI-15 | Permission levels and approval gates | FL Gopher | 5 |
| AI-16 | Comments pinned to bars, tracks or notes for agents to resolve | MaxDaw | 5 |
| AI-17 | Singing synthesis | Yeban | 10 |
| AI-18 | Replay file that rebuilds a song without calling any model | none found | 1 |

### Song rebuild

| ID | Feature | Reference | Phase |
|---|---|---|---|
| SR-1 | Test songs with known answers, generated by our own engine | none found | 1 |
| SR-2 | Import a finished song and keep the original untouched | all | 5 |
| SR-3 | Project skeleton: tempo map, metre, key, chords, sections, timed lyrics | Rearmix | 5 |
| SR-4 | Split into layers plus a remainder, so nothing is lost | partly Rearmix | 5 |
| SR-5 | Editable notes per layer, with pitch bends, estimated velocity and confidence | Doseedo, Jukeblocks | 5 |
| SR-6 | Clean-up: quantise but keep the groove, turn repeats into linked clips | none found | 5 |
| SR-7 | Start from the user's own stems or multitracks instead of a mix | none found | 5 |
| SR-8 | Compare original and rebuilt per layer, with scores and difference playback | none found | 5 |
| SR-9 | Choose original audio, rebuilt or a blend for each part and section | partly Jukeblocks | 5 |
| SR-10 | Label every part that still contains the original recording | none found | 5 |
| SR-11 | Drum kit rebuild: separate hits, clean one-shots, editable pattern | Rearmix | 8 |
| SR-12 | Find repeated loops and samples and recover one clean copy | Rearmix | 8 |
| SR-13 | Instrument matching: nearest preset, fitted synth patch, or sampler built from the song | Controlla | 8 |
| SR-14 | Mix recovery: level, pan, EQ, dynamics, space, sidechain, automation | none found | 8 |
| SR-15 | Master chain estimate | none found | 8 |
| SR-16 | Full rebuild with no original audio | none found | 8 |

### Experience and platform

| ID | Feature | Reference | Phase |
|---|---|---|---|
| UX-1 | Windows, macOS and Linux desktop builds | Bitwig, REAPER | 2 |
| UX-2 | High-DPI, multi-monitor, detachable panels | all | 2 |
| UX-3 | Themes | REAPER | 9 |
| UX-4 | Remappable shortcuts and a command palette | REAPER | 2 |
| UX-5 | Screen-reader and full keyboard support | Live, REAPER | 9 |
| UX-6 | Localisation | all | 9 |
| UX-7 | Manual, lessons and example songs | Live | 9 |
| UX-8 | Extension and scripting API | REAPER, Live Extensions | 9 |
| UX-9 | Real-time collaboration | openDAW Live Rooms | 10 |
| UX-10 | Web and tablet versions | openDAW, Logic for iPad | 10 |
| UX-11 | Signed installers and updates | all | 9 |
| UX-12 | CPU, dropout and latency diagnostics | all | 2 |

### Deliberately excluded

- **VST2:** the SDK is no longer licensed to new hosts. Other projects use clean-room headers; that legal risk is not worth taking at the start.
- **AAX hosting:** the format is for Pro Tools.
- **Matching effect counts:** Live Suite lists 58 audio effects. A smaller set that sounds excellent, plus plugin hosting, serves users better.
- **Bundled sample libraries without clear licences**, however good they sound.
