use crate::{Error, Result};
use alujo_time::{Curve, MicroBpm, PPQ, TempoMap, TempoPoint, Tick};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub type Map<T> = BTreeMap<String, T>;

macro_rules! record {
    ($name:ident { $($(#[$attr:meta])* $key:ident : $ty:ty = $val:expr),* $(,)? }) => {
        #[derive(Debug,Clone,Serialize,Deserialize,PartialEq,schemars::JsonSchema)]
        #[serde(default,deny_unknown_fields)]
        pub struct $name {$($(#[$attr])* pub $key:$ty,)*}
        impl Default for $name{
            fn default()->Self { Self{$($key:$val,)*} }
        }
    };
}
// Missing fields preserve the original journal representation and mix.
fn legacy_law(s: &str) -> bool {
    s == "legacy"
}
fn default_pan_mode(s: &str) -> bool {
    s == "balance"
}
fn hard_right(v: &f64) -> bool {
    *v == 1.
}
// Clocks and edits always use MicroBpm. Preserve sub-micro decimal bits
// from earlier MIDI imports solely for journal preconditions and hashes.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(from = "TempoWire", into = "TempoWire")]
#[schemars(with = "TempoWire")]
pub struct Tempo {
    pub at: i64,
    pub bpm: MicroBpm,
    pub linear: bool,
    #[doc(hidden)]
    pub original_bpm_bits: Option<u64>,
}
#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(rename = "Tempo")]
struct TempoWire {
    at: i64,
    bpm: f64,
    linear: bool,
}
impl Default for TempoWire {
    fn default() -> Self {
        Self {
            at: 0,
            bpm: 120.,
            linear: false,
        }
    }
}
impl Default for Tempo {
    fn default() -> Self {
        TempoWire::default().into()
    }
}
impl From<TempoWire> for Tempo {
    fn from(w: TempoWire) -> Self {
        let bpm = MicroBpm::from_bpm(w.bpm);
        Self {
            at: w.at,
            bpm,
            linear: w.linear,
            original_bpm_bits: (bpm.as_bpm() != w.bpm).then_some(w.bpm.to_bits()),
        }
    }
}
impl From<Tempo> for TempoWire {
    fn from(t: Tempo) -> Self {
        let bpm = t
            .original_bpm_bits
            .map(f64::from_bits)
            .filter(|v| v.is_finite() && MicroBpm::from_bpm(*v) == t.bpm)
            .unwrap_or(t.bpm.as_bpm());
        Self {
            at: t.at,
            bpm,
            linear: t.linear,
        }
    }
}
#[test]
fn old_midi_tempo_replays_with_original_digest_until_changed() {
    let legacy = serde_json::json!({"at":0,"bpm":60_000_000.0/473_621.0,"linear":true});
    let mut t: Tempo = serde_json::from_value(legacy.clone()).unwrap();
    assert_ne!(legacy["bpm"], t.bpm.as_bpm());
    assert_eq!(serde_json::json!(&t), legacy);
    t.bpm = MicroBpm(115_500_000);
    assert_eq!(serde_json::json!(t)["bpm"], 115.5);
}
record!(Meter {
    at: i64 = 0,
    numerator: u8 = 4,
    denominator: u8 = 4
});
record!(Key {
    at: i64 = 0,
    tonic: u8 = 0,
    scale: String = "major".into()
});
record!(Chord{ at:i64=0,length:i64=PPQ*4,root:u8=0,quality:String="major".into(),bass:Option<u8> =None,extensions:Vec<u8> =vec![] });
record!(Section {
    name: String = String::new(),
    at: i64 = 0,
    length: i64 = PPQ * 4
});
record!(Marker {
    name: String = String::new(),
    at: i64 = 0
});
record!(Track{
    name:String=String::new(),kind:String="instrument".into(),role:String=String::new(),
    order:String=String::new(), color:String=String::new(),output:String="master".into(),
    chain:Vec<String> =vec![], gain_db:f64=0.,pan:f64=0., mute:bool=false,solo:bool=false,solo_safe:bool=false,
    #[serde(skip_serializing_if="default_pan_mode")] pan_mode:String="balance".into(),
    #[serde(skip_serializing_if="hard_right")] pan_right:f64=1.,
    parent:Option<String> =None,armed:bool=false,monitor:String="off".into(),channels:u8=2
});
record!(AudioEdit{
    #[serde(skip_serializing_if="Option::is_none")] fade_trim:Option<[i64;2]> =None,
    invert:bool=false,shape:u8=0,line:Vec<Point> =vec![],delay:u32=0,
    group:String=String::new(),take:u32=0,lane:bool=false
});
fn zero_cents(x: &i32) -> bool {
    *x == 0
}
fn disabled(x: &bool) -> bool {
    !*x
}
record!(Warp{
    #[serde(skip_serializing_if="zero_cents")] pitch_cents:i32=0,
    #[serde(skip_serializing_if="zero_cents")] formant_cents:i32=0,
    #[serde(skip_serializing_if="disabled")] preserve_formants:bool=false,
    #[serde(skip_serializing_if="disabled")] transients:bool=false,
    #[serde(skip_serializing_if="Vec::is_empty")] ticks:Vec<i64> =vec![],
    mode:String="resample".into(),markers:Vec<[usize;2]> =vec![]
});
impl Warp {
    /// Tick anchors are relative to the untrimmed clip start. Empty ticks
    /// preserve the frame-locked interpretation of earlier project files.
    pub fn resolve(&self, map: &TempoMap, origin: i64) -> Result<Self> {
        let mut w = self.clone();
        if !w.ticks.is_empty() {
            if w.ticks.len() != w.markers.len() {
                return Err(Error::new("E_RANGE", "warp", "Missing marker ticks"));
            }
            let start = map.frame_at(Tick(origin)).0;
            for (pair, &tick) in w.markers.iter_mut().zip(&w.ticks) {
                pair[1] =
                    (map.frame_at(Tick(origin.saturating_add(tick))).0 - start).max(0) as usize;
            }
            if w.markers.windows(2).any(|m| m[0][1] >= m[1][1])
                || w.markers.last().is_none_or(|m| m[1] > 67_108_864)
            {
                return Err(Error::new(
                    "E_RANGE",
                    "warp",
                    "Tempo collapses adjacent markers or exceeds the stretch limit",
                ));
            }
            w.ticks.clear();
        }
        Ok(w)
    }
    pub fn destination(&self, frame: usize) -> usize {
        let i = self.markers.partition_point(|m| m[0] <= frame);
        if i == 0 {
            return 0;
        }
        let [a, b] = self.markers[i - 1];
        let Some(&[x, y]) = self.markers.get(i) else {
            return b;
        };
        b + (((frame - a) as u64 * (y - b) as u64 + (x - a) as u64 / 2) / (x - a) as u64) as usize
    }
}
// All positions are relative to the first frame of the clip (before delay).
record!(EnvelopeFrames{
    start:i64=0,end:i64=0,fade_in:i64=0,fade_out:i64=0,line:Vec<i64> =vec![]
});
record!(Clip{
    #[serde(skip_serializing_if="Option::is_none")] envelope_frames:Option<EnvelopeFrames> =None,
    // Elapsed output frames before this trim, including any placement delay.
    // A relocated take must not reinterpret its source through the new tempo.
    #[serde(skip_serializing_if="Option::is_none")] elapsed_frames:Option<i64> =None,
    #[serde(skip_serializing_if="Option::is_none")] audio:Option<AudioEdit> =None,
    track:String=String::new(), content:String=String::new(),at:i64=0,length:i64=PPQ*4,
    offset:i64=0,loop_ticks:Option<i64> =None, gain_db:f64=0.,transpose:i32=0,
    fade_in:i64=0,fade_out:i64=0,mute:bool=false,name:String=String::new()
});
impl Clip {
    /// Freeze the original envelope timing before cutting through a changing
    /// tempo map. The original tick controls remain editable.
    pub fn pin_envelope(&mut self, map: &TempoMap) {
        if self.envelope_frames.is_some()
            || (self.fade_in == 0
                && self.fade_out == 0
                && self.audio.as_ref().is_none_or(|a| a.line.is_empty()))
        {
            return;
        }
        let [left, right] = self
            .audio
            .as_ref()
            .and_then(|a| a.fade_trim)
            .unwrap_or_default();
        let start = self.at - left;
        let end = self.at + self.length + right;
        let frame = |t| map.frame_at(Tick(t)).0 - map.frame_at(Tick(self.at)).0;
        self.envelope_frames = Some(EnvelopeFrames {
            start: frame(start),
            end: frame(end),
            fade_in: frame(start + self.fade_in.min(end - start)) - frame(start),
            fade_out: frame(end) - frame(end - self.fade_out.min(end - start)),
            line: self
                .audio
                .iter()
                .flat_map(|a| &a.line)
                .map(|q| frame(self.at + q.at))
                .collect(),
        });
    }
    /// Frame offset in the current cycle, before delay and playback rate.
    pub fn elapsed(&self, map: &TempoMap, tick: i64) -> i64 {
        self.elapsed_in(map, tick, true)
    }
    pub fn elapsed_in(&self, map: &TempoMap, tick: i64, frame_locked: bool) -> i64 {
        let start = self.at - self.loop_ticks.map_or(self.offset, |l| self.offset % l);
        let base = self
            .loop_ticks
            .map_or(start, |l| start + (tick - start).div_euclid(l) * l);
        let frame = |at| map.frame_at(Tick(at)).0;
        if frame_locked
            && base == start
            && let Some(frames) = self.elapsed_frames
        {
            return frames + frame(tick) - frame(self.at);
        }
        frame(tick) - frame(base)
    }
    pub fn section_in(&self, map: &TempoMap, a: i64, b: i64) -> Self {
        let mut piece = self.section(a, b);
        if let Some(mut env) = self.envelope_frames.clone() {
            let delta = map.frame_at(Tick(a)).0 - map.frame_at(Tick(self.at)).0;
            env.start -= delta;
            env.end -= delta;
            for pt in &mut env.line {
                *pt -= delta;
            }
            piece.envelope_frames = Some(env);
        }
        if self.elapsed_frames.is_some() {
            piece.elapsed_frames = Some(self.elapsed(map, a));
        }
        piece
    }
    /// Split without restarting the original fades or moving envelope anchors.
    pub fn section(&self, a: i64, b: i64) -> Self {
        let mut piece = self.clone();
        let left = a - self.at;
        let right = self.at + self.length - b;
        piece.at = a;
        piece.offset += left;
        if left != 0 {
            piece.elapsed_frames = None;
            piece.envelope_frames = None;
        }
        piece.length = b - a;
        if self.fade_in > 0 || self.fade_out > 0 {
            let audio = piece.audio.get_or_insert_default();
            let trim = audio.fade_trim.get_or_insert([0, 0]);
            trim[0] += left;
            trim[1] += right;
        }
        if let Some(audio) = piece.audio.as_mut() {
            for pt in &mut audio.line {
                pt.at -= left;
            }
        }
        piece
    }
}
record!(Content{
    #[serde(skip_serializing_if="Option::is_none")] warp:Option<Warp> =None,
    notes:Map<Note> =Map::new(),asset:Option<String> =None,reverse:bool=false,start_frame:usize=0,
    end_frame:Option<usize> =None,cc:Map<Vec<Point>> =Map::new()
});
impl Content {
    pub fn frame_locked(&self) -> bool {
        self.asset.is_some() && self.warp.as_ref().is_none_or(|w| w.ticks.is_empty())
    }
}
record!(Note{
    at:i64=0,length:i64=PPQ,key:u8=60,detune_cents:f64=0.,velocity:f64=96./127.,
    release_velocity:f64=0.,chance:f64=1.,mute:bool=false,expr:Map<Vec<Point>> =Map::new()
});
impl Note {
    /// Local onset used by playback, comments and timeline inspection.
    pub fn attack(&self) -> i64 {
        let shift = |k: &str| {
            self.expr
                .get(k)
                .and_then(|v| v.first())
                .map_or(0, |v| (v.value as i64).clamp(-1_000_000, 1_000_000))
        };
        self.at
            .saturating_add(shift("timing"))
            .saturating_add(shift("humanise"))
            .max(0)
    }
}
record!(Region{
    keytrack:f64=100.,loop_sustain:bool=false,vel_tune:f64=0.,
    vel_gain_db:f64=0., wheel_gain_db:f64=0., wheel_tune:f64=0.,
    asset:String=String::new(),lo:u8=0,hi:u8=127,vel_lo:u8=0,vel_hi:u8=127,
    root:u8=60,tune:f64=0.,gain_db:f64=0.,pan:f64=0.,round_robin:u16=0,
    loop_start:Option<usize> =None,loop_end:Option<usize> =None,start:usize=0,end:Option<usize> =None,
    attack_ms:f64=0.,release_ms:f64=40.,decay_ms:f64=200.,sustain:f64=1.,choke:u8=0,
    cutoff:f64=20000.,drive:f64=0.,bus:Option<String> =None
});
// Only local scan records can resolve an executable. Projects store identities and hashes.
record!(PluginRef{
    #[serde(skip_serializing_if="disabled")]instrument:bool=false,
    #[serde(skip_serializing_if="zero")]bus:u32=0,
    format:String=String::new(),id:String=String::new(),name:String=String::new(),
    binary:String=String::new(),state:Option<String> =None
});
record!(Freeze {
    key: String = String::new(),
    pcm: String = String::new()
});

fn zero(v: &u32) -> bool {
    *v == 0
}
record!(Pins {
    input: u32 = 0,
    output: u32 = 0,
    mid_side: bool = false
});
record!(Device{
    #[serde(skip_serializing_if="Option::is_none")]pins:Option<Pins> =None,
    #[serde(skip_serializing_if="Option::is_none")] frozen:Option<Freeze> =None,
    #[serde(skip_serializing_if="disabled")] buffered:bool=false,
    #[serde(skip_serializing_if="zero")] latency:u32=0,

    #[serde(skip_serializing_if="Option::is_none")]
    plugin:Option<PluginRef> =None,
    kind:String="synth".into(),params:Map<f64> =Map::new(),bypass:bool=false,sidechain:Option<String> =None,
    preset:Option<String> =None,regions:Vec<Region> =vec![]
});
record!(Send {
    #[serde(skip_serializing_if = "zero")]
    source_pair: u32 = 0,
    #[serde(skip_serializing_if = "zero")]
    target_pair: u32 = 0,
    #[serde(skip_serializing_if = "disabled")]
    before_fx: bool = false,
    from: String = String::new(),
    to: String = String::new(),
    gain_db: f64 = 0.,
    pre: bool = false
});
record!(Point {
    at: i64 = 0,
    value: f64 = 0.
});
record!(Lane{target:String=String::new(),param:String=String::new(),points:Vec<Point> =vec![]});
record!(Asset{ name:String=String::new(),frames:usize=0,rate:u32=48000,original:String=String::new(),licence:String="user supplied".into(),tags:Vec<String> =vec![] });
/// One-based bar positions are absolute or counted from a named section.
/// Note identity includes the clip instance, because patterns can be linked.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Anchor {
    Bar {
        bar: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        section: Option<String>,
    },
    Track {
        track: String,
    },
    Note {
        clip: String,
        note: String,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub target: Anchor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub text: String,
    pub resolved: bool,
    pub detached: bool,
}
record!(Project{
    id:String="prj_default".into(),name:String="Untitled".into(),seed:u64=0,sample_rate:u32=48000,
    #[serde(skip_serializing_if="legacy_law")] pan_law:String="legacy".into(),
    length:i64=0,tempo:Vec<Tempo> =vec![Tempo::default()],meter:Vec<Meter> =vec![Meter::default()],
    keys:Vec<Key> =vec![Key::default()],chords:Vec<Chord> =vec![],
    sections:Map<Section> =Map::new(),markers:Map<Marker> =Map::new(),tracks:Map<Track> =Map::new(),
    clips:Map<Clip> =Map::new(),contents:Map<Content> =Map::new(),devices:Map<Device> =Map::new(),
    lanes:Map<Lane> =Map::new(),sends:Map<Send> =Map::new(),assets:Map<Asset> =Map::new(),
    presets:Map<Device> =Map::new(),master:Vec<String> =vec![],origins:Map<serde_json::Value> =Map::new(),
    #[serde(default,skip_serializing_if="Map::is_empty")] pins:Map<Pin> =Map::new(),
    comments:Map<String> =Map::new(),versions:Map<u64> =Map::new()
});
pub fn tempo_at(points: &[Tempo], tick: i64) -> f64 {
    let index = points.partition_point(|t| t.at <= tick).saturating_sub(1);
    let Some(t) = points.get(index) else {
        return 120.;
    };
    let bpm = t.bpm.as_bpm();
    if t.linear
        && let Some(next) = points.get(index + 1)
        && next.at > t.at
    {
        bpm + (next.bpm.as_bpm() - bpm)
            * alujo_dsp::math::wide::clamp((tick - t.at) as f64 / (next.at - t.at) as f64, 0., 1.)
    } else {
        bpm
    }
}
impl Project {
    pub fn bpm_at(&self, tick: i64) -> f64 {
        tempo_at(&self.tempo, tick)
    }
    pub fn tempo_map(&self) -> Result<TempoMap> {
        let points: Vec<_> = self
            .tempo
            .iter()
            .map(|p| TempoPoint {
                at: Tick(p.at),
                bpm: p.bpm,
                curve: if p.linear { Curve::Linear } else { Curve::Step },
            })
            .collect();
        TempoMap::new(self.sample_rate, &points)
            .map_err(|e| Error::new("E_RANGE", "tempo", format!("{e:?}")))
    }
    pub fn end_tick(&self) -> i64 {
        self.clips
            .values()
            .map(|c| c.at.saturating_add(c.length))
            .chain(
                self.sections
                    .values()
                    .map(|s| s.at.saturating_add(s.length)),
            )
            .fold(self.length, i64::max)
    }
    /// Zero-based bar, its first tick and its actual duration. A meter
    /// change before the expected downbeat closes a partial bar.
    pub fn bar_at(&self, tick: i64) -> (i64, i64, i64) {
        let tick = tick.max(0);
        let mut index = 0;
        for (i, m) in self.meter.iter().enumerate() {
            let bar = 4 * PPQ * i64::from(m.numerator.max(1)) / i64::from(m.denominator.max(1));
            let next = self.meter.get(i + 1).map_or(i64::MAX, |v| v.at);
            if tick < next {
                let offset = (tick - m.at) / bar;
                let start = m.at + bar * offset;
                return (index + offset, start, bar.min(next - start));
            }
            index += (next - m.at - 1) / bar + 1;
        }
        (0, 0, PPQ * 4)
    }
    pub fn bar_position(&self, tick: i64) -> f64 {
        let (n, start, len) = self.bar_at(tick);
        n as f64 + (tick - start) as f64 / len as f64
    }
    pub fn bar_tick(&self, position: f64) -> i64 {
        let position = alujo_dsp::math::wide::max(position, 0.);
        let mut n = position as i64;
        let frac = position - n as f64;
        for (i, m) in self.meter.iter().enumerate() {
            let bar = 4 * PPQ * i64::from(m.numerator.max(1)) / i64::from(m.denominator.max(1));
            let next = self.meter.get(i + 1).map_or(i64::MAX, |v| v.at);
            let count = (next - m.at - 1) / bar + 1;
            if n < count {
                let start = m.at + n * bar;
                return start + (frac * bar.min(next - start) as f64 + 0.5) as i64;
            }
            n -= count;
        }
        0
    }
    pub fn musical_position(&self, tick: i64) -> (i64, i64, i64) {
        let (n, start, _) = self.bar_at(tick);
        let unit = self
            .meter
            .iter()
            .rev()
            .find(|m| m.at <= tick)
            .map_or(PPQ, |m| 4 * PPQ / i64::from(m.denominator.max(1)));
        (
            n + 1,
            (tick - start) / unit + 1,
            (tick - start) % unit * 96 / unit,
        )
    }
    pub fn bar_ticks(&self, at: i64) -> i64 {
        let p = self
            .meter
            .iter()
            .rev()
            .find(|m| m.at <= at)
            .cloned()
            .unwrap_or_default();
        4 * PPQ * i64::from(p.numerator) / i64::from(p.denominator.max(1))
    }
}

#[cfg(test)]
mod time_tests {
    use super::*;
    #[test]
    fn bar_changes_and_microtempo() {
        let p = Project {
            meter: vec![
                Meter::default(),
                Meter {
                    at: 8 * PPQ,
                    numerator: 6,
                    denominator: 8,
                },
                Meter {
                    at: 12 * PPQ,
                    numerator: 3,
                    denominator: 4,
                },
            ],
            ..Default::default()
        };
        assert_eq!(p.musical_position(8 * PPQ + 5 * PPQ / 2), (3, 6, 0));
        assert_eq!(p.musical_position(12 * PPQ), (5, 1, 0));
        for tick in (0..PPQ * 20).step_by(137) {
            assert_eq!(p.bar_tick(p.bar_position(tick)), tick)
        }
        let tempo: Tempo = serde_json::from_str(r#"{"bpm":103.1234567}"#).unwrap();
        assert_eq!(tempo.bpm.0, 103123457);
        assert_eq!(serde_json::to_value(tempo).unwrap()["bpm"], 103.1234567);
    }
}
