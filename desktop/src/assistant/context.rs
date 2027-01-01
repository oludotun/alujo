//! Keep complete records and server pagination semantics in provider history.
use serde_json::{Value, json};

const LIMIT: usize = 8192;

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

pub(super) fn observation(tool: &str, args: &Value, value: Value) -> Value {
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
            out["hint"] = json!(if tool == "comments" {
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
