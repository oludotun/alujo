//! Pure edits shared by keyboard commands and pointer gestures.
use super::*;
pub fn fresh(kind: &str) -> String {
    let nonce = getrandom::u64().expect("OS random number generator unavailable");
    format!("{kind}_{nonce:016x}")
}
pub fn add_clip(track: &str, at: i64, length: i64) -> (String, Vec<Value>) {
    let id = fresh("clp");
    let content = fresh("cnt");
    (
        id.clone(),
        vec![
            json!({"op":"content.create","id":content,"value":{}}),
            json!({"op":"clip.create","id":id,"value":{"track":track,"at":at,"content":content,"length":length,"name":"Pattern"}}),
        ],
    )
}
pub fn add_track(name: &str, kind: &str, order: usize) -> (String, String, Vec<Value>) {
    let id = fresh("trk");
    let is_drums = alujo_studio::engine::kits().iter().any(|k| k == name);
    let mut ops = vec![
        json!({"op":"track.create","id":id,"value":{"name":name,"kind":kind,"order":format!("{order:04}"),"gain_db":-9.}}),
    ];
    let mut clip = String::new();
    if kind == "instrument" || kind == "midi" {
        ops.push(json!({"op":"device.insert","track":id,"value":{"kind":if is_drums{"drums"}else{"synth"},"preset":name}}));
        let (key, create) = add_clip(&id, 0, BAR);
        ops.extend(create);
        clip = key;
    }
    (id, clip, ops)
}
pub fn blank() -> Project {
    let mut ops = Vec::new();
    for (i, (name, voice)) in [
        ("Kick", "electro"),
        ("Snare", "studio"),
        ("Hi-hats", "tape"),
        ("Bass", "rubber"),
        ("Keys", "tines"),
        ("Lead", "ribbon"),
        ("Pad", "aurora"),
    ]
    .iter()
    .enumerate()
    {
        let (_, _, mut batch) = add_track(voice, "instrument", i);
        batch[0]["value"]["name"] = json!(name);
        batch[0]["value"]["role"] = json!(if i < 3 { "Drums" } else { "Synth" });
        batch[3]["value"]["name"] = json!(format!("{name} A"));
        batch[3]["value"]["length"] = json!(BAR * 16);
        batch[3]["value"]["loop_ticks"] = json!(BAR);
        ops.extend(batch)
    }
    for (i, name) in ["Intro", "Verse", "Hook", "Outro"].iter().enumerate() {
        ops.push(
            json!({"op":"section.create","value":{"name":name,"at":i as i64*BAR*4,"length":BAR*4}}),
        )
    }
    ops.push(json!({"op":"device.insert","track":"master","value":{"kind":"limiter"}}));
    alujo_studio::ops::edit(
        &Project {
            pan_law: "constant_power".into(),
            id: fresh("prj"),
            name: "First beat".into(),
            length: 16 * BAR,
            ..Default::default()
        },
        &mut ops,
        0,
    )
    .expect("valid empty beat template")
}
pub fn tracks(p: &Project) -> Vec<String> {
    let mut ids: Vec<_> = p.tracks.keys().cloned().collect();
    ids.sort_by_key(|k| &p.tracks[k].order);
    ids
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Move,
    Copy,
    Link,
    Resize,
    Loop,
}
pub fn transform(
    p: &Project,
    ids: &BTreeSet<String>,
    action: Action,
    dt: i64,
    dy: i32,
) -> (Vec<Value>, BTreeSet<String>) {
    let rows = tracks(p);
    let mut after = BTreeSet::new();
    let mut ops = vec![];
    let mut copies = BTreeMap::new();
    let earliest = ids
        .iter()
        .filter_map(|id| p.clips.get(id).map(|c| c.at))
        .min()
        .unwrap_or(0);
    for id in ids {
        let Some(c) = p.clips.get(id) else { continue };
        let row = rows.iter().position(|s| s == &c.track).unwrap();
        let target = &rows[(row as i32 + dy).clamp(0, rows.len() as i32 - 1) as usize];
        let at = c.at + dt.max(-earliest);
        let mut dst = id.clone();
        match action {
            Action::Resize | Action::Loop => {
                let mut v = json!({"length":(c.length+dt).max(1)});
                if action == Action::Loop {
                    v["loop_ticks"] = json!(c.loop_ticks.unwrap_or(c.length))
                }
                ops.push(json!({"op":"clip.resize","id":id,"value":v}));
            }
            Action::Copy | Action::Link => {
                dst = fresh("clp");
                let content = if action == Action::Copy {
                    copies.entry(&c.content).or_insert_with(||{
 let new=fresh("cnt");ops.push(json!({"op":"content.create","id":new,"value":p.contents[&c.content]}));new
 }).clone()
                } else {
                    c.content.clone()
                };
                ops.push(json!({"op":"clip.duplicate","id":id,"new_id":dst,"value":{"track":target,"at":at,"content":content}}));
            }
            Action::Move => {
                ops.push(json!({"op":"clip.move","id":id,"value":{"track":target,"at":at}}))
            }
        }
        after.insert(dst);
    }
    (ops, after)
}
pub fn step(p: &Project, c: &Clip, at: i64, key: u8) -> Vec<Value> {
    let content = &p.contents[&c.content];
    let found = content
        .notes
        .iter()
        .filter(|(_, n)| n.at == at && n.key == key)
        .map(|(id, _)| json!({"op":"notes.delete","id":c.content,"note":id}))
        .collect::<Vec<_>>();
    if found.is_empty() {
        vec![json!({"op":"notes.add","id":c.content,"notes":[{"key":key,"at":at,"length":PPQ/4}]})]
    } else {
        found
    }
}
pub fn lane_ops(id: &str, lane: &Lane, replace: bool) -> Vec<Value> {
    let mut ops = vec![];
    if replace {
        ops.push(json!({"op":"automation.clear","id":id}))
    }
    if !lane.points.is_empty() {
        ops.push(json!({"op":"param.automate","id":id,"value":lane}))
    }
    ops
}
/// Cut out one time range, close the gap and insert it at its final position.
/// The permutation uses half-open tick ranges even when the ranges overlap.
pub fn section(p: &Project, id: &str, dst: i64, tempo: bool) -> Vec<Value> {
    let s = &p.sections[id];
    let a = s.at;
    let b = a + s.length;
    if a == dst {
        return vec![];
    }
    let edges = if dst < a {
        [dst, a, b]
    } else {
        [a, b, dst + s.length]
    };
    let shift = |x: i64| {
        if (a..b).contains(&x) {
            x + dst - a
        } else if (edges[0]..edges[2]).contains(&x) {
            x + if dst < a { s.length } else { -s.length }
        } else {
            x
        }
    };
    let pieces = |x: i64, len: i64| {
        let mut starts = vec![x];
        starts.extend(edges.into_iter().filter(|&e| x < e && e < x + len));
        starts.push(x + len);
        starts
            .windows(2)
            .map(|v| (v[0], v[1] - v[0]))
            .collect::<Vec<_>>()
    };
    let mut ops = vec![];
    for (key, c) in &p.clips {
        for (j, (start, length)) in pieces(c.at, c.length).into_iter().enumerate() {
            if start == shift(start) && length == c.length {
                continue;
            }
            let offset = c.offset + start - c.at;
            let part = Clip {
                at: shift(start),
                offset,
                length,
                ..c.clone()
            };
            if j == 0 {
                ops.push(json!({"op":"clip.update","id":key,"value":part}))
            } else {
                ops.push(json!({"op":"clip.create","value":part}))
            }
        }
    }
    for (key, m) in &p.markers {
        if shift(m.at) != m.at {
            ops.push(json!({"op":"marker.update","id":key,"value":{"at":shift(m.at)}}))
        }
    }
    for (key, s) in &p.sections {
        for (j, (start, length)) in pieces(s.at, s.length).into_iter().enumerate() {
            if shift(start) == start && length == s.length {
                continue;
            }
            let value = json!({"at":shift(start),"length":length,"name":s.name});
            if j == 0 {
                ops.push(json!({"op":"section.update","id":key,"value":value}))
            } else {
                ops.push(json!({"op":"section.create","value":value}))
            }
        }
    }
    let mut chords = vec![];
    for c in &p.chords {
        for (at, length) in pieces(c.at, c.length) {
            chords.push(Chord {
                at: shift(at),
                length,
                ..c.clone()
            })
        }
    }
    chords.sort_by_key(|c| c.at);
    if chords != p.chords {
        ops.push(json!({"op":"chord.write","value":chords}))
    }
    for (key, lane) in &p.lanes {
        let mut n = lane.clone();
        for point in &mut n.points {
            point.at = shift(point.at)
        }
        n.points.sort_by_key(|a| a.at);
        if &n != lane {
            ops.extend(lane_ops(key, &n, true))
        }
    }
    macro_rules! shift_map{($key:ident,$op:literal)=>{
 let mut map=p.$key.clone();
 for e in edges{if !map.iter().any(|v|v.at==e)&&let Some(mut v)=p.$key.iter().rev().find(|v|v.at<=e).cloned(){v.at=e;map.push(v)}}
 for v in &mut map{v.at=shift(v.at)}map.sort_by_key(|v|v.at);
 ops.push(json!({"op":$op,"value":map}));
 }}
    shift_map!(keys, "key.write");
    if tempo {
        shift_map!(tempo, "tempo.write");
        shift_map!(meter, "meter.write");
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn beat_and_arrangement() {
        let p = blank();
        // Clip IDs are random. The lowest ID can be on the last row.
        let rows = tracks(&p);
        let id = p.clips.iter().find(|(_, c)| c.track == rows[0]).unwrap().0;
        let sel = BTreeSet::from([id.clone()]);
        for mode in [
            Action::Move,
            Action::Link,
            Action::Copy,
            Action::Resize,
            Action::Loop,
        ] {
            let (mut ops, next) = transform(&p, &sel, mode, BAR, 1);
            let q = alujo_studio::ops::edit(&p, &mut ops, 1).unwrap();
            let dest = next.first().unwrap();
            let c = &q.clips[dest];
            match mode {
                Action::Resize | Action::Loop => assert_eq!(c.length, 17 * BAR),
                _ => {
                    assert_eq!(c.at, BAR);
                    assert_eq!(c.track, rows[1]);
                    assert_eq!(c.content == p.clips[id].content, mode != Action::Copy);
                }
            }
            let mut n = step(&q, c, 0, 36);
            let r = alujo_studio::ops::edit(&q, &mut n, 2).unwrap();
            if mode == Action::Link {
                assert_eq!(r.contents[&p.clips[id].content].notes.len(), 1);
                let u =
                    alujo_studio::ops::edit(&r, &mut [json!({"op":"clip.unlink","id":dest})], 3)
                        .unwrap();
                assert_ne!(u.clips[dest].content, u.clips[id].content);
            }
        }
    }
    #[test]
    fn moving_down_on_the_last_row_only_changes_time() {
        let p = blank();
        let last = tracks(&p).pop().unwrap();
        let id = p.clips.iter().find(|(_, c)| c.track == last).unwrap().0;
        let (mut ops, _) = transform(&p, &BTreeSet::from([id.clone()]), Action::Move, BAR, 1);
        let q = alujo_studio::ops::edit(&p, &mut ops, 1).unwrap();
        assert_eq!(q.clips[id].track, last);
        assert_eq!(q.clips[id].at, BAR);
    }
    #[test]
    fn move_section_then_reverse() {
        let p = blank();
        let key = p.sections.iter().find(|(_, s)| s.at == 0).unwrap().0;
        let mut ops = section(&p, key, BAR * 8, true);
        let q = alujo_studio::ops::edit(&p, &mut ops, 2).unwrap();
        assert_eq!(q.sections[key].at, 8 * BAR);
        assert_eq!(q.clips.len(), 21);
        let mut after = json!(q);
        for c in alujo_studio::ops::diff(&json!(p), &after) {
            c.reverse().apply(&mut after).unwrap()
        }
        assert_eq!(
            p.hash(),
            serde_json::from_value::<Project>(after).unwrap().hash()
        );
    }
}
