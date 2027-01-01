//! P5-08 reference exercises. Expectations are hand-authored in different
//! representations from the library (step chains and named C-root tones).
use alujo_analysis::theory::*;
use std::collections::BTreeSet;

// Steps from the tonic through the octave, in semitones.
const STEPS: &[(&str, &str)] = &[
    ("Ionian", "2212221"),
    ("aeolian", "2122122"),
    ("Dorian", "2122212"),
    ("Phrygian", "1222122"),
    ("Lydian", "2221221"),
    ("Mixolydian", "2212212"),
    ("Locrian", "1221222"),
    ("harmonic_minor", "2122131"),
    ("jazz minor", "2122221"),
    ("major pentatonic", "22323"),
    ("minor-pentatonic", "32232"),
    ("minor blues", "321132"),
    ("major blues", "211323"),
    ("whole tone", "222222"),
    ("whole half diminished", "21212121"),
    ("half whole diminished", "12121212"),
    ("phrygian dominant", "1312122"),
    ("lydian dominant", "2221212"),
    ("altered", "1212222"),
    ("chromatic", "111111111111"),
];
// Enharmonic spellings here test sounding pitches only, including compound
// extensions above C5. These are individual untimed chords.
const SPELLINGS: &[(&str, &str)] = &[
    ("M", "C E G"),
    ("m", "C Eb G"),
    ("7", "C E G Bb"),
    ("M7", "C E G B"),
    ("m7", "C Eb G Bb"),
    ("sus2", "C D G"),
    ("sus4", "C F G"),
    ("dim", "C Eb Gb"),
    ("aug", "C E Ab"),
    ("5", "C G"),
    ("dim7", "C Eb Gb A"),
    ("m7b5", "C Eb Gb Bb"),
    ("mMaj7", "C Eb G B"),
    ("augMaj7", "C E Ab B"),
    ("6", "C E G A"),
    ("m6", "C Eb G A"),
    ("add9", "C E G D5"),
    ("madd9", "C Eb G D5"),
    ("9", "C E G Bb D5"),
    ("maj9", "C E G B D5"),
    ("m9", "C Eb G Bb D5"),
    ("7sus4", "C F G Bb"),
    ("7b9", "C E G Bb Db5"),
    ("7#9", "C E G Bb Eb5"),
    ("7b5", "C E Gb Bb"),
    ("7#5", "C E Ab Bb"),
    ("6/9", "C E G A D5"),
    ("m11", "C Eb G Bb D5 F5"),
    ("11", "C E G Bb D5 F5"),
    ("13", "C E G Bb D5 F5 A5"),
];
fn semitones(label: &str) -> u8 {
    let name = label.trim_end_matches('5');
    let names = [
        "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
    ];
    let index = names.iter().position(|&n| n == name).unwrap() as u8;
    index + if name == label { 0 } else { 12 }
}

#[test]
fn scale_steps_in_twelve_keys_240_examples() {
    let mut cases = BTreeSet::new();
    for &(alias, chain) in STEPS {
        let (name, steps) = scale(alias).unwrap();
        for tonic in 0..12 {
            let mut pitch = 60 + tonic;
            let mut expected = vec![];
            for (i, distance) in chain.bytes().enumerate() {
                expected.push(pitch % 12);
                assert_eq!(degree(60 + tonic, steps, i as i32), Some(pitch));
                pitch += distance - b'0';
            }
            assert_eq!(pitch, 72 + tonic);
            assert_eq!(
                degree(60 + tonic, steps, -1),
                Some(60 + tonic - (chain.as_bytes()[chain.len() - 1] - b'0'))
            );
            assert_eq!(pitch_classes(tonic, steps), expected, "{alias} {tonic}");
            for key in 0..128 {
                assert_eq!(
                    snap(key, mask(tonic, steps)) == key,
                    expected.contains(&(key % 12))
                );
            }
            assert!(cases.insert((name, tonic)));
        }
    }
    assert_eq!(cases.len(), 240);
    assert_eq!(cases.len(), SCALES.len() * 12);
}
#[test]
fn spelled_chords_in_twelve_keys_360_examples() {
    let mut cases = BTreeSet::new();
    for &(symbol, spelling) in SPELLINGS {
        let (name, tones) = chord(symbol).unwrap();
        for root in 0..12 {
            let expected: Vec<_> = spelling
                .split_whitespace()
                .map(|s| 48 + root + semitones(s))
                .collect();
            let actual: Vec<_> = tones.iter().map(|&i| 48 + root + i).collect();
            assert_eq!(actual, expected, "{symbol} {root}");
            for (i, &bass) in expected.iter().enumerate() {
                let mut inverted = expected.clone();
                inverted.push(bass - 24);
                inverted.reverse();
                assert!(
                    identify(&inverted).contains(&Identification {
                        root,
                        quality: name,
                        bass: bass % 12,
                        inversion: i
                    }),
                    "{symbol} {root} {i}"
                );
            }
            assert!(cases.insert((name, root)));
        }
    }
    assert_eq!(cases.len(), 360);
    assert_eq!(cases.len(), chords().len() * 12);
}
#[test]
fn all_major_triad_transitions_and_bass_constraints_432_examples() {
    // Independent exhaustive search through every strictly ascending triple.
    let range = Range { low: 48, high: 71 };
    for start in 0u8..12 {
        let previous = [48 + start, 52 + start, 55 + start];
        for root in 0u8..12 {
            let allowed = [root, (root + 4) % 12, (root + 7) % 12];
            for bass in [None, Some(root), Some(allowed[1])] {
                let mut solutions = vec![];
                for x in 48u8..=69 {
                    if bass.is_some_and(|b| x % 12 != b) {
                        continue;
                    }
                    for y in x + 1..=70 {
                        for z in y + 1..=71 {
                            let pcs = [x % 12, y % 12, z % 12];
                            if !allowed.iter().all(|k| pcs.contains(k)) {
                                continue;
                            }
                            let notes = [x, y, z];
                            let movement = notes
                                .iter()
                                .zip(previous)
                                .map(|(&a, b)| a.abs_diff(b))
                                .sum::<u8>();
                            let center = notes.iter().map(|&k| (2 * k).abs_diff(119)).sum::<u8>();
                            solutions.push((movement, z - x, center, notes));
                        }
                    }
                }
                let best = solutions.iter().min().unwrap().3;
                assert_eq!(
                    voice(mask(root, &[0, 4, 7]), bass, range, 3, &previous).unwrap(),
                    best
                );
            }
        }
    }
}

#[test]
fn role_boundaries_over_the_full_midi_domain() {
    for &(name, r) in RANGES {
        assert_eq!(instrument(name), Some(r));
        for pitch in 0..=127 {
            let folded = r.fold(pitch).unwrap();
            assert_eq!(pitch % 12, folded % 12);
            assert!(r.contains(folded));
            assert_eq!(pitch == folded, r.contains(pitch));
            assert!(
                (r.low..=r.high)
                    .filter(|k| k % 12 == pitch % 12)
                    .all(|n| n.abs_diff(pitch) >= folded.abs_diff(pitch))
            );
        }
    }
    assert_eq!(instrument("piano"), Some(Range { low: 21, high: 108 }));
    assert_eq!(instrument("bass guitar").unwrap().low, 28);
    assert_eq!(instrument("violin").unwrap().low, 55);
    assert_eq!(instrument("unknown"), None);
    assert_eq!(Range { low: 60, high: 61 }.fold(62), None);
}

#[test]
fn harmonization_ambiguity_and_invalid_inputs() {
    let major = scale("major").unwrap().1;
    for (index, expected) in [
        "major 7",
        "minor 7",
        "minor 7",
        "major 7",
        "dominant 7",
        "minor 7",
        "half diminished 7",
    ]
    .iter()
    .enumerate()
    {
        let stack = harmonize(60, major, index as i32, 4).unwrap();
        assert_eq!(identify(&stack)[0].quality, *expected);
    }
    assert_eq!(identify(&[64, 67, 72])[0].inversion, 1);
    assert_eq!(identify(&[60, 63, 66, 69]).len(), 4);
    assert_eq!(identify(&[60, 64, 67, 69]).len(), 2);
    assert!(identify(&[60, 61, 62]).is_empty());
    assert!(identify(&[128]).is_empty());
    assert!(estimate_keys(&[0; 12]).is_empty());
    assert_eq!(scale("custom"), None);
    assert_eq!(chord("custom"), None);
    assert_eq!(degree(0, major, -1), None);
    assert_eq!(degree(127, major, 1), None);
    assert_eq!(degree(60, &[], 0), None);
    assert_eq!(harmonize(60, major, i32::MAX, 4), None);
    let r = Range { low: 48, high: 72 };
    let c = mask(0, &[0, 4, 7]);
    assert_eq!(
        voice(c, Some(4), r, 3, &[52, 55, 60]).unwrap(),
        [52, 55, 60]
    );
    let doubled = voice(c, None, r, 4, &[]).unwrap();
    assert!(doubled.is_sorted());
    assert_eq!(mask(0, &doubled), c);
    let slash = voice(c, Some(2), r, 4, &[]).unwrap();
    assert_eq!(slash[0] % 12, 2);
    assert_eq!(voice(c, Some(2), r, 3, &[]), None);
    assert_eq!(voice(c, None, r, 3, &[67, 60, 64]), None);
    assert_eq!(voice(c, None, r, 9, &[]), None);
    assert_eq!(voice(c, None, r, 3, &[60, 62]), None);
    assert_eq!(voice(c, None, Range { low: 55, high: 56 }, 3, &[]), None);
}
