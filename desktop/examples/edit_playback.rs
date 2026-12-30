//! Silent, real-device edit test. Times start at Live::update, after a project
//! commit. Endpoints are the plan handover and the first packet reaching the
//! driver callback. Neither measures acoustic latency or the physical DAC.
use alujo_desktop::live::Live;
use alujo_studio::model::{Note, Project};
use alujo_time::PPQ;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

#[path = "../../crates/studio/examples/support/fifty.rs"]
mod fifty;

fn observe(live: &Live, until: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let s = live.status();
        assert!(
            s["error"].as_str().unwrap_or_default().is_empty(),
            "{}",
            s["error"]
        );
        if until(&s) {
            assert_eq!(s["volume"], 0.);
            return s;
        }
        assert!(
            start.elapsed().as_secs() < 5,
            "stalled at revision {}, {} frames",
            s["applied_revision"],
            s["frames"]
        );
        thread::sleep(Duration::from_millis(2))
    }
}

fn setup(count: usize) -> Project {
    let mut p = fifty::fixture(false);
    for n in count..50 {
        let t = p.tracks.remove(&format!("trk_{n:02}")).unwrap();
        for d in t.chain {
            p.devices.remove(&d);
        }
        p.contents.remove(&format!("cnt_{n:02}"));
        p.clips.remove(&format!("clp_{n}"));
    }
    p
}

fn run(count: usize, edits: usize) -> bool {
    let mut live = Live::new();
    let mut p = setup(count);
    live.command(json!({"op":"volume","value":0.0}));
    live.update(Arc::new(p.clone()), Path::new("."));
    live.command(json!({"op":"loop","enabled":true}));
    live.command(json!({"op":"play"}));
    let init = observe(&live, |s| {
        s["applied_revision"] == 1 && s["frames"].as_u64().unwrap_or_default() > 24000
    });
    let mut callback = Vec::new();
    let mut estimated = Vec::new();
    let begin = Instant::now();
    let mut load = Vec::new();
    for i in 0..edits {
        let at = begin + Duration::from_secs(i as u64);
        while Instant::now() < at {
            let s = live.status();
            if let Some(v) = s["load"].as_f64()
                && v > 0.
            {
                load.push(v);
            }
            thread::sleep(Duration::from_millis(15));
        }
        let track = p.tracks.get_mut("trk_00").unwrap();
        let kind = match i % 3 {
            0 => {
                track.gain_db = if track.gain_db == -24. { -12. } else { -24. };
                "gain_db"
            }
            1 => {
                track.mute = !track.mute;
                "mute"
            }
            _ => {
                let tick = live.status()["tick"].as_i64().unwrap_or_default();
                p.contents.get_mut("cnt_01").unwrap().notes.insert(
                    format!("not_new_{i}"),
                    Note {
                        at: (tick + PPQ / 2) % (p.length - PPQ),
                        key: 72 + (i % 12) as u8,
                        ..Default::default()
                    },
                );
                "add_note"
            }
        };
        live.update(Arc::new(p.clone()), Path::new("."));
        let s = observe(&live, |s| s["applied_revision"] == i + 2);
        println!(
            "{}",
            json!({"tracks":count,"kind":kind,"revision":i+2,"swap_us":s["edit_us"],"callback_us":s["edit_callback_us"],"estimated_output_us":s["estimated_output_us"],"transfers":s["state_transfers"]})
        );
        callback.push(s["edit_callback_us"].as_u64().unwrap());
        if let Some(us) = s["estimated_output_us"].as_u64() {
            estimated.push(us)
        }
    }
    let s = observe(&live, |_| true);
    live.command(json!({"op":"stop"}));
    callback.sort_unstable();
    estimated.sort_unstable();
    load.sort_by(f64::total_cmp);
    let max = callback[edits - 1];
    let ok = s["dropouts"] == 0
        && s["gap_frames"] == 0
        && s["generation"] == init["generation"]
        && s["allocations"] == 0
        && s["dsp_allocations"] == 0
        && s["max_silence"].as_u64().unwrap() < 48
        && s["edit_swaps"] == edits / 3
        && s["fast_edits"] == edits - edits / 3
        && max <= 50_000;
    println!(
        "{}",
        json!({
            "tracks":count,"edits":edits,"swaps":s["edit_swaps"],"fast":s["fast_edits"],"rate":s["rate"],
            "frames":s["frames"],"period":[s["min_buffer"],s["max_buffer"]],"priority":s["priority"],
            "estimated_max_us":estimated.last(),"estimated_median_us":estimated.get(estimated.len()/2),
            "max_us":max,"median_us":callback[edits/2],"driver_latency_ms":s["device_ms"],
            "render_load_median_pct":load.get(load.len()/2),"peak_render_us":s["peak_us"],"late_render":s["render_overruns"],
            "dropouts":s["dropouts"],"queue_reset":s["generation"]!=init["generation"],"longest_silence_frames":s["max_silence"],
            "startup_missing_frames":init["gap_frames"],"missing_frames":s["gap_frames"],"dsp_allocations":s["dsp_allocations"],"callback_allocations":s["allocations"],"callback_ok":ok,"estimated_within_50ms":estimated.last().map(|us|*us<=50_000)
        })
    );
    ok
}

fn main() {
    if !cfg!(feature = "rt-audit") {
        panic!("Use --features rt-audit");
    }
    if std::env::args().nth(1).as_deref() == Some("--fixture") {
        let root = std::env::args()
            .nth(2)
            .expect("Fresh eight-track fixture directory");
        alujo_studio::store::Store::create(Path::new(&root), setup(8))
            .unwrap()
            .checkpoint()
            .unwrap();
        return;
    }
    let edits = std::env::args()
        .nth(1)
        .map_or(12, |x| x.parse::<usize>().unwrap())
        .max(3);
    let mut ok = true;
    for count in [8, 50] {
        ok &= run(count, edits);
    }
    assert!(
        ok,
        "edit playback conditions missed; inspect the per-track reports"
    );
}
