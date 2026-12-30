# Alujo testing on the HP ZBook

30 December 2026 · [Development plan](../../02-implementation-plan.md#when-each-phase-0-check-is-due) · [Proposed budgets](../../spec/foundations.md#f10-performance-budgets-proposed) · [Hands-on guide](../../../lab/ui-checks.md)

**Phase 2 development can proceed on this laptop.** Use the ZBook for local hardware, playback and performance checks. Keep cross-platform CI for reproducibility. The owner deferred choosing and testing an 8-core, 16 GB integrated-graphics laptop until a machine and time are available. Human prototype checks can be completed gradually. Neither requires a purchase or blocks development.

## Machine and scope

- HP ZBook Fury 16 G9 Mobile Workstation, Windows 11 Pro build 26300.
- Intel Core i9-12950HX, 16 physical cores, 24 logical processors, 64 GB installed RAM.
- Intel UHD Graphics, driver 32.0.101.7085. The Vulkan adapter reports Intel UHD Graphics 770.
- NVIDIA RTX A5500 Laptop GPU, driver 32.0.15.9671.

The figures below describe this machine under normal development conditions. The existing loader soak was running during the tests. A worker cap or disabling the NVIDIA GPU would not reproduce a different CPU, memory system or power envelope.

## Frame time

The [UI lab](../../../lab/ui/src/main.rs) used the release build at `44692ba`. The two Vulkan runs were sequential. Each drew 100 tracks, 100 meters, 2,000 clips with waveforms and 10,000 notes at 1280 × 800, with scripted scrolling, zoom and a selection box. After 12 warmup frames the lab recorded five minutes of work paced at 60 Hz. Times include GPU completion and exclude pacing sleep and desktop presentation.

| Hybrid egui and wgpu | Seconds | Frames | Median | p99 | Maximum |
| --- | ---: | ---: | ---: | ---: | ---: |
| Intel UHD | 300.00 | 18,000 | 1.957 ms | 7.043 ms | 15.350 ms |
| NVIDIA RTX A5500 Laptop | 300.00 | 17,975 | 5.137 ms | 8.967 ms | 84.212 ms |

The integrated run met the proposed p99 below 8 ms. The RTX missed that target in this run. Some individual frames took longer on both adapters. The tests ran sequentially on a shared machine, with other activity including an opening benchmark during the RTX run. These numbers do not establish relative GPU speed. The [earlier Intel results](README.md#gpu-and-input-results) were 4.131 ms standalone and 6.752 ms during concurrent work. These measurements show run-to-run variation. The original per-item egui and Slint runs both exceeded 8 ms. Use the hybrid approach for the desktop prototype and revisit the decision after interaction testing.

## Project and engine measurements

| Workload | Proposed budget | ZBook result |
| --- | --- | --- |
| 100 tracks, 10,000 notes | Open in 3 s | Five fresh server processes took 77.031–87.109 ms through the first overview. Median 78.699 ms. |
| Memory without audio | 300 MB | The same processes held 33.73–33.99 MB resident at the first overview. The highest peak working set was 53.15 MB. |
| 100 edits per commit | 20 ms | [400 quieter batches](../phase1/edit-speed.md) stayed below 17.21 ms. A separate loaded run missed 20 ms on 86 of 400 batches. |
| 50-track offline rendering | 20× | [Static EQ and compressor](../phase1/render-speed.md) reached 22.94× median. Automated EQ reached 15.23×. |
| Edit to audible change | 50 ms | Open. Playback currently uses a fixed project revision. |
| 50 tracks, 48 kHz, 128 frames | Worst audio load 60% of deadline over 30 minutes | Open. The Phase 2 scrolling desktop test needs the editor. [Two shorter device checks](../phase1/arrangements.md#playback-and-other-checks) matched offline PCM without callback budget overruns. |

The startup timer includes process creation, MCP initialization, loading the saved project and parsing its first overview. The fixture has 100 note contents and clips, no samples and one committed edit batch. The OS file cache was left intact. The working set covers the headless process at startup. Neither test measures desktop startup or full-session memory.

## UI coverage

The [scale check](../../../lab/check-ui-scales.ps1) captured nine images using Intel integrated graphics. Egui, Slint and the hybrid each produced 1280 × 800, 1920 × 1200 and 2560 × 1600 images at 100%, 150% and 200%. All nine passed size and nonblank title, clip and piano-roll region checks. This uses the lab scale parameter. Windows display settings were left unchanged.

The first Windows UI Automation probe found no controls in the egui inspector. The pinned eframe backend attaches AccessKit to the root viewport. Moving the controls to that viewport and the painted timeline into the secondary window restored access. The timed render loop was unchanged.

On the rebuilt lab the [native control check](../../../lab/check-ui-controls.ps1) passed in egui and Slint. Each opened two windows. Windows activated Track 1, Clip 1 and Note 1 and read back 2 for each. It set Rename track to **Bass 02**, Scroll to 180, Zoom to 1.375 and Selection width to 225, then read back all four values. This test uses accessibility APIs and does not change the Windows keyboard layout, start Narrator or control the pointer. It covers the seven sample controls. Navigation of every painted clip and note remains unverified.

The guide self-test exercised all eight steps, kept the two prototypes' answers separate and read back Unicode notes. The local release runs passed 81 workspace tests including optional codec comparisons and one UI lab test. The lab also passed Clippy.

Keep the [weighted assessment](../../spec/phase-00.md#ui-experiment) open until the manual observations exist. Test assistive speech, keyboard focus, text composition, trackpad and pen input, window switching and actual Windows scaling with the [guide](../../../lab/ui-checks.md). Leave missing devices marked unavailable. No human results are inferred from a successful launch or an automation tree.

## Repeat on either laptop

Run from a Windows checkout with the pinned toolchain. The opening benchmark uses Python and psutil (7.2.2 in this run). Skip the discrete command on a machine without a discrete adapter.

```powershell
cargo build --release --locked --bin alujo
cargo build --manifest-path lab/Cargo.toml --release --locked -p alujo-ui-lab
lab/target/release/alujo-ui-lab.exe hybrid IntegratedGpu 300
lab/target/release/alujo-ui-lab.exe hybrid DiscreteGpu 300
powershell.exe -NoProfile -File lab/check-ui-scales.ps1
powershell.exe -NoProfile -STA -File lab/check-ui-controls.ps1
powershell.exe -NoProfile -STA -File lab/ui-checks.ps1 -SelfTest
python tools/bench_open.py target/release/alujo.exe
python tools/bench_mcp_edits.py target/release/alujo.exe 100 --width 100
cargo run --locked --release -p alujo-studio --example fifty_tracks -- 0 5
```

When the other laptop is available, record its exact model, OS, CPU, RAM, drivers and power conditions. Repeat the measurements with the same build, including a run under concurrent work. Add those figures separately, run the [desktop playback and accessibility checks](../../spec/phase-02.md#gate-procedure) when supported, then confirm or revise F10. Preserve the ZBook observations for comparison.
