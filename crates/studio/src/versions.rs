//! Owner-operated versions. The checksummed journal is the only source of
//! truth for branch heads, ancestry and snapshot pins. Assets stay in place.
use crate::{Error, Result, model::*, provenance, store::Store};
use serde_json::{Value, json};
use std::collections::BTreeSet;
mod comparison;
mod merge;
mod mixer;
pub use comparison::{Comparison, compare, match_levels};
pub use merge::three_way;

fn bad(text: &str) -> Error {
    Error::new("E_SCHEMA", "versions", text)
}
fn conflict(text: &str) -> Error {
    Error::new("E_CONFLICT", "versions", text)
}
fn validate(p: &Project) -> Result<()> {
    p.validate()?;
    provenance::Index::new(p)?;
    Ok(())
}
fn name(v: &Value) -> Result<&str> {
    v.as_str().filter(|s|!s.is_empty()&&s.trim()==*s&&s.len()<=80&&s.chars().all(|c|c.is_alphanumeric()||" -_.".contains(c)))
        .ok_or_else(||bad("Use a name of up to 80 bytes with letters, digits, spaces, dot, dash or underscore"))
}

struct Graph {
    active: String,
    heads: Map<u64>,
    snapshots: Map<Value>,
    parents: std::collections::BTreeMap<u64, Vec<u64>>,
}
impl Graph {
    fn read(s: &Store) -> Result<Self> {
        let mut g = Self {
            active: "main".into(),
            heads: Map::from([("main".into(), 0)]),
            snapshots: Map::new(),
            parents: Default::default(),
        };
        for e in s.entries.iter().skip(1) {
            let op = e.ops.first().unwrap_or(&Value::Null);
            let key = || name(&op["name"]).map(str::to_owned);
            let here = g.heads[&g.active];
            let pointer = |k: &str| {
                op[k]
                    .as_u64()
                    .filter(|&r| r < e.revision)
                    .ok_or_else(|| bad("Invalid history pointer"))
            };
            match op["op"].as_str() {
                Some("branch.create") => {
                    g.heads.insert(key()?, here);
                }
                Some("branch.switch") => {
                    let target = key()?;
                    if g.heads.get(&target) != Some(&pointer("parent")?) {
                        return Err(bad("Branch history mismatch"));
                    }
                    g.active = target;
                }
                Some("branch.discard") => {
                    let n = key()?;
                    if n == g.active || n == "main" {
                        return Err(bad("Invalid branch removal"));
                    }
                    g.heads.remove(&n);
                }
                Some("mixer.save") => {
                    g.snapshots.insert(key()?, op.clone());
                }
                Some("mixer.delete") => {
                    g.snapshots.remove(&key()?);
                }
                action => {
                    let mut parents = vec![here];
                    if action == Some("branch.merge") {
                        parents.push(pointer("source")?)
                    }
                    if action == Some("branch.adopt") {
                        g.active = key()?;
                        parents = vec![pointer("parent")?]
                    }
                    g.parents.insert(e.revision, parents);
                    g.heads.insert(g.active.clone(), e.revision);
                }
            }
        }
        Ok(g)
    }
    fn list(&self, rev: u64) -> Value {
        json!({"active":self.active,"branches":self.heads,"snapshots":self.snapshots,"revision":rev})
    }
    fn ancestors(&self, head: u64) -> BTreeSet<u64> {
        let mut todo = vec![head];
        let mut found = BTreeSet::new();
        while let Some(r) = todo.pop() {
            if found.insert(r)
                && let Some(v) = self.parents.get(&r)
            {
                todo.extend(v)
            }
        }
        found
    }
    fn common(&self, a: u64, b: u64) -> Result<u64> {
        let left = self.ancestors(a);
        let right = self.ancestors(b);
        let mut common = left.intersection(&right).copied().collect::<BTreeSet<_>>();
        let base = common
            .pop_last()
            .ok_or_else(|| conflict("No shared history"))?;
        if !common.is_subset(&self.ancestors(base)) {
            return Err(conflict(
                "Multiple independent merge bases. Reconcile the branches first.",
            ));
        }
        Ok(base)
    }
    fn target(&self, n: &str) -> Result<u64> {
        self.heads
            .get(n)
            .copied()
            .ok_or_else(|| bad("Unknown branch"))
    }
    fn mixer(&self, s: &Store, n: &str, options: &Value) -> Result<Project> {
        let snap = self
            .snapshots
            .get(n)
            .ok_or_else(|| bad("Unknown snapshot"))?;
        let mut p = s.project.clone();
        let r = snap["source"]
            .as_u64()
            .ok_or_else(|| bad("Invalid snapshot revision"))?;
        mixer::recall(&mut p, &s.project_at(r)?, snap, options)?;
        Ok(p)
    }
    fn merge(&self, s: &Store, n: &str, choices: &Value) -> Result<(Project, Value)> {
        if self.active == n {
            return Err(bad("Choose a different source branch"));
        }
        let here = self.target(&self.active)?;
        let source = self.target(n)?;
        let base = self.common(here, source)?;
        let (p, mut report) = three_way(
            &s.project_at(base)?,
            &s.project,
            &s.project_at(source)?,
            choices,
        )?;
        report["base"] = json!(base);
        report["source"] = json!(source);
        report["changes"] = json!(crate::ops::diff(&json!(s.project), &json!(p)).len());
        Ok((p, report))
    }
}

pub fn list(s: &Store) -> Result<Value> {
    Ok(Graph::read(s)?.list(s.revision()))
}
fn guard(s: &Store, options: &Value) -> Result<()> {
    if options["base"].as_u64() != Some(s.revision()) {
        return Err(conflict("The project changed. Refresh versions."));
    }
    Ok(())
}

fn commit(s: &mut Store, p: Project, mut op: Value) -> Result<Value> {
    validate(&p)?;
    if *s.project != p {
        s.check_project_assets(&p)?
    }
    op["version"] = json!(1);
    s.commit_version(s.revision(), p, op)?;
    list(s)
}

/// Import an owner's chosen private agent revision onto a new branch. Its
/// fork point must be an exact match in this journal, including comments.
pub fn adopt(s: &mut Store, options: &Value, agent: &Store) -> Result<Value> {
    guard(s, options)?;
    let n = name(&options["name"])?;
    let g = Graph::read(s)?;
    if g.heads.contains_key(n) {
        return Err(bad("Branch already exists"));
    }
    let fork = agent.project_at(0)?;
    let mut matched = None;
    for e in s
        .entries
        .iter()
        .rev()
        .filter(|e| e.hash == agent.entries[0].hash)
    {
        if s.project_at(e.revision)? == fork {
            matched = Some(e.revision);
            break;
        }
    }
    let r = matched.ok_or_else(|| conflict("Missing agent fork point"))?;
    let mut parent = r;
    while parent != 0 && !g.parents.contains_key(&parent) {
        let op = &s.entries[parent as usize].ops[0];
        parent = if op["op"] == "branch.switch" {
            op["parent"].as_u64().unwrap_or(0)
        } else {
            parent - 1
        };
    }
    commit(
        s,
        agent.project.clone(),
        json!({"op":"branch.adopt","name":n,"parent":parent,"agent_revision":agent.revision(),"agent_head":agent.entries.last().unwrap().checksum}),
    )
}

/// Both the CLI and the desktop use exactly the same owner commands.
pub fn command(s: &mut Store, options: &Value) -> Result<Value> {
    let action = options["action"].as_str().unwrap_or_default();
    if action == "list" {
        return list(s);
    }
    let (p, op) = prepare(s, options)?;
    if action == "branch.review" {
        return Ok(op);
    }
    commit(s, p, op)
}

/// Compute the exact journal operation and project without changing either
/// branch. Agent review and owner commands share these checks.
pub fn prepare(s: &Store, options: &Value) -> Result<(Project, Value)> {
    let action = options["action"].as_str().unwrap_or_default();
    guard(s, options)?;
    let g = Graph::read(s)?;
    let n = name(&options["name"])?;
    let mut op = json!({"op":action,"name":n});
    let mut p = s.project.clone();
    match action {
        "branch.create" => {
            if g.heads.contains_key(n) {
                return Err(bad("Branch already exists"));
            }
        }
        "branch.switch" => {
            if n == g.active {
                return Err(bad("Branch is already active"));
            }
            let target = g.target(n)?;
            op["parent"] = json!(target);
            p = s.project_at(target)?;
        }
        "branch.discard" => {
            g.target(n)?;
            if n == g.active || n == "main" {
                return Err(bad("Cannot discard main or the active branch"));
            }
        }
        "branch.merge" | "branch.review" => {
            let (merged, mut report) = g.merge(s, n, &options["choices"])?;
            if action == "branch.review" {
                report["revision"] = json!(s.revision());
                return Ok((p, report));
            }
            if report["unresolved"] != 0 {
                return Err(conflict(&format!(
                    "Resolve conflicts before merging. {}",
                    report["conflicts"]
                )));
            }
            if g.ancestors(g.target(&g.active)?).contains(&g.target(n)?) {
                return Err(conflict("Already merged"));
            }
            op["source"] = report["source"].take();
            op["ancestor"] = report["base"].take();
            op["choices"] = options["choices"].clone();
            p = merged;
        }
        "mixer.save" => {
            if g.snapshots.contains_key(n) {
                return Err(bad("Snapshot already exists"));
            }
            op["source"] = json!(g.target(&g.active)?);
            op["devices"] = json!(mixer::devices(&p, options)?);
        }
        "mixer.recall" => {
            p = g.mixer(s, n, options)?;
            op["selection"] = json!({"tracks":options["tracks"],"fields":options["fields"],"devices":options["devices"]});
        }
        "mixer.delete" => {
            if !g.snapshots.contains_key(n) {
                return Err(bad("Unknown snapshot"));
            }
        }
        _ => return Err(bad("Unknown version operation")),
    }
    validate(&p)?;
    op["version"] = json!(1);
    Ok((p, op))
}

pub fn pair(s: &Store, options: &Value) -> Result<(Project, Project)> {
    guard(s, options)?;
    let g = Graph::read(s)?;
    let n = name(&options["name"])?;
    let (a, b) = match options["kind"].as_str().unwrap_or("branch") {
        "branch" => (s.project.clone(), s.project_at(g.target(n)?)?),
        "snapshot" => (s.project.clone(), g.mixer(s, n, options)?),
        "merge" => {
            let mut choices = options["choices"].clone();
            if choices.is_null() {
                choices = json!({})
            }
            if !choices.is_object() {
                return Err(bad("Expected resolution map"));
            }
            choices["*"] = json!("ours");
            let left = g.merge(s, n, &choices)?.0;
            choices["*"] = json!("theirs");
            (left, g.merge(s, n, &choices)?.0)
        }
        _ => return Err(bad("Expected branch, merge or snapshot")),
    };
    Ok((a, b))
}
