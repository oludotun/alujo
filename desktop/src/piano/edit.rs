//! Musical coordinates are content ticks. A linked clip may present only a
//! slice of its content or many repetitions of one pattern.
use super::*;
pub(super) fn bounds(c: &Clip) -> (i64, i64) {
    c.loop_ticks
        .map_or((c.offset, c.offset + c.length), |len| (0, len))
}
pub(super) fn origin(c: &Clip) -> i64 {
    c.at - c.loop_ticks.map_or(c.offset, |len| c.offset % len)
}
pub(super) fn position(c: &Clip, tick: i64) -> i64 {
    let offset = tick - origin(c);
    c.loop_ticks.map_or(offset, |len| offset.rem_euclid(len))
}
pub(super) fn add(id: &str, notes: &[Note]) -> Value {
    json!({"op":"notes.add","id":id,"at":0,"notes":notes})
}
pub(super) fn update(id: &str, key: &str, n: &Note) -> Value {
    json!({"op":"notes.update","id":id,"note":key,"value":n})
}
pub(super) fn remove(id: &str, key: &str) -> Value {
    json!({"op":"notes.delete","id":id,"note":key})
}
pub(super) fn set_point(points: &mut Vec<Point>, at: i64, value: f64) {
    let p = Point { at, value };
    match points.binary_search_by_key(&at, |p| p.at) {
        Ok(i) => points[i] = p,
        Err(i) => points.insert(i, p),
    }
}
pub(super) fn point_value(points: &[Point], at: i64) -> f64 {
    let i = points.partition_point(|p| p.at <= at);
    let a = &points[i.saturating_sub(1)];
    if i == 0 || i == points.len() {
        return a.value;
    }
    let b = &points[i];
    a.value + (b.value - a.value) * (at - a.at) as f64 / (b.at - a.at) as f64
}
pub(super) fn slice(c: &Clip, id: &str, n: &Note, at: i64) -> Vec<Value> {
    let split = at - n.at;
    if split <= 0 || split >= n.length {
        return vec![];
    }
    let mut a = n.clone();
    let mut b = n.clone();
    a.length = split;
    b.length -= split;
    b.at = at;
    for (name, curve) in n
        .expr
        .iter()
        .filter(|(k, v)| matches!(k.as_str(), "pitch" | "timbre" | "pressure") && !v.is_empty())
    {
        let end = point_value(curve, split);
        let aa = a.expr.get_mut(name).unwrap();
        let bb = b.expr.get_mut(name).unwrap();
        aa.retain(|v| v.at < split);
        bb.retain(|v| v.at >= split);
        for point in bb.iter_mut() {
            point.at -= split
        }
        if !aa.is_empty() {
            set_point(aa, split, end);
            set_point(bb, 0, end);
        }
    }
    vec![update(&c.content, id, &a), add(&c.content, &[b])]
}
pub(super) fn glue(c: &Clip, data: &Content, id: &str, n: &Note) -> Vec<Value> {
    let Some((other, b)) = data
        .notes
        .iter()
        .filter(|(_, v)| v.key == n.key && v.at > n.at)
        .min_by_key(|(_, v)| v.at)
    else {
        return vec![];
    };
    let mut joined = n.clone();
    let distance = b.at - n.at;
    joined.length = n.length.max(distance + b.length);
    joined.release_velocity = b.release_velocity;
    for (name, curve) in b
        .expr
        .iter()
        .filter(|(k, _)| matches!(k.as_str(), "pitch" | "timbre" | "pressure"))
    {
        let lane = joined.expr.entry(name.clone()).or_default();
        lane.retain(|s| s.at < distance);
        lane.extend(curve.iter().map(|v| Point {
            at: v.at + distance,
            value: v.value,
        }));
    }
    vec![update(&c.content, id, &joined), remove(&c.content, other)]
}

pub(super) const STAMPS: [(&str, &[u8]); 11] = [
    ("Single note", &[0]),
    ("Major", &[0, 4, 7]),
    ("Minor", &[0, 3, 7]),
    ("Dominant 7", &[0, 4, 7, 10]),
    ("Major 7", &[0, 4, 7, 11]),
    ("Minor 7", &[0, 3, 7, 10]),
    ("Sus2", &[0, 2, 7]),
    ("Sus4", &[0, 5, 7]),
    ("Diminished", &[0, 3, 6]),
    ("Augmented", &[0, 4, 8]),
    ("Power", &[0, 7]),
];
#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Lock {
    #[default]
    Off,
    Highlight,
    Snap,
}
pub(super) fn palette(p: &Project, c: &Clip, time: i64, chords: bool) -> u16 {
    let at = origin(c) + time;
    let mut mask = 0_u16;
    let mut allow = |root: u8, interval: u8| {
        mask |= 1 << ((i32::from(root) + i32::from(interval) - c.transpose).rem_euclid(12));
    };
    if chords
        && let Some(event) = p
            .chords
            .iter()
            .rev()
            .find(|ch| ch.at <= at && ch.at + ch.length > at)
    {
        let chord = match event.quality.as_str() {
            "m" | "min" | "minor" => 2,
            "7" | "dominant7" => 3,
            "maj7" | "major7" => 4,
            "min7" | "m7" | "minor7" => 5,
            "sus2" => 6,
            "sus4" => 7,
            "dim" | "diminished" => 8,
            "aug" | "augmented" => 9,
            _ => 1,
        };
        for &v in STAMPS[chord].1.iter().chain(&event.extensions) {
            allow(event.root, v)
        }
        if let Some(bass) = event.bass {
            allow(bass, 0)
        }
    } else if let Some(key) = p.keys.iter().rev().find(|k| k.at <= at) {
        let steps: &[u8] = match key.scale.as_str() {
            "minor" | "natural minor" | "aeolian" => &[0, 2, 3, 5, 7, 8, 10],
            "dorian" => &[0, 2, 3, 5, 7, 9, 10],
            "phrygian" => &[0, 1, 3, 5, 7, 8, 10],
            "lydian" => &[0, 2, 4, 6, 7, 9, 11],
            "mixolydian" => &[0, 2, 4, 5, 7, 9, 10],
            "locrian" => &[0, 1, 3, 5, 6, 8, 10],
            "harmonic minor" => &[0, 2, 3, 5, 7, 8, 11],
            "melodic minor" => &[0, 2, 3, 5, 7, 9, 11],
            "major pentatonic" => &[0, 2, 4, 7, 9],
            "minor pentatonic" => &[0, 3, 5, 7, 10],
            "chromatic" => return 0xfff,
            _ => &[0, 2, 4, 5, 7, 9, 11],
        };
        for &v in steps {
            allow(key.tonic, v)
        }
    } else {
        return 0xfff;
    }
    mask
}
pub(super) fn snap(key: u8, mask: u16) -> u8 {
    for d in 0..12 {
        for k in [key.checked_sub(d), key.checked_add(d)]
            .into_iter()
            .flatten()
        {
            if k <= 127 && mask & (1 << (k % 12)) != 0 {
                return k;
            }
        }
    }
    key
}

#[derive(Clone, Copy)]
pub(super) struct Rhythm {
    pub strength: i64,
    pub range: i64,
    pub ends: bool,
    pub swing: i64,
    pub groove: usize,
    pub jitter: i64,
    pub seed: u32,
}
impl Default for Rhythm {
    fn default() -> Self {
        Self {
            strength: 100,
            range: 100,
            ends: false,
            swing: 0,
            groove: 0,
            jitter: 0,
            seed: 0,
        }
    }
}
pub(super) const GROOVES: [(&str, [i64; 4]); 4] = [
    ("Straight", [0, 0, 0, 0]),
    ("Shuffle", [0, 33, 0, 33]),
    ("Laid back", [0, 7, 13, 7]),
    ("Push", [0, -8, 0, -4]),
];

impl Rhythm {
    fn quantise(self, t: i64, grid: i64) -> i64 {
        let shift = ((t + grid / 2) / grid) * grid - t;
        if shift.abs() * 200 <= self.range * grid {
            t + shift * self.strength / 100
        } else {
            t
        }
    }
    pub fn transform(self, grid: i64, seed: u64, id: &str, n: &Note, start: i64, end: i64) -> Note {
        let mut out = n.clone();
        out.at = self.quantise(n.at, grid).clamp(start, end - 1);
        if self.ends {
            out.length = (self.quantise(n.at + n.length, grid).min(end) - out.at).max(1);
        }
        let slot = (out.at + grid / 2) / grid;
        let offset = GROOVES[self.groove].1[slot as usize % 4] + (slot % 2) * self.swing;
        let timing = (grid * offset / 100).clamp(start - out.at, end - 1 - out.at);
        // Use a stable note ID rather than iteration order. Adding a note
        // elsewhere must not reroll the notes that were already there.
        let hash = id.bytes().fold(self.seed, |acc, b| {
            acc.wrapping_mul(31).wrapping_add(b as u32)
        });
        let random = alujo_dsp::random::philox(hash, seed as u32, seed >> 32, 0)[0];
        let jitter = (i64::from(random) * 2 - i64::from(u32::MAX)) * (grid * self.jitter / 100)
            / i64::from(u32::MAX);
        for (name, ticks) in [
            ("timing", timing),
            (
                "humanise",
                jitter.clamp(start - out.at - timing, end - 1 - out.at - timing),
            ),
        ] {
            if ticks == 0 {
                out.expr.remove(name);
            } else {
                out.expr.insert(
                    name.into(),
                    vec![Point {
                        at: 0,
                        value: ticks as f64,
                    }],
                );
            }
        }

        // Preserve the secondary seed even when this note drew zero offset.
        if self.jitter > 0 {
            out.expr.insert(
                "humanise_seed".into(),
                vec![Point {
                    at: 0,
                    value: self.seed as f64,
                }],
            );
        } else {
            out.expr.remove("humanise_seed");
        }
        out
    }

    #[cfg(test)]
    pub fn apply(self, p: &Project, c: &Clip, data: &Content, grid: i64) -> Vec<Value> {
        self.apply_selected(p, c, data, grid, &Default::default())
    }
    pub fn apply_selected(
        self,
        p: &Project,
        c: &Clip,
        data: &Content,
        grid: i64,
        selected: &std::collections::BTreeSet<String>,
    ) -> Vec<Value> {
        let (start, end) = bounds(c);
        let mut notes = data.notes.clone();
        let mut changed = vec![];
        for (id, n) in notes.iter_mut().filter(|(key, n)| {
            n.at >= start && n.at < end && (selected.is_empty() || selected.contains(*key))
        }) {
            let after = self.transform(grid, p.seed, id, n, start, end);
            if *n != after {
                *n = after;
                if changed.len() < 17 {
                    changed.push(update(&c.content, id, n))
                }
            }
        }
        // Avoid serialising the complete content once per changed note.
        if changed.len() > 16 {
            vec![json!({"op":"content.update","id":c.content,"value":{"notes":notes}})]
        } else {
            changed
        }
    }
}
