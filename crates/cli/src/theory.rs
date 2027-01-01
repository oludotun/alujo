//! Read-only theory workbench. All inputs and outputs are concert pitch.
use alujo_studio::{Error, Result, theory::*};
use serde_json::{Value, json};

fn bad() -> Error {
    Error::new(
        "E_SCHEMA",
        "theory",
        "Use theory list for names. Roots and bass use 0–11, pitches 0–127. Quote multi-word names.",
    )
}
fn pitches(s: &str) -> Result<Vec<u8>> {
    s.split(',')
        .map(|n| {
            n.trim()
                .parse::<u8>()
                .ok()
                .filter(|&key| key <= 127)
                .ok_or_else(bad)
        })
        .collect()
}
fn pc(s: &str) -> Result<u8> {
    s.parse().ok().filter(|&key| key < 12).ok_or_else(bad)
}
pub fn run(args: &[String]) -> Result<Value> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["list"] => Ok(
            json!({"scales":SCALES,"chords":chords(),"ranges":RANGES.iter().map(|(name,r)|(name,r.low,r.high)).collect::<Vec<_>>()}),
        ),
        ["range", name] => {
            let r = instrument(name).ok_or_else(bad)?;
            Ok(json!({"instrument":name,"low":r.low,"high":r.high}))
        }
        ["identify", keys] => {
            let notes = pitches(keys)?;
            let candidates:Vec<_>=identify(&notes).iter().map(|m|json!({"root":m.root,"quality":m.quality,"bass":m.bass,"inversion":m.inversion})).collect();
            Ok(json!({"matches":candidates}))
        }
        [action @ ("scale" | "chord"), root, name] => {
            let root = pc(root)?;
            let (name, steps) = if *action == "scale" {
                scale(name)
            } else {
                chord(name)
            }
            .ok_or_else(bad)?;
            let mut report = json!({"name":name,"root":root,"intervals":steps,"pitch_classes":pitch_classes(root,steps)});
            if *action == "scale" && steps.len() == 7 {
                report["triads"] = json!(
                    (0..7)
                        .map(|i| harmonize(root, steps, i, 3))
                        .collect::<Vec<_>>()
                );
            }
            Ok(report)
        }
        ["voice", root, quality, name, options @ ..] => {
            let root = pc(root)?;
            let (_, steps) = chord(quality).ok_or_else(bad)?;
            let range = instrument(name).ok_or_else(bad)?;
            let (mut bass, mut previous, mut count) = (None, None, None);
            let pairs = options.chunks_exact(2);
            if !pairs.remainder().is_empty() {
                return Err(bad());
            }
            for pair in pairs {
                match pair[0] {
                    "--bass" if bass.is_none() => bass = Some(pc(pair[1])?),
                    "--from" if previous.is_none() => previous = Some(pitches(pair[1])?),
                    "--voices" if count.is_none() => {
                        count = Some(pair[1].parse::<usize>().map_err(|_| bad())?)
                    }
                    _ => return Err(bad()),
                }
            }
            let previous = previous.unwrap_or_default();
            let tones = mask(root, steps);
            let voices = count.unwrap_or_else(|| {
                if previous.is_empty() {
                    (tones | bass.map_or(0, |b| 1 << b)).count_ones() as usize
                } else {
                    previous.len()
                }
            });
            let notes=voice(tones,bass,range,voices,&previous).ok_or_else(||Error::new("E_RANGE","voice",
                "Supply 1–8 ordered voices with room for all tones and the bass in this register"))?;
            let movement = (!previous.is_empty()).then(|| {
                notes
                    .iter()
                    .zip(&previous)
                    .map(|(&a, &b)| u16::from(a.abs_diff(b)))
                    .sum::<u16>()
            });
            Ok(json!({"pitches":notes,"movement":movement,"range":[range.low,range.high]}))
        }
        _ => Err(bad()),
    }
}
