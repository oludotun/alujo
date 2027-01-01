//! Compound arrangement edits use the same ordinary operations in the UI
//! and in headless proposals. Inputs are validated project coordinates.
use crate::model::*;
use alujo_time::TempoMap;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Resolve the requested one-based bar in the grid that remains after removal.
/// Without a meter move, the original grid stays in place.
pub fn destination(p: &Project, s: &Section, bar: i64, tempo: bool) -> i64 {
    let original = p.bar_tick((bar - 1) as f64);
    if !tempo || original <= s.at {
        return original;
    }
    let end = s.at + s.length;
    let mut meter: Vec<_> = p
        .meter
        .iter()
        .take_while(|m| m.at < s.at)
        .cloned()
        .collect();
    let mut join = p.meter.iter().rev().find(|m| m.at <= end).unwrap().clone();
    join.at = s.at;
    meter.push(join);
    meter.extend(p.meter.iter().filter(|m| m.at > end).cloned().map(|mut m| {
        m.at -= s.length;
        m
    }));
    Project {
        meter,
        ..Default::default()
    }
    .bar_tick((bar - 1) as f64)
}

/// Keep unwarped takes frame-locked when a cut moves across tempo changes.
/// Warped clips retain their musical coordinates.
pub fn placement(p: &Project, map: &TempoMap, c: &Clip, from: i64, to: i64) -> Value {
    let mut v = json!({"at":to});
    let d = &p.contents[&c.content];
    if d.frame_locked() && (from != c.at || c.offset != 0 || c.elapsed_frames.is_some()) {
        v["elapsed_frames"] = json!(c.elapsed(map, from));
    }
    v
}

/// Clone each shared source once per command, retaining links within the copy.
pub fn independent(
    p: &Project,
    c: &mut Clip,
    copies: &mut Map<String>,
    ops: &mut Vec<Value>,
    fresh: &mut impl FnMut(&str) -> String,
) {
    c.content = copies
        .entry(c.content.clone())
        .or_insert_with(|| {
            let id = fresh("cnt");
            ops.push(json!({"op":"content.create","id":id,"value":p.contents[&c.content]}));
            id
        })
        .clone();
}

pub fn val(points: &[Point], at: i64) -> f64 {
    let i = points.partition_point(|p| p.at <= at);
    let a = &points[i.saturating_sub(1)];
    if i == 0 || i == points.len() {
        return a.value;
    }
    let b = &points[i];
    a.value + (b.value - a.value) * (at - a.at) as f64 / (b.at - a.at) as f64
}
/// Match device automation, which interpolates between sample frames.
pub fn value_at(map: &TempoMap, points: &[Point], at: i64) -> f64 {
    let frame = |tick| map.frame_at(alujo_time::Tick(tick)).0;
    let now = frame(at);
    let i = points.partition_point(|q| frame(q.at) <= now);
    let a = &points[i.saturating_sub(1)];
    if i == 0 || i == points.len() {
        return a.value;
    }
    let b = &points[i];
    a.value
        + (b.value - a.value) * ((now - frame(a.at)) as f64 / (frame(b.at) - frame(a.at)) as f64)
}
pub fn lane_ops(id: &str, lane: &Lane, previous: Option<&Lane>) -> Vec<Value> {
    if lane.points.is_empty() {
        return previous
            .map(|_| json!({"op":"automation.clear","id":id}))
            .into_iter()
            .collect();
    }
    let Some(previous) = previous else {
        return vec![json!({"op":"param.automate","id":id,"value":lane})];
    };
    let (old, new) = (&previous.points, &lane.points);
    let at = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if at == old.len() && at == new.len() {
        return vec![];
    }
    let tail = old[at..]
        .iter()
        .rev()
        .zip(new[at..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    vec![
        json!({"op":"automation.splice","id":id,"index":at,"remove":old.len()-at-tail,"points":&new[at..new.len()-tail]}),
    ]
}
/// Cut out one time range, close the gap and insert it at its final position.
/// The permutation uses half-open tick ranges even when the ranges overlap.
/// None inserts an independent copy immediately after the named section.
pub fn section(
    p: &Project,
    id: &str,
    destination: Option<i64>,
    tempo: bool,
    mut fresh: impl FnMut(&str) -> String,
) -> Vec<Value> {
    let s = &p.sections[id];
    let a = s.at;
    let b = a + s.length;
    let duplicate = destination.is_none();
    let dst = destination.unwrap_or(b);
    let mut copies = BTreeMap::new();
    let clock = p.tempo_map().expect("validated tempo");
    if a == dst {
        return vec![];
    }
    let edges = if duplicate {
        vec![a, b]
    } else if dst < a {
        vec![dst, a, b]
    } else {
        vec![a, b, dst + s.length]
    };
    let shift = |x: i64| {
        if duplicate {
            if x >= b { x + s.length } else { x }
        } else if (a..b).contains(&x) {
            x + dst - a
        } else if (edges[0]..*edges.last().unwrap()).contains(&x) {
            x + if dst < a { s.length } else { -s.length }
        } else {
            x
        }
    };
    let pieces = |x: i64, len: i64| {
        let mut starts = vec![x];
        starts.extend(edges.iter().copied().filter(|&e| x < e && e < x + len));
        starts.push(x + len);
        starts
            .windows(2)
            .map(|v| (v[0], v[1] - v[0]))
            .collect::<Vec<_>>()
    };
    let mut ops = vec![];
    if duplicate && p.length >= b {
        ops.push(json!({"op":"project.set","value":{"length":p.length+s.length}}));
    }
    let changes_clock = tempo && p.tempo.iter().any(|t| t.bpm != p.tempo[0].bpm);
    for (key, c) in &p.clips {
        // The new tempo can reach into an unmoved take's trim or fade.
        // Pin its original coordinates before splitting so each half inherits
        // the same interpolation window.
        let mut pinned;
        let c = if changes_clock && p.contents[&c.content].frame_locked() {
            pinned = c.clone();
            pinned.pin_envelope(&clock);
            let mut value = json!({});
            if pinned.envelope_frames != c.envelope_frames {
                value["envelope_frames"] = json!(pinned.envelope_frames);
            }
            if c.at == shift(c.at) && c.offset > 0 && c.elapsed_frames.is_none() && c.at > edges[0]
            {
                value["elapsed_frames"] = json!(c.elapsed(&clock, c.at));
            }
            if !value.as_object().unwrap().is_empty() {
                ops.push(json!({"op":"clip.update","id":key,"value":value}));
            }
            &pinned
        } else {
            c
        };
        if duplicate && c.at < b && c.at + c.length > a {
            let lo = c.at.max(a);
            let mut copy = c.section_in(&clock, lo, (c.at + c.length).min(b));
            let data = &p.contents[&c.content];
            if data.frame_locked() {
                copy.elapsed_frames = Some(c.elapsed(&clock, lo));
            }
            copy.at += s.length;
            independent(p, &mut copy, &mut copies, &mut ops, &mut fresh);
            ops.push(json!({"op":"clip.create","id":fresh("clp"),"value":copy}));
        }
        // Cut from right to left so scoped note feedback stays with its part.
        for &edge in edges
            .iter()
            .rev()
            .filter(|&&e| (!duplicate || e == b) && c.at < e && e < c.at + c.length)
        {
            ops.push(json!({"op":"clip.split","id":key,"at":edge,"new_id":fresh("clp"),"value":placement(p,&clock,c,edge,shift(edge))}))
        }
        if c.at != shift(c.at) {
            ops.push(
                json!({"op":"clip.update","id":key,"value":placement(p,&clock,c,c.at,shift(c.at))}),
            )
        }
    }
    for (key, m) in &p.markers {
        if duplicate && (a..b).contains(&m.at) {
            ops.push(json!({"op":"marker.create","value":{"name":m.name,"at":m.at+s.length}}));
        }
        if shift(m.at) != m.at {
            ops.push(json!({"op":"marker.update","id":key,"value":{"at":shift(m.at)}}))
        }
    }
    let mut fragments = BTreeMap::new();
    for (key, s) in &p.sections {
        if duplicate && !(s.at >= a && s.at + s.length <= b) {
            // An insertion extends enclosing labels, not their number.
            if s.at >= b {
                ops.push(json!({"op":"section.update","id":key,"value":{"at":shift(s.at)}}));
            } else if s.at + s.length > b {
                ops.push(json!({"op":"section.update","id":key,"value":{"length":s.length+b-a}}));
            }
            continue;
        }
        for (j, (start, length)) in pieces(s.at, s.length).into_iter().enumerate() {
            if duplicate && (a..b).contains(&start) {
                ops.push(json!({"op":"section.create","value":{"at":start+b-a,"length":length,"name":s.name}}));
            }
            let fragment = if j == 0 { key.clone() } else { fresh("sec") };
            fragments.insert((key.clone(), start), fragment.clone());
            if shift(start) == start && length == s.length {
                continue;
            }
            let value = json!({"at":shift(start),"length":length,"name":s.name});
            if j == 0 {
                ops.push(json!({"op":"section.update","id":key,"value":value}))
            } else {
                ops.push(json!({"op":"section.create","id":fragment,"value":value}))
            }
        }
    }
    let mut chords = vec![];
    for c in &p.chords {
        for (at, length) in pieces(c.at, c.length) {
            if duplicate && (a..b).contains(&at) {
                chords.push(Chord {
                    at: at + s.length,
                    length,
                    ..c.clone()
                });
            }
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
    macro_rules! permute {
        ($map:ident) => {{
            let copies: Vec<_> = $map
                .iter()
                .filter(|v| duplicate && (a..b).contains(&v.at))
                .cloned()
                .collect();
            for v in &mut $map {
                v.at = shift(v.at)
            }
            $map.extend(copies.into_iter().map(|mut v| {
                v.at += s.length;
                v
            }));
            $map.sort_by_key(|v| v.at);
        }};
    }
    for (key, lane) in &p.lanes {
        let mut n = lane.clone();
        if !lane.points.is_empty() {
            // Anchor both sides of each cut so a segment never interpolates
            // across two previously unrelated pieces of the arrangement.
            for at in edges
                .iter()
                .copied()
                .flat_map(|e| [e - 1, e])
                .filter(|e| *e >= 0)
            {
                if !n.points.iter().any(|v| v.at == at) {
                    n.points.push(Point {
                        at,
                        value: value_at(&clock, &lane.points, at),
                    });
                }
            }
        }
        if !tempo {
            // A fixed destination grid can cross steps in either clock.
            for &edge in &edges {
                let delta = shift(edge) - edge;
                if delta == 0 {
                    continue;
                }
                for t in &p.tempo {
                    for at in [t.at, t.at - delta] {
                        if at >= 0
                            && shift(at) == at + delta
                            && lane.points.binary_search_by_key(&at, |q| q.at).is_err()
                        {
                            n.points.push(Point {
                                at,
                                value: value_at(&clock, &lane.points, at),
                            });
                        }
                    }
                }
            }
            n.points.sort_by_key(|q| q.at);
            n.points.dedup_by_key(|q| q.at);
        }
        let mut points = n.points;
        permute!(points);
        n.points = points;
        if &n != lane {
            ops.extend(lane_ops(key, &n, Some(lane)))
        }
    }
    macro_rules! shift_map {
        ($key:ident,$op:literal) => {{
            let mut map=p.$key.clone();
            for &e in &edges {
                if !map.iter().any(|v|v.at==e) && let Some(mut v)=p.$key.iter().rev().find(|v|v.at<=e).cloned(){
                    v.at=e;
                    map.push(v)
                }
            }
            permute!(map);
            ops.push(json!({"op":$op,"value":map}));
        }}
    }
    if p.keys.len() > 1 {
        shift_map!(keys, "key.write");
    }
    if changes_clock {
        let mut map = p.tempo.clone();
        for at in edges
            .iter()
            .copied()
            .flat_map(|e| [e - 1, e])
            .filter(|e| *e >= 0)
        {
            if !map.iter().any(|v| v.at == at) {
                let linear = p
                    .tempo
                    .iter()
                    .rev()
                    .find(|t| t.at <= at)
                    .is_some_and(|t| t.linear);
                map.push(Tempo {
                    at,
                    linear,
                    bpm: alujo_time::MicroBpm::from_bpm(p.bpm_at(at)),
                    ..Default::default()
                });
            }
        }
        for t in &mut map {
            if edges.contains(&(t.at + 1)) {
                t.linear = false;
            }
        }
        permute!(map);
        ops.push(json!({"op":"tempo.write","value":map}));
    }
    if tempo && (p.meter.len() > 1 || edges.iter().any(|&e| p.bar_at(e).1 != e)) {
        shift_map!(meter, "meter.write");
    }
    if !p.pins.is_empty() {
        let meter = ops
            .iter()
            .find(|op| op["op"] == "meter.write")
            .and_then(|op| serde_json::from_value(op["value"].clone()).ok())
            .unwrap_or_else(|| p.meter.clone());
        let grid = Project {
            meter,
            ..Default::default()
        };
        for (id, pin) in &p.pins {
            if pin.detached {
                continue;
            }
            let Anchor::Bar { bar, section } = &pin.target else {
                continue;
            };
            let Some(location) = crate::comments::locate(p, pin).filter(|l| !l.outside) else {
                continue;
            };
            let Some(old) = location.tick else {
                continue;
            };
            let (target, origin) = if let Some(key) = section {
                let s = &p.sections[key];
                if duplicate {
                    (Some(key.clone()), shift(s.at))
                } else {
                    let Some(((k, start), fragment)) =
                        fragments.range(..=(key.clone(), old)).next_back()
                    else {
                        continue;
                    };
                    if k != key {
                        continue;
                    }
                    (Some(fragment.clone()), shift(*start))
                }
            } else {
                (None, 0)
            };
            let new = grid.bar_at(shift(old)).0 - grid.bar_at(origin).0 + 1;
            if new != i64::from(*bar) || &target != section {
                ops.push(json!({"op":"comment.repin","id":id,"target":{"kind":"bar","bar":new,"section":target}}))
            }
        }
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::edit;
    const BAR: i64 = 4 * alujo_time::PPQ;
    #[test]
    fn duplicate_keeps_parent_pin_and_constant_recipe_grid() {
        let p=edit(&Project::default(),&mut [
            json!({"op":"section.create","id":"sec_parent","value":{"length":4*BAR}}),
            json!({"op":"section.create","id":"sec_hook","value":{"at":BAR,"length":BAR}}),
            json!({"op":"comment.create","id":"cmt_next","target":{"kind":"bar","section":"sec_parent","bar":4},"text":"Listen"})
        ],1).unwrap();
        let q = edit(
            &p,
            &mut [json!({"op":"arrangement.duplicate","id":"sec_hook"})],
            2,
        )
        .unwrap();
        assert_eq!(q.sections.len(), 3);
        assert_eq!(q.sections["sec_parent"].length, 5 * BAR);
        assert_eq!(q.tempo, p.tempo);
        assert_eq!(q.meter, p.meter);
        assert_eq!(
            crate::comments::locate(&q, &q.pins["cmt_next"])
                .unwrap()
                .tick,
            Some(4 * BAR)
        );
        let r = edit(
            &p,
            &mut [json!({"op":"arrangement.move","id":"sec_hook","bar":4})],
            2,
        )
        .unwrap();
        assert_eq!(
            crate::comments::locate(&r, &r.pins["cmt_next"])
                .unwrap()
                .tick,
            Some(2 * BAR)
        );
        assert_eq!(r.meter, p.meter);
    }
    #[test]
    fn changed_trim_or_loop_discard_inherited_positions() {
        let p=edit(&Project::default(),&mut [
            json!({"op":"track.create","id":"trk_a"}),
            json!({"op":"content.create","id":"cnt_a"}),
            json!({"op":"clip.create","id":"clp_a","value":{"track":"trk_a","content":"cnt_a","offset":100,"elapsed_frames":900}})
        ],1).unwrap();
        for op in ["clip.split", "clip.duplicate"] {
            let mut cmd = json!({"op":op,"id":"clp_a","new_id":"clp_b","value":{"offset":0}});
            if op == "clip.split" {
                cmd["at"] = json!(300);
            }
            let q = edit(&p, &mut [cmd], 2).unwrap();
            assert_eq!(q.clips["clp_b"].elapsed_frames, None);
        }
        let q = edit(
            &p,
            &mut [json!({"op":"clip.update","id":"clp_a","value":{"loop_ticks":100}})],
            2,
        )
        .unwrap();
        assert_eq!(q.clips["clp_a"].elapsed_frames, None);
    }
}
