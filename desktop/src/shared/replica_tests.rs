use super::*;
use alujo_studio::model::Track;

fn batch(revision: u64, old: i64, new: i64, hash: Option<String>) -> Delta {
    Delta {
        history: History {
            branch: None,
            revision,
            author: "agent".into(),
            title: "Track level".into(),
        },
        changes: vec![Change {
            path: vec!["tracks".into(), "trk_01".into(), "gain_db".into()],
            existed: true,
            exists: true,
            before: json!(old as f64),
            after: json!(new as f64),
        }],
        hash,
    }
}

fn fixture() -> (Project, Mirror) {
    let mut p = Project::default();
    p.tracks.insert("trk_01".into(), Track::default());
    let m = Mirror {
        doc: json!(p),
        revision: 0,
    };
    (p, m)
}

#[test]
fn replica_contiguous_deltas() {
    // Exercise the same delta decoder and periodic hash as a subscription,
    // without faking a million disk syncs or replaying the same revision.
    let (mut source, mut m) = fixture();
    let count: u64 = if cfg!(debug_assertions) {
        1_000
    } else {
        1_000_000
    };
    let mut old = 0;
    for revision in 1..=count {
        let next = -((revision * 13 % 60) as i64);
        source.tracks.get_mut("trk_01").unwrap().gain_db = next as f64;
        let delta = batch(
            revision,
            old,
            next,
            revision.is_multiple_of(100).then(|| source.hash()),
        );
        let bytes = serde_json::to_vec(&delta).unwrap();
        m.apply(serde_json::from_slice(&bytes).unwrap()).unwrap();
        old = next;
    }
    assert_eq!(m.revision, count);
    assert_eq!(*m.project().unwrap(), source);
    eprintln!(
        "Matched {count} serialised deltas and {} independent project hashes",
        count / 100
    );
}

#[test]
fn replica_rejects_gaps_bad_preconditions_and_hash_drift() {
    let (source, mut m) = fixture();
    assert!(m.apply(batch(2, 0, -1, None)).is_err());
    assert!(m.apply(batch(1, 8, -1, None)).is_err());
    assert!(m.apply(batch(1, 0, -1, Some(source.hash()))).is_err());
    assert_eq!(m.revision, 0);
}
