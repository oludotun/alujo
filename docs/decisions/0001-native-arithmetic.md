# 0001 Native arithmetic

Accepted for the Phase 0 renderer on 30 December 2026.

## Context

The same score must survive changes in CPU, worker count and callback length. Standard-library transcendental functions and unordered bus reductions can introduce platform or schedule dependence.

## Decision

Use libm 0.2.16 without its default architecture feature, f64 recursive state, narrow f32 at the interfaces, and guard the thread floating-point environment. Dispatch eight-lane arithmetic to scalar, SSE2, AVX2 or NEON after feature detection. Reduce the lanes with one fixed tree. Keep unsafe code limited to the architecture modules in the DSP crate. Source tasks write independent buffers and the reducer visits them in ID order.

## Consequences

The [audio experiment](../results/phase0/README.md) passed on the four targets. Keep the compiler and lockfile pinned. Re-test each toolchain change. Integer conversions use Rust casts and the SIMD speedup has not been established. The reference scheduler materializes source buffers for the whole piece. The real-time graph still needs bounded buffers and persistent workers.
