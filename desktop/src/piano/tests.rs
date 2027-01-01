use super::*;
use alujo_studio::{
    model::{Chord, Key, Track},
    ops,
};
fn song() -> Project {
    let mut p = Project::default();
    p.tracks.insert("trk_a".into(), Track::default());
    p.contents.insert("cnt_a".into(), Content::default());
    p.clips.insert(
        "clp_a".into(),
        Clip {
            track: "trk_a".into(),
            content: "cnt_a".into(),
            length: 16 * PPQ,
            ..Clip::default()
        },
    );
    p
}
fn run(p: &Project, mut batch: Vec<Value>, revision: u64) -> Project {
    let result = ops::edit(p, &mut batch, revision).unwrap();
    result.validate().unwrap();
    result
}
fn viewport(state: &mut Piano, p: &Project) -> View {
    assert!(state.select_clip(p, "clp_a"));
    View::new(
        state,
        &p.clips["clp_a"],
        Rect::from_min_size(pos2(0., 0.), vec2(1280., 330.)),
    )
}
#[test]
fn paint_drag_cancel_slice_glue_mute_resize() {
    let mut p = song();
    let mut roll = Piano {
        tool: Tool::Paint,
        length: PPQ / 4,
        ..Piano::default()
    };
    let v = viewport(&mut roll, &p);
    let c = &p.clips["clp_a"];
    let pos = pos2(v.x(0) + 2., v.grid.center().y);
    let drag_to = pos2(v.x(PPQ) + 2., pos.y);
    let data = &p.contents[&c.content];
    assert!(roll.begin(&v, &p, c, data, pos, false).is_empty());
    roll.motion(&v, &p, c, drag_to, false);
    assert!(roll.editing());
    roll.cancel();
    assert!(roll.finish(c, data).is_empty());
    assert!(roll.begin(&v, &p, c, data, pos, false).is_empty());
    roll.motion(&v, &p, c, drag_to, false);
    p = run(&p, roll.finish(c, data), 0);
    assert_eq!(p.contents["cnt_a"].notes.len(), 5);
    let at = pos2(v.x(PPQ / 8), pos.y);
    for (i, tool) in [Tool::Glue, Tool::Slice, Tool::Mute]
        .into_iter()
        .enumerate()
    {
        roll.tool = tool;
        let op = roll.begin(&v, &p, &p.clips["clp_a"], &p.contents["cnt_a"], at, true);
        p = run(&p, op, i as u64 + 1);
        assert_eq!(p.contents["cnt_a"].notes.len(), if i == 0 { 4 } else { 5 });
    }
    assert!(v.hit(&p.contents["cnt_a"], at).unwrap().1.mute);
    let c = &p.clips["clp_a"];
    let data = &p.contents["cnt_a"];
    let edge = pos2(v.x(PPQ / 2) - 1., pos.y);
    roll.tool = Tool::Draw;
    let (id, n) = v.hit(data, edge).unwrap();
    assert!(roll.begin(&v, &p, c, data, edge, false).is_empty());
    roll.motion(&v, &p, c, edge + vec2(v.x(PPQ) - v.x(0), 0.), false);
    let modified = run(&p, roll.finish(c, data), 4);
    assert_eq!(modified.contents["cnt_a"].notes[id].length, n.length + PPQ);
    let cleared = run(&p, vec![remove(&c.content, id)], 5);
    assert_eq!(cleared.contents["cnt_a"].notes.len(), 4);
}
#[test]
fn shared_theory_handles_extensions_transposition_unknowns_and_midi_ceiling() {
    let mut p = song();
    p.keys[0].scale = "Dorian".into();
    let c = Clip {
        transpose: 2,
        ..p.clips["clp_a"].clone()
    };
    assert_eq!(snap(61, palette(&p, &c, 0, false)), 61); // sounding E-flat
    p.keys[0].scale = "custom".into();
    assert_eq!(palette(&p, &c, 0, false), 0xfff);
    p.chords.push(Chord {
        quality: "maj9".into(),
        bass: Some(6),
        extensions: vec![17],
        ..Chord::default()
    });
    let mask = palette(&p, &c, 0, true);
    for k in [58, 60, 62, 63, 64, 65, 69] {
        assert_ne!(mask & (1 << (k % 12)), 0)
    }
    assert_eq!(mask.count_ones(), 7);
    for (index, (_, tones)) in STAMPS.iter().enumerate() {
        for inversion in 0..tones.len() {
            let state = Piano {
                stamp: index,
                inversion,
                ..Piano::default()
            };
            let notes = state.stamp(&p, &c, 0, 127);
            assert_eq!(notes.len(), tones.len());
            assert_eq!(notes[0].key % 12, (127 + tones[inversion]) % 12);
            assert!(
                notes
                    .windows(2)
                    .all(|n| n[0].key < n[1].key && n[1].key <= 127)
            );
        }
    }
}
#[test]
fn changes_follow_the_key_chord_inversion_and_clip_offset() {
    let mut p = song();
    p.keys.push(Key {
        at: PPQ,
        tonic: 2,
        ..Key::default()
    });
    p.chords.push(Chord {
        root: 0,
        length: PPQ,
        ..Chord::default()
    });
    let mut s = Piano {
        lock: Lock::Snap,
        ..Piano::default()
    };
    let c = &p.clips["clp_a"];
    assert_eq!(s.locked(&p, c, 0, 61), 60);
    assert_eq!(s.locked(&p, c, PPQ, 61), 61);
    let trimmed = Clip {
        offset: PPQ,
        ..c.clone()
    };
    assert_eq!(s.locked(&p, &trimmed, PPQ, 61), 60);
    s.chords = true;
    assert_eq!(s.locked(&p, c, 0, 62), 60);
    assert_eq!(s.locked(&p, c, PPQ, 62), 62);
    s.stamp = 1;
    s.inversion = 1;
    let after = run(&p, s.step(&p, "clp_a", 60), 1);
    let mut keys: Vec<_> = after.contents["cnt_a"]
        .notes
        .values()
        .map(|v| v.key)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, [64, 67, 72]);
}
#[test]
fn groove_is_reversible_and_seed_is_stable() {
    let mut p = song();
    let grid = PPQ / 4;
    for i in 0..32 {
        p.contents.get_mut("cnt_a").unwrap().notes.insert(
            format!("not_{i}"),
            Note {
                at: i * grid,
                length: grid,
                ..Note::default()
            },
        );
    }
    let mut r = Rhythm {
        swing: 23,
        groove: 2,
        jitter: 11,
        seed: 19,
        ..Rhythm::default()
    };
    let apply = |project: &Project, r: Rhythm| {
        run(
            project,
            r.apply(
                project,
                &project.clips["clp_a"],
                &project.contents["cnt_a"],
                grid,
            ),
            1,
        )
    };
    let changed = apply(&p, r);
    assert_ne!(changed.hash(), p.hash());
    assert_eq!(changed.hash(), apply(&p, r).hash());
    r.seed += 1;
    assert_ne!(changed.hash(), apply(&p, r).hash());
    let restored = apply(&changed, Rhythm::default());
    assert_eq!(restored.hash(), p.hash());
    for (id, n) in &changed.contents["cnt_a"].notes {
        assert_eq!(n.at, p.contents["cnt_a"].notes[id].at)
    }
    let raw = Note {
        at: grid - 200,
        length: grid + 100,
        ..Note::default()
    };
    let mut quantise = Rhythm {
        strength: 50,
        ends: true,
        ..Rhythm::default()
    };
    let out = quantise.transform(grid, 0, "not_q", &raw, 0, PPQ);
    assert_eq!(out.at, grid - 100);
    assert_eq!(out.length, grid + 50);
    quantise.range = 1;
    assert_eq!(quantise.transform(grid, 0, "not_q", &raw, 0, PPQ), raw);
}
#[test]
fn lanes_and_expression_remain_per_note_when_sliced() {
    let mut p = song();
    let mut n = Note {
        length: PPQ,
        ..Note::default()
    };
    for lane in [
        Lane::Velocity,
        Lane::Release,
        Lane::Chance,
        Lane::Pitch,
        Lane::Timbre,
        Lane::Pressure,
    ] {
        lane.set(&mut n, PPQ, 0.75);
    }
    assert_eq!(n.release_velocity, 0.75);
    assert_eq!(n.expr["pitch"][1].value, 24.);
    p.contents
        .get_mut("cnt_a")
        .unwrap()
        .notes
        .insert("not_a".into(), n.clone());
    let q = run(&p, slice(&p.clips["clp_a"], "not_a", &n, PPQ / 2), 2);
    for n in q.contents["cnt_a"].notes.values() {
        assert_eq!(n.expr["pitch"].len(), 2);
        assert_eq!(n.expr["pressure"].last().unwrap().at, n.length);
    }
    let mut roll = Piano {
        lanes: vec![Lane::Velocity, Lane::Cc(74)],
        ..Piano::default()
    };
    let v = viewport(&mut roll, &p);
    let pos = v.lanes[1].1.center();
    let c = &p.clips["clp_a"];
    roll.begin(&v, &p, c, &p.contents["cnt_a"], pos, false);
    roll.motion(&v, &p, c, pos, false);
    let q = run(&p, roll.finish(c, &p.contents["cnt_a"]), 3);
    assert_eq!(q.contents["cnt_a"].cc["74"][0].value, 0.5);
}
fn frame(
    ctx: &egui::Context,
    state: &mut Piano,
    p: &Project,
    events: Vec<egui::Event>,
) -> Vec<Value> {
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1150., 450.))),
        events,
        ..Default::default()
    };
    let mut edits = vec![];
    let mut output = ctx.run_ui(input, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            edits = state.show(ui, p, "clp_a", Color32::LIGHT_GREEN, PPQ);
        });
    });
    output.textures_delta.clear();
    let shapes = ctx.tessellate(output.shapes, output.pixels_per_point);
    std::hint::black_box(shapes);
    edits
}

#[test]
fn real_pointer_and_keyboard_enter_eight_notes() {
    use egui::{Event, Key, Modifiers};
    let mut p = song();
    let mut s = Piano::default();
    let ctx = egui::Context::default();
    frame(&ctx, &mut s, &p, vec![]);
    let pos = pos2(75., 155.);
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(
        &ctx,
        &mut s,
        &p,
        vec![Event::PointerMoved(pos), button(true)],
    );
    let edits = frame(&ctx, &mut s, &p, vec![button(false)]);
    p = run(&p, edits, 1);
    for i in 2..=8 {
        let enter = |pressed| Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let batch = frame(&ctx, &mut s, &p, vec![enter(true)]);
        p = run(&p, batch, i);
        frame(&ctx, &mut s, &p, vec![enter(false)]);
    }
    assert_eq!(p.contents["cnt_a"].notes.len(), 8);
    assert_eq!(
        p.contents["cnt_a"]
            .notes
            .values()
            .map(|n| n.at)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        8
    );
}

#[test]
fn ten_thousand_note_frame_preparation() {
    let mut p = song();
    let mut roll = Piano::default();
    let ctx = egui::Context::default();
    let notes = &mut p.contents.get_mut("cnt_a").unwrap().notes;
    for i in 0..10000 {
        notes.insert(
            format!("not_{i}"),
            Note {
                at: (i / 20) * PPQ / 32,
                key: 48 + (i % 20) as u8,
                length: PPQ / 32,
                ..Note::default()
            },
        );
    }
    let mut times = vec![];
    for i in 0..if cfg!(debug_assertions) { 5 } else { 310 } {
        let begin = std::time::Instant::now();
        assert!(frame(&ctx, &mut roll, &p, vec![]).is_empty());
        if i >= 3 {
            times.push(begin.elapsed().as_micros());
        }
    }
    times.sort_unstable();
    println!(
        "10,000 notes, CPU preparation only, p99 {} us, {} frames",
        times[times.len() * 99 / 100],
        times.len()
    );
}

#[test]
fn accessible_grid_and_every_button_has_a_name() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let p = song();
    let mut s = Piano::default();
    let mut out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1050., 400.))),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                assert!(s.show(ui, &p, "clp_a", Color32::LIGHT_GREEN, 0).is_empty());
            });
        },
    );
    out.textures_delta.clear();
    let tree = out.platform_output.accesskit_update.unwrap();
    let mut grid = false;
    for (_, node) in &tree.nodes {
        if matches!(
            node.role(),
            egui::Role::Button
                | egui::Role::Slider
                | egui::Role::SpinButton
                | egui::Role::CheckBox
                | egui::Role::ComboBox
        ) {
            assert!(
                node.label().is_some_and(|s| !s.is_empty()) || !node.labelled_by().is_empty(),
                "Unnamed {node:?}"
            );
            if node
                .label()
                .is_some_and(|n| n.starts_with("Piano roll.") && n.contains("C4"))
            {
                grid = true;
            }
        }
    }
    assert!(grid, "Missing accessible note position");
}

#[test]
fn seed_survives_reopen_and_step_navigation_wraps() {
    let mut p = song();
    let mut s = Piano::default();
    for (i, key) in [60, 62, 64].into_iter().enumerate() {
        p = run(&p, s.step(&p, "clp_a", key), i as u64 + 1);
    }
    let r = Rhythm {
        seed: 1234,
        jitter: 10,
        ..Rhythm::default()
    };
    let ops = r.apply(&p, &p.clips["clp_a"], &p.contents["cnt_a"], PPQ / 4);
    let q = run(&p, ops, 4);
    let mut reopened = Piano::default();
    reopened.select_clip(&q, "clp_a");
    assert_eq!(reopened.rhythm.seed, 1234);
    for (next, key) in [(true, 60), (true, 62), (true, 64), (true, 60), (false, 64)] {
        reopened.inspect_note(&q.contents["cnt_a"], &q.clips["clp_a"], next);
        assert_eq!(reopened.pitch, key);
    }
}

#[test]
fn marquee_command_copy_paste_group_move_and_delete() {
    let mut p = song();
    for (i, key) in [60, 64, 67].into_iter().enumerate() {
        let note = Note {
            key,
            at: PPQ * (1 + i as i64),
            length: PPQ / 2,
            expr: Map::from([("pressure".into(), vec![Point { at: 2, value: 0.7 }])]),
            ..Default::default()
        };
        p.contents
            .get_mut("cnt_a")
            .unwrap()
            .notes
            .insert(format!("not_{i}"), note);
    }
    let mut s = Piano::default();
    let view = viewport(&mut s, &p);
    let c = &p.clips["clp_a"];
    let data = &p.contents["cnt_a"];
    assert!(s.command(&p, "clp_a", "notes_all").is_empty());
    assert_eq!(s.selection.len(), 3);
    let a = view.note(&data.notes["not_0"]).left_bottom() - vec2(4., -2.);
    let b = view.note(&data.notes["not_1"]).right_top() + vec2(4., -2.);
    s.select_at(&view, data, a, false);
    s.motion(&view, &p, c, b, false);
    s.marquee(&view, data);
    assert!(s.finish(c, data).is_empty());
    assert_eq!(s.selection.len(), 2);
    assert!(!s.selection.contains("not_2"));
    let extra = view.note(&data.notes["not_2"]).center();
    s.select_at(&view, data, extra, true);
    assert_eq!(s.selection.len(), 3);
    s.select_at(&view, data, extra, true);
    assert_eq!(s.selection.len(), 2);
    let pos = view.note(&data.notes["not_0"]).center();
    s.begin(&view, &p, c, data, pos, false);
    s.motion(&view, &p, c, pos + vec2(view.x(PPQ) - view.x(0), 0.), false);
    let edits = s.finish(c, data);
    assert_eq!(edits.len(), 2);
    let moved = run(&p, edits, 1);
    assert_eq!(moved.contents["cnt_a"].notes["not_0"].at, 2 * PPQ);
    assert_eq!(moved.contents["cnt_a"].notes["not_1"].at, 3 * PPQ);
    assert_eq!(moved.contents["cnt_a"].notes["not_2"].at, 3 * PPQ);
    assert!(s.command(&p, "clp_a", "notes_copy").is_empty());
    s.cursor = 5 * PPQ;
    let q = run(&p, s.command(&p, "clp_a", "notes_paste"), 2);
    let added: Vec<_> = q.contents["cnt_a"]
        .notes
        .values()
        .filter(|n| n.at >= 5 * PPQ)
        .collect();
    assert_eq!(added.len(), 2);
    assert!(added.iter().all(|n| n.expr["pressure"][0].value == 0.7));
    let r = run(&q, s.command(&q, "clp_a", "notes_up"), 3);
    assert_eq!(r.contents["cnt_a"].notes["not_0"].key, 61);
    assert_eq!(r.contents["cnt_a"].notes["not_2"].key, 67);
    let t = run(&r, s.command(&r, "clp_a", "notes_cut"), 4);
    assert_eq!(t.contents["cnt_a"].notes.len(), 3);
    let u = run(&t, s.command(&t, "clp_a", "notes_paste"), 5);
    assert_eq!(u.contents["cnt_a"].notes.len(), 5);
    s.command(&u, "clp_a", "notes_all");
    let v = run(&u, s.command(&u, "clp_a", "notes_delete"), 6);
    assert!(v.contents["cnt_a"].notes.is_empty());
}

#[test]
fn larger_selection_uses_one_atomic_edit() {
    let mut p = song();
    for i in 0..100 {
        p.contents.get_mut("cnt_a").unwrap().notes.insert(
            format!("not_{i}"),
            Note {
                at: i * 64,
                length: 64,
                ..Default::default()
            },
        );
    }
    let mut s = Piano::default();
    s.command(&p, "clp_a", "notes_all");
    let edit = s.command(&p, "clp_a", "notes_mute");
    assert_eq!(edit.len(), 1);
    let q = run(&p, edit, 1);
    assert!(q.contents["cnt_a"].notes.values().all(|n| n.mute));
    let r = run(&q, s.command(&q, "clp_a", "notes_delete"), 2);
    assert!(r.contents["cnt_a"].notes.is_empty());
}

#[test]
fn native_clipboard_events_paste_once_and_ignore_unrelated_text() {
    use egui::{Event, Key, Modifiers};
    let p = song();
    let mut s = Piano::default();
    let ctx = egui::Context::default();
    frame(&ctx, &mut s, &p, vec![]);
    let id = s.focus.unwrap();
    ctx.memory_mut(|m| m.request_focus(id));
    let entered = s.step(&p, "clp_a", 60);
    let p = run(&p, entered, 1);
    s.sync(1, 0, false);
    s.command(&p, "clp_a", "notes_all");
    assert!(frame(&ctx, &mut s, &p, vec![Event::Copy]).is_empty());
    assert!(s.grid_focused(&ctx));
    assert_eq!(s.clipboard.len(), 1);
    assert!(
        frame(
            &ctx,
            &mut s,
            &p,
            vec![Event::Paste("some other text".into())]
        )
        .is_empty()
    );
    let text = s.clipboard_label();
    let action = Event::Key {
        key: Key::V,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    };
    assert!(frame(&ctx, &mut s, &p, vec![action, Event::Paste(text.clone())]).is_empty());
    let ops = frame(&ctx, &mut s, &p, vec![Event::Paste(text)]);
    assert_eq!(ops.len(), 1);
    let after = run(&p, ops, 2);
    assert_eq!(after.contents["cnt_a"].notes.len(), 2);
}
