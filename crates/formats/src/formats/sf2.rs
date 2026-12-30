//! SoundFont 2 RIFF/Hydra loader. Readers work on bounded slices, never on
//! unchecked offsets into the file. Only playable intersections become regions.
use super::{Import, Report, Sample};
use crate::{
    Error, Result,
    model::{Device, Region},
};
use alujo_dsp::math::wide::{exp2, pow};
use std::collections::BTreeMap;

fn bad(message: &str) -> Error {
    Error::new("E_SCHEMA", "sf2", message)
}
fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn name(b: &[u8]) -> String {
    String::from_utf8_lossy(&b[..20])
        .split('\0')
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

type Chunks<'a> = BTreeMap<[u8; 4], &'a [u8]>;
fn chunks(mut data: &[u8], lists: bool) -> Result<Chunks<'_>> {
    let mut out = Chunks::new();
    while !data.is_empty() {
        let header = data
            .split_off(..8)
            .ok_or_else(|| bad("Incomplete RIFF chunk"))?;
        let mut id: [u8; 4] = header[..4].try_into().unwrap();
        let n = u32le(&header[4..]) as usize;
        let mut part = data
            .split_off(..n)
            .ok_or_else(|| bad("Truncated chunk data"))?;
        if !n.is_multiple_of(2) {
            data.split_off(..1)
                .ok_or_else(|| bad("Missing RIFF padding"))?;
        }
        if lists {
            if &id != b"LIST" {
                continue;
            }
            id = part
                .split_off(..4)
                .ok_or_else(|| bad("Incomplete LIST header"))?
                .try_into()
                .unwrap();
        }
        if out.len() > 128 || out.insert(id, part).is_some() {
            return Err(bad("Too many or duplicate chunks"));
        }
    }
    Ok(out)
}

fn chunk<'a>(map: &Chunks<'a>, id: &[u8; 4]) -> Result<&'a [u8]> {
    map.get(id)
        .copied()
        .ok_or_else(|| bad("Missing required soundfont chunk"))
}
fn records<'a, const N: usize>(map: &Chunks<'a>, id: &[u8; 4]) -> Result<&'a [[u8; N]]> {
    let (items, tail) = chunk(map, id)?.as_chunks::<N>();
    if !tail.is_empty() || items.is_empty() || items.len() > 65536 {
        return Err(bad("Invalid Hydra table length"));
    }
    Ok(items)
}

// A local zone replaces matching global generators and modulators. A preset,
// by contrast, adds offsets to the values inherited from its instrument.
#[derive(Clone, Default)]
struct Zone {
    settings: BTreeMap<u16, u16>,
    modulators: BTreeMap<(u16, u16), i16>,
}

impl Zone {
    fn value(&self, op: u16, default: i32) -> i32 {
        self.settings
            .get(&op)
            .map_or(default, |&v| i32::from(v as i16))
    }
    fn range(&self, op: u16) -> (u8, u8) {
        let [a, b] = self
            .settings
            .get(&op)
            .copied()
            .unwrap_or(0x7f00)
            .to_le_bytes();
        (a, b)
    }
    fn modulate(&self, r: &mut Region) {
        for (&(src, dest), &amount) in &self.modulators {
            let negative = src & 256 != 0;
            let bipolar = src & 512 != 0;
            let mut a = if bipolar { 2. } else { 1. };
            let mut b = if bipolar { -1. } else { 0. };
            if negative {
                a = -a;
                b = 1.;
            }
            let wheel = src & 255 == 129;
            let delta = f64::from(amount);
            if dest == 48 {
                r.gain_db -= delta * b * 0.1;
                let gain = if wheel {
                    &mut r.wheel_gain_db
                } else {
                    &mut r.vel_gain_db
                };
                *gain -= delta * a * 0.1;
            } else {
                let cents = if dest == 51 { delta * 100. } else { delta };
                r.tune += b * cents;
                let tune = if wheel {
                    &mut r.wheel_tune
                } else {
                    &mut r.vel_tune
                };
                *tune += a * cents;
            }
        }
    }
}

struct Level<'a> {
    bags: &'a [[u8; 4]],
    gens: &'a [[u8; 4]],
    mods: &'a [[u8; 10]],
    link: u16,
}
impl Level<'_> {
    fn zones(
        &self,
        range: std::ops::Range<usize>,
        report: &mut Report,
    ) -> Result<Vec<(usize, Zone)>> {
        if range.start > range.end || range.end >= self.bags.len() {
            return Err(bad("Invalid zone index"));
        }
        let mut global = Zone::default();
        let mut result = Vec::new();
        for (pos, index) in range.enumerate() {
            let bounds = |offset: usize| {
                usize::from(u16le(&self.bags[index][offset..]))
                    ..usize::from(u16le(&self.bags[index + 1][offset..]))
            };
            let gens = self
                .gens
                .get(bounds(0))
                .ok_or_else(|| bad("Bad generator range"))?;
            let mods = self
                .mods
                .get(bounds(2))
                .ok_or_else(|| bad("Bad modulator range"))?;
            let mut zone = global.clone();
            let mut linked = None;
            for g in gens {
                let op = u16le(g);
                let amount = u16le(&g[2..]);
                if op == self.link {
                    linked = Some(usize::from(amount));
                    continue;
                }
                match op {
                    0..=4 | 8 | 12 | 17 | 34 | 36..=38 | 43..=45 | 48 | 50..=52 | 54 | 56..=58 => {
                        zone.settings.insert(op, amount);
                    }
                    _ => report.skip(&format!("generator {op}")),
                }
            }
            for m in mods {
                let src = u16le(m);
                let dest = u16le(&m[2..]);
                if matches!(src & 255, 2 | 129)
                    && src < 1024
                    && matches!(dest, 48 | 51 | 52)
                    && u16le(&m[6..]) == 0
                    && u16le(&m[8..]) == 0
                {
                    zone.modulators.insert((src, dest), u16le(&m[4..]) as i16);
                } else {
                    report.skip(&format!("modulator {src} -> {dest}"));
                }
            }
            match linked {
                Some(id) => result.push((id, zone)),
                None if pos == 0 => global = zone,
                None => return Err(bad("A local zone must reference an instrument or sample")),
            }
        }
        Ok(result)
    }
}

struct Voice {
    region: Region,
    start: usize,
    end: usize,
    rate: u32,
    name: String,
}
fn voice(p: &Zone, i: &Zone, s: &[u8; 46], frames: usize) -> Result<Option<Voice>> {
    let intersect = |op| {
        let (a, b) = p.range(op);
        let (c, d) = i.range(op);
        (a.max(c), b.min(d).min(127))
    };
    let (lo, hi) = intersect(43);
    let (vel_lo, vel_hi) = intersect(44);
    if lo > hi || vel_lo > vel_hi {
        return Ok(None);
    }
    let address = |offset: usize, fine, coarse| -> Result<usize> {
        let at = i64::from(u32le(&s[offset..]))
            + i64::from(i.value(fine, 0))
            + 32768 * i64::from(i.value(coarse, 0));
        if !(0..=frames as i64).contains(&at) {
            return Err(bad("Sample offsets outside smpl"));
        }
        Ok(at as usize)
    };
    let rate = u32le(&s[36..]);
    if !(8000..=384000).contains(&rate) {
        return Err(bad("Unsupported sample rate"));
    }
    let start = address(20, 0, 4)?;
    let end = address(24, 1, 12)?;
    if start >= end {
        return Err(bad("Empty sample"));
    }
    let mode = i.value(54, 0) & 3;
    let kind = u16le(&s[44..]);
    let pan = match kind {
        1 | 8 => 0,
        2 => 500,
        4 => -500,
        _ => return Err(bad("Unsupported ROM or compressed sample")),
    };
    let op = |id, default| i.value(id, default) + p.value(id, 0);
    let ms = |id| {
        let time = op(id, -12000);
        if time <= -32768 {
            0.
        } else {
            1000. * exp2(f64::from(time.clamp(-12000, 8000)) / 1200.)
        }
    };
    let original = if s[40] > 127 { 60 } else { s[40] };
    let root = i.value(58, -1);
    let mut r = Region {
        lo,
        hi,
        vel_lo,
        vel_hi,
        root: if (0..128).contains(&root) {
            root as u8
        } else {
            original
        },
        tune: 100. * f64::from(op(51, 0)) + f64::from(op(52, 0)) + f64::from(s[41] as i8),
        keytrack: f64::from(op(56, 100).clamp(0, 1200)),
        attack_ms: ms(34),
        decay_ms: ms(36),
        release_ms: ms(38),
        sustain: pow(10., -f64::from(op(37, 0).clamp(0, 1440)) / 200.),
        gain_db: -f64::from(op(48, 0).clamp(0, 1440)) / 10.,
        cutoff: 8.176 * exp2(f64::from(op(8, 13500).clamp(1500, 13500)) / 1200.),
        pan: f64::from(op(17, pan).clamp(-500, 500)) / 500.,
        choke: i.value(57, 0).clamp(0, 127) as u8,
        loop_sustain: mode == 3,
        ..Default::default()
    };
    if mode == 1 || mode == 3 {
        let a = address(28, 2, 45)?;
        let b = address(32, 3, 50)?;
        if a < start || a >= b || b > end {
            return Err(bad("Loop outside sample"));
        }
        r.loop_start = Some(a - start);
        r.loop_end = Some(b - start);
    }
    p.modulate(&mut r);
    i.modulate(&mut r);
    Ok(Some(Voice {
        region: r,
        start,
        end,
        rate,
        name: name(s),
    }))
}

pub(super) struct Bank<'a> {
    smpl: &'a [u8],
    sm24: Option<&'a [u8]>,
    presets: Vec<(String, Vec<Voice>)>,
}

pub(super) fn parse<'a>(data: &'a [u8], report: &mut Report) -> Result<Bank<'a>> {
    if data.len() < 12 || &data[..4] != b"RIFF" || &data[8..12] != b"sfbk" {
        return Err(bad("Expected RIFF sfbk"));
    }
    let lists = chunks(
        data.get(12..8 + u32le(&data[4..]) as usize)
            .ok_or_else(|| bad("Invalid bank length"))?,
        true,
    )?;
    let audio = chunks(chunk(&lists, b"sdta")?, false)?;
    let smpl = chunk(&audio, b"smpl")?;
    let sm24 = audio.get(b"sm24").copied();
    if !smpl.len().is_multiple_of(2) || sm24.is_some_and(|b| b.len() < smpl.len() / 2) {
        return Err(bad("Invalid sample pool"));
    }
    let hydra = chunks(chunk(&lists, b"pdta")?, false)?;
    let phdr = records::<38>(&hydra, b"phdr")?;
    let inst = records::<22>(&hydra, b"inst")?;
    let shdr = records::<46>(&hydra, b"shdr")?;
    let pr = Level {
        bags: records(&hydra, b"pbag")?,
        gens: records(&hydra, b"pgen")?,
        mods: records(&hydra, b"pmod")?,
        link: 41,
    };
    let ins = Level {
        bags: records(&hydra, b"ibag")?,
        gens: records(&hydra, b"igen")?,
        mods: records(&hydra, b"imod")?,
        link: 53,
    };
    if phdr.len() > 513 {
        return Err(bad("Too many presets"));
    }
    let mut presets = Vec::new();
    let mut cache = BTreeMap::new();
    let mut count = 0;
    for pair in phdr.windows(2) {
        let label = format!(
            "{} [{}:{}]",
            name(&pair[0]),
            u16le(&pair[0][22..]),
            u16le(&pair[0][20..])
        );
        let mut voices = Vec::new();
        let bag = |n: usize| usize::from(u16le(&pair[n][24..]));
        for (index, zone) in pr.zones(bag(0)..bag(1), report)? {
            if index + 1 >= inst.len() {
                return Err(bad("Invalid instrument index"));
            }
            if let std::collections::btree_map::Entry::Vacant(slot) = cache.entry(index) {
                let bag = |n: usize| usize::from(u16le(&inst[n][20..]));
                slot.insert(ins.zones(bag(index)..bag(index + 1), report)?);
            }
            for (sample, local) in &cache[&index] {
                count += 1;
                if count > 65536 || *sample + 1 >= shdr.len() {
                    return Err(bad("Bad sample index or too many regions"));
                }
                if let Some(v) = voice(&zone, local, &shdr[*sample], smpl.len() / 2)? {
                    voices.push(v);
                }
            }
        }
        if !voices.is_empty() {
            presets.push((label, voices));
        }
    }
    if presets.is_empty() {
        return Err(bad("No playable regions"));
    }
    Ok(Bank {
        smpl,
        sm24,
        presets,
    })
}

pub(super) fn load(ctx: &mut Import<'_>, data: &[u8]) -> Result<()> {
    let bank = parse(data, &mut ctx.report)?;
    let mut cache = BTreeMap::<(usize, usize, u32), Sample>::new();
    let mut frames = 0;
    for (name, voices) in bank.presets {
        let mut regions = Vec::new();
        for v in voices {
            let key = (v.start, v.end, v.rate);
            if let std::collections::btree_map::Entry::Vacant(slot) = cache.entry(key) {
                frames += v.end - v.start;
                if frames > 64 * 1024 * 1024 {
                    return Err(bad("Sample bank too large"));
                }
                let pcm = (v.start..v.end)
                    .map(|k| {
                        let high = i32::from(u16le(&bank.smpl[2 * k..]) as i16);
                        let low = i32::from(bank.sm24.map_or(0, |x| x[k]));
                        [((high * 256 + low) as f32) / 8388608.; 2]
                    })
                    .collect();
                let sample = ctx.sample(v.name, ctx.original.clone(), v.rate, pcm)?;
                slot.insert(sample);
            }
            let mut r = v.region;
            cache[&key].bind(&mut r, ctx.project.sample_rate)?;
            regions.push(r);
        }
        ctx.track(
            &name,
            Some(Device {
                kind: "sampler".into(),
                regions,
                ..Default::default()
            }),
            "sampler",
        );
    }
    Ok(())
}
