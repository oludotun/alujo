# Using studio operations

The [generated reference](phase-01-ops-reference.md) lists each operation, its input fields and a complete JSON example. Run `alujo ops` to list the names. Run `alujo ops clip.split --schema --json` or call MCP `describe_ops` with `{"name":"clip.split"}` to inspect the same schema.

## Apply an edit

On a new project, save this as `edit.json` and run `alujo apply <dir> edit.json --dry-run`. Remove `--dry-run` to commit.

```json
{
  "base": 0,
  "author": "example",
  "ops": [
    {"op":"track.create","id":"trk_a","value":{"name":"Keys"}},
    {"op":"device.insert","track":"trk_a","value":{"kind":"synth"}},
    {"op":"content.create","id":"cnt_a"},
    {"op":"notes.add","id":"cnt_a","text":"C4:w"},
    {"op":"clip.create","id":"clp_a","value":{"track":"trk_a","content":"cnt_a"}},
    {"op":"clip.split","id":"clp_a","at":15360}
  ]
}
```

Positions and durations use 15,360 ticks per quarter note. A whole note spans 61,440 ticks. In a note operation, `id` names the content. A note's own `at` is relative to the operation's `at` when inserting it. Supply either `text` or `notes`.

Use the current revision for `base`. The store checks intervening edits if the revision is older. The documented schemas describe individual inputs. The project checks references, ordering, routing, sample rates and other cross-field constraints when applying a batch. Send history actions alone.

## Read the examples

Field tables use `[]` for array entries and `*` for map values. A dash means no extra unit or numeric restriction is specified. The JSON schema includes field examples and, where appropriate, numeric bounds, enums, patterns and defaults. `x-unit` records the unit. `x-omitted` describes context-dependent behavior, such as allocating a new ID or keeping an existing value. Updates replace each supplied field, including complete maps and arrays.

Examples are independent. Replace sample IDs with IDs from the target project and supply an unused ID for each new entity. The sample asset hash stands for a real local asset at the project sample rate. A split point must be strictly inside its clip. A deletion requires that the remaining references still resolve.

## Maintain the reference

In `crates/studio/src/schema.rs`, the `operations!` macro defines each envelope and its description. Payload records derive `JsonSchema` alongside their serde implementation. A shared traversal annotates fields and supplies both the reference and CLI help. Add domain-specific units and bounds in `annotate` when introducing a new quantity.

`schema::generate(name, seed)` returns a JSON operation. Seed zero yields the reference example. Other seeds vary independent values and keep fixture references stable. IDs and project-dependent values can therefore be identical across seeds. The tests apply every operation to a matching project, exercise undo and redo through the journal and check the generated manual for drift.

After changing a record or envelope, regenerate the checked-in reference with this PowerShell command sequence.

```powershell
$env:ALUJO_UPDATE_OPS = '1'
cargo test --locked -p alujo-studio --lib schema::tests::reference_is_current
Remove-Item Env:ALUJO_UPDATE_OPS
cargo test --locked -p alujo-studio --lib schema
```
