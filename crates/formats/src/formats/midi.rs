//! Standard MIDI Files. SMPTE division and asynchronous format 2 are out of scope.
use super::{Import, Report};
use crate::{Error, Result, model::*};
use alujo_time::PPQ;
use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
};

fn bad(msg: &str) -> Error {
    Error::new("E_SCHEMA", "midi", msg)
}
fn take<'a>(buf: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    buf.split_off(..n).ok_or_else(|| bad("truncated MIDI data"))
}
fn byte(buf: &mut &[u8]) -> Result<u8> {
    Ok(take(buf, 1)?[0])
}
fn u16be(buf: &mut &[u8]) -> Result<u16> {
    Ok(u16::from_be_bytes(take(buf, 2)?.try_into().unwrap()))
}
fn chunk<'a>(buf: &mut &'a [u8], tag: &[u8]) -> Result<&'a [u8]> {
    if take(buf, 4)? != tag {
        return Err(bad("unexpected chunk type"));
    }
    let n = u32::from_be_bytes(take(buf, 4)?.try_into().unwrap());
    take(buf, n as usize)
}
fn vlq(buf: &mut &[u8]) -> Result<u32> {
    let mut value = 0;
    for _ in 0..4 {
        let b = byte(buf)?;
        value = (value << 7) | u32::from(b & 127);
        if b < 128 {
            return Ok(value);
        }
    }
    Err(bad("oversized variable-length quantity"))
}
fn blob<'a>(buf: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = vlq(buf)? as usize;
    take(buf, n)
}

#[derive(Default)]
pub(super) struct Song {
    tempos: BTreeMap<i64, Tempo>,
    meters: BTreeMap<i64, Meter>,
    keys: BTreeMap<i64, Key>,
    markers: Vec<Marker>,
    parts: Vec<(String, u8, Content, i64)>,
}

impl Song {
    fn track(
        &mut self,
        mut buf: &[u8],
        division: i64,
        report: &mut Report,
        count: &mut u32,
    ) -> Result<()> {
        let mut status = 0u8;
        let mut pos = 0i64;
        let mut name = String::new();
        let mut parts = BTreeMap::<u8, Content>::new();
        let mut pending = BTreeMap::<(u8, u8), VecDeque<(i64, u8)>>::new();
        let mut ended = false;
        let mut at = 0;
        while !buf.is_empty() {
            *count += 1;
            if *count > 1_000_000 {
                return Err(bad("over one million MIDI events"));
            }
            pos += i64::from(vlq(&mut buf)?);
            at = (pos * PPQ + division / 2) / division;
            if buf.first().is_some_and(|&v| v >= 128) {
                status = byte(&mut buf)?;
            }
            match status {
                0xff => {
                    status = 0;
                    let kind = byte(&mut buf)?;
                    let data = blob(&mut buf)?;
                    match (kind, data) {
                        (0x03, s) => {
                            if s.len() > 4096 {
                                return Err(bad("Track name too long"));
                            }
                            name = String::from_utf8_lossy(s).into_owned();
                        }
                        (0x06, s) => self.markers.push(Marker {
                            at,
                            name: String::from_utf8_lossy(s).into_owned(),
                        }),
                        (0x2f, []) => {
                            ended = true;
                            if !buf.is_empty() {
                                report.skip("events after end-of-track");
                            }
                            break;
                        }
                        (0x51, &[a, b, c]) => {
                            let us = u32::from_be_bytes([0, a, b, c]);
                            if us == 0 {
                                return Err(bad("zero tempo"));
                            }
                            self.tempos.insert(
                                at,
                                Tempo {
                                    at,
                                    bpm: alujo_time::MicroBpm::from_bpm(
                                        60_000_000. / f64::from(us),
                                    ),
                                    linear: false,
                                    ..Default::default()
                                },
                            );
                        }
                        (0x58, &[numerator, power, _, _]) if power <= 7 && numerator > 0 => {
                            self.meters.insert(
                                at,
                                Meter {
                                    at,
                                    numerator,
                                    denominator: 1 << power,
                                },
                            );
                        }
                        (0x59, &[sf, mode]) if (-7..=7).contains(&(sf as i8)) && mode <= 1 => {
                            let tonic = (i32::from(sf as i8) * 7 + i32::from(mode) * 9)
                                .rem_euclid(12) as u8;
                            self.keys.insert(
                                at,
                                Key {
                                    at,
                                    tonic,
                                    scale: if mode == 1 { "minor" } else { "major" }.into(),
                                },
                            );
                        }
                        _ => report.skip(&format!("meta 0x{kind:02x}")),
                    }
                }
                0xf0 | 0xf7 => {
                    status = 0;
                    blob(&mut buf)?;
                    report.skip("SysEx");
                }
                0x80..=0xef => {
                    let channel = status & 15;
                    let op = status >> 4;
                    let first = byte(&mut buf)?;
                    let second = if matches!(op, 12 | 13) {
                        0
                    } else {
                        byte(&mut buf)?
                    };
                    if first > 127 || second > 127 {
                        return Err(bad("invalid channel data byte"));
                    }
                    match op {
                        9 if second > 0 => pending
                            .entry((channel, first))
                            .or_default()
                            .push_back((at, second)),
                        8 | 9 => {
                            if let Some((start, vel)) = pending
                                .get_mut(&(channel, first))
                                .and_then(|q| q.pop_front())
                            {
                                let part = parts.entry(channel).or_default();
                                if at <= start {
                                    report.skip("zero-length note extended to one tick");
                                }
                                part.notes.insert(
                                    format!("not_{count:08x}"),
                                    Note {
                                        at: start,
                                        length: (at - start).max(1),
                                        key: first,
                                        velocity: f64::from(vel) / 127.,
                                        release_velocity: f64::from(second) / 127.,
                                        ..Default::default()
                                    },
                                );
                            } else {
                                report.skip("unmatched note-off");
                            }
                        }
                        11 => {
                            let curve = parts
                                .entry(channel)
                                .or_default()
                                .cc
                                .entry(first.to_string())
                                .or_default();
                            if curve.last().is_some_and(|p| p.at == at) {
                                curve.pop();
                                report.skip("same-tick controller overwritten");
                            }
                            curve.push(Point {
                                at,
                                value: f64::from(second) / 127.,
                            });
                        }
                        10 => report.skip("polyphonic pressure"),
                        12 => report.skip("program change"),
                        13 => report.skip("channel pressure"),
                        14 => report.skip("pitch bend"),
                        _ => unreachable!(),
                    }
                }
                _ => return Err(bad("invalid MIDI status or running status")),
            }
        }
        if !ended {
            report.skip("missing end-of-track");
        }
        for open in pending.values() {
            *report
                .ignored
                .entry("unmatched note-on".into())
                .or_default() += open.len();
        }
        for (channel, content) in parts {
            let length = content
                .notes
                .values()
                .map(|n| n.at + n.length)
                .max()
                .unwrap_or(1)
                .max(at);
            self.parts.push((name.clone(), channel, content, length));
        }
        Ok(())
    }

    pub(super) fn apply(self, ctx: &mut Import<'_>) {
        let p = &mut ctx.project;
        let mut tempos = self.tempos;
        let mut meters = self.meters;
        let mut keys = self.keys;
        if !tempos.is_empty() {
            tempos.entry(0).or_default();
            p.tempo = tempos.into_values().collect();
        }
        if !meters.is_empty() {
            meters.entry(0).or_default();
            p.meter = meters.into_values().collect();
        }
        if !keys.is_empty() {
            keys.entry(0).or_default();
            p.keys = keys.into_values().collect();
        }
        for m in self.markers {
            let id = ctx.id("mrk");
            ctx.project.markers.insert(id, m);
        }
        for (name, ch, mut content, length) in self.parts {
            content.notes = content
                .notes
                .into_values()
                .map(|n| (ctx.id("not"), n))
                .collect();
            let label = if name.is_empty() {
                format!("MIDI {}", ch + 1)
            } else {
                name
            };
            let device = Device {
                kind: if ch == 9 { "drums" } else { "synth" }.into(),
                ..Default::default()
            };
            let track = ctx.track(&label, Some(device), &format!("midi-{}", ch + 1));
            ctx.clip(track, content, length);
        }
    }
}

pub(super) fn parse(mut data: &[u8], report: &mut Report) -> Result<Song> {
    let mut hdr = chunk(&mut data, b"MThd")?;
    let format = u16be(&mut hdr)?;
    let tracks = u16be(&mut hdr)?;
    let division = i64::from(u16be(&mut hdr)?);
    if format > 1 || tracks == 0 || (format == 0 && tracks != 1) || !(1..32768).contains(&division)
    {
        return Err(bad("expected format 0 or 1 and PPQ timing"));
    }
    let mut song = Song::default();
    let mut count = 0;
    for _ in 0..tracks {
        song.track(chunk(&mut data, b"MTrk")?, division, report, &mut count)?;
    }
    if !data.is_empty() {
        report.skip("trailing file data");
    }
    report.ignored.retain(|_, n| *n > 0);
    Ok(song)
}

fn put_vlq(buf: &mut Vec<u8>, n: i64) -> Result<()> {
    if !(0..=0x0fff_ffff).contains(&n) {
        return Err(bad("value too large for MIDI delta"));
    }
    for shift in [21, 14, 7] {
        if n >> shift > 0 {
            buf.push(((n >> shift) as u8 & 127) | 128);
        }
    }
    buf.push((n & 127) as u8);
    Ok(())
}
type Events = Vec<(i64, u8, Vec<u8>)>;
fn meta(events: &mut Events, at: i64, kind: u8, payload: &[u8]) -> Result<()> {
    let mut buf = vec![255, kind];
    put_vlq(&mut buf, payload.len() as i64)?;
    buf.extend(payload);
    events.push((at, 0, buf));
    Ok(())
}

fn encode_track(dest: &mut Vec<u8>, mut events: Events, end: i64) -> Result<()> {
    events.sort_by_key(|(at, rank, _)| (*at, *rank));
    let mut bytes = Vec::new();
    let mut last = 0;
    for (at, _, data) in events {
        put_vlq(&mut bytes, at - last)?;
        bytes.extend(data);
        last = at;
    }
    put_vlq(&mut bytes, (end - last).max(0))?;
    bytes.extend([255, 47, 0]);
    dest.extend(b"MTrk");
    dest.extend(
        u32::try_from(bytes.len())
            .map_err(|_| bad("MIDI track too large"))?
            .to_be_bytes(),
    );
    dest.extend(bytes);
    Ok(())
}

fn conductor(p: &Project) -> Result<Events> {
    let mut events = Events::new();
    for (i, t) in p.tempo.iter().enumerate() {
        let next = p.tempo.get(i + 1).filter(|_| t.linear);
        let mut at = t.at;
        loop {
            let bpm = if let Some(next) = next {
                t.bpm.as_bpm()
                    + (next.bpm.as_bpm() - t.bpm.as_bpm()) * (at - t.at) as f64
                        / (next.at - t.at) as f64
            } else {
                t.bpm.as_bpm()
            };
            let us = (60_000_000. / bpm + 0.5) as u32;
            if !(1..=0xffffff).contains(&us) {
                return Err(bad("tempo outside MIDI range"));
            }
            meta(&mut events, at, 0x51, &us.to_be_bytes()[1..])?;
            at = at.saturating_add(PPQ / 16);
            if events.len() > 1_000_000 {
                return Err(bad("too many tempo points"));
            }
            if next.is_none_or(|n| at >= n.at) {
                break;
            }
        }
    }
    for m in &p.meter {
        if !m.denominator.is_power_of_two() {
            return Err(bad("meter is not a power of two"));
        }
        meta(
            &mut events,
            m.at,
            0x58,
            &[m.numerator, m.denominator.trailing_zeros() as u8, 24, 8],
        )?;
    }
    for k in &p.keys {
        let minor = u8::from(k.scale == "minor");
        let sf = (i32::from(k.tonic) * 7 - i32::from(minor) * 3 + 6).rem_euclid(12) - 6;
        meta(&mut events, k.at, 0x59, &[sf as u8, minor])?;
    }
    for m in p.markers.values() {
        meta(&mut events, m.at, 0x06, m.name.as_bytes())?;
    }
    Ok(events)
}

fn track_events(p: &Project, id: &str, channel: u8) -> Result<Events> {
    let mut result = Events::new();
    let mut visited = 0usize;
    for clip in p.clips.values().filter(|c| c.track == id && !c.mute) {
        let c = p
            .contents
            .get(&clip.content)
            .ok_or_else(|| bad("missing clip content"))?;
        if c.asset.is_some() || (c.notes.is_empty() && c.cc.is_empty()) {
            continue;
        }
        let step = clip.loop_ticks.unwrap_or(clip.length);
        if step <= 0 || clip.offset < 0 || clip.length <= 0 || clip.at < 0 {
            return Err(bad("invalid clip time"));
        }
        let mut origin = if clip.loop_ticks.is_some() {
            -(clip.offset % step)
        } else {
            -clip.offset
        };
        while origin < clip.length {
            visited = visited
                .saturating_add(1 + c.notes.len() + c.cc.values().map(Vec::len).sum::<usize>());
            if visited > 2_000_000 {
                return Err(bad("expanded MIDI event limit"));
            }
            for n in c.notes.values().filter(|n| !n.mute) {
                if clip.loop_ticks.is_some() && n.at >= step {
                    continue;
                }
                let raw = origin.saturating_add(n.at);
                let start = raw.max(0);
                let stop = if clip.loop_ticks.is_some() {
                    clip.length.min(origin.saturating_add(step))
                } else {
                    clip.length
                };
                let finish = raw.saturating_add(n.length).min(stop);
                if start >= finish {
                    continue;
                }
                let key = (i32::from(n.key) + clip.transpose).clamp(0, 127) as u8;
                let v = ((n.velocity * 127. + 0.5) as u8).clamp(1, 127);
                let release = ((n.release_velocity * 127. + 0.5) as u8).min(127);
                result.push((clip.at + start, 3, vec![0x90 | channel, key, v]));
                result.push((clip.at + finish, 1, vec![0x80 | channel, key, release]));
            }
            for (cc, points) in &c.cc {
                let Ok(controller @ 0..=127) = cc.parse::<u8>() else {
                    continue;
                };
                for point in points {
                    let at = origin.saturating_add(point.at);
                    if (0..clip.length).contains(&at)
                        && (clip.loop_ticks.is_none() || point.at < step)
                    {
                        result.push((
                            clip.at + at,
                            2,
                            vec![
                                0xb0 | channel,
                                controller,
                                ((point.value * 127. + 0.5) as u8).min(127),
                            ],
                        ));
                    }
                }
            }
            if clip.loop_ticks.is_none() {
                break;
            }
            origin = origin.saturating_add(step);
        }
    }
    Ok(result)
}

fn encode(project: &Project) -> Result<Vec<u8>> {
    let mut tempo = conductor(project)?;
    let mut tracks = Vec::new();
    let mut channel = 0_u8;
    for (id, t) in &project.tracks {
        if t.mute {
            continue;
        }
        let drums = t
            .chain
            .iter()
            .any(|key| project.devices.get(key).is_some_and(|d| d.kind == "drums"));
        let original = t
            .role
            .strip_prefix("midi-")
            .and_then(|ch| ch.parse::<u8>().ok())
            .filter(|ch| (1..=16).contains(ch));
        let ch = original
            .map(|v| v - 1)
            .unwrap_or(if drums { 9 } else { channel });
        let mut events = track_events(project, id, ch)?;
        if events.is_empty() {
            continue;
        }
        if !drums {
            channel = (channel + 1) % 16;
            if channel == 9 {
                channel = 10;
            }
        }
        meta(&mut events, 0, 3, t.name.as_bytes())?;
        tracks.push(events);
    }
    let format = u16::from(tracks.len() > 1);
    if format == 0 {
        tempo.extend(tracks.pop().unwrap_or_default());
    }
    let count = u16::try_from(tracks.len() + 1).map_err(|_| bad("too many MIDI tracks"))?;
    let mut out = b"MThd\0\0\0\x06".to_vec();
    out.extend(format.to_be_bytes());
    out.extend(count.to_be_bytes());
    out.extend((PPQ as u16).to_be_bytes());
    let end = project.end_tick();
    encode_track(&mut out, tempo, end)?;
    for t in tracks {
        encode_track(&mut out, t, end)?;
    }
    Ok(out)
}

pub fn midi(project: &Project, path: &Path) -> Result<()> {
    use std::io::Write;
    let encoded = encode(project)?;
    let mut file = std::fs::File::create_new(path)?;
    file.write_all(&encoded)?;
    file.sync_all()?;
    Ok(())
}
