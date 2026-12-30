# Private audio maths dependency

The source tree, build script, configure.rs and [licence and attribution](LICENSE.txt)
are from [libm 0.2.16](https://crates.io/crates/libm/0.2.16), archive SHA-256
`b6d2cec3eae94f9f509c767b45932f1ada8350c4bdb85af2fcab4a3c14807981`. The Rust source
differs only by formatting. To reproduce the import, unpack the verified crate
and run `rustfmt --edition 2021 src/lib.rs build.rs` from its top-level directory
using the workspace toolchain (Rust 1.95.0). All 149 files in the source tree,
build scripts and licence then match the import byte for byte.

The local manifest renames the package, disables publication and omits all
features and development dependencies. This prevents Cargo feature unification
with the UI's registry libm, even in a combined build. Keep the projects'
package identities distinct.

For an upgrade, verify the crate checksum, replace the upstream files together,
review configuration and licence changes, and rerun the accuracy tests, the
combined lab build and the four-platform comparison.
