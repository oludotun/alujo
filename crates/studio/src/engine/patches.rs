//! Factory voices. The original ten and their legacy modifiers stay bit stable.
//! Patch values are defaults, below device overrides and automation.
const CORE: [&str; 10] = [
    "bass", "lead", "pad", "pluck", "keys", "organ", "bell", "brass", "string", "flute",
];
type Settings = &'static [(&'static str, f64)];
macro_rules! patches{
    ($($name:literal => {$($key:ident:$value:expr),*}),* $(,)?)=>{
        const PATCHES:&[(&str,Settings)]=&[$(($name,&[$((stringify!($key),$value as f64)),*])),*];
    }
}
patches! {
    "felt" => {shape:3,osc2_shape:0,osc2_semitones:19,osc2_level:0.11,attack_ms:17,decay_ms:260,sustain_db:-13,release_ms:280,noise:0.016,pink:1,cutoff:1700,gain_db:9.04},
    "tines" => {shape:0,osc2_shape:0,osc2_semitones:27.86,osc2_level:0.34,decay_ms:220,sustain_db:-8,filter_depth:2,filter_decay_ms:90,cutoff:1200,gain_db:4.11},
    "clavinet" => {shape:2,pulse_width:0.19,osc2_shape:1,osc2_semitones:12,filter_depth:3,cutoff:730,resonance:1.3,decay_ms:130,sustain_db:-11,release_ms:48,drive:1.45,gain_db:7.66},
    "reed" => {shape:2,pulse_width:0.49,osc2_shape:3,osc2_semitones:19,osc2_level:0.09,attack_ms:21,noise:0.018,cutoff:2600,lfo1_hz:5.7,lfo1_depth:0.075,gain_db:-0.38},
    "vibraphone" => {shape:0,osc2_shape:0,osc2_semitones:24,osc2_level:0.14,attack_ms:1,decay_ms:430,sustain_db:-8,release_ms:1090,lfo1_dest:2,lfo1_depth:0.27,lfo1_hz:5.2,gain_db:3.95},
    "gamelan" => {shape:0,osc2_shape:0,osc2_semitones:17.5,osc2_level:0.54,unison:2,detune:6,decay_ms:255,sustain_db:-13,release_ms:740,gain_db:11.73},
    "woodblock" => {shape:3,osc2_shape:0,osc2_semitones:22.4,osc2_level:0.29,attack_ms:1,decay_ms:125,sustain_db:-17,release_ms:42,filter_depth:3,filter_decay_ms:50,cutoff:680,gain_db:12.93},
    "harpsichord" => {shape:1,osc2_shape:2,osc2_pulse_width:0.18,osc2_semitones:12.08,osc2_level:0.37,attack_ms:1,decay_ms:260,sustain_db:-10,release_ms:39,cutoff:9600,gain_db:5.74},
    "nylon" => {shape:3,osc2_shape:2,osc2_pulse_width:0.23,osc2_semitones:0.04,attack_ms:3,decay_ms:300,sustain_db:-9,release_ms:107,cutoff:610,filter_depth:3,filter_decay_ms:86,gain_db:5.2},
    "dulcimer" => {shape:2,pulse_width:0.29,osc2_shape:1,osc2_semitones:19.02,unison:3,detune:8,attack_ms:1,decay_ms:260,sustain_db:-9,release_ms:430,gain_db:11.31},
    "contrabow" => {shape:1,osc2_shape:1,osc2_semitones:-12.04,osc2_level:0.4,noise:0.035,pink:1,attack_ms:64,cutoff:1160,resonance:1.2,lfo1_depth:0.07,gain_db:-0.98},
    "rubber" => {shape:1,osc2_shape:2,osc2_semitones:-12,osc2_level:0.36,cutoff:320,resonance:1.9,filter_depth:3,filter_decay_ms:143,slope:24,drive:1.4,release_ms:62,gain_db:-5.34},
    "submarine" => {shape:0,osc2_shape:3,osc2_level:0.12,sub_level:0.42,glide_ms:38,mono:1,cutoff:950,attack_ms:12,release_ms:89,gain_db:-0.95},
    "acid" => {shape:2,pulse_width:0.39,osc2_level:0,drive:2,cutoff:460,resonance:2.7,filter_depth:3.4,filter_decay_ms:105,glide_ms:26,mono:1,gain_db:-4.53},
    "fuzz" => {shape:1,osc2_shape:2,osc2_semitones:-12,osc2_level:0.56,sub_level:0.18,drive:3.3,cutoff:1630,slope:24,attack_ms:7,gain_db:-3.15},
    "hollow" => {shape:2,pulse_width:0.5,osc2_shape:0,osc2_semitones:-12,level:0.46,osc2_level:0.55,cutoff:1070,lfo1_dest:1,lfo1_depth:0.67,lfo1_beats:2,gain_db:1.29},
    "whistle" => {shape:0,osc2_shape:0,osc2_semitones:12,osc2_level:0.045,noise:0.035,attack_ms:29,glide_ms:40,mono:1,lfo1_hz:5.8,lfo1_depth:0.12,gain_db:-0.03},
    "horn" => {shape:1,osc2_shape:3,osc2_semitones:0,osc2_level:0.43,filter_attack_ms:110,filter_depth:2,filter_decay_ms:520,cutoff:810,attack_ms:44,resonance:1.14,gain_db:-3.24},
    "oboe" => {shape:2,pulse_width:0.31,osc2_shape:1,osc2_semitones:12.03,osc2_level:0.42,noise:0.023,cutoff:2260,resonance:2.1,attack_ms:26,lfo1_hz:5.2,lfo1_depth:0.09,gain_db:-2.11},
    "harmonica" => {shape:2,pulse_width:0.42,osc2_shape:1,osc2_semitones:7.03,osc2_level:0.24,attack_ms:37,noise:0.025,lfo1_dest:2,lfo1_hz:4.6,lfo1_depth:0.17,gain_db:-0.82},
    "choir" => {shape:1,osc2_shape:2,osc2_semitones:12.04,unison:4,detune:11,attack_ms:170,release_ms:795,cutoff:1550,resonance:1.6,lfo1_hz:4.9,lfo1_depth:0.09,gain_db:7.48},
    "aurora" => {shape:3,osc2_shape:0,osc2_semitones:19.02,osc2_level:0.48,unison:3,detune:7,attack_ms:310,release_ms:1450,lfo1_dest:2,lfo1_depth:0.21,lfo1_beats:4,gain_db:5.06},
    "tide" => {shape:1,osc2_shape:3,osc2_semitones:-12,osc2_level:0.51,attack_ms:191,release_ms:1020,noise:0.08,pink:1,cutoff:850,lfo1_dest:1,lfo1_beats:8,lfo1_depth:1.4,gain_db:-1.35},
    "haze" => {shape:2,pulse_width:0.22,osc2_shape:3,osc2_semitones:7,unison:5,detune:16,attack_ms:235,release_ms:1300,cutoff:1420,drive:1.5,gain_db:6.96},
    "glass" => {shape:0,osc2_shape:0,osc2_semitones:31.13,osc2_level:0.18,unison:2,detune:4,attack_ms:68,release_ms:1210,lfo1_dest:2,lfo1_hz:2.2,lfo1_depth:0.12,gain_db:4.66},
    "scanner" => {shape:1,osc2_shape:2,osc2_semitones:0.11,lfo1_shape:1,lfo1_dest:1,lfo1_depth:1.7,lfo1_beats:0.5,cutoff:1140,resonance:1.7,gain_db:-1.37},
    "tremolo" => {shape:3,osc2_shape:3,osc2_semitones:12.1,osc2_level:0.34,lfo1_dest:2,lfo1_depth:0.62,lfo1_beats:0.5,lfo1_shape:3,attack_ms:13,gain_db:-0.9},
    "arcade" => {shape:2,pulse_width:0.125,osc2_shape:2,osc2_semitones:12,osc2_pulse_width:0.5,osc2_level:0.24,cutoff:8700,release_ms:25,lfo1_dest:2,lfo1_depth:0.28,lfo1_shape:2,lfo1_beats:0.25,gain_db:0.18},
    "ribbon" => {shape:1,osc2_shape:1,osc2_semitones:-0.09,osc2_level:0.48,mono:1,glide_ms:75,unison:3,detune:5,lfo1_hz:6,lfo1_depth:0.11,drive:1.6,gain_db:3.01},
    "spark" => {shape:0,osc2_shape:1,osc2_semitones:24.05,osc2_level:0.25,attack_ms:3,decay_ms:165,sustain_db:-8,lfo1_dest:2,lfo1_depth:0.37,lfo1_beats:0.333333,lfo2_depth:0.06,gain_db:4.2}
}
pub(super) fn defaults(name: &str) -> Settings {
    PATCHES
        .iter()
        .find(|(k, _)| *k == name)
        .map_or(&[], |&(_, v)| v)
}
pub fn presets() -> Vec<String> {
    CORE.into_iter()
        .chain(PATCHES.iter().map(|&(k, _)| k))
        .map(str::to_owned)
        .collect()
}
pub fn has_preset(name: &str) -> bool {
    CORE.contains(&name)
        || !defaults(name).is_empty()
        || name.split_once(' ').is_some_and(|(flavour, base)| {
            matches!(flavour, "bright" | "dark" | "soft") && CORE.contains(&base)
        })
}
