# Phase 1 MCP checks

On 30 December 2026 the Windows x64 release build passed the three applicable general server scenarios from the [official conformance runner](https://github.com/modelcontextprotocol/conformance) at protocol revision 2025-11-25. The runner requires an HTTP URL. The [test script](../../../tools/check_mcp.mjs) starts a temporary loopback relay for each scenario, forwards JSON-RPC messages to a fresh `alujo mcp` process and checks the runner's saved results. Alujo itself only serves stdio.

| Scenario | Passed | Checks |
| --- | ---: | --- |
| `server-initialize` | 2/2 | Handshake and response wire schema |
| `ping` | 2/2 | Ping response and wire schema |
| `tools-list` | 3/3 | Tool structure, names and wire schema |

All three reported zero failures and zero warnings. This covers seven checks. The wider suite includes HTTP-specific behavior, optional capabilities, clients and named fixture tools such as `test_error_handling`. Those scenarios were outside this run.

## Direct stdio tests

The [official TypeScript SDK](https://github.com/modelcontextprotocol/typescript-sdk) connected to the release binary directly and exercised all eight tools. The test discovered operations and presets, previewed an edit, checked that a notification could not commit it, applied the edit once, queried the track, analyzed a silent project and checked that a verified WAV render returned a PCM hash and a file. It also checked two protocol errors, twelve schema errors, an inverted range and a revision conflict. The revision stayed unchanged after failures.

The returned `overview` text used **639 of 1,500 tokens** with `o200k_base`. The test adds 30 tracks, each with a synth and EQ, and 120 clips sharing empty content across eight sections. This measurement covers the tool's text for this fixture. Other IDs, roles, device names, warnings, tokenizers and transport overhead can change the count.

Three [Rust tests](../../../crates/cli/src/mcp.rs) also passed. They cover malformed input, recovery on the next line, request IDs, version negotiation, notification handling, session state and the [distinction between protocol and tool errors](https://modelcontextprotocol.io/specification/2025-11-25/server/tools#error-handling).

## Reproduce

Run from the repository root with Node 22.22.0 and npm. Test packages and runner reports stay under `target/mcp-conformance`. The script creates and removes a temporary project.

```sh
cargo test --locked -p alujo-cli mcp::
cargo build --release --locked --bin alujo
npm install --prefix target/mcp-conformance --ignore-scripts --no-audit --no-fund @modelcontextprotocol/conformance@0.2.0 @modelcontextprotocol/sdk@1.32.3 js-tiktoken@1.0.21
node tools/check_mcp.mjs
```

On this Windows host Node 24.15.0 aborted in libuv when the runner exited after the first scenario. The successful run used this local Node 22 binary for the last command. It leaves the system Node installation unchanged.

```powershell
npm install --prefix target/mcp-conformance --ignore-scripts --no-audit --no-fund node-win-x64@22.22.0
target/mcp-conformance/node_modules/node-win-x64/bin/node.exe tools/check_mcp.mjs
```
