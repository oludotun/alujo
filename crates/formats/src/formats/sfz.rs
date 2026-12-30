//! SFZ is declarative data. Includes, macros and external sample paths are not executed.
use super::{Import, Report, label, notes::pitch};
use crate::{Error, Result, model::*};
use std::path::{Component, Path, PathBuf};

type Fields<'a> = Map<&'a str>;

fn invalid(op: &str, why: &str) -> Error {
    Error::new("E_SCHEMA", &format!("sfz.{op}"), why)
}
fn number(m: &Fields<'_>, key: &str, default: f64, lo: f64, hi: f64) -> Result<f64> {
    let Some(s) = m.get(key) else {
        return Ok(default);
    };
    s.parse::<f64>()
        .ok()
        .filter(|x| (lo..=hi).contains(x))
        .ok_or_else(|| invalid(key, "Value outside supported range"))
}
fn integer(m: &Fields<'_>, key: &str, default: u32, max: u32) -> Result<u32> {
    let Some(s) = m.get(key) else {
        return Ok(default);
    };
    s.parse::<u32>()
        .ok()
        .filter(|n| *n <= max)
        .ok_or_else(|| invalid(key, "Expected nonnegative integer in range"))
}
fn key(m: &Fields<'_>, op: &str, default: u8) -> Result<u8> {
    let Some(s) = m.get(op) else {
        return Ok(default);
    };
    s.parse::<u8>()
        .ok()
        .or_else(|| pitch(s))
        .filter(|&n| n <= 127)
        .ok_or_else(|| invalid(op, "Expected a note or MIDI key 0–127"))
}

fn region(m: &Fields<'_>, report: &mut Report) -> Result<(PathBuf, Region)> {
    let sample = m
        .get("sample")
        .ok_or_else(|| invalid("sample", "Missing region sample"))?;
    let default = m.get("default_path").copied().unwrap_or("");
    let safe = |s: &str| -> Result<PathBuf> {
        let path = PathBuf::from(s.replace('\\', "/"));
        if s.contains([':', '\0'])
            || path
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return Err(Error::new(
                "E_PERMISSION",
                "sfz.sample",
                "Use a relative sample path inside the SFZ directory",
            ));
        }
        Ok(path)
    };
    let relative = safe(default)?.join(safe(sample)?);
    let lo = key(m, "lokey", 0)?;
    let hi = key(m, "hikey", 127)?;
    let vel_lo = integer(m, "lovel", 0, 127)? as u8;
    let vel_hi = integer(m, "hivel", 127, 127)? as u8;
    if lo > hi || vel_lo > vel_hi {
        return Err(invalid("region", "Inverted key or velocity range"));
    }
    let rr = integer(m, "seq_position", 0, 65535)?;
    if rr > integer(m, "seq_length", rr, 65535)? || (m.contains_key("seq_position") && rr == 0) {
        return Err(invalid(
            "seq_position",
            "Sequence position must be 1 through seq_length",
        ));
    }
    let mut r = Region {
        lo,
        hi,
        vel_lo,
        vel_hi,
        root: key(m, "pitch_keycenter", 60)?,
        keytrack: number(m, "pitch_keytrack", 100., -1200., 1200.)?,
        tune: 100. * number(m, "transpose", 0., -127., 127.)?
            + number(m, "tune", 0., -12000., 12000.)?,
        gain_db: number(m, "volume", 0., -144., 48.)?,
        pan: number(m, "pan", 0., -100., 100.)? * 0.01,
        start: integer(m, "offset", 0, u32::MAX)? as usize,
        round_robin: rr as u16,
        attack_ms: 1000. * number(m, "ampeg_attack", 0., 0., 100.)?,
        decay_ms: 1000. * number(m, "ampeg_decay", 0.2, 0., 100.)?,
        sustain: number(m, "ampeg_sustain", 100., 0., 100.)? * 0.01,
        release_ms: 1000. * number(m, "ampeg_release", 0.04, 0., 100.)?,
        cutoff: number(m, "cutoff", 20000., 0., 100000.)?,
        ..Default::default()
    };
    if m.contains_key("end") {
        r.end = Some(integer(m, "end", 0, u32::MAX)? as usize + 1);
    }
    let mode = m
        .get("loop_mode")
        .copied()
        .unwrap_or(if m.contains_key("loop_end") {
            "loop_continuous"
        } else {
            "no_loop"
        });
    match mode {
        "loop_continuous" | "loop_sustain" => {
            r.loop_start = Some(integer(m, "loop_start", r.start as u32, u32::MAX)? as usize);
            r.loop_end = if m.contains_key("loop_end") {
                Some(integer(m, "loop_end", 0, u32::MAX)? as usize + 1)
            } else {
                r.end
            };
            r.loop_sustain = mode == "loop_sustain";
        }
        "no_loop" => {}
        _ => report.skip(&format!("loop_mode={mode}")),
    }
    Ok((relative, r))
}

// A sample name can contain unquoted spaces. End a value only at a recognized
// lexical boundary (another assignment, a section header or the end of line).
fn value(s: &str) -> Result<(&str, &str)> {
    if let Some(rest) = s.strip_prefix('"') {
        return rest
            .split_once('"')
            .ok_or_else(|| invalid("sample", "Unclosed quoted value"));
    }
    let mut n = s.len();
    for (i, c) in s.char_indices() {
        if c == '<' {
            n = i;
            break;
        }
        if c == '=' {
            let before = &s[..i];
            if let Some(j) = before.rfind(char::is_whitespace) {
                n = j;
                break;
            }
        }
    }
    let (v, rest) = s.split_at(n);
    if v.trim().is_empty() {
        return Err(invalid("value", "Empty opcode value"));
    }
    Ok((v.trim(), rest))
}

pub(super) fn parse(data: &[u8], report: &mut Report) -> Result<Vec<(PathBuf, Region)>> {
    let raw = std::str::from_utf8(data).map_err(|_| invalid("text", "Expected UTF-8"))?;
    let mut scopes: [Fields<'_>; 5] = Default::default();
    let mut scope = 1;
    let mut regions = Vec::new();
    let mut finish = |all: &[Fields<'_>], rep: &mut Report| -> Result<()> {
        if regions.len() >= 16384 {
            return Err(invalid("region", "Too many regions"));
        }
        let merged = all
            .iter()
            .flat_map(|m| m.iter().map(|(key, val)| (key.clone(), *val)))
            .collect();
        regions.push(region(&merged, rep)?);
        Ok(())
    };
    for line in raw.trim_start_matches('\u{feff}').lines() {
        let mut input = line.split("//").next().unwrap_or("").trim();
        if input.starts_with('#') {
            report.skip(input.split_whitespace().next().unwrap_or("#"));
            continue;
        }
        while !input.is_empty() {
            if let Some(tag) = input.strip_prefix('<') {
                if scope == 4 {
                    finish(&scopes, report)?;
                }
                let (section, rest) = tag
                    .split_once('>')
                    .ok_or_else(|| invalid("header", "Missing >"))?;
                scope = match section.trim() {
                    "control" => 0,
                    "global" => 1,
                    "master" => 2,
                    "group" => 3,
                    "region" => 4,
                    other => {
                        report.skip(&format!("<{other}>"));
                        5
                    }
                };
                for item in scopes.iter_mut().skip(scope) {
                    item.clear();
                }
                input = rest.trim_start();
                continue;
            }
            let (name, tail) = input
                .split_once('=')
                .ok_or_else(|| invalid("opcode", "Expected name=value"))?;
            let name = name.trim();
            if name.len() > 128 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Err(invalid("opcode", "Invalid opcode name"));
            }
            let (v, rest) = value(tail.trim_start())?;
            if v.len() > 2048 {
                return Err(invalid(name, "Value too long"));
            }
            input = rest.trim_start();
            if scope >= scopes.len() {
                report.skip(name);
                continue;
            }
            let m = &mut scopes[scope];
            match name {
                "key" => {
                    for k in ["lokey", "hikey", "pitch_keycenter"] {
                        m.insert(k.into(), v);
                    }
                }
                "default_path" | "sample" | "lokey" | "hikey" | "pitch_keycenter" | "lovel"
                | "hivel" | "pitch_keytrack" | "tune" | "transpose" | "volume" | "pan"
                | "offset" | "end" | "seq_length" | "seq_position" | "loop_start" | "loop_end"
                | "loop_mode" | "ampeg_attack" | "ampeg_decay" | "ampeg_sustain"
                | "ampeg_release" | "cutoff" => {
                    m.insert(name.into(), v);
                }
                _ => report.skip(name),
            }
        }
    }
    if scope == 4 {
        finish(&scopes, report)?;
    }
    if regions.is_empty() {
        return Err(invalid("region", "No playable regions"));
    }
    Ok(regions)
}

pub(super) fn load(ctx: &mut Import<'_>, path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .canonicalize()?
        .parent()
        .ok_or_else(|| invalid("path", "Missing directory"))?
        .to_owned();
    let mut regions = Vec::new();
    for (relative, mut region) in parse(bytes, &mut ctx.report)? {
        let sample = dir
            .join(&relative)
            .canonicalize()
            .map_err(|e| Error::new("E_ASSET_MISSING", &relative.to_string_lossy(), e))?;
        if !sample.starts_with(&dir) {
            return Err(Error::new(
                "E_PERMISSION",
                "sfz.sample",
                "Sample escapes the SFZ directory",
            ));
        }
        let s = ctx.local_sample(&sample)?;
        s.bind(&mut region, ctx.project.sample_rate)?;
        regions.push(region);
    }
    let d = Device {
        kind: "sampler".into(),
        regions,
        ..Default::default()
    };
    ctx.track(&label(path), Some(d), "sampler");
    Ok(())
}
