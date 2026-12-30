# Phase 9: 1.0

**Outcome:** a release that people can trust with their work for years, including people who use a screen reader or another DAW.
**Features:** TP-10, MX-11, MX-14, IN-10, PL-4, IO-4, IO-8, UX-3, UX-5, UX-6, UX-7, UX-8, UX-11

## Design

### DAWproject (IO-4)

- A `dawproject` crate (0.12) exists. Evaluate it first; write our own reader only if it falls short.
- A mapping table in `docs/dawproject.md` covers every element: exact, approximate or not supported.
- **Export:** plugin tracks carry plugin state. Native devices have no equivalent elsewhere, so the user chooses frozen audio, plain notes, or both.
- **Import:** produces an editable project and a loss report grouped by "changed", "approximated" and "dropped", each with a jump link.

### Extensions (UX-8)

- Lua, using the phase 6 sandbox. Extensions add commands, panels built from standard widgets, note tools, importers and controller scripts.
- They change the song only through operations. Undo, permissions, attribution and replay therefore work without extra effort.
- Manifest with requested permissions: read project, edit, files in a chosen folder, network host list. The user approves on installation and on every increase.
- The API has a version. Within 1.x, additions only. A test suite of sample extensions runs in CI.

### Modular device builder (IN-10)

A device made of blocks: oscillators, filters, envelopes, maths, logic, delay, sample playback, sequencing, input and output. Signals are audio rate, `f32`, with event signals for notes. The patch compiles to a flat block list inside one `Device`, evaluated 8 voices at a time. Feedback goes through an explicit one-sample delay block, which makes that loop run sample by sample. Patches are JSON, so agents can build them. They save as normal devices with a panel and macros. Blocks: about 60.

### Accessibility (UX-5)

- Labels have existed since phase 2. This phase makes the work efficient: custom navigation for arrangement, piano roll, mixer and session.
- Arrangement: up and down for tracks, left and right for clips, Enter to go inside. Speech is short first ("Bass, clip 3 of 5, bar 9"), with details on request.
- Announcement levels: brief, normal, detailed. Meter and playhead values on request.
- Tested with NVDA, JAWS and Narrator (Windows), VoiceOver (macOS) and Orca (Linux).
- Also: visible focus, no information by colour alone, contrast of at least 4.5:1, reduced motion, 200% text size.

### Project format freeze

- Specification published in `docs/format/`, with JSON schemas and an independent small reader in Python as proof.
- Promise: every 1.x opens all projects since 0.5. Newer files open read-only in older versions where possible, with a clear message.
- **Sound promise:** old projects keep their device versions. A changed algorithm is a new device version, and updating is the user's choice.
- `alujo export --receipt` can be signed (Ed25519) so others can check who made it.

### Other features

| Feature | Design |
|---|---|
| **TP-10** Import from another project | Browse tracks, clips, devices, tempo map, or sections of another project. IDs are remapped, assets copied, origins kept |
| **MX-11** VCA faders | A VCA offsets the gain of member tracks in dB. No audio passes through it. VCAs can be nested. "Print" writes its automation to members |
| **MX-14** Hardware inserts | Send and return channels, latency measured by ping, gain trim, real-time bounce. For verified export, the recorded return is stored |
| **PL-4** LV2 | The needed LV2 extensions as a published list; same host process design as phase 4 |
| **IO-8** Release data | Title, artists, ISRC, UPC, BWF, iXML, ID3, cover, credits from packs, AI disclosure from origins. MP3 and Opus export |
| **UX-3** Themes | Colour and size tokens in a TOML file, live reload, contrast check. Dark, light and high-contrast included |
| **UX-6** Languages | Fluent text files. First: English, German, French, Spanish, Portuguese, Japanese, Chinese, Yoruba. Agent and CLI output stays in English, with stable codes |
| **UX-7** Learning | Manual generated partly from operation docs; 10 interactive lessons driven by the operation log; 5 open example songs |
| **UX-11** Installers | MSIX or MSI, notarised DMG, AppImage, Flatpak and deb. Signed updates with staged release and rollback; never during playback |

### Release preparation

- **Security review:** MCP server, extension sandbox, file parsers, update channel, plugin shared memory. An outside reviewer if funds allow.
- **Privacy:** no telemetry unless the user turns it on. Everything sent can be viewed first.
- **Third-party notices** and a software bill of materials are generated for each build.
- **Beta:** at least 4 weeks with no new features. Entry: all gates of phases 0 to 8 rerun and passed.

## Tasks

| Task | What | Features | Needs | kLines | Done when |
|---|---|---|---|---|---|
| P9-01 | DAWproject export and import with loss report | IO-4 | – | 2.5 | 30 projects round trip with no unreported change |
| P9-02 | Exchange tests by hand in Bitwig and Cubase (person) | IO-4 | P9-01 | 0 | Loss report published for both directions |
| P9-03 | Track and section import from other projects | TP-10 | – | 1.2 | Imported part renders the same hash as in its source, given the same tempo map and seed |
| P9-04 | VCA faders | MX-11 | – | 0.7 | Printing changes the render by less than −100 dB |
| P9-05 | Hardware inserts | MX-14 | – | 1.1 | A cable loop nulls below −80 dB after measurement |
| P9-06 | LV2 hosting | PL-4 | – | 1.8 | 15 of 20 chosen plugins pass the phase 4 test |
| P9-07 | Modular device builder: compiler and blocks | IN-10 | – | 3.4 | 1,000 random patches run without instability or audio-thread allocation |
| P9-08 | Modular editor and 40 example devices | IN-10 | P9-07 | 2.0 | Usable by keyboard; agents can build a described device |
| P9-09 | Release metadata, disclosure, MP3 and Opus export | IO-8 | – | 1.2 | Checked with outside tag readers |
| P9-10 | Theme system | UX-3 | – | 0.8 | Contrast check passes on included themes |
| P9-11 | Screen-reader navigation for all editors | UX-5 | – | 2.6 | Every phase 1–8 task in the test script can be done without a mouse |
| P9-12 | Sessions with at least 5 blind users, twice (person) | UX-5 | P9-11 | 0 | Second round has no blocking problem |
| P9-13 | Localisation system and text extraction | UX-6 | – | 0.9 | No untranslated or cut-off text in test mode |
| P9-14 | Translation by native speakers who make music (person) | UX-6 | P9-13 | 0 | Each language reviewed by a second speaker |
| P9-15 | Extension API, manager, documentation, 6 example extensions | UX-8 | – | 2.4 | Sandbox escape tests pass; examples run on all platforms |
| P9-16 | Manual, lessons, example songs | UX-7 | P9-11 | 1.6 | 5 new users finish the first 3 lessons without help |
| P9-17 | Signed installers and updates | UX-11 | – | 1.2 | Update and rollback tested on clean machines for all formats |
| P9-18 | Format specification, compatibility corpus, independent reader, signed receipts | – | – | 0.9 | All projects since 0.5 open with the same render hash for their device versions |
| P9-19 | Security review fixes, notices, bill of materials | – | P9-15, P9-17 | 0.7 | No open finding rated high |
| P9-20 | Beta period, bug fixing | – | P9-01, P9-11, P9-16, P9-18, P9-19 | 0 | Four weeks; no known data-loss bug; crash-free sessions above 99.5% among users who report |
| P9-21 | Signing certificates, legal review of licence wording, trademarks and AI rules (person) | – | – | 0 | Written advice archived |

## Gate procedure

1. Five blind users each make a 1-minute song with recording, notes, effects and export (person). All finish; none needs sighted help.
2. The 30-project DAWproject set goes to Bitwig and Cubase and back. The report lists every difference found by hand comparison.
3. Every project in the compatibility corpus opens and gives its recorded hash.
4. Installers pass on clean Windows 11, the two latest macOS versions, Ubuntu LTS and Fedora.
5. The full test suite and all earlier gate checks that can be automated pass on the release build.

## Release decision

Any known data-loss bug, failed hash or open high-rated security finding blocks 1.0. Everything else is listed in the release notes with its severity.
