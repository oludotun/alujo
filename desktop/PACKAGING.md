# Alujo desktop previews

These unsigned archives are for local development. The source and build instructions are in [oludotun/alujo](https://github.com/oludotun/alujo). Keep the matching revision with each build and include the corresponding source when distributing binaries. Desktop code is GPL-3.0-or-later. The archive includes dependency names and upstream notices.

## Run

- Windows users can extract the ZIP and open `Alujo/Alujo.exe`.
- On macOS, extract the ZIP and move `Alujo.app` to Applications. A managed device may restrict unsigned apps.
- On Linux, extract the tar.gz and run `./Alujo/Alujo`. The default package uses ALSA and requires a Vulkan-capable driver, X11 or Wayland and a desktop file portal.

First launch opens a project in your Alujo settings directory. You can also pass a project folder as the first argument. Projects and preferences stay outside the archive. Delete the extracted application to uninstall.

If the app panics, inspect `last-crash.txt` under the Alujo settings directory. It records the version, OS and source location and stays local. You choose what to share in an issue. Review any content before sending. No automatic uploads.

## Build

Run `python desktop/package.py` from the repository root, or `./desktop/package-windows.ps1` on Windows. Each command builds for the current host with locked dependencies and writes an archive and SHA-256 file to `desktop/target/packages/`. Run separately on each operating system. Use `--skip-build` only for the matching release binary from the same tree.

The Windows x64 package enables ASIO. The build helper downloads the Steinberg ASIO SDK 2.3.5 and libclang runtime 21.1.8 to `desktop/target/asio-build` and checks both SHA-256 digests. These are build inputs. The archive includes the SDK licence and source URL. ASIO is a registered trademark of Steinberg Media Technologies GmbH. Install the hardware manufacturer's ASIO driver separately if needed. The packager checks the executable's version and audio features via `--audio-build` and rejects instrumented binaries.

To test the Windows build with ASIO and allocation counters, run the following from the repository root with the MSVC Rust toolchain.

```powershell
python desktop/asio_build.py test --locked --release --manifest-path desktop/Cargo.toml --features asio,rt-audit --all-targets
```

For a release check, extract on a fresh machine, verify the archive digest, launch, create a clip, play, save, quit and reopen. Confirm the Inspector width and visibility survive the restart. Record graphics and audio device names. The workflow checks that the packaged binary can run the engine and read the fixture. The interactive test still requires a real desktop.

## Dependency review

On 30 December 2026, cargo-deny 0.22.3 checked the locked desktop graph on the ZBook. The supported targets are Windows x64, Linux x64 and Apple Silicon macOS. The default features passed all four checks, with 22 duplicate-version warnings. The all-features check including optional audio backends passed advisories, bans, licences and sources with 26 duplicate-version warnings. These checks inspect dependencies, so they do not verify builds or driver support on those platforms.

```sh
cargo deny --manifest-path desktop/Cargo.toml --locked --all-features check
```

The desktop policy allows GPL-3.0-or-later only for Alujo's desktop and CLI crates. Import-only Symphonia crates retain their MPL-2.0 exceptions. Additional exceptions name the embedded font crate, specific Unicode data crates and the target-lexicon build dependency. The root core and CLI workflow remains separate.
