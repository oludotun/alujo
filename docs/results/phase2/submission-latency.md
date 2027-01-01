# Where the 17 slow edits spent their time

1 January 2027 · [Original device trials](playback-stability.md) · [All 192 edits](stability-edits.csv)

**The live 50 ms gate remains open.** Fourteen of the 17 misses took at least 20 ms before audio submission. Three had already used the entire budget. The other 14 crossed the limit when playback time was included. All 17 took less than 50 ms from submission to estimated output.

| Original trials | Count | Median before submission | Median from submission to output | Median total |
|---|---:|---:|---:|---:|
| Below 50 ms | 175 | 5.054 ms | 26.252 ms | 34.045 ms |
| At least 50 ms | 17 | 32.876 ms | 32.014 ms | 66.027 ms |

Medians are calculated separately. The total starts when the server receives the request. It includes waiting for dispatch, authorisation, project preparation, journal write, plan handover, callback and estimated endpoint delay. The graph added zero milliseconds in these trials. The client round trip overlaps this clock. The plan swap is already included in the callback time.

* The worst miss was an eight-track note edit at 90.953 ms. It took 58.886 ms before submission and 32.067 ms afterwards.
* The single shared miss took 8.485 ms plus 42.073 ms. The longest playback estimate in any trial was 45.005 ms, leaving less than 4.995 ms for submission to meet the strict limit.
* Twelve misses were on the 50-track project. Eleven were note additions, four gain changes and two mute changes. Notes rebuild the playback plan. On 50 tracks the median plan swap for a note took 4.566 ms, compared with about 0.26 ms for a gain or mute change.

The original trace cannot separate dispatch delay, file access, scheduling and computation within the first interval. It does not establish the cause of each stall. Future audit builds report `dispatch_wait_ms` and `dispatch_to_submit_ms` in the live test. Both are parts of `before_submit_ms`. The clock and acceptance threshold are unchanged.

## Changes

The direct agent path previously validated, diffed and hashed the same edit twice. The store now checks approval against the actual proposed changes once, before writing or auditioning. It still checks the grant on each request, holds the registry lock through commit and waits for journal sync before acknowledging success. A failed sync still restores the previous audio project.

For single current-revision track updates and structured note additions without pins, the dispatcher edits and compares just the affected record. The resulting project still passes the existing validation and hashing steps. Rebased edits, multi-operation batches, pinned projects and text notation retain full-document processing. Tool schemas are reused and operation schemas are initialised on demand. The desktop also reads the playing flag without copying the whole status report. Audio buffers and scheduling are unchanged.

## Offline results

Two 192-edit comparisons used the original 8-track and 50-track fixtures. The first ran the baseline then the updated build. The second reversed that order. Across [384 matched edits](submission-latency.csv), 373 reached the preview callback faster. The project hashes, normalised operations and change lists matched at every revision. All journals replayed successfully.

| Submission time | Edits per build | Baseline median → updated | Baseline p95 → updated | Baseline maximum → updated |
|---|---:|---:|---:|---:|
| All edits | 384 | 5.708 → 1.691 ms | 9.434 → 3.824 ms | 31.374 → 14.365 ms |
| First edit on a fresh project | 32 | 8.345 → 5.080 ms | 18.049 → 13.479 ms | 31.374 → 14.365 ms |
| Subsequent edits | 352 | 5.558 → 1.544 ms | 8.200 → 2.355 ms | 29.814 → 4.744 ms |
| 50-track note additions | 64 | 7.471 → 2.097 ms | 9.595 → 2.498 ms | 13.721 → 2.989 ms |

For the 50-track notes, the baseline spent a median 3.329 ms in the dry run and review, then 3.181 ms preparing the edit again through preview. The baseline also showed sporadic long waits in several stages. Opening and authenticating a new grant took up to 29.609 ms. The grant check remains mandatory. All 16 updated submissions at or above 4.995 ms were first edits on fresh projects. These start immediately after issuing a grant, whereas the live harness also authenticates earlier transport and status calls.

As a sensitivity check, pairing each updated submission with the historical playback estimate for the same fixture and edit position gave maxima of 47.128 and 47.125 ms. The same calculation using the baseline produced just six misses across the two passes. It failed to recreate the original 17 misses per 192 edits. Dispatch delays, concurrent rendering, driver timing and host activity can change the outcome. These sums cannot establish a live pass.

## Offline procedure

Build the [submission benchmark](../../../crates/cli/examples/edit_submission.rs) with `cargo build --release --locked -p alujo-cli --example edit_submission`. Supply a fixture directory with `eight/ops.jsonl` and `fifty/ops.jsonl` from the `--fixture` modes of the desktop `edit_playback` and `soak` examples. Set `ALUJO_HOME` to a fresh absolute path and pass a separate fresh output path as the second argument. Both paths must be absent before running.

Each pass uses eight pairs of disposable projects with 12 edits per project. It measures from the direct agent call to the preview callback after journal write, and separately through the reply. It checks every preview against the committed hash and replays each journal from revision zero. The benchmark uses a 10 ms pause between edits, a single process and no audio device. It excludes IPC, desktop dispatch and actual playback.

To repeat the comparison, copy the benchmark source to the same path in a separate checkout of `4c78633`. Build in each checkout and run each binary with the same fixture directory as its first argument. Use fresh settings and output paths for each run. Match the zero-based `trial`, `tracks` and `edit` columns between runs. For each matching project directory, read both `ops.jsonl` files in revision order and compare the `hash`, `ops` and `changes` fields of every entry. Fresh grants change the author and the journal checksums. The example reports submission and reply totals. Reproducing the four baseline component columns also requires the timing probes described below, which were local to the diagnostic build.

Both release builds used the same isolated target directory, one logical CPU and below-normal priority on Windows. The baseline was `4c78633` with timing probes around grant validation, tool validation, dry run and application. It emitted those samples after preview. Truncation and probe overhead can leave small differences between the component sum and total. CSV pair and edit numbers start at one. The p95 is the nearest rank over pooled samples. The endurance executable and queue were unchanged.

## Device verification

After both endurance conditions finish, repeat the [live harness](../../../tools/check_live_edits.py) on a rebuilt release editor with `asio,rt-audit`. Use both fixtures, 12 edits and two rounds per configuration. Test shared 128 and exclusive 128, 256 and 512. Save each per-edit report and confirm the actual transfers. Require all 192 estimates below 50 ms with no missing revisions, interruptions or measured audio allocations. Keep these measurements separate from the endurance logs and from physical loopback.
