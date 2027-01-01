//! P5-07. These are the same six entry points in standalone and connected
//! sessions. Never take a filesystem path, provider or grant from a request.
use alujo_studio::{Error, Result, inspect, model::*, ops, provenance, store::Store, versions};
use serde_json::{Value, json};
use std::path::Path;
mod jobs;
mod production;

pub fn catalogue(tool: &mut impl FnMut(&str, &str, Value, &[&str])) {
    let text = json!({"type":"string"});
    let base = json!({"type":"integer","minimum":0});
    let choices = json!({"type":"object","description":"Conflict path to ours or theirs. Use * as fallback."});
    tool(
        "branch",
        "List versions or review a merge. Create, switch, merge and discard require the current base. Switching, merging and discarding always require owner review.",
        json!({"action":{"type":"string","enum":["list","review","create","switch","merge","discard"]},
            "base":base,"name":text,"choices":choices}),
        &["action"],
    );
    tool(
        "comments",
        "List pins or create, update, repin, resolve, reopen or delete. Use base for edits. Target kind is bar (one-based bar, optional section), track (track ID) or note (clip and note IDs).",
        json!({"action":{"type":"string","enum":["list","create","update","repin","resolve","reopen","delete"]},
          "base":base,"id":text,"text":text,"target":{"type":"object","properties":{
             "kind":{"type":"string","enum":["bar","track","note"]},"bar":{"type":"integer","minimum":1},
             "section":text,"track":text,"clip":text,"note":text},"required":["kind"],"additionalProperties":false},
          "resolved":{"type":"boolean"},"detached":{"type":"boolean"},"track":text,
          "limit":{"type":"integer","minimum":1,"maximum":1000},"cursor":base}),
        &["action"],
    );
    let job = json!({"action":{"type":"string","enum":["start","status","result","cancel"]},"job":text,"base":base});
    let mut compare = job.clone();
    compare["name"] = text.clone();
    compare["kind"] = json!({"type":"string","enum":["branch","merge","snapshot"]});
    compare["choices"] = choices;
    tool(
        "compare",
        "Start a synchronized loudness comparison with base and name. Poll status, result or cancel with job. Returns measurements only.",
        compare,
        &["action"],
    );
    let mut analysis = job.clone();
    analysis["asset"] = text.clone();
    analysis["rights"] = json!({"type":"string","enum":["own","licensed","private_study"]});
    tool(
        "deconstruct",
        "Start with base and a registered asset hash to measure onsets, tempo candidates and levels locally. Only after owner rights confirmation. No separation or transcription. Use job for status, result or cancel.",
        analysis,
        &["action"],
    );
    let mut draft = job;
    draft["action"]["enum"]
        .as_array_mut()
        .unwrap()
        .push(json!("submit"));
    draft["seed"] = base.clone();
    draft["bars"] = json!({"type":"integer","minimum":1,"maximum":8});
    draft["at"] = base;
    draft["tonic"] = json!({"type":"integer","minimum":0,"maximum":11});
    draft["role"] = json!({"type":"string","enum":["arrangement","drums","bass","keys","lead"]});
    tool(
        "compose",
        "Start a seeded native major-key 4/4 draft with base, seed, bars, optional role, tonic and at tick. Use job for status, result or cancel. Submit a finished job with base to propose editable tracks.",
        draft.clone(),
        &["action"],
    );
    draft["prompt"] = text;
    tool(
        "generate",
        "As compose, but render a native instrumental audio take. Optional prompt salts the seed only. No external models. Submit a finished job with base for owner review.",
        draft,
        &["action"],
    );
}

pub enum Route {
    Reply(Value),
    Edit(Value),
    Review(Value),
}
fn bad(msg: &str) -> Error {
    Error::new("E_SCHEMA", "arguments", msg)
}
fn exact(args: &Value, allowed: &[&str]) -> Result<()> {
    if args.as_object().is_none_or(|v| {
        v.keys()
            .any(|k| k != "action" && !allowed.contains(&k.as_str()))
    }) {
        return Err(bad("Unexpected field for this action"));
    }
    Ok(())
}
fn current(s: &Store, args: &Value) -> Result<()> {
    let base = args["base"]
        .as_u64()
        .ok_or_else(|| bad("Supply base from overview"))?;
    if s.revision() != base {
        return Err(Error::new(
            "E_CONFLICT",
            "base",
            "Refresh the current revision",
        ));
    }
    Ok(())
}
pub fn expanded(name: &str) -> bool {
    matches!(
        name,
        "comments" | "branch" | "compose" | "generate" | "compare" | "deconstruct"
    )
}
pub fn mutation(tool: &str, action: &str) -> bool {
    match tool {
        "branch" => !matches!(action, "review" | "list"),
        "comments" => action != "list",
        "compose" | "generate" => action == "submit",
        _ => false,
    }
}
pub fn route(s: &Store, grant: &str, name: &str, mut args: Value) -> Result<Route> {
    let action = args["action"].as_str().unwrap_or_default().to_owned();
    if name == "branch" {
        if action == "list" {
            exact(&args, &[])?;
            return Ok(Route::Reply(versions::list(s)?));
        }
        if !matches!(action.as_str(), "review" | "merge") && args.get("choices").is_some() {
            return Err(bad("Choices require merge or review"));
        }
        current(s, &args)?;
        args["action"] = json!(format!("branch.{action}"));
        if action == "review" {
            return Ok(Route::Reply(versions::prepare(s, &args)?.1));
        }
        return Ok(Route::Review(json!({"workflow":"branch","options":args})));
    }
    if name == "comments" {
        if action == "list" {
            exact(&args, &["resolved", "detached", "track", "limit", "cursor"])?;
            let mut q =
                json!({"select":"pins","where":{},"limit":args["limit"],"cursor":args["cursor"]});
            for k in ["resolved", "detached", "track"] {
                if let Some(v) = args.get(k) {
                    q["where"][k] = v.clone();
                }
            }
            let mut response = inspect::query(&s.project, &q)?;
            response["revision"] = json!(s.revision());
            return Ok(Route::Reply(response));
        }
        current(s, &args)?;
        exact(&args, &["id", "base", "target", "text"])?;
        let obj = args.as_object_mut().unwrap();
        obj.remove("action");
        obj.remove("base");
        args["op"] = json!(format!("comment.{action}"));
        return Ok(Route::Edit(json!({"base":s.revision(),"ops":[args]})));
    }
    jobs::handle(s, grant, name, &action, args)
}

/// Rebuild exclusively from a server-created recipe. A journal edit, even
/// one with unchanged audio, invalidates a pending proposal.
pub fn prepare(s: &Store, batch: &Value) -> Result<(Project, Value)> {
    let (p, op) = match batch["workflow"].as_str() {
        Some("branch") => versions::prepare(s, &batch["options"])?,
        Some("compose" | "generate") => production::prepare(s, batch)?,
        _ => return Err(bad("Unsupported workflow")),
    };
    p.validate()?;
    provenance::Index::new(&p)?;
    Ok((p, op))
}
pub fn checked(s: &Store, batch: &Value, expected: &str, diff: &Value) -> Result<(Project, Value)> {
    let (p, op) = prepare(s, batch)?;
    if p.hash() != expected || json!(ops::diff(&json!(s.project), &json!(p))) != *diff {
        return Err(Error::new(
            "E_CONFLICT",
            "proposal",
            "Review changed. Request a fresh proposal.",
        ));
    }
    if batch["workflow"] == "generate" {
        production::materialize(s, batch)?;
    }
    s.check_project_assets(&p)?;
    Ok((p, op))
}
