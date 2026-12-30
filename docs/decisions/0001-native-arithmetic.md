# 0001 Native arithmetic

Accepted for the Phase 0 renderer on 30 December 2026.

## Context

The same score must survive changes in CPU, worker count and callback length. Standard-library transcendental functions and unordered bus reductions can introduce platform or schedule dependence.

## Decision

Use the source of [libm 0.2.16](../../vendor/alujo-libm/README.md) under a private Cargo package identity. Disabling defaults on a shared dependency let a UI dependency enable architecture code in the combined build. The private manifest declares no selectable features. The Windows workflow checks the dependency graph and renders the 48 kHz fixture with the UI and host selected together.

Use f64 for recursive state and bus sums. Narrow to f32 between nodes. Set and restore the floating-point environment on render workers and device callbacks. Dispatch the effect send and stereo return once per block. Adjacent frames can run in parallel, while each frame keeps the same reduction tree. Only the environment and SIMD modules use unsafe code in Alujo DSP.

Offline, a per-render Rayon pool shuffles independent voices and reduces their buffers in ID order. The drum bus runs independently of the sidechained strip. The previous window’s reverb and master can run alongside those tasks. State within each path advances in time order. Live pulls use the same nodes on one thread with no worker handoff.

## Consequences

Keep the compiler and lockfiles pinned. Recheck the [audio results](../results/phase0/README.md) after any source or toolchain update, including the vendored maths. Specialising block kernels avoids paying an AVX2 call for each arithmetic operation. Single-operation benchmarks do not predict complete graph throughput. The fixture has serial dependencies and limited parallel work. The fastest worker count can vary by machine.
