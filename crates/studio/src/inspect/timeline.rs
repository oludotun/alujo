//! Project-time views. Keep the content-local notes and whole-lane queries
//! compatible with older clients. Only materialize the requested page.
use super::*;
use crate::ops::arrangement::value_at;

pub(super) fn page(
    p: &Project,
    select: &str,
    args: &Value,
    cursor: usize,
    limit: usize,
) -> Result<Value> {
    let (a, b) = match args.get("range") {
        None => (0, i64::MAX),
        Some(v) => match (v[0].as_i64(), v[1].as_i64()) {
            (Some(a), Some(b)) if a >= 0 && b > a => (a, b),
            _ => {
                return Err(Error::new(
                    "E_RANGE",
                    "range",
                    "Expected increasing nonnegative ticks",
                ));
            }
        },
    };
    let mut total = 0usize;
    let mut items = vec![];
    let mut result = json!({});
    let other_filters = args["where"].as_object().is_some_and(|f| {
        f.keys().any(|k| {
            if select == "lane_points" {
                k != "id"
            } else {
                !matches!(k.as_str(), "track" | "clip" | "content")
            }
        })
    });
    let skip = if select == "lane_points" && !other_filters {
        0
    } else {
        cursor
    };
    let mut emit = |row: &dyn Fn() -> Value| {
        if !other_filters && (total < skip || items.len() >= limit) {
            total += 1;
            return;
        }
        let mut row = row();
        if args["where"]
            .as_object()
            .is_some_and(|f| f.iter().any(|(k, v)| row.get(k) != Some(v)))
        {
            return;
        }
        if total >= skip && items.len() < limit {
            if let Some(fields) = args["fields"].as_array() {
                row.as_object_mut()
                    .unwrap()
                    .retain(|k, _| fields.iter().any(|v| v == k));
            }
            items.push(row);
        }
        total += 1;
    };
    if select == "lane_points" {
        let id = args["where"]["id"]
            .as_str()
            .ok_or_else(|| Error::new("E_SCHEMA", "where.id", "Supply the lane ID"))?;
        let lane = p
            .lanes
            .get(id)
            .ok_or_else(|| Error::new("E_UNKNOWN_ID", "where.id", id))?;
        let points = &lane.points;
        let lo = points.partition_point(|q| q.at < a);
        let hi = points.partition_point(|q| q.at < b);
        result["window"] = json!({"id":id,"target":lane.target,"param":lane.param,
            "index":lo,"count":hi-lo,"before":lo.checked_sub(1).map(|i|&points[i]),"after":points.get(hi)});
        if b != i64::MAX {
            let clock = p.tempo_map()?;
            result["window"]["edge_values"] =
                json!([value_at(&clock, points, a), value_at(&clock, points, b - 1)]);
        }
        let start = if other_filters {
            lo
        } else {
            lo.saturating_add(cursor).min(hi)
        };
        let stop = if other_filters {
            hi
        } else {
            start.saturating_add(limit).min(hi)
        };
        for (i, q) in points[start..stop].iter().enumerate() {
            emit(&|| json!({"id":id,"index":start+i,"at":q.at,"value":q.value}));
        }
        if !other_filters {
            total = hi - lo;
        }
    } else {
        let mut budget = 1_000_000usize;
        for (clip, c) in &p.clips {
            let end = c.at + c.length;
            if end <= a
                || c.at >= b
                || [("clip", clip), ("track", &c.track), ("content", &c.content)]
                    .iter()
                    .any(|(k, id)| args["where"].get(*k).is_some_and(|v| v != *id))
            {
                continue;
            }
            let notes = &p.contents[&c.content].notes;
            if notes.is_empty() {
                continue;
            }
            let first = c.at - c.loop_ticks.map_or(c.offset, |l| c.offset % l);
            let mut base = first;
            if let Some(step) = c.loop_ticks {
                base += (a.max(c.at) - first) / step * step;
            }
            while base < end.min(b) {
                budget = budget.checked_sub(notes.len()).ok_or_else(|| {
                    Error::new(
                        "E_RANGE",
                        "range",
                        "Narrow the tick range or filter by clip",
                    )
                })?;
                let stop = c.loop_ticks.map_or(end, |step| end.min(base + step));
                for (id, n) in notes {
                    let onset = base + n.attack();
                    let at = onset.max(c.at);
                    let off = (onset + n.length).min(stop);
                    if off <= at || off <= a || at >= b {
                        continue;
                    }
                    emit(&|| {
                        json!({"id":id,"content":c.content,"clip":clip,"track":c.track,
                        "at":at,"length":off-at,"source_at":n.at,"source_length":n.length,
                        "key":(i32::from(n.key)+c.transpose).clamp(0,127),"source_key":n.key,
                        "cycle":c.loop_ticks.map_or(0,|step|(base-first)/step),
                        "mute":c.mute||n.mute,"chance":n.chance,"velocity":n.velocity})
                    });
                }
                let Some(step) = c.loop_ticks else { break };
                base += step;
            }
        }
    }
    result["total"] = json!(total);
    result["cursor"] = json!((cursor.saturating_add(limit) < total).then(|| cursor + limit));
    result["items"] = Value::Array(items);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timeline_tracks_clipped_loop_occurrences_and_shared_content() {
        let mut p = Project::default();
        let mut d = Content::default();
        let mut n = Note {
            at: 1,
            length: 6,
            key: 60,
            ..Default::default()
        };
        n.expr
            .insert("timing".into(), vec![Point { at: 0, value: 1. }]);
        d.notes.insert("not_x".into(), n);
        p.contents.insert("cnt_x".into(), d);
        p.tracks.insert("trk_x".into(), Track::default());
        let c = Clip {
            track: "trk_x".into(),
            content: "cnt_x".into(),
            at: 100,
            length: 20,
            loop_ticks: Some(10),
            offset: 4,
            transpose: 7,
            ..Default::default()
        };
        p.clips.insert(
            "clp_b".into(),
            Clip {
                at: 200,
                ..c.clone()
            },
        );
        p.clips.insert("clp_a".into(), c);
        p.validate().unwrap();
        let q = |args: Value| query(&p, &args).unwrap();
        let page = q(json!({"select":"timeline_notes","where":{"content":"cnt_x"},"limit":2}));
        assert_eq!(page["total"], 6);
        assert_eq!(page["cursor"], 2);
        let first = &page["items"][0];
        assert_eq!(first["at"], 100);
        assert_eq!(first["length"], 4);
        assert_eq!(first["source_at"], 1);
        assert_eq!(first["key"], 67);
        let last = q(
            json!({"select":"timeline_notes","cursor":2,"where":{"clip":"clp_a"},"fields":["at","length","cycle"]}),
        );
        assert_eq!(last["items"], json!([{"at":118,"length":2,"cycle":2}]));
        assert_eq!(
            q(json!({"select":"timeline_notes","range":[104,108]}))["total"],
            0
        );
        assert_eq!(
            q(json!({"select":"timeline_notes","range":[109,110]}))["items"][0]["at"],
            108
        );
        assert_eq!(q(json!({"select":"notes","format":"json"}))["total"], 1);
    }
    #[test]
    fn lane_indices_and_neighbors_are_global_across_pages() {
        let mut p = Project {
            sample_rate: 30_720,
            ..Default::default()
        };
        p.lanes.insert(
            "lan_x".into(),
            Lane {
                points: (0..500)
                    .map(|i| Point {
                        at: i * 10,
                        value: i as f64,
                    })
                    .collect(),
                ..Default::default()
            },
        );
        let mut args =
            json!({"select":"lane_points","range":[15,50],"where":{"id":"lan_x"},"limit":2});
        let first = query(&p, &args).unwrap();
        assert_eq!(first["total"], 3);
        assert_eq!(first["window"]["before"]["at"], 10);
        assert_eq!(first["window"]["after"]["at"], 50);
        assert_eq!(first["window"]["edge_values"], json!([1.5, 4.9]));
        args["cursor"] = first["cursor"].clone();
        let last = query(&p, &args).unwrap();
        assert_eq!(last["items"][0]["index"], 4);
        assert!(last["cursor"].is_null());
        args["range"] = json!([11, 15]);
        let empty = query(&p, &args).unwrap();
        assert_eq!(empty["window"]["index"], 2);
        assert_eq!(empty["total"], 0);
        assert!(query(&p, &json!({"select":"lane_points"})).is_err());
    }
}
