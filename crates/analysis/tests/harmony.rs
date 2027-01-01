use alujo_analysis::notes::report;
use alujo_model::model::*;
use alujo_time::PPQ;
use serde_json::json;

fn example(notes: &[(i64, u8, i64)]) -> Project {
    let mut p = Project::default();
    p.tracks.insert("trk_a".into(), Track::default());
    p.clips.insert(
        "clp_a".into(),
        Clip {
            content: "cnt_a".into(),
            track: "trk_a".into(),
            ..Default::default()
        },
    );
    let mut content = Content::default();
    for (i, &(at, key, length)) in notes.iter().enumerate() {
        content.notes.insert(
            format!("not_{i}"),
            Note {
                at,
                key,
                length,
                ..Default::default()
            },
        );
    }
    p.contents.insert("cnt_a".into(), content);
    p
}
#[test]
fn transposed_loop_matches_changing_keys_chords_and_range() {
    let mut p = example(&[(0, 59, PPQ), (0, 62, PPQ), (0, 66, PPQ), (PPQ, 75, 1)]);
    p.tracks.get_mut("trk_a").unwrap().role = "flute".into();
    let c = p.clips.get_mut("clp_a").unwrap();
    c.loop_ticks = Some(PPQ);
    c.transpose = -2;
    p.keys[0].tonic = 9;
    p.keys[0].scale = "harmonic minor".into();
    p.keys.push(Key {
        at: 2 * PPQ,
        tonic: 9,
        scale: "major".into(),
    });
    p.chords.push(Chord {
        root: 9,
        quality: "minor".into(),
        ..Default::default()
    });
    p.chords.push(Chord {
        at: PPQ,
        length: PPQ,
        root: 9,
        quality: "major".into(),
        ..Default::default()
    });
    p.validate().unwrap();
    let before = p.hash();
    let report = report(&p);
    let harmony = &report["harmony"];
    assert_eq!(report["notes"]["count"], 12);
    assert_eq!(report["notes"]["peak_voices"], 3);
    assert_eq!(report["notes"]["key_fit"], 1. - 2. / 12.);
    assert_eq!(harmony["chord_checked"], 12);
    assert_eq!(harmony["chord_fit"], 11. / 12.);
    assert_eq!(harmony["out_of_range"], 4);
    assert_eq!(report["findings"][0]["suggested_octave_pitch"], 69);
    assert_eq!(harmony["declared"][0]["diatonic"], true);
    assert_eq!(harmony["declared"][1]["diatonic"], false);
    assert_eq!(harmony["declared"][1]["scale_degree"], 1);
    assert_eq!(harmony["key_candidates"][0]["tonic"], 9);
    assert_eq!(harmony["key_candidates"][0]["scale"], "minor");
    assert_eq!(p.hash(), before);
}
#[test]
fn clipped_sustain_and_inversion_span_bars() {
    let mut p = example(&[(0, 52, 10 * PPQ), (0, 55, 10 * PPQ), (0, 60, 10 * PPQ)]);
    let c = p.clips.get_mut("clp_a").unwrap();
    c.length = 5 * PPQ;
    c.offset = PPQ;
    let r = report(&p);
    let bars = r["harmony"]["bars"].as_array().unwrap();
    assert_eq!(bars.len(), 2);
    assert_eq!(bars[0]["length"], 4 * PPQ);
    assert_eq!(bars[1]["length"], PPQ);
    assert_eq!(
        bars[1]["matches"][0],
        json!({"quality":"major","root":0,"inversion":1})
    );
    assert_eq!(r["harmony"]["pitch_class_ticks"][4], 5 * PPQ);
    assert_eq!(r["harmony"]["key_candidates"][0]["tonic"], 0);
    assert_eq!(r["harmony"]["key_candidates"][0]["scale"], "major");
    assert!(r["harmony"]["chord_fit"].is_null());
}
#[test]
fn no_spurious_major_or_chords_for_unknowns_or_melody() {
    let mut p = example(&[(0, 61, PPQ), (PPQ, 66, PPQ), (2 * PPQ, 70, PPQ)]);
    p.keys[0].scale = "external tuning".into();
    p.chords.push(Chord {
        quality: "unknown".into(),
        ..Default::default()
    });
    let r = report(&p);
    assert_eq!(r["findings"], json!([]));
    assert_eq!(r["notes"]["key_checked"], 0);
    assert!(r["notes"]["key_fit"].is_null());
    assert!(r["harmony"]["chord_fit"].is_null());
    assert!(r["harmony"]["declared"][0]["diatonic"].is_null());
    assert_eq!(r["harmony"]["bars"], json!([]));
    let notes = &mut p.contents.get_mut("cnt_a").unwrap().notes;
    notes.get_mut("not_0").unwrap().mute = true;
    notes.get_mut("not_1").unwrap().velocity = 0.;
    notes.get_mut("not_2").unwrap().chance = 0.;
    assert_eq!(report(&p)["notes"]["count"], 0);
    p.contents
        .get_mut("cnt_a")
        .unwrap()
        .notes
        .insert("not_0".into(), Note::default());
    p.tracks.get_mut("trk_a").unwrap().role = "drums".into();
    assert_eq!(report(&p)["notes"]["count"], 0);
}
#[test]
fn bass_extensions_and_truncated_summaries() {
    let mut p = example(&[
        (0, 50, PPQ),
        (0, 60, PPQ),
        (0, 64, PPQ),
        (0, 67, PPQ),
        (0, 71, PPQ),
    ]);
    let c = p.clips.get_mut("clp_a").unwrap();
    c.length = 65 * 4 * PPQ;
    c.loop_ticks = Some(4 * PPQ);
    p.chords = (0..65)
        .map(|i| Chord {
            at: i * 4 * PPQ,
            bass: Some(2),
            extensions: vec![11],
            ..Default::default()
        })
        .collect();
    let r = report(&p);
    let h = &r["harmony"];
    assert_eq!(h["chord_fit"], 1.);
    assert_eq!(h["chord_checked"], 325);
    assert_eq!(h["bars"].as_array().unwrap().len(), 64);
    assert_eq!(h["bars_truncated"], true);
    assert_eq!(h["declared_truncated"], true);
    assert_eq!(h["bars"][0]["matches"][0]["quality"], "major 9");
}
