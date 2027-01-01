# Playback stability on Windows

1 January 2027 · Realtek speakers · 48 kHz · [Audio procedure](../../../desktop/AUDIO.md) · [Phase 2 checks](README.md)

**Acceptance remains open.** The first four shared runs used different binaries under uncontrolled machine load. All completed eight hours. Three failed continuity. None demonstrated the requested 128-frame period. A muted run can detect a short read in the application but cannot establish what reached a listener.

## Completed shared runs

Each run used 50 tracks with EQ and compression and offscreen scrolling for the first 30 minutes. Times are local (UTC+1). The run ID is the folder under `desktop/target/soaks`. The last ID records the queue time, several hours before playback began.

| Finished | Run ID | Block range | Underruns | Missed deadlines | Missing frames | Exit |
|---|---|---:|---:|---:|---:|---:|
| 31 Dec 03:36 | `20261230-193646-415` | 480–1,056 | 0 | 0 | Unmeasured | 2 |
| 31 Dec 11:39 | `20261230-203059-298` | 480–1,056 | 4 | 0 | Unmeasured | 101 |
| 1 Jan 00:08 | `20261231-160812-557-reserve` | 96–1,056 | 0 | 1 | 0 | 101 |
| 1 Jan 08:08 | `20261231-172825-334-latency-b3b95b7` | 120–480 | 90 | 0 | 18,928 | 101 |

The four final records showed zero driver errors and zero allocations in the instrumented callback and feeder DSP regions. The first run completed with a different driver period (exit 2). Each later run failed its dropout assertion (exit 101). The [31 December investigation](../../../desktop/AUDIO.md#shared-playback-investigation-on-the-zbook-31-december-2026) describes the two clusters in the second run.

Build `3eb1484` missed a callback deadline around 26,704 seconds. The callback peak rose to 33.588 ms without any measured queue deficit. Build `b3b95b7` had a different failure. Between 10,510.035 and 10,520.041 seconds, near 03:03 local time, the underrun count rose from zero to 90 and the late render packet count rose from 199 to 437. The peak packet render reached 12.951 ms against 2.667 ms of audio per packet. Short reads totalled 394.33 ms across the burst. Only the last 12 individual short reads were retained. All 12 show a render in progress.

The software target was 3,072 frames (64 ms). Repeated slow refills can drain it even when no single render takes 64 ms. The recorded 214.9% peak measures rendering time relative to the audio produced. It is not system CPU utilisation. There was no synchronised host load trace. These data do not identify the triggering process or establish a regression between builds.

## Changes under test

Shared playback detects depletion after the sustained reserve has filled. When the queue falls behind, the feeder can use the existing worker pool more fully and suspend edit checkpoint capture until it catches up. It preserves sample order and the 64 ms cap. A recovery can delay an edit. A long enough interruption can still exhaust the reserve.

On the earlier exclusive adapter, the 48-edit trials lost 297,568, 237,824 and 70,912 frames for requested sizes 128, 256 and 512. A fresh five-edit 50-track reproduction on the P5-08 tree had 466 underruns and 40,656 missing frames with no render overruns. A 144-frame transfer represents 3 ms at this rate. The last 12 short reads had call intervals of only 62–183 µs.

The revised exclusive writer checks the space available in the endpoint before it consumes each period. A first attempt with a 12 ms endpoint target passed short checks but recorded one short read and two missed deadlines in a longer 48-edit test. The revised target rounds 18 ms up to whole periods and keeps a corresponding editable software reserve. The writer counts an empty running endpoint as a missed deadline. This does not change the ASIO buffer policy.

## Short retests on 1 January

The Windows release editor used `asio,rt-audit` and application gain zero. Each row covers two rounds on copies of the 8-track and 50-track projects, with 12 gain, mute and note changes per project per round. All 192 edits reached the requested revision without a queue reset. The counters showed zero short reads, missing frames, missed deadlines, driver errors and measured callback or feeder DSP allocations. These trials used a real output device and did not measure acoustic timing.

| Mode | Requested → transferred frames | Earlier drops | New drops | Below 50 ms | Median | p95 | Maximum |
|---|---|---:|---:|---:|---:|---:|---:|
| Exclusive | 128 → 144 | 3,594 | 0 | 40/48 | 29.523 ms | 70.630 ms | 82.078 ms |
| Exclusive | 256 → 256 | 1,308 | 0 | 47/48 | 32.331 ms | 47.481 ms | 63.722 ms |
| Exclusive | 512 → 512 | 187 | 0 | 41/48 | 36.229 ms | 76.525 ms | 90.953 ms |
| Shared | 128 → 480 | 0 | 0 | 47/48 | 38.288 ms | 47.621 ms | 50.558 ms |

**Continuity passed these short checks. The strict edit budget failed in all four sets.** The [individual measurements](stability-edits.csv) cover server receipt through estimated output. Three edits had already taken at least 50 ms before submission to the audio engine. The earlier trials used different binaries and machine load was uncontrolled. The shared repeat overlapped a local build and some shared device testing. Do not infer a ranking between buffer sizes from these runs.

The [investigation of the 17 misses](submission-latency.md) separates the time before audio submission from the playback estimate. Its offline replays do not replace these device results.

The first shared attempt completed one project and returned “Playback did not start” on the other three at the single 700 ms status check. That attempt remains incomplete. The revised harness polls for an applied revision and delivered frames before the warm-up, rejects driver and mute errors, and fails after 80 unsuccessful polls. The repeat observed the first active status in 219–516 ms. It used the same editor binary. These results do not establish what delayed the original starts.

The six deliberate feeder stalls (three each at 20 and 38 ms) exercised the recovery path without missing frames. A 60.01-second shared scrolling run with 16 burst workers transferred 2,880,480 frames in 6,004 calls. Two packets exceeded their render budget. The queue absorbed both without urgent refills, dropouts or missed deadlines. The observed 480-frame period produced exit 2. The offscreen view measured 5.940 ms p99. The short paired monitor rehearsal also completed both conditions at the negotiated period. These checks cannot qualify an eight-hour run.

## Endurance procedure

The new pair is pending. The playback source is `13ecfe3` and the monitor is `1416b76`. The staged release soak executable has SHA-256 `cdf80589695a15dede98c04dccf46f9b2953bda8db675e6aa5c90aefffb05e49`. The short retests used the same playback implementation before a test-only range assertion was reformatted. Keep the long-run results separate from the short trials above.

Run the [paired monitor](../../../desktop/AUDIO.md#compare-idle-and-controlled-cpu-load) on a single release executable built with `asio,rt-audit`. Keep the default shared endpoint, 50-track project and application mute unchanged. Each condition requires 1,382,400,000 delivered frames at 48 kHz. The first adds no test load. The second adds up to 16 CPU workers, each sleeping 750 ms then computing for 250 ms per cycle. Neither scrolls. A system CPU trace records other activity in both cases. The earlier scrolling runs are historical observations, not matched controls.

Only compare full final records with the same binary, endpoint and rate. Check the measured sizes separately. Report the actual period even when continuity is clean. Physical loopback, a full interactive 128-frame trial and unplug recovery remain separate checks.
