//! Offline arrangement diagnostics. Compare samples and curves independently
//! of the transaction, validation and history checks.
use super::*;
use alujo_studio::{engine, formats, ops::edit};
use alujo_time::MicroBpm;

const U: i64 = PPQ / 4;
fn fixture() -> Project {
    let mut p = Project {
        length: 4 * U,
        ..Default::default()
    };
    p.meter[0].numerator = 1;
    p.meter[0].denominator = 16;
    assert_eq!(p.bar_tick(2.), 2 * U);
    p.tempo[0].bpm = MicroBpm::from_bpm(120.);
    p.tracks.insert(
        "trk_x".into(),
        Track {
            kind: "audio".into(),
            ..Default::default()
        },
    );
    p.contents.insert("cnt_x".into(), Content::default());
    p.clips.insert(
        "clp_x".into(),
        Clip {
            track: "trk_x".into(),
            content: "cnt_x".into(),
            length: 4 * U,
            ..Default::default()
        },
    );
    p.sections.insert(
        "sec_x".into(),
        Section {
            at: U,
            length: U,
            ..Default::default()
        },
    );
    p
}
fn selection() -> BTreeSet<String> {
    BTreeSet::from(["trk_x".into()])
}

fn difference(a: &[[f32; 2]], b: &[[f32; 2]]) -> Value {
    assert_eq!(a.len(), b.len());
    assert!(a.iter().flatten().any(|x| *x != 0.));
    let mut count = 0;
    let mut first = None;
    let mut peak = 0_f32;
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if x != y {
            first.get_or_insert(i);
            count += 1;
            peak = peak.max((x[0] - y[0]).abs()).max((x[1] - y[1]).abs());
        }
    }
    json!({"frames":a.len(),"different":count,"first":first,"peak_abs":peak})
}

fn samples(root: &Path) -> Value {
    let mut base = fixture();
    std::fs::create_dir_all(root.join("assets")).unwrap();
    let pcm: Vec<_> = (0..60000)
        .map(|i| [(i % 997) as f32 / 4096. - 0.125; 2])
        .collect();
    let asset = formats::stage_pcm(root, &mut base, "probe".into(), &pcm).unwrap();
    base.contents.get_mut("cnt_x").unwrap().asset = Some(asset);
    let render = |p: &Project| engine::render(p, root, false).unwrap().master;
    let mut results = json!({});
    for case in [
        "plain",
        "reverse_envelope",
        "overlap",
        "up_octave",
        "fractional_reverse",
        "loop_delay",
        "down_octave",
        "tempo_split",
        "move_flat",
        "move_tempo",
        "move_stationary",
        "move_envelope",
        "move_frame_warp",
    ] {
        let mut p = base.clone();
        let c = p.clips.get_mut("clp_x").unwrap();
        match case {
            "reverse_envelope" => {
                p.contents.get_mut("cnt_x").unwrap().reverse = true;
                c.fade_in = 2 * U;
                c.fade_out = 2 * U;
                c.audio = Some(AudioEdit {
                    delay: 7,
                    invert: true,
                    shape: 3,
                    line: vec![
                        Point { at: 0, value: -12. },
                        Point {
                            at: 4 * U,
                            value: 0.,
                        },
                    ],
                    ..Default::default()
                });
            }
            "overlap" => {
                c.fade_out = 4 * U;
                c.audio = Some(AudioEdit {
                    shape: 1,
                    ..Default::default()
                });
                let other = Clip {
                    fade_in: 4 * U,
                    fade_out: 0,
                    ..c.clone()
                };
                p.clips.insert("clp_y".into(), other);
            }
            "fractional_reverse" => {
                c.transpose = 7;
                p.contents.get_mut("cnt_x").unwrap().reverse = true;
                c.audio = Some(AudioEdit {
                    delay: 9,
                    ..Default::default()
                });
            }
            "loop_delay" => {
                c.transpose = -3;
                c.loop_ticks = Some(2 * U);
                c.audio = Some(AudioEdit {
                    delay: 17,
                    ..Default::default()
                });
            }
            "up_octave" => c.transpose = 12,
            "down_octave" => c.transpose = -12,
            "tempo_split" | "move_tempo" | "move_stationary" | "move_envelope"
            | "move_frame_warp" => {
                if case == "move_stationary" {
                    c.at = 3 * U;
                    c.length = U;
                    c.offset = U;
                }
                if case == "move_envelope" {
                    c.fade_in = 2 * U;
                    c.fade_out = 2 * U;
                    c.audio = Some(AudioEdit {
                        line: vec![
                            Point { at: 0, value: -12. },
                            Point {
                                at: 4 * U,
                                value: 0.,
                            },
                        ],
                        ..Default::default()
                    });
                }
                if case == "move_frame_warp" {
                    p.contents.get_mut("cnt_x").unwrap().warp = Some(Warp {
                        markers: vec![[0, 0], [60000, 60000]],
                        ..Default::default()
                    });
                }
                p.tempo.push(Tempo {
                    at: 2 * U,
                    bpm: MicroBpm::from_bpm(60.),
                    ..Default::default()
                });
            }
            _ => {}
        }
        p.validate().unwrap();
        let mut expected = render(&p);
        let mut ops = if case.starts_with("move") {
            // Swap the second and third intervals, carrying tempo.
            let map = p.tempo_map().unwrap();
            let [a, b, d] = [U, 2 * U, 3 * U].map(|t| map.frame_at(Tick(t)).0 as usize);
            expected[a..d].rotate_left(b - a);
            crate::edit::section(&p, "sec_x", 2 * U, true)
        } else {
            range(&p, &selection(), U, 3 * U, Action::Split, false).0
        };
        let q = edit(&p, &mut ops, 1).unwrap();
        results[case] = difference(&expected, &render(&q));
        assert_eq!(results[case]["different"], 0, "{case}: {}", results[case]);
        if case == "move_tempo" {
            let mut split = vec![
                json!({"op":"clip.split","id":q.clips.iter().find(|(_,c)|c.at==2*U).unwrap().0,"at":2*U+U/2}),
            ];
            let again = edit(&q, &mut split, 2).unwrap();
            assert_eq!(difference(&expected, &render(&again))["different"], 0);
        }
    }
    results
}

// Each bar spans exactly 6,000 frames in this fixture. Use the same local
// frame in each bar so floating-point rounding of half-frame ticks at
// different absolute times cannot compare two neighbouring samples.
fn frame(clock: &TempoMap, t: i64) -> usize {
    let bar = clock.frame_at(Tick(U)).0;
    assert_eq!(bar, 6000);
    (t / U * bar + clock.frame_at(Tick(t % U)).0) as usize
}

fn curves(root: &Path) -> Value {
    let mut p = fixture();
    p.lanes.insert(
        "lan_x".into(),
        Lane {
            target: "trk_x".into(),
            param: "gain_db".into(),
            points: vec![
                Point { at: 0, value: -24. },
                Point {
                    at: 4 * U,
                    value: 0.,
                },
            ],
        },
    );
    p.tracks.insert("trk_y".into(), Track::default());
    p.lanes.insert(
        "lan_y".into(),
        Lane {
            target: "trk_y".into(),
            ..p.lanes["lan_x"].clone()
        },
    );
    let clock = p.tempo_map().unwrap();
    let level = |p: &Project| engine::device_lanes(p, &clock, "trk_x").remove(0);
    let original = level(&p);
    let mut results = json!({});
    for (name, action) in [
        ("insert", Action::Insert),
        ("delete", Action::Delete),
        ("duplicate", Action::Duplicate),
        ("cut", Action::Cut),
        ("split", Action::Split),
        ("section", Action::Split),
    ] {
        let path = root.join(name);
        let mut s = Store::create(&path, p.clone()).unwrap();
        let (mut ops, board) = range(&p, &selection(), U, 2 * U, action, true);
        if name == "section" {
            ops = crate::edit::section(&p, "sec_x", 2 * U, true);
        }
        s.apply(json!({"author":"desktop","ops":ops}), false)
            .unwrap();
        let q = s.project.clone();
        drop(s);
        let mut s = Store::open(&path, true).unwrap();
        assert_eq!(s.project.hash(), q.hash());
        if name != "section" {
            assert_eq!(q.lanes["lan_y"], p.lanes["lan_y"]);
        }
        let after = level(&q);
        let mut worst = 0_f64;
        let mut mismatches = 0;
        for src in 0..4 * U {
            let dst = match name {
                "insert" if src >= U => src + U,
                "duplicate" if src >= 2 * U => src + U,
                "cut" | "delete" if (U..2 * U).contains(&src) => continue,
                "cut" | "delete" if src >= 2 * U => src - U,
                "section" if (U..2 * U).contains(&src) => src + U,
                "section" if (2 * U..3 * U).contains(&src) => src - U,
                _ => src,
            };
            let error =
                (original.value(frame(&clock, src)) - after.value(frame(&clock, dst))).abs();
            worst = worst.max(error);
            mismatches += usize::from(error > 1e-8);
        }
        results[name] = json!({"affected_retained_ticks":mismatches,"max_error_db":worst});
        assert_eq!(mismatches, 0, "{name}");
        if name == "cut" {
            assert_eq!(board.lanes.len(), 1);
            let pasted = level(&edit(&q, &mut board.paste(&q, U), 2).unwrap());
            for t in 0..3 * U {
                let expected = if (U..2 * U).contains(&t) {
                    original.value(frame(&clock, t))
                } else {
                    after.value(frame(&clock, t))
                };
                assert!((expected - pasted.value(frame(&clock, t))).abs() < 1e-8);
            }
            results[name]["clipboard_lanes"] = json!(board.lanes.len());
        }
        if name == "duplicate" {
            for t in U..2 * U {
                assert!(
                    (original.value(frame(&clock, t)) - after.value(frame(&clock, t + U))).abs()
                        < 1e-8
                );
            }
            results[name]["copy_start_db"] = json!(after.value(frame(&clock, 2 * U)));
            results[name]["source_start_db"] = json!(original.value(frame(&clock, U)));
            results[name]["distinct_content_ids"] = json!(
                q.clips
                    .values()
                    .map(|c| &c.content)
                    .collect::<BTreeSet<_>>()
                    .len()
            );
        }
        s.apply(
            json!({"author":"desktop","ops":[{"op":"history.undo"}]}),
            false,
        )
        .unwrap();
        assert_eq!(s.project.hash(), p.hash());
    }
    assert_eq!(results["split"]["affected_retained_ticks"], 0);
    results
}

fn meter() -> Value {
    let mut p = fixture();
    p.meter = vec![
        Meter::default(),
        Meter {
            at: BAR,
            numerator: 3,
            denominator: 4,
        },
    ];
    p.length = BAR + 6 * PPQ;
    p.sections.get_mut("sec_x").unwrap().at = 0;
    p.sections.get_mut("sec_x").unwrap().length = BAR;
    p.markers.insert(
        "mrk_next".into(),
        Marker {
            at: BAR + 3 * PPQ,
            ..Default::default()
        },
    );
    p.chords.push(Chord {
        at: BAR,
        length: 3 * PPQ,
        ..Default::default()
    });
    p.validate().unwrap();
    // Same destination calculation as the desktop Move to bar control.
    let dst = alujo_studio::ops::arrangement::destination(&p, &p.sections["sec_x"], 2, true);
    let mut ops = crate::edit::section(&p, "sec_x", dst, true);
    let q = edit(&p, &mut ops, 1).unwrap();
    assert_eq!(q.chords[0].at, 0);
    let lengths = [0., 1., 2.].map(|n| q.bar_at(q.bar_tick(n)).2 / PPQ);
    assert_eq!(lengths, [3, 4, 3]);
    assert_eq!(q.markers["mrk_next"].at, 7 * PPQ);
    assert_eq!(q.sections["sec_x"].at, q.bar_tick(1.));
    json!({
        "requested_bar":2,
        "actual_bar":q.bar_at(q.sections["sec_x"].at).0+1,
        "moved_start_quarters":q.sections["sec_x"].at/PPQ,
        "marker_quarters":q.markers["mrk_next"].at/PPQ,
        "first_three_bars_quarters":lengths
    })
}

fn links() -> Value {
    let mut p = fixture();
    p.tracks.get_mut("trk_x").unwrap().kind = "instrument".into();
    p.clips.get_mut("clp_x").unwrap().length = U;
    let mut results = json!({});
    for (name, mode) in [
        ("range", None),
        ("copy", Some(crate::edit::Action::Copy)),
        ("link", Some(crate::edit::Action::Link)),
    ] {
        let mut ops = match mode {
            Some(mode) => {
                crate::edit::transform(&p, &BTreeSet::from(["clp_x".into()]), mode, U, 0).0
            }
            None => range(&p, &selection(), 0, U, Action::Duplicate, true).0,
        };
        let q = edit(&p, &mut ops, 1).unwrap();
        let c = q.clips.values().find(|v| v.at == U).unwrap();
        let mut notes = crate::edit::step(&q, c, 0, 61);
        let r = edit(&q, &mut notes, 2).unwrap();
        assert_eq!(r.contents[&c.content].notes.len(), 1);
        assert_eq!(r.contents["cnt_x"].notes.len(), usize::from(name == "link"));
        results[name] =
            json!({"original_notes_after_editing_duplicate":r.contents["cnt_x"].notes.len()});
    }
    results
}

#[test]
fn arrangement() {
    let root = std::env::temp_dir().join(fresh("arrangement"));
    std::fs::create_dir(&root).unwrap();
    let report = json!({"meter":meter(),"links":links(),"samples":samples(&root.join("pcm")),"automation":curves(&root)});
    std::fs::remove_dir_all(root).unwrap();
    println!("ARRANGEMENT {report}");
}

#[test]
fn range_copy_preserves_links_within_the_copy_only() {
    let mut p = fixture();
    p.clips.get_mut("clp_x").unwrap().length = U;
    let second = Clip {
        at: U,
        ..p.clips["clp_x"].clone()
    };
    p.clips.insert("clp_y".into(), second);
    for ripple in [true, false] {
        let (mut ops, _) = range(&p, &selection(), 0, 2 * U, Action::Duplicate, ripple);
        assert!(declared_edit("audio_edit", &ops));
        let q = edit(&p, &mut ops, 1).unwrap();
        assert_eq!(q.contents.len(), 2);
        assert_eq!(q.clips.len(), 4);
        for c in q.clips.values() {
            assert_eq!(c.content == "cnt_x", c.at < 2 * U);
        }
    }
}

#[test]
fn no_ripple_copy_replaces_only_destination_curve_and_includes_inserts() {
    let mut p = fixture();
    let mut setup =
        [json!({"op":"device.insert","track":"trk_x","id":"dev_x","value":{"kind":"eq"}})];
    p = edit(&p, &mut setup, 1).unwrap();
    p.lanes.insert(
        "lan_fx".into(),
        Lane {
            target: "dev_x".into(),
            param: "gain_db".into(),
            points: vec![
                Point { at: 0, value: -12. },
                Point {
                    at: 2 * U + 10,
                    value: -3.,
                },
                Point {
                    at: 4 * U,
                    value: 0.,
                },
            ],
        },
    );
    p.validate().unwrap();
    let (mut ops, _) = range(&p, &selection(), U, 2 * U, Action::Duplicate, false);
    let q = edit(&p, &mut ops, 2).unwrap();
    let clock = p.tempo_map().unwrap();
    let before = engine::device_lanes(&p, &clock, "dev_x").remove(0);
    let after = engine::device_lanes(&q, &clock, "dev_x").remove(0);
    for t in 0..4 * U {
        let src = if (2 * U..3 * U).contains(&t) {
            t - U
        } else {
            t
        };
        assert!((before.value(frame(&clock, src)) - after.value(frame(&clock, t))).abs() < 1e-8);
    }
}

#[test]
fn editor_range_is_scoped_to_active_clip() {
    let mut state = EditorState {
        open: true,
        clip: "clp_x".into(),
        a: U,
        b: 2 * U,
        scope: 1,
        ..Default::default()
    };
    assert_eq!(
        state.selection("clp_x"),
        Some(json!({"range":[U,2*U],"ripple":"selected"}))
    );
    assert!(state.selection("clp_other").is_none());
    state.open = false;
    assert!(state.selection("clp_x").is_none());
}

#[test]
fn tempo_step_curves_match_the_playback_engine() {
    let mut p = fixture();
    // One and two frames per tick respectively, so every tick is exact.
    p.sample_rate = 30_720;
    p.tempo.push(Tempo {
        at: 2 * U,
        bpm: MicroBpm::from_bpm(60.),
        ..Default::default()
    });
    p.lanes.insert(
        "lan_x".into(),
        Lane {
            target: "trk_x".into(),
            param: "gain_db".into(),
            points: vec![
                Point { at: 0, value: -24. },
                Point {
                    at: 4 * U,
                    value: 0.,
                },
            ],
        },
    );
    let curve = |p: &Project| {
        let map = p.tempo_map().unwrap();
        let lane = engine::device_lanes(p, &map, "trk_x").remove(0);
        move |t| lane.value(map.frame_at(Tick(t)).0 as usize)
    };
    let original = curve(&p);
    assert_eq!(original(U), -20.);
    for (mut ops, source_bars) in [
        (
            crate::edit::section(&p, "sec_x", 2 * U, true),
            &[0, 2, 1, 3][..],
        ),
        (
            range(&p, &selection(), U, 2 * U, Action::Duplicate, true).0,
            &[0, 1, 1, 2, 3][..],
        ),
        (
            range(&p, &selection(), U, 2 * U, Action::Delete, true).0,
            &[0, 2, 3][..],
        ),
    ] {
        let q = edit(&p, &mut ops, 1).unwrap();
        let after = curve(&q);
        for (dst, src) in source_bars.iter().enumerate() {
            for t in 0..U {
                let error = (after(dst as i64 * U + t) - original(src * U + t)).abs();
                assert!(error < 1e-8, "{source_bars:?} bar {dst} tick {t}: {error}");
            }
        }
    }
}
