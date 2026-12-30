//! Original synthetic stress fixture. Tick positions precede humanisation.
use alujo_dsp::{math::wide::exp2, random::philox};
use alujo_time::{Curve::*, MicroBpm, PPQ, TempoMap, TempoPoint, Tick};

#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub at: usize,
    pub speed: f64,
    pub velocity: f64,
    pub release: usize,
}

pub const LEADS: usize = 8;
pub const BASS: usize = 8;
pub const DRUMS: usize = 9;
// Three round-robin players per one-shot allow overlapping tails.
pub const SOURCES: usize = DRUMS + 6 * 3;

pub fn score(rate: u32) -> [Vec<Event>; SOURCES] {
    let point = |beat, bpm: i64, curve| TempoPoint {
        at: Tick(beat * PPQ),
        bpm: MicroBpm(bpm * 1_000_000),
        curve,
    };
    let map = TempoMap::new(
        rate,
        &[
            point(0, 96, Step),
            point(16, 96, Linear),
            point(48, 140, Step),
        ],
    )
    .unwrap();
    let mut parts: [Vec<Event>; SOURCES] = std::array::from_fn(|_| Vec::new());
    let mut round = [0; 6];
    let mut event_id = 0;
    let mut alloc = [(0, 0); LEADS];
    for step in 0..640 {
        let tick = step * PPQ / 4;
        let start = map.frame_at(Tick(tick)).0 as usize;
        if start >= 58 * rate as usize {
            break;
        }
        let mut note = |id: usize, pitch: f64, length: i64, level: f64| {
            let draw = philox(0xa170, id as u32, event_id, 0);
            event_id += 1;
            let jitter = draw[0] as i32 as f64 / 2147483648.0;
            let at = start.saturating_add_signed((jitter * 0.003 * rate as f64) as isize);
            let release = map.frame_at(Tick(tick + length * PPQ / 4)).0 as usize;
            let speed = exp2(pitch / 12.);
            let velocity = level * (0.82 + 0.18 * draw[1] as f64 / u32::MAX as f64);
            parts[id].push(Event {
                at,
                speed,
                velocity,
                release,
            });
            (release, at)
        };
        let root = [0., -5., 3., -2., 5., -4., -2.][(step / 16 % 7) as usize];
        if step % 3 != 1 {
            for interval in [0., 7.] {
                // Prefer fully released voices, then the oldest active voice and stable ID.
                let id = (0..LEADS)
                    .min_by_key(|&i| {
                        let (end, at) = alloc[i];
                        (end > start, if end <= start { end } else { at }, i)
                    })
                    .unwrap();
                let offset = [0., 3., 10., 7., 5., 14., 12., 7., 3.][(step % 9) as usize];
                alloc[id] = note(id, root + offset + interval, 9, 0.065);
            }
        }
        if matches!(step % 16, 0 | 3 | 6 | 10 | 12 | 15) {
            note(BASS, root + if step % 3 == 0 { 7. } else { 0. }, 3, 0.22);
        }
        for (drum, mask) in [0x4949, 0x1010, 0xaaaa, 0x0404, 0x8100, 0x2040]
            .into_iter()
            .enumerate()
        {
            if mask & (1 << (step % 16)) != 0 {
                let id = DRUMS + drum * 3 + round[drum] % 3;
                round[drum] += 1;
                note(
                    id,
                    ((step / 5) % 5) as f64 - 2.,
                    1,
                    if drum == 0 { 0.46 } else { 0.19 },
                );
            }
        }
    }
    parts
}
