//! Lower named phrases to ordinary linked note contents and looping clips.
//! Each sequence term creates at most one clip, regardless of repeat count.
use super::*;

pub(super) fn place(doc: &mut Value, op: &Value, id: impl Fn(&str, usize) -> String) -> Result<()> {
    let track = text(op, "track")?;
    existing(doc, "tracks", track)?;
    let start = op["at"].as_i64().unwrap_or(0);
    if !(0..=2_000_000_000).contains(&start) {
        return Err(bad("at", "Start within the project tick range"));
    }
    let mut at = start;
    let meters: Vec<Meter> = serde_json::from_value(doc["meter"].clone())?;
    let m = meters
        .iter()
        .rev()
        .find(|m| m.at <= start && m.denominator > 0)
        .ok_or_else(|| bad("meter", "Write a valid meter before placing patterns"))?;
    if m.numerator == 0 || !m.denominator.is_power_of_two() || m.denominator > 64 {
        return Err(bad("meter", "Write a valid meter before placing patterns"));
    }
    let bar = 4 * alujo_time::PPQ * i64::from(m.numerator) / i64::from(m.denominator);
    let patterns = op["patterns"]
        .as_object()
        .filter(|m| (1..=128).contains(&m.len()))
        .ok_or_else(|| bad("patterns", "Supply 1 to 128 named note phrases"))?;
    let mut phrases = Map::new();
    let mut note_index = 0;
    for (slot, (name, value)) in patterns.iter().enumerate() {
        if !(1..=32).contains(&name.len()) || !name.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err(bad(
                "patterns",
                "Use short alphanumeric names. _ is a silent bar.",
            ));
        }
        let phrase = value.as_str().filter(|t| t.len() <= 65536).ok_or_else(|| {
            bad(
                "patterns",
                "Expected at most 64 KiB of note text per pattern",
            )
        })?;
        let notes = parse_notes(phrase, bar).map_err(|mut e| {
            e.path = format!("patterns.{name}.{}", e.path);
            e
        })?;
        if note_index + notes.len() > 100000 {
            return Err(bad("patterns", "Too many notes in pattern bank"));
        }
        let content = id("cnt", slot);
        unique(&doc["contents"], &content)?;
        let notes = notes
            .into_iter()
            .map(|n| {
                let nid = id("not", note_index);
                note_index += 1;
                (nid, n)
            })
            .collect();
        doc["contents"][&content] = json!(Content {
            notes,
            ..Default::default()
        });
        phrases.insert(
            name.clone(),
            (content, bar * phrase.split('|').count() as i64),
        );
    }
    let mut placed = 0;
    for (i, term) in text(op, "sequence")?.split_whitespace().enumerate() {
        let invalid = || {
            bad(
                "sequence",
                &format!("Term {} ({term}): expected A, A+5*4@-3 or _*2", i + 1),
            )
        };
        if i >= 4096 {
            return Err(bad("sequence", "At most 4096 terms"));
        }
        let (term, gain) = match term.split_once('@') {
            Some((t, n)) => (
                t,
                n.parse::<f64>()
                    .ok()
                    .filter(|v| (-144.0..=48.).contains(v))
                    .ok_or_else(invalid)?,
            ),
            None => (term, 0.),
        };
        let (name, times) = match term.split_once('*') {
            Some((t, n)) => (
                t,
                n.parse::<i64>()
                    .ok()
                    .filter(|n| (1..=4096).contains(n))
                    .ok_or_else(invalid)?,
            ),
            None => (term, 1),
        };
        let (name, transpose) = match name.find(['+', '-']) {
            Some(k) => (
                &name[..k],
                name[k..]
                    .parse::<i32>()
                    .ok()
                    .filter(|n| (-127..=127).contains(n))
                    .ok_or_else(invalid)?,
            ),
            None => (name, 0),
        };
        if name == "_" {
            if gain != 0. || transpose != 0 {
                return Err(invalid());
            }
            at += times * bar;
        } else {
            let (content, period) = phrases.get(name).ok_or_else(invalid)?;
            let length = times * period;
            let key = id("clp", i);
            unique(&doc["clips"], &key)?;
            doc["clips"][key] = json!(Clip {
                track: track.into(),
                name: name.into(),
                content: content.clone(),
                at,
                length,
                loop_ticks: (times > 1).then_some(*period),
                transpose,
                gain_db: gain,
                ..Default::default()
            });
            at += length;
            placed += 1;
        }
        if at > 2_000_000_000 {
            return Err(bad("sequence", "Pattern ends beyond the project limit"));
        }
    }
    if placed == 0 {
        return Err(bad("sequence", "Include at least one named phrase"));
    }
    if meters.iter().any(|m| m.at > start && m.at < at) {
        return Err(bad("sequence", "Split the sequence at each meter change"));
    }
    if doc["length"].as_i64().is_some_and(|len| len < at)
        && text(op, "sequence")?
            .split_whitespace()
            .next_back()
            .is_some_and(|t| t.starts_with('_'))
    {
        doc["length"] = at.into();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn project(sequence: &str) -> Result<Project> {
        edit(
            &Project::default(),
            &mut [
                json!({"op":"track.create","id":"trk_a"}),
                json!({"op":"pattern.place","track":"trk_a","patterns":{"A":"C4:q E4:q r:h | G4:w","B":"G4:h A4:h"},"sequence":sequence}),
            ],
            1,
        )
    }
    #[test]
    fn linked_repeats_have_exact_ticks_and_compact_storage() {
        let p = project("A*8 _*2 B A-5*2@-3").unwrap();
        assert_eq!(p.contents.len(), 2);
        assert_eq!(p.clips.len(), 3);
        let mut clips: Vec<_> = p.clips.values().collect();
        clips.sort_by_key(|c| c.at);
        assert_eq!(clips[0].content, clips[2].content);
        assert_eq!(clips[2].at, 19 * 61440);
        assert_eq!(clips[2].transpose, -5);
        assert_eq!(clips[2].gain_db, -3.);
        assert_eq!(p.end_tick(), 23 * 61440);
        let mut report = json!({"findings":[]});
        alujo_analysis::notes::notes(&p, &mut report);
        assert_eq!(report["notes"]["count"], 32);
        for invalid in ["", "A*0", "A*9999999", "A@NaN", "X", "A+300", "_*2", "B**3"] {
            assert!(project(invalid).is_err());
        }
    }
}
