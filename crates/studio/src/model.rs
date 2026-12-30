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
record!(Tempo {
    at: i64 = 0,
    bpm: f64 = 120.,
    linear: bool = false
});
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
record!(Clip{
    track:String=String::new(), content:String=String::new(),at:i64=0,length:i64=PPQ*4,
    offset:i64=0,loop_ticks:Option<i64> =None, gain_db:f64=0.,transpose:i32=0,
    fade_in:i64=0,fade_out:i64=0,mute:bool=false,name:String=String::new()
});
record!(Content{
    notes:Map<Note> =Map::new(),asset:Option<String> =None,reverse:bool=false,start_frame:usize=0,
    end_frame:Option<usize> =None,cc:Map<Vec<Point>> =Map::new()
});
record!(Note{
    at:i64=0,length:i64=PPQ,key:u8=60,detune_cents:f64=0.,velocity:f64=96./127.,
    release_velocity:f64=0.,chance:f64=1.,mute:bool=false,expr:Map<Vec<Point>> =Map::new()
});
record!(Region{
    keytrack:f64=100.,loop_sustain:bool=false,vel_tune:f64=0.,
    vel_gain_db:f64=0., wheel_gain_db:f64=0., wheel_tune:f64=0.,
    asset:String=String::new(),lo:u8=0,hi:u8=127,vel_lo:u8=0,vel_hi:u8=127,
    root:u8=60,tune:f64=0.,gain_db:f64=0.,pan:f64=0.,round_robin:u16=0,
    loop_start:Option<usize> =None,loop_end:Option<usize> =None,start:usize=0,end:Option<usize> =None,
    attack_ms:f64=0.,release_ms:f64=40.,decay_ms:f64=200.,sustain:f64=1.,choke:u8=0,
    cutoff:f64=20000.,drive:f64=0.,bus:Option<String> =None
});
record!(Device{
    kind:String="synth".into(),params:Map<f64> =Map::new(),bypass:bool=false,sidechain:Option<String> =None,
    preset:Option<String> =None,regions:Vec<Region> =vec![]
});
record!(Send {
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
record!(Project{
    id:String="prj_default".into(),name:String="Untitled".into(),seed:u64=0,sample_rate:u32=48000,
    #[serde(skip_serializing_if="legacy_law")] pan_law:String="legacy".into(),
    length:i64=0,tempo:Vec<Tempo> =vec![Tempo::default()],meter:Vec<Meter> =vec![Meter::default()],
    keys:Vec<Key> =vec![Key::default()],chords:Vec<Chord> =vec![],
    sections:Map<Section> =Map::new(),markers:Map<Marker> =Map::new(),tracks:Map<Track> =Map::new(),
    clips:Map<Clip> =Map::new(),contents:Map<Content> =Map::new(),devices:Map<Device> =Map::new(),
    lanes:Map<Lane> =Map::new(),sends:Map<Send> =Map::new(),assets:Map<Asset> =Map::new(),
    presets:Map<Device> =Map::new(),master:Vec<String> =vec![],origins:Map<serde_json::Value> =Map::new(),
    comments:Map<String> =Map::new(),versions:Map<u64> =Map::new()
});
impl Project {
    pub fn tempo_map(&self) -> Result<TempoMap> {
        let points: Vec<_> = self
            .tempo
            .iter()
            .map(|p| TempoPoint {
                at: Tick(p.at),
                bpm: MicroBpm((p.bpm * 1e6 + 0.5) as i64),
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
