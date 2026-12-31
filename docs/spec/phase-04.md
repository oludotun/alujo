# Phase 4: Third-party plugins

**Outcome:** users can work with the plugins they own. A bad plugin can never take the song down or silently break a verified export.
**Features:** AR-8, MX-4, PL-1, PL-2, PL-3, PL-5, PL-6, PL-7, PL-8

**[Entry checks](phase-00.md#before-phase-4)** — Killing a host inside plugin processing must preserve native audio. [Passed on Windows x64](../results/phase4/README.md) with the two instrumented fixtures.

[Windows offline implementation](../results/phase4/printing.md) · [Review, regressions and outstanding acceptance checks](../results/phase4/review.md)

[Software validation results](../results/phase4/validation.md) · [VST3 and timing retest](../results/phase4/revalidation.md) · [Formal test population](../results/phase4/gate.csv)

## Design

### Host processes (PL-5)

One `alujo-plugin-host` process per plugin type by default. Users can choose per instance, per maker, or all together, and override it for one plugin.

**Shared memory per instance:** header (version, sequence numbers, status), audio in and out (up to 64 channels × maximum block), event queues in both directions, and parameter output. Offsets instead of pointers, sizes checked on both sides.

**One block:**

1. The engine writes audio and events, increases the sequence number and signals.
2. The host processes and signals back.
3. The engine worker waits, up to a deadline. The graph runs other tasks first where it can.
4. If the deadline passes, the block outputs the last sample faded to silence. After 8 misses in a row the instance is suspended and shown as "not responding".

| Setting | Behaviour | Use |
|---|---|---|
| Direct | Waits in the same cycle | Default; armed tracks |
| Buffered | Result arrives one device buffer later, compensated | Heavy projects |

Neighbouring plugins in the same host are sent as one chain, with one round trip. Plugins get the device buffer size, not 64 frames, because many run badly on tiny blocks. Offline render uses fixed 512-frame blocks, so block size never varies between renders.

**Crash:** the track goes silent, the UI names the plugin, and the state from the last commit or 10-second checkpoint is offered with "restart". Three crashes in a row stop automatic restarts.

### Plugin state and parameters

- State is saved as an asset by hash after a user edit settles for 1 second, and before save, freeze and export. It becomes `plugin.state` in the log.
- Parameter changes from the plugin's window become `gesture.param`, then one `param.set`.
- Parameters are addressed by the format's stable ID. Name, unit and displayed text come from the plugin, so agents see "Cutoff: 1.2 kHz" as well as the raw value.
- Missing plugin: a placeholder keeps the state, passes audio through, and uses frozen audio if there is any.

### Formats

| Format | Library | Includes |
|---|---|---|
| CLAP (PL-1) | `clack-host` | Note expressions, modulation, state, latency, tail, presets, multiple outputs, voice info |
| VST3 (PL-2) | `vst3` | Component and controller, note expression, program lists, bus layouts, sample-accurate automation |
| Audio Units (PL-3) | Apple frameworks from Rust | AUv2 in our host process; AUv3 through the system's own process |

**Windows:** plugin windows float and belong to the host process. This works on every platform; embedding is a later improvement. Wayland sessions use XWayland. High-DPI plugins are scaled by the host where the plugin does not do it.

### Scanning (PL-6)

A separate scan process per plugin with a 30-second limit. Results are cached by path, size, date and hash. A crash or time-out puts it on the blocklist with the reason and "try again". Scanning runs in the background, and the browser fills as results arrive. The manager shows format, version, architecture, maker, last result and reproducibility.

### Reproducibility test (PL-8)

On first use, and after a plugin update, in the background:

1. Start twice from the same state, in two new processes.
2. Render a fixed 10-second test: notes for instruments, a sweep and drum loop for effects.
3. Compare hashes. If they differ, compare again after aligning and measure the difference level.
4. Repeat with a changed parameter and after a save and restore.

| Result | Meaning | Verified export |
|---|---|---|
| Stable | Same hash in all runs | Frozen, because other machines may differ |
| Varies | Different, for example free-running LFOs | Frozen |
| Fails | State does not restore | Frozen, with a warning on save |

All plugins are frozen for a verified export. The result tells users whether a re-render of this plugin can be trusted at all.

### Freeze (AR-8)

`freeze.commit` stores rendered audio with a key: hash of input content, device states, automation, tempo map, plugin version and settings. If the key no longer matches, the freeze is marked outdated and can be redone in the background. Variants: freeze track, freeze up to a device, bounce in place, consolidate clips, resample a bus to a new track. Bounce can include the tail.

### Routing (MX-4)

Tracks have up to 64 channels. Each device has a pin matrix from track channels to device channels, with presets for stereo, mid-side and multi-output instruments. A multi-output instrument can create its output tracks in one step. Any track can take audio before or after effects from any other, unless it creates a cycle.

## Tasks

| Task | What | Features | Needs | kLines | Done when |
|---|---|---|---|---|---|
| P4-01 | Shared-memory transport, signals, deadline handling on three platforms | PL-5 | – | 2.4 | Fuzzed host data never crashes the engine; round trip meets the phase 0 target |
| P4-02 | Host process: lifecycle, window thread, message loop, grouping, chain calls | PL-5 | P4-01 | 2.4 | 100 instances load, play and close without leaks |
| P4-03 | Engine device proxy, buffered mode, compensation, crash and hang recovery | PL-5 | P4-01 | 1.6 | Kill and hang tests: other tracks have zero dropouts |
| P4-04 | CLAP hosting | PL-1 | P4-02 | 2.2 | Passes with the CLAP test plugins and 10 real ones |
| P4-05 | VST3 hosting | PL-2 | P4-02 | 3.2 | Passes with the SDK examples and 20 real ones |
| P4-06 | Audio Units hosting | PL-3 | P4-02 | 2.6 | Passes with Apple's built-in units and 10 real ones |
| P4-07 | Scanner, cache, blocklist, manager | PL-6 | P4-04, P4-05 | 1.5 | 500 plugins scanned with planted crashes; the app stays usable |
| P4-08 | State, parameter gestures, generic parameter panel, missing-plugin placeholder | PL-1, PL-2 | P4-03 | 1.7 | Save, close, reopen gives the same state hash for every "stable" plugin |
| P4-09 | Presets: format lists, preset files, tags, audition | PL-7 | P4-07 | 1.4 | One search covers native, CLAP and VST3 presets |
| P4-10 | Reproducibility test and result store | PL-8 | P4-08 | 1.1 | Correctly labels 6 test plugins with known behaviour |
| P4-11 | Freeze, bounce, consolidate, resample | AR-8 | P4-08 | 1.6 | Frozen and live playback of native tracks null completely |
| P4-12 | Verified export with automatic freeze and receipt entries | PL-8 | P4-10, P4-11 | 0.6 | A song with a "varies" plugin verifies on a machine without the plugin |
| P4-13 | Multichannel tracks, pin matrix, multi-output instruments, free routing | MX-4 | P4-03 | 1.7 | Every routing in the test table is sample-aligned |
| P4-14 | Nightly plugin test runner and public compatibility page | – | P4-07, P4-10 | 1.0 | Runs unattended and publishes results |
| P4-15 | Buy or license the test plugins; test windows and copy protection by hand (person) | – | P4-05, P4-06 | 0 | Results in the compatibility list |

CLAP comes first because its host interface is simplest. It proves the process design before VST3 and Audio Units use it.

## Gate procedure

1. Choose 50 plugins before testing starts: 10 CLAP, 25 VST3, 15 Audio Units, with instruments and effects from at least 25 makers, including heavy synths, samplers and plugins with copy protection.
2. Each goes through load, play, automate, save, reopen, render and window resize. At least 45 must pass every step. Publish all 50 results.
3. Make a song with a "varies" plugin. Export verified, copy to a machine without the plugin, run `alujo verify`.
4. Kill a random plugin host every minute for an hour of playback. Zero dropouts elsewhere, no loss of state older than 10 seconds.

## Risks

- **Plugins that assume one process or a certain window parent.** Keep a per-plugin exceptions file in the repository, open to contributions.
- **Trademark and licence terms for "VST" and Audio Units branding.** Follow the usage guidelines; include this in the legal review.
