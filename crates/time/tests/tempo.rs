use alujo_time::{Curve::*, *};

fn point(beat: i64, bpm: i64, curve: Curve) -> TempoPoint {
    TempoPoint {
        at: Tick(beat * PPQ),
        bpm: MicroBpm(bpm * 1_000_000),
        curve,
    }
}

#[test]
fn invalid_maps_are_rejected() {
    let start = point(0, 120, Step);
    for points in [
        vec![],
        vec![point(1, 120, Step)],
        vec![point(0, 0, Step)],
        vec![start, start],
        vec![start, point(2, 80, Linear), point(1, 100, Step)],
    ] {
        assert!(TempoMap::new(48000, &points).is_err());
    }
    assert!(TempoMap::new(0, &[start]).is_err());
}

#[test]
fn constant_segments_steps_and_half_up() {
    let map = TempoMap::new(48000, &[point(0, 120, Step), point(2, 60, Step)]).unwrap();
    assert_eq!(map.frame_at(Tick(PPQ * 3)), Frame(96000));
    assert_eq!(map.frame_at(Tick(8)), Frame(13)); // 12.5
    assert_eq!(map.frame_at(Tick(-8)), Frame(-12));
    assert_eq!(map.tick_at(Frame(-24000)), Tick(-PPQ));
}

#[test]
fn ten_hours_including_up_and_down_ramps() {
    let points = [
        point(0, 96, Step),
        point(16, 96, Linear),
        point(48, 140, Linear),
        point(80, 120, Step),
        point(200, 100, Step),
    ];
    for rate in [44100, 48000, 96000] {
        let map = TempoMap::new(rate, &points).unwrap();
        for tick in (0..=80 * PPQ)
            .step_by(53)
            .chain(
                (0..=10 * 3600 * rate as i64)
                    .step_by(7919)
                    .map(|frame| map.tick_at(Frame(frame)).0),
            )
            .chain(points.iter().flat_map(|p| [p.at.0 - 1, p.at.0, p.at.0 + 1]))
        {
            assert!(
                map.tick_at(map.frame_at(Tick(tick))).0.abs_diff(tick) <= 1,
                "{tick}"
            );
        }
    }
}

#[test]
fn independent_integral_and_shallow_ramp() {
    let map = TempoMap::new(48000, &[point(0, 60, Linear), point(1, 120, Step)]).unwrap();
    assert_eq!(map.frame_at(Tick(PPQ)), Frame(33271)); // 48000 * ln(2)
    assert_eq!(map.frame_at(Tick(PPQ * 2)), Frame(57271));
    let end = TempoPoint {
        bpm: MicroBpm(60_000_001),
        ..point(10000, 60, Step)
    };
    let map = TempoMap::new(48000, &[point(0, 60, Linear), end]).unwrap();
    assert_eq!(map.frame_at(end.at), Frame(480_000_000));
    assert_eq!(map.tick_at(Frame(480_000_000)), end.at);
}
