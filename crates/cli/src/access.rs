//! Agent-only dispatch. Local owner controls are deliberately absent from MCP.
use crate::workflows::{self, Route};
use alujo_studio::{
    Error, Result,
    store::{Store, atomic},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

mod vault;
use vault::Vault;
pub use vault::{manage, preflight};
pub const TOKEN_ENV: &str = "ALUJO_AGENT_TOKEN";

fn denied(reason: &str) -> Error {
    Error::new("E_PERMISSION", "agent", reason)
}
pub fn token() -> String {
    std::env::var(TOKEN_ENV).unwrap_or_default()
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Level {
    Read,
    Suggest,
    Branch,
    Direct,
}

impl Level {
    fn parse(level: &str) -> Result<Self> {
        match level {
            "read" => Ok(Self::Read),
            "suggest" => Ok(Self::Suggest),
            "branch" => Ok(Self::Branch),
            "direct" => Ok(Self::Direct),
            _ => Err(denied("Unknown permission level")),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Proposal {
    grant: String,
    level: Level,
    revision: u64,
    head: String,
    reason: String,
    batch: Value,
    diff: Value,
    expected: String,
}

fn check_project(root: &Path) -> Result<()> {
    let canonical = root.canonicalize()?;
    for name in [
        "ops.jsonl",
        ".alujo.lock",
        "assets",
        "originals",
        "exports",
        "receipts",
    ] {
        let path = root.join(name);
        if path.is_symlink() || (path.try_exists()? && path.canonicalize()? != canonical.join(name))
        {
            return Err(denied("Linked project paths are not available to agents"));
        }
    }
    Ok(())
}

/// Owner-only handoff. Never give the private journal the main writer lock.
pub fn owner_versions(main: &mut Store, options: &Value) -> Result<Value> {
    if options["action"] == "branch.adopt" {
        let id = options["agent"]
            .as_str()
            .map(|s| s.strip_prefix("agent-").unwrap_or(s))
            .filter(|s| s.len() == 24 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| denied("Expected a private branch grant ID"))?;
        let fork = branch(main, id, false)?;
        return alujo_studio::versions::adopt(main, options, &fork);
    }
    alujo_studio::versions::command(main, options)
}

fn branch(main: &Store, id: &str, create: bool) -> Result<Store> {
    let dir = main.root.join("branches");
    let path = dir.join(format!("agent-{id}"));
    if dir.is_symlink() || path.is_symlink() {
        return Err(denied("Linked branch directories are not allowed"));
    }
    if path.try_exists()? || !create {
        if path.canonicalize()?
            != main
                .root
                .canonicalize()?
                .join("branches")
                .join(format!("agent-{id}"))
        {
            return Err(denied("Expected a local project branch"));
        }
        check_project(&path)?;
        return Store::open(&path, false);
    }
    fs::create_dir_all(&dir)?;
    if dir.canonicalize()? != main.root.canonicalize()?.join("branches") {
        return Err(denied("Invalid branch directory"));
    }
    // Stage a complete, independent journal before making the branch visible.
    // Content-addressed assets are immutable and can be shared by hard link.
    let stage = dir.join(format!(".new-{id}-{}", std::process::id()));
    fs::create_dir(&stage)?;
    let init = (|| -> Result<()> {
        drop(Store::create(&stage, main.project.clone())?);
        let assets = main.root.join("assets");
        if assets.is_symlink() {
            return Err(denied("Linked asset directory"));
        }
        if assets.is_dir() {
            for entry in fs::read_dir(assets)? {
                let entry = entry?;
                let source = entry.path();
                if entry.file_type()?.is_file()
                    && matches!(
                        source.extension().and_then(|e| e.to_str()),
                        Some("wav" | "freeze" | "plugin")
                    )
                    && source
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    fs::hard_link(source, stage.join("assets").join(entry.file_name()))?;
                }
            }
        }
        fs::rename(&stage, &path)?;
        Ok(())
    })();
    if let Err(err) = init {
        let _ = fs::remove_dir_all(stage);
        return Err(err);
    }
    Store::open(&path, false)
}

// A newly created device or content may be a single whole-object diff.
fn contains_media(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(key, v)| {
            (matches!(key.as_str(), "plugin" | "audio" | "asset" | "frozen") && !v.is_null())
                || contains_media(v)
        }),
        Value::Array(items) => items.iter().any(contains_media),
        _ => false,
    }
}

// Inspect the whole batch and the engine's effective changes. Undo, cascades,
// nested replacements and content relinks must not bypass audio approval.
fn sensitive(batch: &Value, diff: &Value) -> bool {
    batch["ops"].as_array().is_none_or(|ops| {
        ops.iter().any(|op| {
            let name = op["op"].as_str().unwrap_or_default();
            name.starts_with("history.")
                || name.starts_with("asset.")
                || name.ends_with(".delete")
                || name.ends_with(".remove")
                || name.ends_with(".clear")
                || matches!(name, "device.replace" | "preset.load")
        })
    }) || diff.as_array().is_none_or(|changes| {
        changes.iter().any(|change| {
            let path = &change["path"];
            contains_media(&change["before"])
                || contains_media(&change["after"])
                || path[0] == "assets"
                || path[0] == "origins"
                || path.as_array().is_none_or(|parts| {
                    parts.iter().any(|field| {
                        matches!(
                            field.as_str(),
                            Some("audio" | "asset" | "regions" | "frozen" | "plugin" | "content")
                        )
                    })
                })
                || (change["existed"] == true
                    && change["exists"] == false
                    && matches!(
                        path[0].as_str(),
                        Some("clips" | "contents" | "tracks" | "devices")
                    ))
        })
    })
}

/// The same gate runs in the standalone journal owner and the desktop engine.
/// Keep the registry lock through commit so revoke and apply have a clear order.
pub fn tool(main: &mut Store, token: &str, name: &str, args: Value) -> Result<Value> {
    tool_inner(main, token, name, args, None)
}

/// The desktop bridge can audition authorized main edits while flushing the journal.
pub fn live_apply(
    main: &mut Store,
    token: &str,
    args: Value,
    preview: &mut dyn FnMut(alujo_studio::model::Project),
) -> Result<Value> {
    tool_inner(main, token, "apply", args, Some(preview))
}

fn tool_inner(
    main: &mut Store,
    token: &str,
    name: &str,
    mut args: Value,
    audition: Option<&mut dyn FnMut(alujo_studio::model::Project)>,
) -> Result<Value> {
    let mut vault = Vault::open(&main.root)?;
    let (grant, level) = vault.authenticate(token, &main.entries[0].checksum)?;
    crate::mcp::validate_tool(name, &args)?;
    let expanded = workflows::expanded(name);
    let action = args["action"].as_str().unwrap_or_default();
    if expanded && level == Level::Read && workflows::mutation(name, action) {
        return Err(denied("Read access cannot submit edits"));
    }
    if expanded || matches!(name, "render" | "analyze") || level == Level::Branch {
        check_project(&main.root)?;
    }
    if name == "apply" && level == Level::Read {
        return Err(denied("Read access cannot submit edits"));
    }
    let mut fork;
    let s = if level == Level::Branch {
        fork = branch(main, &grant, true)?;
        &mut fork
    } else {
        main
    };
    let name = if expanded {
        match workflows::route(s, &grant, name, args)? {
            Route::Reply(mut result) => {
                if level == Level::Branch {
                    result["branch"] = json!(format!("agent-{grant}"))
                }
                return Ok(result);
            }
            Route::Edit(batch) => {
                args = batch;
                "apply"
            }
            Route::Review(batch) => {
                let (project, op) = workflows::prepare(s, &batch)?;
                if op["op"] == "branch.create" && level != Level::Suggest {
                    return s.commit_as(s.revision(), project, op, &format!("agent:{grant}"));
                }
                let diff = json!(alujo_studio::ops::diff(&json!(s.project), &json!(project)));
                let proposal = Proposal {
                    grant,
                    level,
                    revision: s.revision(),
                    head: s.entries.last().unwrap().checksum.clone(),
                    reason: format!("Review {name} change"),
                    batch: batch.clone(),
                    diff: diff.clone(),
                    expected: project.hash(),
                };
                let id = vault.propose(proposal)?;
                return Ok(
                    json!({"proposal":id,"status":"pending_approval","committed":false,
                    "revision":s.revision(),"diff":diff,"batch":batch}),
                );
            }
        }
    } else {
        name
    };
    if matches!(name, "apply" | "preview") {
        args["author"] = json!(format!("agent:{grant}"));
    }
    let mut result = if name == "apply" {
        let live = level == Level::Direct && audition.is_some();
        let mut review = false;
        let preview = s.apply_if(
            args.clone(),
            |diff| {
                review = sensitive(&args, diff);
                level != Level::Suggest && !review
            },
            if live { audition } else { None },
        )?;
        if level == Level::Suggest || review {
            let p = Proposal {
                grant,
                level,
                revision: s.revision(),
                head: s.entries.last().unwrap().checksum.clone(),
                reason: if review {
                    "Destructive edit or media change"
                } else {
                    "Suggested edit"
                }
                .into(),
                batch: args,
                diff: preview["diff"].clone(),
                expected: preview["project_hash"].as_str().unwrap().to_owned(),
            };
            let id = vault.propose(p)?;
            return Ok(
                json!({"proposal":id,"status":"pending_approval","committed":false,
                "revision":s.revision(),"diff":preview["diff"]}),
            );
        }
        if live {
            return Ok(preview);
        }
        crate::mcp::compact_apply(preview)
    } else {
        crate::mcp::execute(s, name, args)?
    };
    if level == Level::Branch && result.is_object() {
        result["branch"] = json!(format!("agent-{grant}"));
    }
    Ok(result)
}

/// Legacy line-based bridge. Never forward arbitrary engine methods.
pub fn bridge(
    main: &mut Store,
    token: &str,
    method: &str,
    args: &Value,
    dispatch: impl FnOnce(&mut Store) -> Result<Value>,
) -> Result<Value> {
    let vault = Vault::open(&main.root)?;
    let (_, level) = vault.authenticate(token, &main.entries[0].checksum)?;
    if level != Level::Branch && matches!(method, "summary" | "subscribe" | "history" | "sync")
        || level == Level::Direct
            && (method == "checkpoint"
                || method == "transport"
                    && matches!(
                        args["op"].as_str(),
                        Some(
                            "disconnect_grace"
                                | "play"
                                | "pause"
                                | "stop"
                                | "loop"
                                | "volume"
                                | "device"
                                | "devices"
                                | "seek"
                        )
                    ))
    {
        dispatch(main)
    } else {
        Err(denied("Unavailable to this automation client"))
    }
}

/// Audition the exact current Suggest proposal without consuming it or
/// accepting replacement operations from a UI or model.
pub fn proposal_pair(
    main: &mut Store,
    id: &str,
) -> Result<(alujo_studio::model::Project, alujo_studio::model::Project)> {
    check_project(&main.root)?;
    let vault = Vault::open(&main.root)?;
    let p = vault.pending(id, &main.entries[0].checksum)?;
    if p.level != Level::Suggest
        || p.revision != main.revision()
        || p.head != main.entries.last().unwrap().checksum
    {
        return Err(denied("Proposal is stale or unavailable for comparison"));
    }
    if p.batch.get("workflow").is_some() {
        let (after, _) = workflows::checked(main, &p.batch, &p.expected, &p.diff)?;
        return Ok((main.project.clone(), after));
    }
    let preview = main.apply(p.batch.clone(), true)?;
    if preview["project_hash"] != p.expected || preview["diff"] != p.diff {
        return Err(denied("The proposed change no longer matches"));
    }
    let mut doc = json!(main.project);
    for change in serde_json::from_value::<Vec<alujo_studio::ops::Change>>(p.diff.clone())? {
        change.apply(&mut doc)?;
    }
    let after: alujo_studio::model::Project = serde_json::from_value(doc)?;
    after.validate()?;
    Ok((main.project.clone(), after))
}

/// Trusted local control only. An approval takes an ID, never replacement operations.
pub fn approve(main: &mut Store, id: &str) -> Result<Value> {
    let mut vault = Vault::open(&main.root)?;
    let p = vault.consume(id, &main.entries[0].checksum)?;
    let mut fork;
    let s = if p.level == Level::Branch {
        fork = branch(main, &p.grant, false)?;
        &mut fork
    } else {
        main
    };
    let stale = || {
        Error::new(
            "E_CONFLICT",
            "approval",
            "Project changed. Request a fresh proposal.",
        )
    };
    if s.revision() != p.revision || s.entries.last().unwrap().checksum != p.head {
        return Err(stale());
    }
    if p.batch.get("workflow").is_some() {
        check_project(&s.root)?;
        let (project, op) = workflows::checked(s, &p.batch, &p.expected, &p.diff)?;
        return s.commit_as(p.revision, project, op, &format!("agent:{}", p.grant));
    }
    let preview = s.apply(p.batch.clone(), true)?;
    if preview["project_hash"] != p.expected || preview["diff"] != p.diff {
        return Err(stale());
    }
    s.apply(p.batch, false)
}

pub fn command(args: &[String]) -> Result<Value> {
    if !(2..=3).contains(&args.len()) {
        return Err(denied("Expected access DIR ACTION [VALUE]"));
    }
    let root = Path::new(&args[0]);
    if args[1] == "approve" && args.len() == 3 {
        check_project(root)?;
        return approve(&mut Store::open(root, false)?, &args[2]);
    }
    manage(root, &args[1], args.get(2).map(String::as_str))
}
