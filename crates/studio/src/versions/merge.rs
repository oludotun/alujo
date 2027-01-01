//! Structural merge. Absence differs from a stored JSON null. Ordered chains
//! are atomic. Automation uses absolute tick intervals, never array offsets.
use super::*;
use std::collections::BTreeSet;

struct Merge<'a> {
    choices: &'a Value,
    conflicts: Vec<Value>,
    unresolved: usize,
}
impl Merge<'_> {
    fn choose(&mut self, path: &str, a: Option<&Value>, b: Option<&Value>) -> Option<Value> {
        let side = self
            .choices
            .get(path)
            .or_else(|| self.choices.get("*"))
            .and_then(Value::as_str);
        self.conflicts.push(json!({"path":path,"ours":a,"theirs":b,"ours_deleted":a.is_none(),"theirs_deleted":b.is_none(),"choice":side}));
        match side {
            Some("theirs") => b.cloned(),
            Some("ours") => a.cloned(),
            _ => {
                self.unresolved += 1;
                a.cloned()
            }
        }
    }

    fn walk(
        &mut self,
        path: &str,
        base: Option<&Value>,
        a: Option<&Value>,
        b: Option<&Value>,
    ) -> Option<Value> {
        if a == b || b == base {
            return a.cloned();
        }
        if a == base {
            return b.cloned();
        }
        if let (Some(Value::Object(z)), Some(Value::Object(x)), Some(Value::Object(y))) =
            (base, a, b)
        {
            let mut out = serde_json::Map::new();
            for key in z
                .keys()
                .chain(x.keys())
                .chain(y.keys())
                .collect::<BTreeSet<_>>()
            {
                let next = format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
                if let Some(v) = self.walk(&next, z.get(key), x.get(key), y.get(key)) {
                    out.insert(key.clone(), v);
                }
            }
            return Some(Value::Object(out));
        }
        if path.starts_with("/lanes/")
            && path.ends_with("/points")
            && let (Some(Value::Array(z)), Some(Value::Array(x)), Some(Value::Array(y))) =
                (base, a, b)
        {
            return Some(self.points(path, z, x, y));
        }
        self.choose(path, a, b)
    }

    fn points(&mut self, path: &str, z: &[Value], x: &[Value], y: &[Value]) -> Value {
        use std::collections::BTreeMap;
        type Line = BTreeMap<i64, Value>;
        fn line(v: &[Value]) -> Line {
            v.iter()
                .map(|p| (p["at"].as_i64().unwrap(), p.clone()))
                .collect()
        }
        // An unchanged anchor separates two edits. A run of replaced or
        // inserted points forms one interval, including its deleted points.
        fn spans(base: &Line, side: &Line) -> Vec<(i64, i64)> {
            let mut spans = Vec::new();
            let mut open = None;
            for &t in base.keys().chain(side.keys()).collect::<BTreeSet<_>>() {
                if base.get(&t) == side.get(&t) {
                    if let Some(range) = open.take() {
                        spans.push(range)
                    }
                } else {
                    open.get_or_insert((t, t)).1 = t;
                }
            }
            spans.extend(open);
            spans
        }
        let (base, a, b) = (line(z), line(x), line(y));
        let mut ranges = spans(&base, &a);
        ranges.extend(spans(&base, &b));
        ranges.sort_unstable();
        let mut groups: Vec<(i64, i64)> = Vec::new();
        for (lo, hi) in ranges {
            if let Some(last) = groups.last_mut()
                && last.1 >= lo
            {
                last.1 = last.1.max(hi)
            } else {
                groups.push((lo, hi))
            }
        }
        let mut out = base.clone();
        for (lo, hi) in groups {
            let part = |v: &Line| Value::Array(v.range(lo..=hi).map(|(_, p)| p.clone()).collect());
            let (old, left, right) = (part(&base), part(&a), part(&b));
            let value = self
                .walk(
                    &format!("{path}/{lo}..{hi}"),
                    Some(&old),
                    Some(&left),
                    Some(&right),
                )
                .unwrap();
            out.retain(|&t, _| t < lo || t > hi);
            out.extend(line(value.as_array().unwrap()));
        }
        Value::Array(out.into_values().collect())
    }
}

pub fn three_way(
    base: &Project,
    ours: &Project,
    theirs: &Project,
    choices: &Value,
) -> Result<(Project, Value)> {
    for p in [base, ours, theirs] {
        p.validate()?;
    }
    if base.id != ours.id || base.id != theirs.id {
        return Err(bad("Different project identities"));
    }
    if !choices.is_null()
        && choices
            .as_object()
            .is_none_or(|o| o.values().any(|v| v != "ours" && v != "theirs"))
    {
        return Err(bad("Expected conflict paths mapped to ours or theirs"));
    }
    let mut m = Merge {
        choices,
        conflicts: vec![],
        unresolved: 0,
    };
    let doc = m
        .walk(
            "",
            Some(&json!(base)),
            Some(&json!(ours)),
            Some(&json!(theirs)),
        )
        .unwrap();
    let mut p: Project = serde_json::from_value(doc)?;
    // E.g. deleting a track on one side and routing to it on the other.
    // Keep both complete alternatives available when a field merge is invalid.
    if let Err(e) = validate(&p) {
        let pick = choices.get("/project").or_else(|| choices.get("*"));
        m.conflicts
            .push(json!({"path":"/project","error":e.to_string(),"choice":pick}));
        if pick.is_none() {
            m.unresolved += 1
        }
        p = if pick.is_some_and(|v| v == "theirs") {
            theirs.clone()
        } else {
            ours.clone()
        };
    }
    validate(&p)?;
    Ok((
        p,
        json!({"conflicts":m.conflicts,"unresolved":m.unresolved}),
    ))
}
