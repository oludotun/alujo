//! Native instrument and insert editor. The selected track owns the chain.
//! Factory values are read from the same preset bank as the audio graph.
use super::*;
use alujo_studio::engine;

const INSERTS: [&str; 9] = [
    "eq",
    "filter",
    "compressor",
    "gate",
    "limiter",
    "delay",
    "reverb",
    "saturator",
    "utility",
];
const SOURCES: [&str; 3] = ["synth", "drums", "sampler"];
struct Parameter {
    key: String,
    init: f64,
    limits: std::ops::RangeInclusive<f64>,
    unit: &'static str,
}
fn parameters(dev: &Device, pad: u8) -> Vec<Parameter> {
    let mut out = vec![];
    let source = match dev.kind.as_str() {
        "synth" => engine::synth_defaults(dev.preset.as_deref().unwrap_or("keys")),
        "drums" => engine::pad_defaults(dev.preset.as_deref().unwrap_or("studio"), pad),
        _ => Map::new(),
    };
    let mut add = |name: &str, init: f64, min: f64, max: f64, unit: &'static str| {
        out.push(Parameter {
            key: name.into(),
            init: source.get(name).copied().unwrap_or(init),
            limits: min..=max,
            unit,
        })
    };
    if INSERTS.contains(&dev.kind.as_str()) {
        let wet = if matches!(dev.kind.as_str(), "reverb" | "delay") {
            0.25
        } else {
            1.
        };
        add("mix", wet, 0., 1., "");
    }
    if matches!(dev.kind.as_str(), "filter" | "compressor" | "gate") {
        add("attack_ms", 6., 0., 3000., " ms");
        add("release_ms", 130., 0., 10000., " ms");
    }
    if matches!(dev.kind.as_str(), "gate" | "compressor") {
        add("threshold_db", -18., -100., 12., " dB");
        add("lookahead_ms", 0., 0., 10., " ms");
    }
    if matches!(dev.kind.as_str(), "filter" | "synth") {
        add("cutoff", 2000., 10., 24000., " Hz");
        add("resonance", 0.707, 0.1, 20., "");
        add("mode", 0., 0., 3., "");
        add("slope", 12., 12., 24., " dB/oct");
        add("drive", 0., 0., 20., "");
    }
    match dev.kind.as_str() {
        "synth" => {
            add("gain_db", 0., -96., 24., " dB");
            add("mono", 0., 0., 1., "");
            add("tune", 0., -48., 48., " st");
            add("unison", 1., 1., 7., " voices");
            add("detune", 9., 0., 100., " ct");
            add("glide_ms", 0., 0., 5000., " ms");
            add("width", 0.65, 0., 1., "");
            add("key_follow", 0.35, -2., 2., "");
            add("filter_depth", 0., -10., 10., " oct");
            add("noise", 0., 0., 1., "");
            add("pink", 0., 0., 1., "");
            for prefix in ["", "filter_"] {
                add(&format!("{prefix}attack_ms"), 0., 0., 10000., " ms");
                add(&format!("{prefix}decay_ms"), 0., 0., 10000., " ms");
                add(&format!("{prefix}sustain_db"), 0., -96., 0., " dB");
                add(&format!("{prefix}release_ms"), 0., 0., 10000., " ms");
            }
            for prefix in ["", "osc2_", "sub_"] {
                add(&format!("{prefix}shape"), 0., 0., 3., "");
                add(&format!("{prefix}level"), 0., 0., 1., "");
                add(&format!("{prefix}pulse_width"), 0.5, 0.02, 0.98, "");
                add(&format!("{prefix}octave"), 0., -6., 6., "");
                add(&format!("{prefix}semitones"), 0., -48., 48., " st");
                add(&format!("{prefix}cents"), 0., -100., 100., " ct");
            }
            for i in 1..=2 {
                add(&format!("lfo{i}_hz"), 4., 0.01, 100., " Hz");
                add(&format!("lfo{i}_beats"), 0., 0., 32., " beats");
                add(&format!("lfo{i}_phase"), 0., 0., 1., "");
                add(&format!("lfo{i}_retrigger"), 1., 0., 1., "");
                add(&format!("lfo{i}_shape"), 0., 0., 3., "");
                add(&format!("lfo{i}_depth"), 0., -48., 48., "");
                add(&format!("lfo{i}_dest"), 0., 0., 2., "");
            }
        }
        "drums" => {
            for (suffix, lo, hi, unit) in [
                ("tune", -48., 48., " st"),
                ("decay_ms", 8., 10000., " ms"),
                ("cutoff", 10., 24000., " Hz"),
                ("drive", 0., 24., ""),
                ("pan", -1., 1., ""),
                ("choke", 0., 255., ""),
            ] {
                add(&format!("pad{pad}_{suffix}"), 0., lo, hi, unit);
            }
        }
        "eq" => {
            for (i, hz) in [60., 120., 250., 500., 1000., 2500., 5000., 11000.]
                .into_iter()
                .enumerate()
            {
                let band = format!("band{}", i + 1);
                add(&format!("{band}_hz"), hz, 10., 24000., " Hz");
                add(&format!("{band}_db"), 0., -30., 30., " dB");
                add(&format!("{band}_q"), 0.9, 0.1, 30., "");
                add(&format!("{band}_type"), 0., 0., 2., "");
            }
        }
        "filter" => add("follow", 0., -10., 10., " oct"),
        "compressor" => {
            add("ratio", 4., 1., 100., "");
            add("knee_db", 3., 0., 40., " dB");
            add("makeup_db", 0., -24., 36., " dB");
            add("rms", 0., 0., 1., "");
            add("sidechain_hz", 0., 0., 20000., " Hz");
        }
        "gate" => {
            add("hysteresis_db", 3., 0., 36., " dB");
            add("hold_ms", 45., 0., 3000., " ms");
            add("range_db", -72., -144., 0., " dB");
        }
        "limiter" => {
            add("ceiling_db", -1., -60., 0., " dB");
            add("release_ms", 130., 0., 3000., " ms");
        }
        "delay" => {
            add("delay_ms", 300., 0., 4000., " ms");
            add("beats", 0., 0., 32., " beats");
            add("feedback", 0.4, -0.995, 0.995, "");
            add("ping_pong", 0., 0., 1., "");
            add("cutoff", 7000., 10., 24000., " Hz");
            add("drive", 0., 0., 20., "");
            add("mod_ms", 0., 0., 200., " ms");
            add("mod_hz", 0.23, 0., 25., " Hz");
        }
        "reverb" => {
            add("size", 1., 0.2, 3., "");
            add("decay_s", 1.6, 0.01, 60., " s");
            add(
                "high_decay_s",
                0.6 * dev.params.get("decay_s").copied().unwrap_or(1.6),
                0.01,
                60.,
                " s",
            );
            add("mod_ms", 0.25, 0., 2., " ms");
        }
        "saturator" => {
            add("drive", 2., 0., 40., "");
            add("tone", 15000., 10., 24000., " Hz");
            add("curve", 0., 0., 3., "");
        }
        "utility" => {
            add("gain_db", 0., -144., 48., " dB");
            add("pan", 0., -1., 1., "");
            add("width", 1., 0., 2., "");
            add("polarity", 0., 0., 1., "");
            for key in ["invert_l", "invert_r"] {
                add(
                    key,
                    dev.params.get("polarity").copied().unwrap_or(0.),
                    0.,
                    1.,
                    "",
                );
            }
            add("mono_hz", 0., 0., 20000., " Hz");
            add("dc_hz", 0., 0., 20000., " Hz");
        }
        _ => (),
    }
    out
}

pub(super) struct Target {
    pub id: String,
    pub key: String,
    pub title: String,
    pub min: f64,
    pub max: f64,
    pub value: f64,
    pub unit: &'static str,
}
pub(super) fn automation_targets(
    p: &Project,
    track: &str,
    cache: &alujo_desktop::plugins::Catalog,
) -> Vec<Target> {
    let mut targets = vec![];
    let chain = if track == "master" {
        &p.master
    } else if let Some(t) = p.tracks.get(track) {
        for (key, title, min, max, value, unit) in [
            ("gain_db", "Volume", -72., 12., t.gain_db, " dB"),
            ("pan", "Pan", -1., 1., t.pan, ""),
        ] {
            targets.push(Target {
                id: track.into(),
                key: key.into(),
                title: title.into(),
                min,
                max,
                value,
                unit,
            });
        }
        &t.chain
    } else {
        return targets;
    };
    for (index, id) in chain.iter().enumerate() {
        let Some(d) = p.devices.get(id) else { continue };
        if let Some(r) = &d.plugin
            && let Some((_, info)) = alujo_desktop::plugins::find(cache, r)
        {
            for param in &info.params {
                let key = param.id.to_string();
                targets.push(Target {
                    id: id.clone(),
                    title: format!("{} · {}", r.name, param.name),
                    min: param.min,
                    max: param.max,
                    value: d.params.get(&key).copied().unwrap_or(param.default),
                    unit: "",
                    key,
                });
            }
        }
        for param in parameters(d, 36) {
            let key = param.key.as_str();
            // Only controls with per-voice modulation or a continuous insert path.
            if d.kind == "synth" {
                if !matches!(
                    key,
                    "gain_db"
                        | "drive"
                        | "noise"
                        | "filter_depth"
                        | "cutoff"
                        | "resonance"
                        | "tune"
                ) {
                    continue;
                }
            } else if !INSERTS.contains(&d.kind.as_str())
                || key.ends_with("_type")
                || matches!(
                    key,
                    "mode"
                        | "slope"
                        | "lookahead_ms"
                        | "rms"
                        | "polarity"
                        | "invert_l"
                        | "invert_r"
                        | "ping_pong"
                        | "curve"
                )
            {
                continue;
            }
            targets.push(Target {
                id: id.clone(),
                key: key.into(),
                title: format!("{} · {} · {}", index + 1, d.kind, name(key)),
                min: *param.limits.start(),
                max: *param.limits.end(),
                value: d.params.get(key).copied().unwrap_or(param.init),
                unit: param.unit,
            });
        }
    }
    targets
}
fn reset(id: &str, d: &Device, k: &str) -> Value {
    let mut params = d.params.clone();
    params.remove(k);
    json!({"op":"device.update","id":id,"value":{"params":params}})
}
fn param_help(k: &str) -> &'static str {
    match k {
        "shape" | "osc2_shape" | "sub_shape" => "0 sine, 1 saw, 2 pulse, 3 triangle",
        "mode" => "0 low-pass, 1 high-pass, 2 band-pass, 3 notch",
        "slope" => "12 or 24 dB per octave",
        "lfo1_shape" | "lfo2_shape" => "0 sine, 1 ramp, 2 square, 3 triangle",
        "lfo1_dest" | "lfo2_dest" => "0 pitch, 1 cutoff, 2 amplitude",
        "curve" => "0 tanh, 1 clip, 2 rational, 3 sine",
        "lfo1_beats" | "lfo2_beats" | "beats" => "Zero disables tempo sync",
        _ if k.ends_with("_type") => "0 bell, 1 low shelf, 2 high shelf",
        _ => "Drag to adjust or click and type a value",
    }
}

fn name(key: &str) -> String {
    let mut text = match key {
        "lo" => "Lowest key".into(),
        "hi" => "Highest key".into(),
        "vel_lo" => "Min velocity".into(),
        "vel_hi" => "Max velocity".into(),
        "rms" => "RMS detection".into(),
        "dc_hz" => "DC filter".into(),
        "keytrack" => "Key tracking".into(),
        _ => {
            let base = key
                .strip_suffix("_ms")
                .or_else(|| key.strip_suffix("_db"))
                .or_else(|| key.strip_suffix("_hz"))
                .unwrap_or(key);
            let mut label = base.replace('_', " ");
            if key.starts_with("band") {
                label = key
                    .replace("_hz", " frequency")
                    .replace("_db", " gain")
                    .replace('_', " ");
            }
            label
                .replace("lfo", "LFO ")
                .replace("osc2", "Osc 2")
                .replace("vel ", "Velocity ")
                .replace("pad", "Pad ")
        }
    };
    if let Some(initial) = text.get_mut(0..1) {
        initial.make_ascii_uppercase();
    }
    text
}

fn region_value(
    ui: &mut Ui,
    key: &str,
    value: f64,
    limits: std::ops::RangeInclusive<f64>,
    unit: &str,
) -> Option<f64> {
    let label = name(key);
    ui.allocate_ui_with_layout(
        vec2(227., 25.),
        eframe::egui::Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_sized([116., 22.], Label::new(&label).truncate())
                .on_hover_text(&label);
            controls::number(ui, &label, value, limits, unit)
        },
    )
    .inner
}

fn regions(ui: &mut Ui, p: &Project, device: &Device, owner: &str, id: &str) -> Option<Value> {
    let mut values = device.regions.clone();
    let mut remove = None;
    for (i, region) in values.iter_mut().enumerate() {
        let name = p
            .assets
            .get(&region.asset)
            .map_or("Missing sample", |a| a.name.as_str());
        ui.push_id(i, |ui| {
            ui.collapsing(format!("Region {}  ·  {name}", i + 1), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ComboBox::from_label("Sample")
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for (key, asset) in &p.assets {
                                if ui
                                    .selectable_value(&mut region.asset, key.clone(), &asset.name)
                                    .changed()
                                {
                                    region.start = 0;
                                    region.end = None;
                                    region.loop_start = None;
                                    region.loop_end = None;
                                }
                            }
                        });
                    ComboBox::from_label("Output")
                        .selected_text(
                            region
                                .bus
                                .as_ref()
                                .and_then(|k| p.tracks.get(k))
                                .map_or("Current track", |t| t.name.as_str()),
                        )
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut region.bus, None, "Current track");
                            for (k, t) in &p.tracks {
                                if k != owner {
                                    ui.selectable_value(&mut region.bus, Some(k.clone()), &t.name);
                                }
                            }
                        });
                    if ui.button("Reset region").clicked() {
                        *region = Region {
                            asset: region.asset.clone(),
                            ..Default::default()
                        };
                    }
                    if ui.button("Remove region").clicked() {
                        remove = Some(i);
                    }
                });
                let Some(asset) = p.assets.get(&region.asset) else {
                    return;
                };
                let frames = asset.frames;
                ui.horizontal_wrapped(|ui| {
                    macro_rules! num {
                        ($key:ident,$min:expr,$max:expr,$unit:literal) => {
                            if let Some(n) = region_value(
                                ui,
                                stringify!($key),
                                region.$key as f64,
                                $min as f64..=$max as f64,
                                $unit,
                            ) {
                                region.$key = n as _;
                            }
                        };
                    }
                    num!(lo, 0, region.hi, "");
                    num!(hi, region.lo, 127, "");
                    num!(root, 0, 127, "");
                    num!(vel_lo, 0, region.vel_hi, "");
                    num!(vel_hi, region.vel_lo, 127, "");
                    num!(keytrack, -200, 200, "%");
                    num!(tune, -4800, 4800, " ct");
                    num!(vel_tune, -4800, 4800, " ct");
                    num!(wheel_tune, -4800, 4800, " ct");
                    num!(gain_db, -144, 48, " dB");
                    num!(vel_gain_db, -144, 48, " dB");
                    num!(wheel_gain_db, -144, 48, " dB");
                    num!(pan, -1, 1, "");
                    num!(round_robin, 0, 65535, "");
                    num!(choke, 0, 255, "");
                    num!(attack_ms, 0, 10000, " ms");
                    num!(decay_ms, 0, 10000, " ms");
                    num!(sustain, 0, 1, "");
                    num!(release_ms, 0, 10000, " ms");
                    num!(cutoff, 10, 24000, " Hz");
                    num!(drive, 0, 20, "");
                    num!(
                        start,
                        0,
                        region.end.unwrap_or(frames).saturating_sub(1),
                        " frames"
                    );
                    if let Some(n) = region_value(
                        ui,
                        "End",
                        region.end.unwrap_or(frames) as f64,
                        (region.start + 1) as f64..=frames as f64,
                        " frames",
                    ) {
                        region.end = if n as usize == frames {
                            None
                        } else {
                            Some(n as usize)
                        };
                    }
                    let mut looping = region.loop_start.is_some();
                    if ui.checkbox(&mut looping, "Loop").changed() {
                        region.loop_start = looping.then_some(region.start);
                        region.loop_end = looping.then_some(region.end.unwrap_or(frames));
                    }
                    if let (Some(a), Some(b)) = (region.loop_start, region.loop_end) {
                        if let Some(n) = region_value(
                            ui,
                            "Loop start",
                            a as f64,
                            0.0..=(b - 1) as f64,
                            " frames",
                        ) {
                            region.loop_start = Some(n as usize);
                        }
                        if let Some(n) = region_value(
                            ui,
                            "Loop end",
                            b as f64,
                            (a + 1) as f64..=frames as f64,
                            " frames",
                        ) {
                            region.loop_end = Some(n as usize);
                        }
                    }
                    ui.checkbox(&mut region.loop_sustain, "Leave loop on release");
                });
            })
        });
    }
    if let Some(i) = remove {
        values.remove(i);
    }
    if p.assets.is_empty() {
        ui.weak("Import a sample to map a region.");
    } else {
        ui.menu_button("Add sample region", |ui| {
            for (key, asset) in &p.assets {
                if ui.button(&asset.name).clicked() {
                    values.push(Region {
                        asset: key.clone(),
                        ..Default::default()
                    });
                    ui.close();
                }
            }
        });
    }
    (values != device.regions)
        .then(|| json!({"op":"device.update","id":id,"value":{"regions":values}}))
}

fn insert(track: &str, id: &str, kind: &str, index: usize) -> Value {
    json!({"op":"device.insert","track":track,"id":id,"index":index,"value":{"kind":kind}})
}
fn chain_controls(
    ui: &mut Ui,
    p: &Project,
    track: &str,
    chain: &[String],
    selected: &mut String,
) -> Option<Value> {
    let mut action = None;
    let contains_source = chain
        .iter()
        .any(|id| SOURCES.contains(&p.devices[id].kind.as_str()));
    ui.horizontal_wrapped(|ui| {
        ui.strong(p.tracks.get(track).map_or("Master", |t| &t.name));
        for (i, id) in chain.iter().enumerate() {
            let d = &p.devices[id];
            let name = d
                .plugin
                .as_ref()
                .map(|r| &r.name)
                .or(d.preset.as_ref())
                .unwrap_or(&d.kind);
            let label = format!("{}  {}", i + 1, name);
            if ui
                .selectable_label(
                    id == selected,
                    RichText::new(label).color(if d.bypass { DIM } else { FG }),
                )
                .clicked()
            {
                *selected = id.clone();
            }
        }
        ui.menu_button("+ Device", |ui| {
            if p.tracks
                .get(track)
                .is_some_and(|t| matches!(t.kind.as_str(), "instrument" | "midi"))
                && !contains_source
            {
                ui.weak("Instrument");
                for kind in SOURCES {
                    if ui.button(kind).clicked() {
                        *selected = fresh("dev");
                        action = Some(insert(track, selected, kind, 0));
                        ui.close();
                    }
                }
                ui.separator();
            }
            ui.weak("Insert");
            for kind in INSERTS {
                if ui.button(kind).clicked() {
                    *selected = fresh("dev");
                    action = Some(insert(track, selected, kind, chain.len()));
                    ui.close();
                }
            }
        });
    });
    action
}

fn device_controls(
    ui: &mut Ui,
    p: &Project,
    track: &str,
    chain: &[String],
    id: &str,
    d: &Device,
) -> Option<Value> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(MINT, d.kind.to_uppercase());
        let mut bypass = d.bypass;
        if ui.checkbox(&mut bypass, "Bypass").changed() {
            action = Some(json!({"op":"device.update","id":id,"value":{"bypass":bypass}}));
        }
        if matches!(d.kind.as_str(), "compressor" | "gate" | "filter") {
            let mut source = d.sidechain.clone();
            ComboBox::from_label("Sidechain")
                .selected_text(source.as_ref().and_then(|k| p.tracks.get(k)).map_or("Internal", |t| &t.name))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut source, None, "Internal");
                    for (k, t) in &p.tracks {
                        if k != track {
                            ui.selectable_value(&mut source, Some(k.clone()), &t.name);
                        }
                    }
                });
            if source != d.sidechain {
                action = Some(json!({"op":"device.update","id":id,"value":{"sidechain":source}}));
            }
        }
        if matches!(d.kind.as_str(), "synth" | "drums") {
            let names = if d.kind == "synth" { engine::presets() } else { engine::kits() };
            let name = d.preset.as_deref().unwrap_or(if d.kind == "synth" { "keys" } else { "studio" });
            ComboBox::from_label("Preset")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    for n in names {
                        if ui.selectable_label(n == name, &n).clicked() {
                            action = Some(json!({"op":"device.update","id":id,"value":{"preset":n,"params":{}}}));
                        }
                    }
                })
                .response
                .on_hover_text("Changing preset clears the device's parameter overrides");
        }
        let index = chain.iter().position(|k| k == id).unwrap();
        if !SOURCES.contains(&d.kind.as_str()) {
            let can_move_left = index > 0 && !SOURCES.contains(&p.devices[&chain[index - 1]].kind.as_str());
            for (ok, name, pos) in [(can_move_left, "Earlier", index.saturating_sub(1)), (index + 1 < chain.len(), "Later", index + 1)] {
                if ui.add_enabled(ok, Button::new(name)).clicked() {
                    action = Some(json!({"op":"device.move","id":id,"track":track,"index":pos}));
                }
            }
        }
        if d.plugin.is_none() && ui.add_enabled(!d.params.is_empty(), Button::new("Reset all")).on_hover_text("Remove all parameter overrides").clicked() {
            action = Some(json!({"op":"device.update","id":id,"value":{"params":{}}}));
        }
        ui.menu_button("Remove", |ui| {
            ui.label("This also removes the device's automation.");
            if ui.button("Remove device").clicked() {
                action = Some(json!({"op":"device.remove","id":id}));
                ui.close();
            }
        });
    });
    action
}

fn options(key: &str) -> &'static [&'static str] {
    match key {
        "mode" => &["Low-pass", "High-pass", "Band-pass", "Notch"],
        "shape" | "osc2_shape" | "sub_shape" => &["Sine", "Saw", "Pulse", "Triangle"],
        "lfo1_shape" | "lfo2_shape" => &["Sine", "Ramp", "Square", "Triangle"],
        "lfo1_dest" | "lfo2_dest" => &["Pitch", "Cutoff", "Amplitude"],
        "curve" => &["Tanh", "Clip", "Rational", "Sine"],
        "mono" | "ping_pong" | "rms" | "pink" | "polarity" | "invert_l" | "invert_r"
        | "lfo1_retrigger" | "lfo2_retrigger" => &["Off", "On"],
        _ if key.ends_with("_type") => &["Bell", "Low shelf", "High shelf"],
        _ => &[],
    }
}

fn section(kind: &str, key: &str) -> &'static str {
    match kind {
        "synth" => match key {
            "cutoff" => "Voice and filter",
            "attack_ms" => "Envelopes",
            "shape" => "Oscillators",
            "lfo1_hz" => "Modulation",
            _ => "",
        },
        "eq" if key.ends_with("_hz") => "Band",
        _ => "",
    }
}

fn parameter_grid(ui: &mut Ui, d: &Device, id: &str, revision: u64) -> Option<(u64, Value)> {
    let pad_id = ui.scope_id().with("pad");
    let mut pad = ui.data(|m| m.get_temp::<u8>(pad_id)).unwrap_or(36);
    if d.kind == "drums" {
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("MIDI pad");
            ui.add(DragValue::new(&mut pad).range(0..=127))
                .labelled_by(label.id);
            for (key, name) in [
                (36, "Kick"),
                (38, "Snare"),
                (42, "Closed hat"),
                (46, "Open hat"),
            ] {
                ui.selectable_value(&mut pad, key, name);
            }
            ui.data_mut(|m| m.insert_temp(pad_id, pad));
        });
    }
    let mut action = None;
    let columns = (ui.available_width() / 282.).floor().clamp(1., 4.) as usize;
    let list = parameters(d, pad);
    let col_width = ui.available_width() / columns as f32 - 6.;
    ui.spacing_mut().item_spacing.y = 2.;
    ui.spacing_mut().interact_size.y = 21.;
    let mut groups = list.as_slice();
    while let Some(first) = groups.first() {
        let heading = section(&d.kind, &first.key);
        if !heading.is_empty() {
            ui.horizontal(|ui| {
                let title = if d.kind == "eq" {
                    first.key.replace("_hz", "").replace("band", "Band ")
                } else {
                    heading.into()
                };
                ui.add_space(3.);
                ui.label(RichText::new(title).strong().color(MINT));
                let pos = ui.cursor().left_center();
                ui.painter()
                    .hline(pos.x..=ui.max_rect().right(), pos.y, (1., EDGE));
            });
        }
        let cut = groups
            .iter()
            .skip(1)
            .position(|p| !section(&d.kind, &p.key).is_empty())
            .map_or(groups.len(), |i| i + 1);
        let (group, remaining) = groups.split_at(cut);
        groups = remaining;
        for row in group.chunks(columns) {
            ui.horizontal(|ui| {
                for param in row {
                    let k = &param.key;
                    ui.allocate_ui_with_layout(vec2(col_width, 23.), eframe::egui::Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_width(col_width);
                        ui.push_id(k, |ui| {
                            let value = d.params.get(k).copied().unwrap_or(param.init);
                            let label = name(k);
                            let choices = options(k);
                            let width = (col_width - 125.).max(50.);
                            ui.allocate_ui_with_layout(vec2(width, 22.), eframe::egui::Layout::left_to_right(Align::Center), |ui| {
                                ui.set_min_width(width);
                                ui.add_space(3.);
                                let hint = format!("{label} ({k})\n{}", param_help(k));
                                if choices.is_empty() {
                                    ui.add(Label::new(&label).truncate()).on_hover_text(hint);
                                } else {
                                    let choice = choices.get(value as usize).copied().unwrap_or("Custom");
                                    ui.menu_button(format!("{label} · {choice}"), |ui| {
                                        for (index, name) in choices.iter().enumerate() {
                                            if ui.selectable_label(index as f64 == value, *name).clicked() {
                                                action = Some((revision, json!({"op":"param.set","id":id,"param":k,"value":index as f64})));
                                                ui.close();
                                            }
                                        }
                                    })
                                    .response
                                    .on_hover_text(hint);
                                }
                            });
                            let field = ui.next_auto_id();
                            let base = field.with("edit_revision");
                            let result = controls::number(ui, &label, value, param.limits.clone(), param.unit);
                            let pinned = ui.data(|m| m.get_temp::<u64>(base)).unwrap_or(revision);
                            if let Some(v) = result {
                                let value = if k == "slope" {
                                    if v < 18. { 12. } else { 24. }
                                } else if !choices.is_empty() || k == "unison" || k.ends_with("_choke") {
                                    v.round()
                                } else {
                                    v
                                };
                                action = Some((pinned, json!({"op":"param.set","id":id,"param":k,"value":value})));
                            }
                            if ui.memory(|m| m.has_focus(field)) || ui.ctx().is_being_dragged(field) {
                                ui.data_mut(|m| m.insert_temp(base, pinned));
                            } else {
                                ui.data_mut(|m| m.remove::<u64>(base));
                            }
                            if d.params.contains_key(k) {
                                let reset_label = format!("Reset {label} to {:.3}{}", param.init, param.unit);
                                let r = ui.small_button("↺").on_hover_text(&reset_label);
                                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &reset_label));
                                if r.clicked() {
                                    action = Some((revision, reset(id, d, k)));
                                }
                            }
                        });
                    });
                }
            });
        }
    }
    action
}
impl App {
    pub fn devices(&mut self, ui: &mut Ui) {
        let p = self.client.project.clone();
        let track = &self.track;
        let chain = if track == "master" {
            &p.master
        } else if let Some(t) = p.tracks.get(track) {
            &t.chain
        } else {
            ui.label("Select a track or the master strip.");
            return;
        };
        if !chain.contains(&self.device) && self.client.pending == 0 {
            self.device = chain.first().cloned().unwrap_or_default();
        }
        if let Some(op) = chain_controls(ui, &p, track, chain, &mut self.device) {
            self.submit_command("device_settings", vec![op]);
            return;
        }
        // Keep the native bypass and reorder controls above long parameter lists.
        let id = &self.device;
        let selected = p.devices.get(id).filter(|_| chain.contains(id));
        if let Some(d) = selected
            && let Some(op) = ui
                .push_id(id, |ui| device_controls(ui, &p, track, chain, id, d))
                .inner
        {
            self.submit_command("device_settings", vec![op]);
            return;
        }
        self.plugin_editor(ui, chain.len(), selected);
        let track = &self.track;
        let id = &self.device;
        let Some(d) = selected.filter(|d| d.plugin.is_none()) else {
            return;
        };
        let revision = self.client.revision;
        ui.separator();
        let item = ui.push_id(id, |ui| {
            if let Some(batch) = parameter_grid(ui, d, id, revision) {
                return Some(batch);
            }
            if matches!(d.kind.as_str(), "sampler" | "drums") {
                let base = ui.scope_id().with("mapping_revision");
                let result = ui.scope(|ui| regions(ui, &p, d, track, id));
                let pinned = ui.data(|m| m.get_temp::<u64>(base)).unwrap_or(revision);
                let pointer = ui.input(|i| {
                    i.pointer.any_down()
                        && i.pointer
                            .press_origin()
                            .is_some_and(|pos| result.response.rect.contains(pos))
                });
                if pointer || ui.ctx().egui_wants_keyboard_input() {
                    ui.data_mut(|m| m.insert_temp(base, pinned));
                } else {
                    ui.data_mut(|m| m.remove::<u64>(base));
                }
                if let Some(op) = result.inner {
                    return Some((pinned, op));
                }
            }
            None
        });
        if let Some((base, op)) = item.inner {
            self.submit_at("device_settings", base, vec![op]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alujo_studio::ops;

    #[test]
    fn all_parameter_overrides_round_trip_through_studio() {
        for kind in SOURCES.into_iter().chain(INSERTS) {
            let mut p = Project::default();
            p.tracks.insert("trk_test".into(), Track::default());
            p = ops::edit(&p, &mut [insert("trk_test", "dev_test", kind, 0)], 1).unwrap();
            let all = parameters(&p.devices["dev_test"], 36);
            assert_eq!(all.is_empty(), kind == "sampler");
            let mut keys = BTreeSet::new();
            for param in all {
                assert!(keys.insert(param.key.clone()));
                assert!(param.limits.contains(&param.init), "{} {}", kind, param.key);
                let alternate = if *param.limits.end() == param.init {
                    *param.limits.start()
                } else {
                    *param.limits.end()
                };
                let value =
                    json!({"op":"param.set","id":"dev_test","param":param.key,"value":alternate});
                let q = ops::edit(&p, &mut [value], 2).unwrap();
                assert_eq!(q.devices["dev_test"].params[&param.key], alternate);
                let mut clear = [reset("dev_test", &q.devices["dev_test"], &param.key)];
                let r = ops::edit(&q, &mut clear, 3).unwrap();
                assert_eq!(p, r);
            }
        }
    }

    #[test]
    fn every_factory_preset_override_is_exposed() {
        for preset in engine::presets() {
            let settings = engine::synth_defaults(&preset);
            let bank = parameters(
                &Device {
                    preset: Some(preset.clone()),
                    ..Default::default()
                },
                36,
            );
            for (key, value) in settings {
                let def = bank
                    .iter()
                    .find(|p| p.key == key)
                    .unwrap_or_else(|| panic!("No control for {key}"));
                assert_eq!(value, def.init);
                assert!(def.limits.contains(&value), "{preset} {key} {value}");
            }
        }
        for kit in engine::kits() {
            for pad in 0..=127 {
                let d = Device {
                    kind: "drums".into(),
                    preset: Some(kit.clone()),
                    ..Device::default()
                };
                let expected = engine::pad_defaults(&kit, pad);
                for v in parameters(&d, pad) {
                    assert_eq!(v.init, expected[&v.key]);
                }
            }
        }
    }

    #[test]
    fn rendering_controls_never_edits_a_project() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut project = blank();
        project.assets.insert(
            "a".repeat(64),
            Asset {
                frames: 1234,
                name: "Test".into(),
                ..Default::default()
            },
        );
        for kind in SOURCES.into_iter().chain(INSERTS) {
            let d = Device {
                kind: kind.into(),
                regions: vec![Region {
                    asset: "a".repeat(64),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(940., 800.))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                CentralPanel::default().show(ui, |ui| {
                    ui.push_id(kind, |ui| {
                        assert!(parameter_grid(ui, &d, "dev_a", 2).is_none());
                        if kind == "sampler" {
                            assert!(regions(ui, &project, &d, "master", "dev_a").is_none());
                        }
                    });
                });
            });
            out.textures_delta.clear();
            let nodes = out.platform_output.accesskit_update.unwrap().nodes;
            let mut sliders = 0;
            for (_, node) in &nodes {
                if matches!(
                    node.role(),
                    Role::Slider
                        | Role::SpinButton
                        | Role::Button
                        | Role::ComboBox
                        | Role::CheckBox
                ) {
                    assert!(
                        node.label().is_some_and(|s| !s.is_empty())
                            || !node.labelled_by().is_empty(),
                        "Unnamed control on {kind} {node:?}"
                    );
                    if matches!(node.role(), Role::Slider | Role::SpinButton) {
                        sliders += 1;
                    }
                }
            }
            assert!(
                sliders >= parameters(&d, 36).len(),
                "{kind} exposes {sliders} controls"
            );
        }
    }
}
