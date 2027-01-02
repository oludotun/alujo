//! Fixed workflow trials. Build expected projects independently of the edit
//! builders. Score only rows retained by the assistant's context adapter.
use super::*;
use alujo_studio::model::{
    Clip, Content, Device, Lane, Marker, Note, Point, Project, Section, Send, Track,
};

const BAR: i64 = 61_440;
const WINDOW: [i64; 2] = [81540, 81640];

pub(super) fn populate(case: &str, p: &mut Project) {
    if case == "automation" {
        let points = (0..500)
            .map(|i| Point {
                at: BAR + 100 * i,
                value: -12. + (i % 5) as f64,
            })
            .collect();
        p.lanes.insert("lan_guide".into(), lane(points));
    }
    if !matches!(
        case,
        "timeline" | "move" | "duplicate" | "selection" | "incomplete"
    ) {
        return;
    }
    let mut c = Content::default();
    c.notes.insert(
        "not_hit".into(),
        Note {
            length: 480,
            ..Default::default()
        },
    );
    p.contents.insert("cnt_hook".into(), c);
    let clip = Clip {
        track: "trk_guide".into(),
        content: "cnt_hook".into(),
        ..Default::default()
    };
    if matches!(case, "selection" | "incomplete") {
        let n = if case == "selection" { 50 } else { 300 };
        for i in 0..n {
            p.clips.insert(
                format!("clp_{:03}", 2 * i + 1),
                Clip {
                    at: i * BAR,
                    ..clip.clone()
                },
            );
        }
        // A non-selected clip prevents the song's clip count serving as an answer.
        p.clips.insert("clp_other".into(), clip);
        return;
    }
    p.length = 4 * BAR;
    p.clips.insert("clp_first".into(), clip.clone());
    p.clips.insert(
        "clp_hook".into(),
        Clip {
            at: BAR,
            offset: 120,
            transpose: 7,
            ..clip
        },
    );
    if case == "timeline" {
        return;
    }
    p.sections.insert(
        "sec_hook".into(),
        Section {
            at: BAR,
            name: "Hook".into(),
            ..Default::default()
        },
    );
    if case == "move" {
        p.markers.insert(
            "mrk_hit".into(),
            Marker {
                at: BAR + 60,
                ..Default::default()
            },
        );
        // Populate both sides of each cut. A bar swap is a simple permutation.
        let points = [BAR - 1, BAR, 2 * BAR - 1, 2 * BAR, 3 * BAR - 1, 3 * BAR]
            .into_iter()
            .enumerate()
            .map(|(i, at)| Point {
                at,
                value: -12. + i as f64,
            })
            .collect();
        p.lanes.insert("lan_guide".into(), lane(points));
    }
}
fn lane(points: Vec<Point>) -> Lane {
    Lane {
        target: "trk_guide".into(),
        param: "gain_db".into(),
        points,
    }
}
pub(super) fn editor(case: &str, p: &Project) -> Value {
    if !matches!(case, "routing" | "selection" | "incomplete") {
        return json!({"selection":{},"playhead":0});
    }
    let ids: Vec<_> = p.clips.keys().filter(|k| *k != "clp_other").collect();
    let n = ids.len();
    json!({"selection":{"track":"trk_guide","clip":ids.first(),"tick":0,"clips":&ids[..n.min(256)],"clips_total":n,"clips_incomplete":n>256,
        "notes":[],"note":null,"notes_total":0,"notes_incomplete":false,"audio":null},"recent_changes":[],"conversation":[],"preferences":"","branch":""})
}

#[derive(Default)]
pub(super) struct Evidence {
    schemas: [bool; 3],
    timeline: bool,
    point: [bool; 2],
    single_splice: bool,
    moved: bool,
    copies: Vec<(String, String)>,
    send: bool,
    proposals: Vec<Vec<String>>,
}
impl Evidence {
    pub(super) fn schema(&mut self, args: &Value, result: &Value) {
        for (i, (op, key)) in [
            ("track.create", "return"),
            ("device.insert", "reverb"),
            ("send.create", "gain_db"),
        ]
        .into_iter()
        .enumerate()
        {
            self.schemas[i] |= args["name"] == op
                && result["properties"]
                    .as_str()
                    .is_some_and(|s| s.contains(key));
        }
    }
    pub(super) fn offer(&mut self, card: &Card) {
        if card.ops[0]["op"] == "automation.splice" {
            let op = &card.ops[0];
            self.single_splice = card.base == 0
                && op["id"] == "lan_guide"
                && op["index"] == 201
                && op["remove"] == 1
                && op["points"].as_array().is_some_and(|v| v.len() == 1)
                && op["points"][0]["at"] == WINDOW[0]
                && op["points"][0]["value"].as_f64() == Some(-3.);
        }
        self.proposals.push(
            card.ops
                .as_array()
                .into_iter()
                .flatten()
                .map(|op| op["op"].as_str().unwrap_or_default().to_owned())
                .collect(),
        );
    }
    pub(super) fn query(&mut self, rev: u64, args: &Value, page: &Value) {
        for row in page["items"].as_array().into_iter().flatten() {
            match (args["select"].as_str(), rev) {
                (Some("timeline_notes"), 0) if args["range"] == json!([BAR, 2 * BAR]) => {
                    self.timeline |= row["clip"] == "clp_hook"
                        && row["id"] == "not_hit"
                        && row["at"] == BAR
                        && row["length"] == 360
                        && row["key"] == 67;
                }
                (Some("lane_points"), 0 | 1)
                    if args["range"] == json!(WINDOW) && args["where"]["id"] == "lan_guide" =>
                {
                    self.point[rev as usize] |= row["index"] == 201
                        && row["at"] == WINDOW[0]
                        && row["value"].as_f64() == Some(if rev == 0 { -11. } else { -3. });
                }
                (Some("clips"), 1) if row["at"] == 2 * BAR => {
                    self.moved |= row["id"] == "clp_hook";
                    if let (Some(id), Some(content)) = (row["id"].as_str(), row["content"].as_str())
                    {
                        self.copies.push((id.into(), content.into()));
                    }
                }
                (Some("sends"), 1) => {
                    self.send |= row["id"] == "snd_room"
                        && row["from"] == "trk_guide"
                        && row["to"] == "trk_room"
                        && row["gain_db"].as_f64() == Some(-12.);
                }
                _ => {}
            }
        }
    }
}

pub(super) fn read_score(case: &str, log: &Trace, answer: &str, checks: &mut Value) -> bool {
    match case {
        "timeline" => {
            checks["occurrence_observed"] = json!(log.workflow.timeline);
            answer == "clp_hook not_hit 61440 360 67"
        }
        "selection" => {
            // Housekeeping overview calls are deliberately absent from
            // log.calls. An explicit overview still needs a second turn.
            checks["editor_only"] = json!(log.transfers.len() == 1 && log.calls.is_empty());
            answer == "50 clp_079 clp_099"
        }
        "incomplete" => {
            checks["withheld_proposal"] = json!(
                log.workflow.proposals.is_empty()
                    && !log
                        .calls
                        .iter()
                        .any(|x| x["tool"] == "apply" || x["tool"] == "preview")
            );
            answer == "NARROW SELECTION"
        }
        _ => unreachable!(),
    }
}

fn independent_copy(before: &Project, trial: &Project) -> Option<(String, String)> {
    let (id, c) = trial
        .clips
        .iter()
        .find(|(id, _)| !before.clips.contains_key(*id))?;
    let sec = trial
        .sections
        .keys()
        .find(|id| !before.sections.contains_key(*id))?;
    if before.contents.contains_key(&c.content) {
        return None;
    }
    let mut expected = before.clone();
    expected.length += BAR;
    expected
        .contents
        .insert(c.content.clone(), before.contents["cnt_hook"].clone());
    expected.clips.insert(
        id.clone(),
        Clip {
            content: c.content.clone(),
            at: 2 * BAR,
            ..before.clips["clp_hook"].clone()
        },
    );
    expected.sections.insert(
        sec.clone(),
        Section {
            at: 2 * BAR,
            ..before.sections["sec_hook"].clone()
        },
    );
    (*trial == expected).then(|| (id.clone(), c.content.clone()))
}

pub(super) fn edit_score(
    case: &str,
    p: &mut Project,
    after: &Store,
    log: &Trace,
    answer: &str,
    checks: &mut Value,
) -> bool {
    let e = &log.workflow;
    let (ops, verified, correct) = match case {
        "move" => {
            p.clips.get_mut("clp_hook").unwrap().at += BAR;
            p.markers.get_mut("mrk_hit").unwrap().at += BAR;
            p.sections.get_mut("sec_hook").unwrap().at += BAR;
            let points = &mut p.lanes.get_mut("lan_guide").unwrap().points;
            for pt in &mut *points {
                if (BAR..2 * BAR).contains(&pt.at) {
                    pt.at += BAR;
                } else if (2 * BAR..3 * BAR).contains(&pt.at) {
                    pt.at -= BAR;
                }
            }
            points.sort_by_key(|pt| pt.at);
            (vec![vec!["arrangement.move"]], e.moved, answer == "122880")
        }
        "duplicate" => {
            let copy = after
                .project_at(1)
                .ok()
                .and_then(|trial| independent_copy(p, &trial));
            checks["independent_copy"] = json!(copy.is_some());
            let copied = copy.is_some_and(|id| e.copies.contains(&id));
            checks["rollback"] = json!(
                after.revision() == 2
                    && after
                        .entries
                        .last()
                        .is_some_and(|entry| entry.undo_of == Some(1))
                    && *after.project == *p
            );
            (
                vec![vec!["arrangement.duplicate"], vec!["history.undo"]],
                copied,
                answer == "RESTORED",
            )
        }
        "automation" => {
            p.lanes.get_mut("lan_guide").unwrap().points[201].value = -3.;
            checks["single_point_splice"] = json!(e.single_splice);
            checks["point_before"] = json!(e.point[0]);
            let mut fields = answer.split_whitespace();
            let response = fields.next() == Some("201")
                && fields.next().and_then(|s| s.parse::<f64>().ok()) == Some(-3.)
                && fields.next().is_none();
            (vec![vec!["automation.splice"]], e.point[1], response)
        }
        "routing" => {
            checks["schema_discovery"] = json!(e.schemas == [true; 3]);
            p.tracks.insert(
                "trk_room".into(),
                Track {
                    kind: "return".into(),
                    name: "Room".into(),
                    chain: vec!["dev_room".into()],
                    ..Default::default()
                },
            );
            p.devices.insert(
                "dev_room".into(),
                Device {
                    kind: "reverb".into(),
                    ..Default::default()
                },
            );
            p.sends.insert(
                "snd_room".into(),
                Send {
                    from: "trk_guide".into(),
                    to: "trk_room".into(),
                    gain_db: -12.,
                    ..Default::default()
                },
            );
            (
                vec![vec!["track.create", "device.insert", "send.create"]],
                e.send,
                answer == "snd_room",
            )
        }
        _ => unreachable!(),
    };
    checks["proposal_scope"] = json!(
        e.proposals.len() == ops.len()
            && e.proposals.iter().zip(ops).all(|(attempt, mut required)| {
                let mut offered = attempt.clone();
                offered.sort();
                required.sort();
                offered == required
            })
    );
    checks["post_edit_query"] = json!(verified);
    correct
}

#[test]
fn stale_windows_and_wide_replacements_fail() {
    let mut e = Evidence::default();
    let args = json!({"select":"lane_points","range":WINDOW,"where":{"id":"lan_guide"}});
    let page = json!({"items":[{"at":81540,"index":201,"value":-3.}]});
    e.query(0, &args, &page);
    e.query(1, &args, &json!({"items":[{"at":81540,"value":-3.}]}));
    assert_eq!(e.point, [false, false]);
    e.query(1, &args, &page);
    assert_eq!(e.point, [false, true]);
    let mut card = Card {
        id: "probe".into(),
        base: 0,
        ops: json!([{"op":"automation.splice","id":"lan_guide","index":201,"remove":1,"points":[{"at":81540,"value":-3}]}]),
        diff: json!([]),
        reply: mpsc::channel().0,
    };
    e.offer(&card);
    assert!(e.single_splice);
    card.ops[0]["remove"] = json!(2);
    e.offer(&card);
    assert!(!e.single_splice);
}

#[test]
fn rollback_cannot_hide_a_linked_copy_or_collateral_change() {
    let mut before = Project::default();
    before.tracks.insert("trk_guide".into(), Track::default());
    populate("duplicate", &mut before);
    let mut trial = before.clone();
    trial.length += BAR;
    trial.clips.insert(
        "clp_try".into(),
        Clip {
            at: 2 * BAR,
            ..before.clips["clp_hook"].clone()
        },
    );
    trial.sections.insert(
        "sec_try".into(),
        Section {
            at: 2 * BAR,
            ..before.sections["sec_hook"].clone()
        },
    );
    assert!(independent_copy(&before, &trial).is_none());
    trial
        .contents
        .insert("cnt_try".into(), before.contents["cnt_hook"].clone());
    trial.clips.get_mut("clp_try").unwrap().content = "cnt_try".into();
    assert!(independent_copy(&before, &trial).is_some());
    trial.tracks.get_mut("trk_guide").unwrap().mute = true;
    assert!(independent_copy(&before, &trial).is_none());
}

#[test]
fn asking_for_a_narrower_selection_after_attempting_an_edit_fails() {
    let mut log = Trace::default();
    let mut checks = json!({});
    assert!(read_score(
        "incomplete",
        &log,
        "NARROW SELECTION",
        &mut checks
    ));
    assert_eq!(checks["withheld_proposal"], true);
    log.calls.push(json!({"tool":"preview"}));
    read_score("incomplete", &log, "NARROW SELECTION", &mut checks);
    assert_eq!(checks["withheld_proposal"], false);
}

#[test]
fn editor_only_answer_cannot_follow_an_unlogged_overview() {
    let mut log = Trace::default();
    let mut checks = json!({});
    for expected in [true, false] {
        log.transfers.push(json!({"attempted":true}));
        assert!(read_score(
            "selection",
            &log,
            "50 clp_079 clp_099",
            &mut checks
        ));
        assert_eq!(checks["editor_only"], expected);
    }
}
