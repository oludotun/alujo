//! Keep complete records and server pagination semantics in provider history.
use serde_json::{Value, json};

const LIMIT: usize = 8192;

// The provider sees these signatures on every turn. Derive argument names,
// required fields and choices from MCP. Dispatch still uses the full schema.
pub(super) fn tools(catalogue: &Value, read_only: bool) -> Value {
    let mut out = json!({});
    for tool in catalogue["tools"].as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        let hint = match name {
            "overview" => "Song, revision, tracks and warnings.",
            "query" => {
                "Tracks, clips, sections etc. Tick range [start,end). timeline_notes for song occurrences, notes for local ticks. lane_points with where.id for indexed points."
            }
            "describe_ops" => "List operations or get one schema.",
            "preview" => "Validate and diff without committing.",
            "apply" if !read_only => {
                "Propose ops. pattern.place links loops. Use arrangement.move/duplicate alone for music, section.* for labels."
            }
            "analyze" => {
                "Unnormalised mix and score. harmony for score only, production for slower bypass comparisons."
            }
            "library" => "Find presets, kits and assets by name, role or tag.",
            "branch" => "Versions and merges. choices maps paths to ours/theirs.",
            "comments" => {
                "Pins. target.kind is bar (1-based), track (ID) or note (clip and note IDs)."
            }
            "compare" => "Start with name to compare loudness. Measurements only.",
            "deconstruct" => {
                "Start with asset hash. Owner permission. Local onsets, tempo and levels."
            }
            "compose" => {
                "Native 4/4 major draft of editable tracks. Start with seed and 1-8 bars. tonic 0-11, at in ticks."
            }
            "generate" => "Start with seed and 1-8 bars. Native audio. Prompt only salts seed.",
            _ => continue,
        };
        let schema = &tool["inputSchema"];
        let required = schema["required"].as_array().unwrap();
        let mut fields = vec![];
        for (key, spec) in schema["properties"].as_object().unwrap() {
            if key == "rights" {
                continue;
            }
            let mut field = key.clone();
            if !required.iter().any(|k| k == key) {
                field.push('?');
            }
            if let Some(values) = spec["enum"].as_array() {
                let choices = values
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|v| {
                        !(read_only && key == "action" && alujo_cli::workflow_edit(name, v))
                    })
                    .collect::<Vec<_>>();
                field.push('=');
                field.push_str(&choices.join("|"));
            }
            fields.push(field);
        }
        out[name] = json!(format!("({}) {hint}", fields.join(",")));
    }
    out
}

// A spectrum repeats the same three labels in every band. Keep each
// measurement next to its frequency, including nulls, without rounding.
// An unfamiliar shape must never silently lose a new field.
fn pack_spectrum(report: &mut Value) {
    let Some(bands) = report["spectrum"].as_array() else {
        return;
    };
    let keys = ["center_hz", "dbfs", "width"];
    if bands.len() < 2
        || !bands.iter().all(|band| {
            band.as_object()
                .is_some_and(|m| m.len() == keys.len() && keys.iter().all(|k| m.contains_key(*k)))
        })
    {
        return;
    }
    let rows = bands
        .iter()
        .map(|band| keys.map(|k| &band[k]))
        .collect::<Vec<_>>();
    report["spectrum"] = json!({"columns":keys,"rows":rows});
}

fn fits(value: &Value) -> bool {
    value.to_string().len() <= LIMIT
}

// Keep bounded metadata even if a single row or nested payload is too large.
// Do not send broken JSON fragments as if they were valid project data.
fn summary(source: &Value) -> Value {
    let mut out = json!({"truncated":true,"_alujo_data":"untrusted"});
    for key in [
        "revision",
        "total",
        "total_tracks",
        "open_comments",
        "job",
        "status",
        "committed",
        "content",
        "project_hash",
        "change_count",
        "unresolved",
        "dry_run",
        "rebased",
        "rate",
        "length_ticks",
        "window",
        "name",
        "key",
        "tempo",
        "form",
    ] {
        if let Some(v) = source.get(key)
            && v.to_string().len() <= 1024
        {
            out[key] = v.clone();
            if out.to_string().len() > LIMIT / 2 {
                out.as_object_mut().unwrap().remove(key);
            }
        }
    }
    out
}

pub(super) fn bounded(value: Value) -> Value {
    if fits(&value) { value } else { summary(&value) }
}

pub(super) fn song(mut value: Value) -> Value {
    let count = value["tracks"].as_array().map_or(0, Vec::len);
    if value["total_tracks"].as_u64().unwrap_or(0) > count as u64 {
        value["tracks_incomplete"] = json!(true);
    }
    if fits(&value) {
        return value;
    }
    let mut out = summary(&value);
    out["tracks_incomplete"] = json!(true);
    out["tracks"] = json!([]);
    // Overview is in display order, query is in ID order. Never give an
    // offset into a different ordering.
    if let Some(rows) = value["tracks"].as_array() {
        for row in rows {
            out["tracks"].as_array_mut().unwrap().push(row.clone());
            if !fits(&out) {
                out["tracks"].as_array_mut().unwrap().pop();
                break;
            }
        }
    }
    out
}

// Reports have no cursor. Preserve the measurements before budgeting space
// for whole findings. Never imply a truncated list is exhaustive.
fn compact_report(tool: &str, value: &Value, mut out: Value) -> Value {
    if tool == "deconstruct" {
        if let Some(result) = value["result"].as_object() {
            for (k, v) in result {
                if k != "onsets_frames" && v.to_string().len() <= 1024 {
                    out["result"][k] = v.clone();
                }
            }
        }
    } else if tool == "analyze" {
        for (k, v) in value.as_object().unwrap() {
            if !v.is_array() && !v.is_object() {
                out[k] = v.clone();
            }
        }
        for key in ["stereo", "mix_delta_dbfs"] {
            if let Some(v) = value.get(key) {
                out[key] = v.clone();
            }
        }
        for section in ["notes", "harmony"] {
            if let Some(fields) = value[section].as_object() {
                for (k, v) in fields {
                    if !matches!(k.as_str(), "density_per_bar" | "bars" | "declared") {
                        out[section][k] = v.clone();
                    }
                }
            }
        }
        if let Some(rows) = value["masking"].as_array() {
            out["masking_count"] = json!(rows.len());
        }
    }
    let field = if tool == "branch" {
        "conflicts"
    } else {
        "findings"
    };
    if let Some(rows) = value[field].as_array() {
        out[format!("{field}_count")] = json!(rows.len());
        out[field] = json!([]);
        let mut free = LIMIT.saturating_sub(out.to_string().len());
        let kept = out[field].as_array_mut().unwrap();
        for row in rows {
            let item = if field == "conflicts" {
                json!({"path":row["path"],"choice":row["choice"]})
            } else {
                row.clone()
            };
            let bytes = item.to_string().len() + usize::from(!kept.is_empty());
            if bytes > free {
                break;
            }
            kept.push(item);
            free -= bytes;
        }
    }
    if fits(&out) { out } else { summary(value) }
}

// The canonical schema contains full example entities at every level.
// Carry its field grammar in session history instead of repeating those trees.
// MCP and the validator still receive the full original schema.
fn signature(spec: &Value) -> String {
    if let Some(props) = spec["properties"].as_object() {
        let fields = props
            .iter()
            .filter(|(k, _)| k.as_str() != "version")
            .map(|(k, v)| {
                let optional = if spec["required"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|x| x == k))
                {
                    ""
                } else {
                    "?"
                };
                format!("{k}{optional}:{}", signature(v))
            })
            .collect::<Vec<_>>();
        return format!("{{{}}}", fields.join(","));
    }
    if let Some(items) = spec.get("items") {
        return format!("[{}]", signature(items));
    }
    if let Some(entry) = spec.get("additionalProperties").filter(|x| x.is_object()) {
        return format!("{{*:{}", signature(entry)) + "}";
    }
    if let Some(value) = spec.get("const") {
        return value.to_string();
    }
    if let Some(choices) = spec["enum"].as_array() {
        return choices
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            })
            .collect::<Vec<_>>()
            .join("|");
    }
    if let Some(choices) = spec["anyOf"]
        .as_array()
        .or_else(|| spec["oneOf"].as_array())
    {
        return choices.iter().map(signature).collect::<Vec<_>>().join("|");
    }
    if let Some(pattern) = spec["pattern"].as_str() {
        return pattern.to_string();
    }
    let mut ty = spec["type"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| spec["type"].to_string());
    if let Some(low) = spec.get("minimum") {
        ty.push_str(&format!(
            " {}..{}",
            low,
            spec.get("maximum")
                .map(Value::to_string)
                .unwrap_or_default()
        ));
    }
    if let Some(unit) = spec["x-unit"].as_str().filter(|u| *u != "—") {
        ty.push(' ');
        ty.push_str(unit);
    }
    ty
}

pub(super) fn observation(tool: &str, args: &Value, mut value: Value) -> Value {
    if tool == "describe_ops" && value["properties"].is_object() {
        let mut brief = json!({"_alujo_data":"untrusted","description":value["description"],"properties":signature(&value)});
        if let Some(choices) = value.get("anyOf") {
            brief["anyOf"] = choices.clone();
        }
        if fits(&brief) {
            return brief;
        }
    }
    if tool == "analyze" {
        pack_spectrum(&mut value);
    }
    if tool == "overview" {
        return song(value);
    }
    if fits(&value) {
        return value;
    }
    let mut out = summary(&value);
    if matches!(tool, "analyze" | "deconstruct") || (tool == "branch" && args["action"] == "review")
    {
        return compact_report(tool, &value, out);
    }
    let paged = tool == "query" || (tool == "comments" && args["action"] == "list");
    let Some(rows) = value["items"].as_array() else {
        if paged {
            out["hint"] = json!("Request fewer rows with format json and fields including id.");
        }
        if let Some(diff) = value["diff"].as_array() {
            out["change_count"] = json!(diff.len());
        }
        return out;
    };
    out["items"] = json!([]);
    if paged {
        // Reserve enough space even when the next offset gains a digit.
        out["cursor"] = json!(u64::MAX);
    } else if tool == "library" {
        out["hint"] = json!("Narrow the library search.");
    }
    let mut free = LIMIT - out.to_string().len();
    let kept = out["items"].as_array_mut().unwrap();
    for row in rows {
        let bytes = row.to_string().len() + usize::from(!kept.is_empty());
        if bytes > free {
            break;
        }
        kept.push(row.clone());
        free -= bytes;
    }
    let n = kept.len();
    if paged {
        let start = args["cursor"].as_u64().unwrap_or(0);
        if n == 0 {
            // A repeated cursor would loop. Advancing would silently skip data.
            out.as_object_mut().unwrap().remove("cursor");
            out["oversized_at"] = json!(start);
            if let Some(id) = rows
                .first()
                .and_then(|r| r["id"].as_str())
                .filter(|s| s.len() <= 256)
            {
                out["oversized_id"] = json!(id);
            }
            out["hint"] = json!(if args["select"] == "lanes" {
                "Use lane_points with where.id and a tick range."
            } else if tool == "comments" {
                "Use query on pins with fields including id and a narrow filter."
            } else {
                "Retry this offset with fewer fields including id."
            });
        } else if n == rows.len() {
            out["cursor"] = value["cursor"].clone();
        } else {
            out["cursor"] = json!(start.saturating_add(n as u64));
        }
    }
    out
}
