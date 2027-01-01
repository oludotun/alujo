//! Time direct agent edits through journal write and preview, without an audio device.
//! Pass a directory containing eight/ and fifty/ and a fresh output directory.
//! Set ALUJO_HOME to a separate new absolute directory for temporary grants.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)] // Benchmark clock only.
use alujo_cli::access;
use alujo_studio::store::Store;
use serde_json::json;
use std::{fs, path::PathBuf, time::Instant};
fn main() {
    let mut args = std::env::args_os().skip(1);
    let fixtures = PathBuf::from(args.next().unwrap());
    let output = PathBuf::from(args.next().unwrap());
    let home = PathBuf::from(std::env::var_os("ALUJO_HOME").expect("Set a temporary ALUJO_HOME"));
    assert!(home.is_absolute());
    fs::create_dir(&home).expect("Use a fresh settings directory");
    fs::create_dir(&output).expect("Use a fresh output directory");
    println!("trial,tracks,edit,kind,before_submit_us,reply_us");
    for trial in 0..8 {
        for (song, tracks) in [("eight", 8), ("fifty", 50)] {
            let root = output.join(format!("{song}-{trial}"));
            fs::create_dir(&root).unwrap();
            fs::copy(
                fixtures.join(song).join("ops.jsonl"),
                root.join("ops.jsonl"),
            )
            .unwrap();
            let grant = access::manage(&root, "issue", Some("direct")).unwrap();
            let mut store = Store::open(&root, false).unwrap();
            assert_eq!(store.project.tracks.len(), tracks);
            let mut muted = store.project.tracks["trk_00"].mute;
            for i in 0..12 {
                let (kind, op) = match i % 3 {
                    0 => (
                        "gain",
                        json!({"op":"track.update","id":"trk_00","value":{"gain_db":-14.1+i as f64*0.2}}),
                    ),
                    1 => {
                        muted = !muted;
                        (
                            "mute",
                            json!({"op":"track.update","id":"trk_00","value":{"mute":muted}}),
                        )
                    }
                    _ => (
                        "note",
                        json!({"op":"notes.add","id":"cnt_00","notes":[{"key":46+i,"at":120*i,"length":100}]}),
                    ),
                };
                let batch = json!({"base":store.revision(),"ops":[op],"author":"review"});
                let t = Instant::now();
                let mut sent = None;
                let reply = access::live_apply(
                    &mut store,
                    grant["token"].as_str().unwrap(),
                    batch,
                    &mut |p| sent = Some((t.elapsed().as_micros(), p)),
                )
                .unwrap();
                let total = t.elapsed().as_micros();
                let (before, p) = sent.unwrap();
                assert_eq!(p.hash(), reply["project_hash"]);
                assert_eq!(p.hash(), store.project.hash());
                println!("{trial},{tracks},{i},{kind},{before},{total}");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let end = store.project.hash();
            drop(store);
            assert_eq!(Store::open(&root, true).unwrap().project.hash(), end);
            access::manage(&root, "revoke", grant["id"].as_str()).unwrap();
        }
    }
}
