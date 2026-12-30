//! Shared static/automated playback and throughput fixture.
use alujo_studio::model::*;
use alujo_time::PPQ;
pub const RATE: u32 = 48000;
pub const SECONDS: usize = 8;

pub fn fixture(auto: bool) -> Project {
    let length = 2 * PPQ * SECONDS as i64;
    let mut p = Project {
        sample_rate: RATE,
        length,
        ..Default::default()
    };
    for i in 0..50 {
        let tid = format!("trk_{i:02}");
        let content = format!("cnt_{i:02}");
        let voice = format!("dev_voice_{i:02}");
        let eq = format!("dev_eq_{i:02}");
        let compressor = format!("dev_comp_{i:02}");
        p.tracks.insert(
            tid.clone(),
            Track {
                chain: vec![voice.clone(), eq.clone(), compressor.clone()],
                gain_db: -24.,
                pan: f64::from(i) / 25. - 1.,
                ..Default::default()
            },
        );
        p.clips.insert(
            format!("clp_{i}"),
            Clip {
                track: tid,
                content: content.clone(),
                length,
                ..Default::default()
            },
        );
        p.contents.insert(
            content,
            Content {
                notes: Map::from([(
                    format!("not_{i}"),
                    Note {
                        key: 36 + i,
                        velocity: 0.8,
                        length,
                        ..Default::default()
                    },
                )]),
                ..Default::default()
            },
        );
        p.devices.insert(
            voice,
            Device {
                preset: Some("keys".into()),
                ..Default::default()
            },
        );
        p.devices.insert(
            eq.clone(),
            Device {
                kind: "eq".into(),
                params: Map::from([("band5_db".into(), 3.)]),
                ..Default::default()
            },
        );
        p.devices.insert(
            compressor,
            Device {
                kind: "compressor".into(),
                params: Map::from([("threshold_db".into(), -24.)]),
                ..Default::default()
            },
        );
        if auto {
            p.lanes.insert(
                format!("lan_{i}"),
                Lane {
                    target: eq,
                    param: "band5_db".into(),
                    points: vec![
                        Point { at: 0, value: 3. },
                        Point {
                            at: length / 2,
                            value: -3.,
                        },
                        Point {
                            at: length,
                            value: 3.,
                        },
                    ],
                },
            );
        }
    }
    p
}
