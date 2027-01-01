//! Concert-pitch, twelve-tone tools. C = 0, middle C = MIDI 60.
//! Project labels stay open-ended. Unknown labels must never imply major.
use alujo_model::model::{Chord, Key};

mod voicing;
pub use voicing::{RANGES, Range, instrument, voice};

pub type Formula = (&'static str, &'static [u8]);
pub const SCALES: &[Formula] = &[
    ("major", &[0, 2, 4, 5, 7, 9, 11]),
    ("minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("dorian", &[0, 2, 3, 5, 7, 9, 10]),
    ("phrygian", &[0, 1, 3, 5, 7, 8, 10]),
    ("lydian", &[0, 2, 4, 6, 7, 9, 11]),
    ("mixolydian", &[0, 2, 4, 5, 7, 9, 10]),
    ("locrian", &[0, 1, 3, 5, 6, 8, 10]),
    ("harmonic minor", &[0, 2, 3, 5, 7, 8, 11]),
    ("melodic minor", &[0, 2, 3, 5, 7, 9, 11]),
    ("major pentatonic", &[0, 2, 4, 7, 9]),
    ("minor pentatonic", &[0, 3, 5, 7, 10]),
    ("blues", &[0, 3, 5, 6, 7, 10]),
    ("major blues", &[0, 2, 3, 4, 7, 9]),
    ("whole tone", &[0, 2, 4, 6, 8, 10]),
    ("whole half diminished", &[0, 2, 3, 5, 6, 8, 9, 11]),
    ("half whole diminished", &[0, 1, 3, 4, 6, 7, 9, 10]),
    ("phrygian dominant", &[0, 1, 4, 5, 7, 8, 10]),
    ("lydian dominant", &[0, 2, 4, 6, 7, 9, 10]),
    ("altered", &[0, 1, 3, 4, 6, 8, 10]),
    ("chromatic", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
];

/// Semitone distances retain compound intervals for piano-roll insertion.
/// The first eleven entries preserve the original stamp indices.
pub const STAMPS: &[Formula] = &[
    ("single note", &[0]),
    ("major", &[0, 4, 7]),
    ("minor", &[0, 3, 7]),
    ("dominant 7", &[0, 4, 7, 10]),
    ("major 7", &[0, 4, 7, 11]),
    ("minor 7", &[0, 3, 7, 10]),
    ("sus2", &[0, 2, 7]),
    ("sus4", &[0, 5, 7]),
    ("diminished", &[0, 3, 6]),
    ("augmented", &[0, 4, 8]),
    ("power", &[0, 7]),
    ("diminished 7", &[0, 3, 6, 9]),
    ("half diminished 7", &[0, 3, 6, 10]),
    ("minor major 7", &[0, 3, 7, 11]),
    ("augmented major 7", &[0, 4, 8, 11]),
    ("major 6", &[0, 4, 7, 9]),
    ("minor 6", &[0, 3, 7, 9]),
    ("add9", &[0, 4, 7, 14]),
    ("minor add9", &[0, 3, 7, 14]),
    ("dominant 9", &[0, 4, 7, 10, 14]),
    ("major 9", &[0, 4, 7, 11, 14]),
    ("minor 9", &[0, 3, 7, 10, 14]),
    ("7sus4", &[0, 5, 7, 10]),
    ("7b9", &[0, 4, 7, 10, 13]),
    ("7#9", &[0, 4, 7, 10, 15]),
    ("7b5", &[0, 4, 6, 10]),
    ("7#5", &[0, 4, 8, 10]),
    ("6/9", &[0, 4, 7, 9, 14]),
    ("minor 11", &[0, 3, 7, 10, 14, 17]),
    ("dominant 11", &[0, 4, 7, 10, 14, 17]),
    ("dominant 13", &[0, 4, 7, 10, 14, 17, 21]),
];
pub fn chords() -> &'static [Formula] {
    &STAMPS[1..]
}

fn normalized(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn find(all: &[Formula], name: &str) -> Option<Formula> {
    all.iter()
        .copied()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .or_else(|| {
            let target = normalized(name);
            all.iter().copied().find(|(n, _)| normalized(n) == target)
        })
}
pub fn scale(name: &str) -> Option<Formula> {
    let name = match normalized(name).as_str() {
        "ionian" => "major",
        "aeolian" | "naturalminor" => "minor",
        "jazzminor" => "melodic minor",
        "minorblues" => "blues",
        "pentatonic" => "major pentatonic",
        _ => name,
    };
    find(SCALES, name)
}
pub fn chord(name: &str) -> Option<Formula> {
    let name = match name.trim() {
        "-" => "minor",
        "-7" => "minor 7",
        "-9" => "minor 9",
        "mM7" => "minor major 7",
        "M" => "major",
        "M7" | "Δ7" => "major 7",
        "M6" => "major 6",
        "M9" => "major 9",
        other => match normalized(other).as_str() {
            "maj" => "major",
            "m" | "min" => "minor",
            "5" => "power",
            "7" | "dom7" => "dominant 7",
            "maj7" => "major 7",
            "m7" | "min7" => "minor 7",
            "sus" => "sus4",
            "dim" | "°" => "diminished",
            "aug" | "+" => "augmented",
            "dim7" | "°7" => "diminished 7",
            "ø" | "ø7" | "m7b5" | "halfdiminished" => "half diminished 7",
            "mmaj7" | "minmaj7" => "minor major 7",
            "augmaj7" => "augmented major 7",
            "6" | "maj6" => "major 6",
            "m6" | "min6" => "minor 6",
            "madd9" => "minor add9",
            "9" | "dom9" => "dominant 9",
            "maj9" => "major 9",
            "m9" | "min9" => "minor 9",
            "m11" | "min11" => "minor 11",
            "11" => "dominant 11",
            "13" => "dominant 13",
            _ => other,
        },
    };
    find(chords(), name)
}

pub fn pitch_classes(root: u8, intervals: &[u8]) -> Vec<u8> {
    intervals
        .iter()
        .map(|&v| (root % 12 + v % 12) % 12)
        .collect()
}
pub fn mask(root: u8, intervals: &[u8]) -> u16 {
    intervals
        .iter()
        .fold(0, |bits, &i| bits | 1 << ((root % 12 + i % 12) % 12))
}
pub fn key_mask(key: &Key) -> Option<u16> {
    Some(mask(key.tonic, scale(&key.scale)?.1))
}
pub fn chord_mask(event: &Chord) -> Option<u16> {
    let tones = mask(event.root, chord(&event.quality)?.1) | mask(event.root, &event.extensions);
    Some(tones | event.bass.map_or(0, |b| 1 << (b % 12)))
}
/// Move a concert-pitch mask into a transposed clip's local coordinates.
pub fn local_mask(bits: u16, transpose: i32) -> u16 {
    let shift = transpose.rem_euclid(12);
    ((bits >> shift) | (bits << (12 - shift))) & 0xfff
}
pub fn snap(key: u8, bits: u16) -> u8 {
    for d in 0..12 {
        for k in [key.checked_sub(d), key.checked_add(d)]
            .into_iter()
            .flatten()
        {
            if k <= 127 && bits & (1 << (k % 12)) != 0 {
                return k;
            }
        }
    }
    key
}
/// Zero-based degree, allowing octaves below the root.
pub fn degree(root: u8, scale: &[u8], index: i32) -> Option<u8> {
    let n = i64::try_from(scale.len()).ok().filter(|&n| n > 0)?;
    let i = i64::from(index);
    let pitch = i64::from(root) + 12 * i.div_euclid(n) + i64::from(scale[i.rem_euclid(n) as usize]);
    u8::try_from(pitch).ok().filter(|&v| v <= 127)
}
/// Stack diatonic thirds, preserving octave placement.
pub fn harmonize(root: u8, scale: &[u8], index: i32, voices: u8) -> Option<Vec<u8>> {
    if !(2..=7).contains(&voices) {
        return None;
    }
    (0..voices)
        .map(|i| degree(root, scale, index.checked_add(2 * i32::from(i))?))
        .collect()
}

/// Exact matches, preferring a root in the bass. Keep alternative readings.
#[derive(Debug, PartialEq, Eq)]
pub struct Identification {
    pub root: u8,
    pub quality: &'static str,
    pub bass: u8,
    pub inversion: usize,
}
pub fn identify(notes: &[u8]) -> Vec<Identification> {
    let Some(&low) = notes.iter().min() else {
        return vec![];
    };
    if notes.iter().any(|&n| n > 127) {
        return vec![];
    }
    let bass = low % 12;
    let set = mask(0, notes);
    let mut matches = vec![];
    for offset in 0..12 {
        let root = (bass + offset) % 12;
        if set & (1 << root) == 0 {
            continue;
        }
        for &(quality, steps) in chords() {
            if mask(root, steps) == set {
                let inversion = steps.iter().position(|&s| (root + s) % 12 == bass).unwrap();
                matches.push(Identification {
                    root,
                    quality,
                    bass,
                    inversion,
                });
            }
        }
    }
    matches
}

/// Rank major and natural minor candidates by weighted scale and triad
/// coverage. Integer arithmetic and stable tie-breaking keep results portable.
pub fn estimate_keys(weights: &[u64; 12]) -> Vec<(u8, &'static str, u128)> {
    if weights.iter().filter(|&&x| x != 0).count() < 3 {
        return vec![];
    }
    let mut scores = vec![];
    for &(quality, steps) in &SCALES[..2] {
        for root in 0..12 {
            let score = steps
                .iter()
                .zip([8u128, 4, 6, 4, 7, 4, 4])
                .map(|(&v, w)| w * u128::from(weights[((root + v) % 12) as usize]))
                .sum();
            scores.push((root, quality, score))
        }
    }
    scores.sort_by_key(|&(_, _, score)| std::cmp::Reverse(score));
    scores
}
