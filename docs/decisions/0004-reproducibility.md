# 0004 State the reproducibility result at fixture scope

Accepted on 30 December 2026.

## Context

The [clean-build matrix](https://github.com/oludotun/alujo/actions/runs/52715394600) tests one fixed 60-second native graph on four target systems. It does not exercise every future instrument, graph or export path.

## Decision

Publish the three reference PCM hashes and reproduction commands. Report a match only for a given rate and version of the fixture. Retain cross-platform bit identity as the D2 design requirement. Do not advertise a verified arbitrary-project export until the project model and full export tests exist.

## Consequences

Rust 1.96.0 matched 1.95.0 here. This is not a blanket guarantee for compiler upgrades. A future native-audio change requires rerunning the matrix. Changes to a golden hash require a documented reason and an engine version bump. Third-party plugin output, model inference and live inputs remain separate levels.
