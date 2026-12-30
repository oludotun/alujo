//! Compact note text for the operations and query interfaces.
use crate::{Error, Result, model::Note};
use alujo_time::PPQ;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn pitch(token: &str) -> Option<u8> {
    let (&letter, rest) = token.as_bytes().split_first()?;
    let semitone: i32 = match letter.to_ascii_uppercase() {
        b'C' => 0,
        b'D' => 2,
        b'E' => 4,
        b'F' => 5,
        b'G' => 7,
        b'A' => 9,
        b'B' => 11,
        _ => return None,
    };
    let (accidental, octave) = match rest.split_first()? {
        (b'#', s) => (1, s),
        (b'b', s) => (-1, s),
        _ => (0, rest),
    };
    let octave: i8 = std::str::from_utf8(octave).ok()?.parse().ok()?;
    let midi = 12 * (octave as i32 + 1) + semitone + accidental;
    (0..=127).contains(&midi).then_some(midi as u8)
}

fn name(key: u8) -> String {
    let names = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!("{}{}", names[(key % 12) as usize], (key / 12) as i16 - 1)
}

fn duration(token: &str) -> Option<i64> {
    let base = match token.as_bytes().first()? {
        b'w' => PPQ * 4,
        b'h' => PPQ * 2,
        b'q' => PPQ,
        b'e' => PPQ / 2,
        b's' => PPQ / 4,
        b't' => PPQ / 8,
        _ => return None,
    };
    match &token[1..] {
        "" | ".3" => Some(base),
        "." => Some(3 * base / 2),
        "3" => Some(2 * base / 3),
        _ => None,
    }
}

fn issue(code: &str, bar: usize, message: impl std::fmt::Display) -> Error {
    Error::new(
        code,
        &format!("bars[{bar}]"),
        format!("bar {}: {message}", bar + 1),
    )
}

pub fn parse_notes(text: &str, bar_ticks: i64) -> Result<Vec<Note>> {
    if bar_ticks <= 0 {
        return Err(issue("E_RANGE", 0, "bar duration must be positive"));
    }
    let mut out = Vec::<Note>::new();
    let mut ties = BTreeMap::<u8, usize>::new();
    let mut at = 0_i64;
    let mut last = 0;
    for (bar, line) in text.split('|').enumerate() {
        last = bar;
        let start = at;
        let bad = |msg: &str| issue("E_SCHEMA", bar, msg);
        for raw in line.split_whitespace() {
            let tie = raw.ends_with('~');
            let event = raw.strip_suffix('~').unwrap_or(raw);
            let (pitches, len) = event
                .split_once(':')
                .ok_or_else(|| bad("expected pitch:length"))?;
            let (len, vel) = len.split_once('@').unwrap_or((len, "96"));
            let vel = vel
                .parse::<u8>()
                .ok()
                .filter(|x| (1..=127).contains(x))
                .ok_or_else(|| issue("E_RANGE", bar, "velocity must be 1 to 127"))?;
            let length = duration(len)
                .ok_or_else(|| bad("expected w, h, q, e, s or t with optional dot and triplet"))?;
            let mut held = BTreeMap::new();
            let mut seen = BTreeSet::new();
            if pitches == "r" {
                if tie {
                    return Err(bad("a rest cannot be tied"));
                }
            } else {
                for note in pitches.split('+') {
                    let key = pitch(note)
                        .ok_or_else(|| bad("pitch outside C-1 to G9 or invalid spelling"))?;
                    if !seen.insert(key) {
                        return Err(bad("duplicate pitch in chord"));
                    }
                    let index = if let Some(index) = ties.remove(&key) {
                        out[index].length += length;
                        index
                    } else {
                        if out.len() >= 1_000_000 {
                            return Err(issue("E_RANGE", bar, "too many notes"));
                        }
                        out.push(Note {
                            at,
                            length,
                            key,
                            velocity: f64::from(vel) / 127.,
                            ..Default::default()
                        });
                        out.len() - 1
                    };
                    if tie {
                        held.insert(key, index);
                    }
                }
            }
            if !ties.is_empty() {
                return Err(bad("tied pitch is missing in next event"));
            }
            ties = held;
            at = at.checked_add(length).ok_or_else(|| bad("tick overflow"))?;
        }
        let actual = at - start;
        if actual != bar_ticks {
            let kind = if actual > bar_ticks {
                "extra"
            } else {
                "missing"
            };
            return Err(issue(
                "E_BAR_LENGTH",
                bar,
                format!(
                    "{} ticks {kind} (expected {bar_ticks}, got {actual})",
                    actual.abs_diff(bar_ticks)
                ),
            ));
        }
    }
    if !ties.is_empty() {
        return Err(issue("E_SCHEMA", last, "unresolved tie at end of text"));
    }
    Ok(out)
}

// The shortest decomposition isn't always greedy: a triplet may leave an
// unrepresentable remainder. Work in units of the GCD of the grammar.
const UNIT: i64 = PPQ / 48;
fn lengths(ticks: i64) -> Option<Vec<&'static str>> {
    let n = usize::try_from(ticks / UNIT).ok()?;
    if ticks % UNIT != 0 || n > 65536 {
        return None;
    }
    let choices = [
        "w.", "w", "h.", "w3", "h", "q.", "h3", "q", "e.", "q3", "e", "s.", "e3", "s", "t.", "s3",
        "t", "t3",
    ];
    let mut paths = vec![(usize::MAX, "", 0); n + 1];
    paths[0].0 = 0;
    for i in 1..=n {
        for token in choices {
            let width = (duration(token)? / UNIT) as usize;
            if i >= width && paths[i - width].0.saturating_add(1) < paths[i].0 {
                paths[i] = (paths[i - width].0 + 1, token, i - width);
            }
        }
    }
    let mut i = n;
    let mut tokens = Vec::new();
    while i != 0 {
        let (cost, label, prev) = paths[i];
        if cost == usize::MAX {
            return None;
        }
        tokens.push(label);
        i = prev;
    }
    Some(tokens)
}

/// Return None for data requiring JSON instead of silently losing expression.
pub fn print_notes(notes: &[Note], bar_ticks: i64, bars: usize) -> Option<String> {
    if bars == 0 || bars > 65536 || bar_ticks <= 0 {
        return None;
    }
    let end = bar_ticks.checked_mul(bars as i64)?;
    let mut changes: BTreeMap<i64, Vec<&Note>> = (0..=bars)
        .map(|i| (i as i64 * bar_ticks, Vec::new()))
        .collect();
    for n in notes {
        let off = n.at.checked_add(n.length)?;
        if n.at < 0
            || off > end
            || n.length <= 0
            || n.key > 127
            || *n
                != (Note {
                    at: n.at,
                    length: n.length,
                    key: n.key,
                    velocity: n.velocity,
                    ..Default::default()
                })
        {
            return None;
        }
        changes.entry(n.at).or_default().push(n);
        changes.entry(off).or_default();
    }
    let mut text = String::new();
    let mut active = Vec::<&Note>::new();
    let mut changes = changes.into_iter().peekable();
    let mut cache = BTreeMap::new();
    while let Some((at, items)) = changes.next() {
        let Some(&(until, _)) = changes.peek() else {
            break;
        };
        active.retain(|n| n.at + n.length > at);
        let velocity = if let Some(first) = items.first() {
            let v = (first.velocity * 127. + 0.5) as u8;
            if !(1..=127).contains(&v) || items.iter().any(|n| n.velocity != f64::from(v) / 127.) {
                return None;
            }
            v
        } else {
            96
        };
        active.extend(items);
        let unique = active.iter().map(|n| n.key).collect::<BTreeSet<_>>();
        if unique.len() != active.len() {
            return None;
        }
        let continues = active.iter().filter(|n| n.at + n.length > until).count();
        if continues > 0 && continues != active.len() {
            return None;
        }
        let pitches = if active.is_empty() {
            "r".to_owned()
        } else {
            active
                .iter()
                .map(|n| name(n.key))
                .collect::<Vec<_>>()
                .join("+")
        };
        let tokens = cache
            .entry(until - at)
            .or_insert_with(|| lengths(until - at))
            .as_ref()?;
        for (i, label) in tokens.iter().enumerate() {
            if !text.is_empty() {
                text.push_str(if i == 0 && at % bar_ticks == 0 {
                    " | "
                } else {
                    " "
                });
            }
            text.push_str(&pitches);
            text.push(':');
            text.push_str(label);
            if i == 0 && velocity != 96 {
                text.push_str(&format!("@{velocity}"));
            }
            if !active.is_empty() && (i + 1 < tokens.len() || continues != 0) {
                text.push('~');
            }
        }
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_round_trip_and_boundaries() {
        for (text, ticks) in [
            ("C4+G4:q@10~ G4+C4+E4:q@80 r:h | Db4:q. C-1:e G9:h", 4 * PPQ),
            ("C4:q3 D4:q3 E4:q3 G4:h~ | G4:w", 4 * PPQ),
            ("r:t3 F#5:t3 B4:t3 r:q", PPQ * 5 / 4),
            ("F3:w. | D3:w G4:h", PPQ * 6),
            ("C4:q.3", PPQ),
        ] {
            let notes = parse_notes(text, ticks).unwrap();
            let printed = print_notes(&notes, ticks, text.split('|').count()).unwrap();
            assert_eq!(parse_notes(&printed, ticks).unwrap(), notes);
        }
        assert_eq!(pitch("C4"), Some(60));
        for key in 0..=127 {
            assert_eq!(pitch(&name(key)), Some(key));
        }
        let error = parse_notes("C4:w|D3:q", 4 * PPQ).unwrap_err();
        assert_eq!(error.code, "E_BAR_LENGTH");
        assert!(error.message.contains("bar 2") && error.message.contains("46080"));
        for bad in [
            "",
            "C4:w~",
            "C4:w@0",
            "G#9:w",
            "C4:h~ D4:h",
            "A4+A4:w",
            "C4:Æ",
            "G5:q@128",
        ] {
            assert!(parse_notes(bad, 4 * PPQ).is_err(), "{bad}");
        }
        assert_eq!(
            print_notes(
                &[Note {
                    mute: true,
                    ..Default::default()
                }],
                PPQ,
                1
            ),
            None
        );
    }
}
