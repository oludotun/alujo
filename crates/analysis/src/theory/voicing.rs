//! Conservative sounding-pitch presets. They are recommendations for arranging,
//! not physical limits or written transpositions. See the Phase 5 theory guide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub low: u8,
    pub high: u8,
}
impl Range {
    pub fn contains(self, pitch: u8) -> bool {
        pitch <= 127 && (self.low..=self.high).contains(&pitch)
    }
    /// Nearest in-range octave, preserving pitch class.
    pub fn fold(self, pitch: u8) -> Option<u8> {
        if pitch > 127 || self.high > 127 {
            return None;
        }
        (self.low..=self.high)
            .filter(|n| n % 12 == pitch % 12)
            .min_by_key(|n| n.abs_diff(pitch))
    }
}
pub const RANGES: &[(&str, Range)] = &[
    ("piano", Range { low: 21, high: 108 }),
    ("keys", Range { low: 36, high: 96 }),
    ("guitar", Range { low: 40, high: 84 }),
    ("bass", Range { low: 28, high: 67 }),
    ("violin", Range { low: 55, high: 96 }),
    ("viola", Range { low: 48, high: 84 }),
    ("cello", Range { low: 36, high: 76 }),
    ("double bass", Range { low: 28, high: 64 }),
    ("flute", Range { low: 60, high: 96 }),
    ("piccolo", Range { low: 74, high: 102 }),
    ("oboe", Range { low: 58, high: 88 }),
    ("clarinet", Range { low: 50, high: 89 }),
    ("bassoon", Range { low: 34, high: 72 }),
    ("trumpet", Range { low: 55, high: 82 }),
    ("trombone", Range { low: 40, high: 72 }),
    ("horn", Range { low: 34, high: 77 }),
    ("tuba", Range { low: 28, high: 58 }),
    ("alto sax", Range { low: 49, high: 80 }),
    ("tenor sax", Range { low: 44, high: 75 }),
    ("harp", Range { low: 24, high: 103 }),
    ("soprano", Range { low: 60, high: 81 }),
    ("alto", Range { low: 53, high: 74 }),
    ("tenor", Range { low: 48, high: 69 }),
    ("baritone", Range { low: 43, high: 64 }),
    ("bass voice", Range { low: 40, high: 60 }),
];
pub fn instrument(name: &str) -> Option<Range> {
    let s = super::normalized(name);
    let label = match s.as_str() {
        "electricbass" | "bassguitar" => "bass",
        "acousticguitar" | "electricguitar" => "guitar",
        "frenchhorn" => "horn",
        "contrabass" => "doublebass",
        "altosaxophone" => "altosax",
        "tenorsaxophone" => "tenorsax",
        _ => &s,
    };
    RANGES
        .iter()
        .find(|(n, _)| super::normalized(n) == label)
        .map(|(_, v)| *v)
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Choice {
    movement: u16,
    span: i16,
    center: u16,
    pitches: [u8; 8],
}
/// Minimum total semitone motion in ordered voices. Break ties by smallest
/// span, proximity to register center and then lexicographic pitch order.
/// All required pitch classes must sound. A specified bass is also required.
/// An empty previous voicing requests a compact first chord.
pub fn voice(
    tones: u16,
    bass: Option<u8>,
    range: Range,
    voices: usize,
    previous: &[u8],
) -> Option<Vec<u8>> {
    if tones == 0
        || tones > 0xfff
        || range.high > 127
        || range.low > range.high
        || !(1..=8).contains(&voices)
        || bass.is_some_and(|b| b >= 12)
        || (!previous.is_empty()
            && (previous.len() != voices || !previous.is_sorted() || previous[voices - 1] > 127))
    {
        return None;
    }
    let required = tones | bass.map_or(0, |b| 1 << b);
    let width = required.count_ones() as usize;
    if width > voices {
        return None;
    }
    // Each state represents all ways of picking k ordered pitches with a
    // given set of covered tones from the pitches already visited. Descending
    // k prevents reusing the same MIDI note. No exponential pitch search.
    let states = 1 << width;
    let mut best = vec![vec![None; states]; voices + 1];
    best[0][0] = Some(Choice::default());
    for pitch in range.low..=range.high {
        let bit = 1u16 << (pitch % 12);
        if required & bit == 0 {
            continue;
        }
        let tone = 1usize << (required & (bit - 1)).count_ones();
        for k in (0..voices).rev() {
            if k == 0 && bass.is_some_and(|b| b != pitch % 12) {
                continue;
            }
            for set in 0..states {
                let Some(mut next) = best[k][set] else {
                    continue;
                };
                next.pitches[k] = pitch;
                if let Some(&prior) = previous.get(k) {
                    next.movement += u16::from(prior.abs_diff(pitch))
                }
                if k == 0 {
                    next.span -= i16::from(pitch)
                }
                if k + 1 == voices {
                    next.span += i16::from(pitch)
                }
                next.center +=
                    (2 * u16::from(pitch)).abs_diff(u16::from(range.low) + u16::from(range.high));
                let slot = &mut best[k + 1][set | tone];
                if slot.is_none_or(|current| next < current) {
                    *slot = Some(next)
                }
            }
        }
    }
    Some(best[voices][states - 1]?.pitches[..voices].to_vec())
}
