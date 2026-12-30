# Contributing to Alujo

See the [Phase 2 tasks](docs/spec/phase-02.md) and [open checks](docs/results/phase2/README.md). Keep changes small and include a test that demonstrates the behaviour. For a design decision, copy the [template](docs/decisions/template.md) to `docs/decisions/NNNN-title.md`.

Sign off every commit with `git commit -s` to certify the [Developer Certificate of Origin](https://developercertificate.org/). Use a name and email you are comfortable publishing. A GitHub no-reply address is fine.

## Local checks

Use rustup, Python 3.10 or newer and cargo-deny. Run from the repository root.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked --release
python tools/check_f3.py
python docs/spec/check_spec.py
python tools/check_phase0.py
cargo deny --locked --all-features check
```

Run the separate [desktop checks](desktop/README.md#development-checks) for the editor and shared engine. For the full studio checks, see [Phase 1 results](docs/results/phase1/README.md). The release suite runs 100,000 generated edit sequences. Debug builds run a shorter sample.

The time, DSP, kernel and studio crates inherit the workspace Clippy rules. They ban platform maths, fused multiply-add, clock reads, thread IDs and unordered collection types. This deliberately rejects even non-iterating uses of the two hash collections in those crates. The CLI is outside the audio path. The negative fixture in `tests/f3` must fail to compile under the lint rules.

The maths test reads checked-in inputs and expected results as hexadecimal IEEE 754 bit patterns. To regenerate them, install `mpmath==1.3.0` in an isolated Python environment and run `python tools/math_vectors.py`. Normal builds and tests do not require mpmath.

For combined builds on Windows, run `python tools/check_math_isolation.py` and `cargo test --manifest-path lab/Cargo.toml --workspace --locked`. These check the resolved maths features and the live fixture hash with the UI selected. Keep the [vendored sources](vendor/alujo-libm/README.md) separate from application changes.

Investigate a changed reference hash before updating it. Document intentional audio changes and bump the engine version. Keep the core free of GPL dependencies. Declare licences in each crate manifest, commit the lockfile and run cargo-deny for dependency changes.
