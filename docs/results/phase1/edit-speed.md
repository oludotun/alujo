# Durable edit latency

On 30 December 2026 the Windows ZBook ran the [release benchmark](../../../crates/studio/examples/edit_speed.rs) against a project with 100 tracks, each with one clip and one content record. The [proposed budget](../../spec/foundations.md#f10-performance-budgets-proposed) is 20 ms for a 100-operation batch. The review also asked about single edits. The 8-core, 16 GB reference laptop remains untested.

## Single edits in the open store

The baseline used five edits per case with the earlier store. The final release run used 500 per case, after the other song verifications finished. It crossed the periodic snapshot boundary on the last edit in each series. Times are milliseconds.

| Notes | Operation | Baseline median | Median | p95 | p99 | Max |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Track gain | 224.967 | 2.992 | 4.611 | 6.311 | 19.819 |
| 10,000 | Clip position | 228.435 | 4.541 | 5.773 | 6.187 | 7.149 |
| 80,000 | Track gain | 1,251.941 | 3.270 | 4.904 | 5.807 | 6.659 |
| 80,000 | Clip position | 1,182.341 | 5.268 | 7.108 | 9.371 | 19.436 |

The timer includes validation, diff, project hash, journal write and disk flush on each call to `Store::apply`. It excludes initial open, final close, CLI startup and MCP transport. The original user measurements used a different fixture.

## End-to-end MCP edits

The [stdio benchmark](../../../tools/bench_mcp_edits.py) keeps one server session open and times from request serialization to parsing the result, including checking the journal under the project lock. Each edit checks the revision and change count. A final CLI replay checks the project hash. Each single-edit row covers 500 calls. Each 100-operation row covers 100 calls touching all tracks or clips per call. The following runs used the same quieter conditions as the open-store test. Times are milliseconds.

| Notes | Operation | Batch size | Median | p95 | p99 | Max | Over 20 ms |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Track gain | 1 | 8.419 | 10.426 | 12.864 | 105.759 | 1 |
| 10,000 | Clip position | 1 | 9.530 | 13.297 | 14.246 | 19.097 | 0 |
| 80,000 | Track gain | 1 | 8.552 | 12.732 | 13.891 | 20.158 | 1 |
| 80,000 | Clip position | 1 | 11.095 | 14.239 | 15.475 | 18.171 | 0 |
| 10,000 | Track gain | 100 | 10.659 | 14.026 | 15.653 | 16.209 | 0 |
| 10,000 | Clip position | 100 | 12.837 | 15.502 | 16.081 | 16.861 | 0 |
| 80,000 | Track gain | 100 | 10.086 | 12.854 | 14.239 | 15.350 | 0 |
| 80,000 | Clip position | 100 | 12.785 | 15.102 | 16.852 | 17.204 | 0 |

**The budget is not guaranteed under load.** Two earlier 2,000-call MCP trials during other development activity had 14 and 88 single-edit misses. The worst was 241.962 ms. In the second trial 80,000-note faders reached 59.391 ms at p95. An earlier 400-call run with 100 operations per call had 86 misses, including 80 of 100 fader batches on the smaller project. Open-store timing also varied. An earlier set of four 500-edit runs had p99 between 6.444 and 10.301 ms, while a separate busy pass reached 105.681 ms at p99. The tests did not isolate the cause of those stalls. No result here establishes drag latency or edit-to-audio time.

## Changes and limits

The [store](../../../crates/studio/src/store.rs) applies common track, clip and device updates to an arrangement retaining all content IDs. The note and controller maps stay in the live project until the journal commit succeeds. Edits that can change notes and stale-base merges still use the full model. The [hash cache](../../../crates/studio/src/store_hash.rs) retains canonical JSON bytes for the contents and a BLAKE3 state after those bytes. A fader usually reuses that state. Moving a clip changes earlier bytes in the canonical stream, so BLAKE3 processes cached contents in parallel. The benchmark compares each series' final hash with a full `Project::hash()`.

Every accepted batch is still synchronously flushed. Creation, dirty close and journal recovery write snapshots directly. Every 500 revisions a worker stages a private snapshot with shared, immutable note bytes. A later commit publishes a completed snapshot under the lock. Explicit checkpoints and dirty close flush the current state. A crash before publication falls back to the earlier snapshot plus the journal. A live MCP connection releases the project lock between calls and checks the journal length and final seal under lock before reusing its parsed project. If another writer appended an edit, the session reopens and verifies the journal.

## Reproduce

```sh
cargo run --release --locked -p alujo-studio --example edit_speed -- 500
cargo test --locked -p alujo-studio --test edit_speed --test project
cargo build --locked --release --bin alujo
python tools/bench_mcp_edits.py target/release/alujo 500
python tools/bench_mcp_edits.py target/release/alujo 100 --width 100
```

The [regression tests](../../../crates/studio/tests/edit_speed.rs) compare full and projected edits, previews, diffs, note changes, rejected batches, undo and redo. They also check recovery from a stale snapshot, handoff between writers, and that a suspended session cannot overwrite a newer snapshot.
