//! Mixer, live gestures and automation recording. Store ordinary Phase 1
//! points, sampling shaped segments before committing a single batch.
use super::*;
use controls::number;
#[derive(PartialEq, Default, Clone, Copy, Debug)]
enum Mode {
    #[default]
    Read,
    Touch,
    Latch,
    Write,
}
#[derive(PartialEq, Default, Clone, Copy, Debug)]
enum Curve {
    Step,
    #[default]
    Linear,
    Exponential,
    Smooth,
}
struct Gesture {
    base: u64,
    source: Arc<Project>,
    track: String,
    param: String,
    points: Vec<Point>,
    mode: Mode,
    latched: bool,
}
#[derive(Default)]
pub struct Mix {
    gesture: Option<Gesture>,
    mode: Mode,
    curve: Curve,
    pan: bool,
    target: Option<(String, String)>,
    paint: Option<Gesture>,
    cancelled: bool,
    refresh: Option<Instant>,
}
impl Mix {
    pub fn cancel(&mut self) {
        self.mode = Mode::Read;
        self.gesture = None;
        self.paint = None;
        self.cancelled = true
    }
}
pub(super) fn val(points: &[Point], at: i64) -> f64 {
    let i = points.partition_point(|p| p.at <= at);
    let a = &points[i.saturating_sub(1)];
    if i == 0 || i == points.len() {
        return a.value;
    }
    let b = &points[i];
    a.value + (b.value - a.value) * (at - a.at) as f64 / (b.at - a.at) as f64
}
fn shaped(a: &Point, b: &Point, curve: Curve) -> Vec<Point> {
    let n = (b.at - a.at).clamp(1, 64);
    let count = if curve == Curve::Linear { 1 } else { n };
    if curve == Curve::Step && b.at > a.at + 1 {
        return vec![
            Point {
                at: b.at - 1,
                value: a.value,
            },
            b.clone(),
        ];
    }
    (1..=count)
        .map(|i| {
            let at = a.at + (b.at - a.at) * i / count;
            let x = (at - a.at) as f64 / (b.at - a.at).max(1) as f64;
            let w = match curve {
                Curve::Step | Curve::Linear => x,
                Curve::Exponential => x * x,
                Curve::Smooth => x * x * (3. - 2. * x),
            };
            Point {
                at,
                value: a.value + (b.value - a.value) * w,
            }
        })
        .collect()
}
/// Retain endpoints and recursively restore the largest pointwise error.
/// Measured vertically, since ticks and decibels are different units.
fn thin(src: &[Point], tolerance: f64) -> Vec<Point> {
    if src.len() < 3 {
        return src.to_vec();
    }
    let end = src.len() - 1;
    let mut keep = vec![false; src.len()];
    keep[0] = true;
    keep[end] = true;
    let mut pending = vec![(0, end)];
    while let Some((lo, hi)) = pending.pop() {
        let mut greatest = tolerance;
        let mut split = lo;
        let a = &src[lo];
        let b = &src[hi];
        for (i, p) in src.iter().enumerate().take(hi).skip(lo + 1) {
            let y = a.value + (b.value - a.value) * (p.at - a.at) as f64 / (b.at - a.at) as f64;
            let error = (y - p.value).abs();
            if error > greatest {
                greatest = error;
                split = i
            }
        }
        if split != lo {
            keep[split] = true;
            pending.extend([(lo, split), (split, hi)])
        }
    }
    src.iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(p, _)| p.clone())
        .collect()
}
fn lane<'a>(p: &'a Project, id: &str, param: &str) -> Option<(&'a String, &'a Lane)> {
    p.lanes
        .iter()
        .find(|(_, l)| l.target == id && l.param == param)
}
fn recorded(g: &Gesture) -> Vec<Value> {
    let Some(t) = g.source.tracks.get(&g.track) else {
        return vec![];
    };
    let Some(first) = g.points.first() else {
        return vec![];
    };
    let last = g.points.last().unwrap();
    if g.mode == Mode::Read {
        return vec![json!({"op":"track.update","id":g.track,"value":{(&g.param):last.value}})];
    }
    let mut points = g.points.clone();
    points.sort_by_key(|p| p.at);
    points.dedup_by_key(|p| p.at);
    let pan = g.param == "pan";
    let fallback = if pan { t.pan } else { t.gain_db };
    let existing = lane(&g.source, &g.track, &g.param);
    let mut l = existing.map_or_else(
        || Lane {
            target: g.track.clone(),
            param: g.param.clone(),
            points: vec![],
        },
        |(_, l)| l.clone(),
    );
    let original = |at| {
        if l.points.is_empty() {
            fallback
        } else {
            val(&l.points, at)
        }
    };
    let before = Point {
        at: first.at - 1,
        value: original(first.at - 1),
    };
    let after = Point {
        at: last.at + 1,
        value: original(last.at + 1),
    };
    l.points.retain(|p| p.at < first.at || p.at > last.at);
    if g.mode == Mode::Touch {
        if first.at > 0 {
            l.points.push(before)
        }
        l.points.push(after)
    }
    l.points
        .extend(thin(&points, if pan { 0.00999 } else { 0.0999 }));
    l.points.sort_by_key(|p| p.at);
    l.points.dedup_by_key(|p| p.at);
    lane_ops(
        &existing.map_or_else(|| fresh("lan"), |(s, _)| s.clone()),
        &l,
        existing.map(|(_, lane)| lane),
    )
}
fn db(v: f64) -> f64 {
    20. * v.max(0.000001).log10()
}
fn meters(ui: &mut Ui, data: &Value, h: f32) {
    let (b, r) = ui.allocate_exact_size(vec2(21., h), Sense::hover());
    let mut boxes = vec![(b, WELL)];
    for (i, k) in ["left", "right", "rms"].iter().enumerate() {
        let v = db(data[k].as_f64().unwrap_or(0.));
        let top = b.bottom() - (h * (v as f32 + 60.) / 60.).clamp(0., h);
        let x = b.left() + i as f32 * 7.;
        if v <= -60. {
            continue;
        }
        for y in (0..h as usize).step_by(5) {
            let y = b.bottom() - y as f32;
            if y < top {
                break;
            }
            let col = if i == 2 {
                color(4)
            } else if y < b.top() + h * 0.03 {
                RED
            } else if y < b.top() + h * 0.16 {
                color(1)
            } else {
                MINT
            };
            boxes.push((Rect::from_min_size(pos2(x, y - 4.), vec2(6., 4.)), col));
        }
    }
    gpu::rects(ui, b, boxes);
    let peak = db(data["peak"].as_f64().unwrap_or(0.));
    let rms = db(data["rms"].as_f64().unwrap_or(0.));
    r.on_hover_text(format!("Peak {peak:.1} dBFS   RMS {rms:.1} dBFS"));
}
fn spectrum(ui: &mut Ui, a: &Value) {
    let Some(bins) = a["spectrum"].as_array() else {
        return;
    };
    let (b, _) = ui.allocate_exact_size(vec2(160., 32.), Sense::hover());
    let w = b.width() / bins.len().max(1) as f32;
    let bars = bins
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let y = (v.as_f64().unwrap_or(-100.) as f32 + 100.).clamp(0., 100.) * b.height() / 100.;
            (
                Rect::from_min_size(
                    pos2(b.left() + w * i as f32, b.bottom() - y),
                    vec2((w - 1.).max(1.), y),
                ),
                MINT,
            )
        })
        .collect();
    gpu::rects(ui, b, bars);
}
impl App {
    fn finish_fader(&mut self) {
        if let Some(g) = self.mix.gesture.take() {
            let ops = recorded(&g);
            if !ops.is_empty() {
                self.submit_at("lane_edit", g.base, ops)
            }
        }
    }
    pub fn latch(&mut self) {
        let tick = self.tick();
        let playing = self.client.status["playing"] == true;
        if playing
            && self.mix.mode == Mode::Write
            && self.mix.gesture.is_none()
            && let Some(t) = self.client.project.tracks.get(&self.track)
        {
            let value = if self.mix.pan { t.pan } else { t.gain_db };
            let param = if self.mix.pan { "pan" } else { "gain_db" };
            self.mix.gesture = Some(Gesture {
                base: self.client.revision,
                source: self.client.project.clone(),
                track: self.track.clone(),
                param: param.into(),
                points: vec![Point { at: tick, value }],
                mode: Mode::Write,
                latched: true,
            });
        }
        if let Some(g) = &self.mix.gesture
            && self
                .mix
                .refresh
                .is_none_or(|time| time.elapsed() >= Duration::from_millis(800))
            && let Some(last) = g.points.last()
        {
            self.client.command(
                json!({"op":"gesture","track":g.track,"param":g.param,"value":last.value}),
            );
            self.mix.refresh = Some(Instant::now());
        }
        if !self.mix.gesture.as_ref().is_some_and(|g| g.latched) {
            return;
        }
        let Some(g) = self.mix.gesture.as_mut() else {
            return;
        };
        let last = g.points.last().unwrap();
        if !playing || tick < last.at || g.mode != self.mix.mode {
            self.finish_fader()
        } else if tick > last.at {
            let value = last.value;
            if g.points.len() > 1 && g.points[g.points.len() - 2].value == value {
                g.points.pop();
            }
            g.points.push(Point { at: tick, value })
        }
    }
    fn strip_fader(&mut self, ui: &mut Ui, id: &str, param: &str, initial: f64, h: f32) {
        let master = id == "master";
        let pan = param == "pan";
        let range = if pan {
            -1.0..=1.
        } else if master {
            0.0..=1.
        } else {
            -72.0..=12.
        };
        let playback = if self.client.status["playing"] == true {
            lane(&self.client.project, id, param)
                .filter(|(_, l)| !l.points.is_empty())
                .map_or(initial, |(_, l)| val(&l.points, self.tick()))
        } else {
            initial
        };
        let mut value = self
            .mix
            .gesture
            .as_ref()
            .filter(|g| g.track == id && g.param == param)
            .and_then(|g| g.points.last())
            .map_or(playback, |p| p.value);
        if !pan {
            ui.spacing_mut().slider_width = h
        }
        let s = Slider::new(&mut value, range)
            .show_value(false)
            .clamping(SliderClamping::Edits);
        let r = ui.add(if pan { s } else { s.vertical() });
        let name = if master {
            "Master output"
        } else if pan {
            "Pan"
        } else {
            "Level"
        };
        r.widget_info(|| WidgetInfo::slider(true, value, name));
        let playing = self.client.status["playing"] == true;
        if r.drag_started() || r.changed() && !r.dragged() {
            self.mix.cancelled = false
        }
        if r.changed() && !self.mix.cancelled {
            if master {
                self.client.command(json!({"op":"volume","value":value}));
                return;
            }
            if self
                .mix
                .gesture
                .as_ref()
                .is_some_and(|g| g.track != id || g.param != param)
            {
                self.finish_fader()
            }
            let tick = self.tick();
            let g = self.mix.gesture.get_or_insert_with(|| Gesture {
                source: self.client.project.clone(),
                track: id.into(),
                param: param.into(),
                mode: self.mix.mode,
                base: self.client.revision,
                points: vec![],
                latched: false,
            });
            g.latched = false;
            if g.points.last().is_some_and(|p| p.at == tick) {
                g.points.pop();
            }
            g.points.push(Point { at: tick, value });
            self.client
                .command(json!({"op":"gesture","track":id,"param":param,"value":value}));
        }
        if !r.dragged()
            && (r.drag_stopped() || r.changed())
            && !master
            && let Some(g) = self.mix.gesture.as_mut()
            && g.track == id
            && g.param == param
        {
            if playing && matches!(g.mode, Mode::Latch | Mode::Write) {
                g.latched = true
            } else {
                self.finish_fader()
            }
        }
    }
    pub fn mixer(&mut self, ui: &mut Ui) {
        let p = self.client.project.clone();
        let rows = tracks(&p);
        ui.horizontal_wrapped(|ui| {
            ui.label("Automation");
            for m in [Mode::Read, Mode::Touch, Mode::Latch, Mode::Write] {
                ui.selectable_value(&mut self.mix.mode, m, format!("{m:?}"));
            }
            if self.mix.mode == Mode::Write {
                ui.colored_label(RED, "Writing selected");
                ui.selectable_value(&mut self.mix.pan, false, "Level");
                ui.selectable_value(&mut self.mix.pan, true, "Pan");
            }
            ui.separator();
            self.pan_law(ui, &p);
            for k in ["master", self.track.as_str()] {
                let a = &self.client.status["analysis"][k];
                if a.is_null() {
                    continue;
                }
                ui.label(format!(
                    "{}   {:.1} LUFS   {:.1} dBTP   r {:.2}",
                    p.tracks.get(k).map_or("Master", |t| &t.name),
                    a["lufs"].as_f64().unwrap_or(-120.),
                    a["true_peak"].as_f64().unwrap_or(-120.),
                    a["correlation"].as_f64().unwrap_or(0.)
                ));
                spectrum(ui, a);
                if k == self.track {
                    break;
                }
            }
        });
        let width = ((ui.available_width() - 5.) / (rows.len() + 1) as f32 - 5.).clamp(121., 158.);
        let h = (ui.available_height() - 358.).max(92.);
        ScrollArea::both().show(ui, |ui| {
            ui.horizontal_top(|ui| {
                for (idx, id) in rows.iter().map(String::as_str).chain(["master"]).enumerate() {
                    let t = p.tracks.get(id);
                    let col = if t.is_some() { color(idx) } else { MINT };
                    let name = t.map_or("Master", |t| t.name.as_str());
                    ui.push_id(id, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            Frame::new()
                                .fill(if self.track == id { PANEL.lerp_to_gamma(col, 0.09) } else { DARK })
                                .inner_margin(5)
                                .show(ui, |ui| {
                                    ui.set_width(width - 10.);
                                    let (line, _) = ui.allocate_exact_size(vec2(width - 10., 3.), Sense::hover());
                                    ui.painter().rect_filled(line, 0, col);
                                    if ui
                                        .add_sized([width - 10., 26.], Button::new(RichText::new(name).color(col).strong()))
                                        .clicked()
                                    {
                                        self.pick_track(id)
                                    }
                                    let chain = t.map_or(&p.master, |t| &t.chain);
                                    ui.label(RichText::new("INSERTS").color(DIM).size(10.));
                                    for j in 0..2 {
                                        let k = chain.get(j);
                                        let title = k.map_or_else(
                                            || "+ Device".to_string(),
                                            |k| p.devices[k].preset.clone().unwrap_or_else(|| p.devices[k].kind.clone()),
                                        );
                                        if ui.add_sized([width - 10., 22.], Button::new(title)).clicked() {
                                            self.pick_track(id);
                                            self.device = k.cloned().unwrap_or_default();
                                            self.editor(Editor::Devices)
                                        }
                                    }
                                    ui.label(RichText::new("SENDS").small().color(DIM));
                                    if let Some(t) = t {
                                        ui.menu_button(format!("{}   ·   Edit", p.sends.values().filter(|s| s.from == id).count()), |ui| {
                                            for (k, s) in &p.sends {
                                                if s.from != id {
                                                    continue;
                                                }
                                                ui.horizontal(|ui| {
                                                    ui.label(&p.tracks[&s.to].name);
                                                      if let Some(op)=plugin_panel::routing::send(ui,&p,k){self.submit_command("routing",vec![op]);}
                                                    if let Some(g) = number(ui, "Send level", s.gain_db, -144.0..=48., " dB") {
                                                        self.submit_command("routing",vec![json!({"op":"send.update","id":k,"value":{"gain_db":g}})])
                                                    }
                                                    if ui.button(if s.pre { "Pre" } else { "Post" }).clicked() {
                                                        self.submit_command("routing",vec![json!({"op":"send.update","id":k,"value":{"pre":!s.pre}})])
                                                    }
                                                    if ui.button("Remove").clicked() {
                                                        self.submit_command("routing",vec![json!({"op":"send.delete","id":k})])
                                                    }
                                                });
                                            }
                                            for (dest, v) in &p.tracks {
                                                if dest != id && ui.button(format!("Send to {}", v.name)).clicked() {
                                                    self.submit_command("routing",vec![json!({"op":"send.create","value":{"from":id,"to":dest,"gain_db":-12.}})]);
                                                    ui.close()
                                                }
                                            }
                                        });
                                        let output = p.tracks.get(&t.output).map_or("Master", |t| &t.name);
                                        ui.menu_button(format!("→ {output}"), |ui| {
                                            if ui.button("Master").clicked() {
                                                self.update_track(id, json!({"output":"master"}));
                                                ui.close()
                                            }
                                            for (k, v) in &p.tracks {
                                                if k != id && ui.button(&v.name).clicked() {
                                                    self.update_track(id, json!({"output":k}));
                                                    ui.close()
                                                }
                                            }
                                        });
                                        self.pan_mode(ui, id, t);
                                        ui.spacing_mut().slider_width = width - 20.;
                                        self.strip_fader(ui, id, "pan", t.pan, h);
                                    } else {
                                        ui.add_space(106.);
                                    }
                                    ui.horizontal(|ui| {
                                        ui.add_space(6.);
                                        let vol = t.map_or_else(|| self.client.status["volume"].as_f64().unwrap_or(0.65), |v| v.gain_db);
                                        self.strip_fader(ui, id, "gain_db", vol, h);
                                        meters(ui, &self.client.status["meters"][id], h);
                                        ui.vertical(|ui| {
                                            ui.set_width(39.);
                                            let data = &self.client.status["meters"][id];
                                            for (key, s) in [("peak", "PK"), ("rms", "RMS")] {
                                                let v = db(data[key].as_f64().unwrap_or(0.));
                                                ui.label(RichText::new(s).size(10.).color(DIM));
                                                ui.monospace(if v < -99. { "—".to_string() } else { format!("{v:.1}") });
                                            }
                                        });
                                    });
                                    if let Some(t) = t {
                                        if let Some(v) = number(ui, "Level", t.gain_db, -144.0..=48., " dB") {
                                            self.update_track(id, json!({"gain_db":v}))
                                        }
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().button_padding.x = 4.;
                                            for (key, title, flag) in [
                                                ("mute", "M", t.mute),
                                                ("solo", "S", t.solo),
                                                ("solo_safe", "Safe", t.solo_safe),
                                                ("armed", "R", t.armed),
                                            ] {
                                                if ui.selectable_label(flag, title).on_hover_text(format!("{name} · {key}")).clicked() {
                                                    self.update_track(id, json!({(key):!flag}))
                                                }
                                            }
                                        });
                                        ui.menu_button(format!("Input · {}", t.monitor), |ui| {
                                            for state in ["off", "auto", "on"] {
                                                if ui.button(state).clicked() {
                                                    self.update_track(id, json!({"monitor":state}));
                                                    ui.close()
                                                }
                                            }
                                        });
                                    } else {
                                        ui.label("Stereo output");
                                    }
                                });
                        });
                    });
                }
            });
        });
    }
}
impl App {
    fn pan_law(&mut self, ui: &mut Ui, p: &Project) {
        ui.menu_button(
            if p.pan_law == "legacy" {
                "Legacy pan"
            } else {
                "−3 dB centre"
            },
            |ui| {
                for (key, title) in [
                    ("legacy", "Legacy balance"),
                    ("constant_power", "Constant power · −3 dB"),
                ] {
                    if ui.button(title).clicked() {
                        self.submit_command(
                            "routing",
                            vec![json!({"op":"project.set","value":{"pan_law":key}})],
                        );
                        ui.close()
                    }
                }
            },
        );
    }
    fn pan_mode(&mut self, ui: &mut Ui, id: &str, t: &Track) {
        ui.menu_button(format!("{}  {:.2}", t.pan_mode, t.pan), |ui| {
            for mode in ["balance", "stereo", "dual"] {
                if ui.selectable_label(mode == t.pan_mode, mode).clicked() {
                    self.update_track(id, json!({"pan_mode":mode}));
                    ui.close()
                }
            }
            if t.pan_mode == "dual"
                && let Some(v) = number(ui, "Right pan", t.pan_right, -1.0..=1., " R")
            {
                self.update_track(id, json!({"pan_right":v}))
            }
        });
    }
    pub fn automation(&mut self, ui: &mut Ui) {
        let id = self.track.clone();
        let p = self.client.project.clone();
        let targets = devices::automation_targets(&p, &id, &self.plugins.db);
        if targets.is_empty() {
            ui.label("Select a track or add a master device.");
            return;
        }
        let mut index = targets
            .iter()
            .position(|t| {
                self.mix
                    .target
                    .as_ref()
                    .is_some_and(|(id, key)| t.id == *id && t.key == *key)
            })
            .unwrap_or(0);
        let name = p.tracks.get(&id).map_or("Master", |t| &t.name);
        ui.horizontal_wrapped(|ui| {
            ui.strong(name);
            ComboBox::from_id_salt("automation-target")
                .width(228.)
                .selected_text(&targets[index].title)
                .show_ui(ui, |ui| {
                    for (i, t) in targets.iter().enumerate() {
                        let active = lane(&p, &t.id, &t.key).is_some();
                        if ui
                            .selectable_value(
                                &mut index,
                                i,
                                format!("{}{}", if active { "● " } else { "" }, t.title),
                            )
                            .changed()
                        {
                            self.mix.target = Some((t.id.clone(), t.key.clone()));
                            self.mix.paint = None;
                        }
                    }
                })
                .response
                .widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, "Automation target"));
            ui.separator();
            for m in [
                Curve::Linear,
                Curve::Smooth,
                Curve::Step,
                Curve::Exponential,
            ] {
                ui.selectable_value(&mut self.mix.curve, m, format!("{m:?}"));
            }
        });
        let target = &targets[index];
        let id = target.id.clone();
        let param = target.key.as_str();
        let (lo, hi, base) = (target.min, target.max, target.value);
        let existing = lane(&p, &id, param);
        let old = existing
            .map(|(_, l)| l.points.as_slice())
            .unwrap_or_default();
        let end = p.end_tick().max(BAR);
        let (b, r) = ui.allocate_exact_size(
            vec2(ui.available_width(), (ui.available_height() - 40.).max(65.)),
            Sense::click_and_drag(),
        );
        r.widget_info(|| {
            WidgetInfo::labeled(
                Role::Slider,
                true,
                format!("{name} automation {}", target.title),
            )
        });
        let paint = ui.painter_at(b);
        paint.rect_filled(b, 4, WELL);
        let pos = |point: &Point| {
            pos2(
                b.left() + b.width() * point.at as f32 / end as f32,
                b.bottom() - b.height() * ((point.value - lo) / (hi - lo)) as f32,
            )
        };
        let mut points = old.to_vec();
        for pair in old.windows(2) {
            paint.line_segment([pos(&pair[0]), pos(&pair[1])], Stroke::new(2., MINT));
        }
        for point in old {
            paint.circle_filled(pos(point), 3., MINT);
        }
        paint.vline(
            b.left() + b.width() * self.tick() as f32 / end as f32,
            b.y_range(),
            Stroke::new(1., FG),
        );
        let mut changed = false;
        if let Some(mouse) = r.interact_pointer_pos() {
            let at = timeline::snap(
                (mouse.x - b.left()) / b.width() * end as f32,
                self.time.grid,
                ui.input(|i| i.modifiers.alt),
            )
            .clamp(0, end);
            let pt = Point {
                at,
                value: lo
                    + f64::from(((b.bottom() - mouse.y) / b.height()).clamp(0., 1.)) * (hi - lo),
            };
            if r.secondary_clicked() {
                points.retain(|p| p.at != at);
                changed = true
            }
            if r.clicked() || r.drag_started() {
                self.mix.paint = Some(Gesture {
                    base: self.client.revision,
                    source: p.clone(),
                    track: id.clone(),
                    param: param.into(),
                    points: vec![pt.clone()],
                    latched: false,
                    mode: Mode::Write,
                })
            }
            if let Some(g) = &mut self.mix.paint {
                g.points[0] = pt;
                paint.circle_filled(pos(&g.points[0]), 5., FG);
            }
        }
        let mut revision = self.client.revision;
        if (r.clicked() || r.drag_stopped())
            && let Some(g) = self.mix.paint.take()
        {
            revision = g.base;
            if let Some((_, l)) = lane(&g.source, &id, param) {
                points = l.points.clone()
            }
            let pt = g.points[0].clone();
            points.retain(|v| v.at != pt.at);
            if let Some(prev) = points.iter().rev().find(|v| v.at < pt.at) {
                let segment = shaped(prev, &pt, self.mix.curve);
                points.extend(segment)
            } else {
                points.push(pt)
            }
            points.sort_by_key(|p| p.at);
            changed = true
        }
        ui.horizontal_wrapped(|ui| {
            let value = if old.is_empty() {
                base
            } else {
                val(old, self.tick())
            };
            if let Some(v) = number(
                ui,
                "Automation value at playhead",
                value,
                lo..=hi,
                target.unit,
            ) {
                points.retain(|p| p.at != self.tick());
                points.push(Point {
                    at: self.tick(),
                    value: v,
                });
                points.sort_by_key(|p| p.at);
                changed = true;
            }
            ui.label("Click to add. Right-click to delete.");
            if ui.button("Clear lane").clicked() {
                points.clear();
                changed = true
            }
            if ui.button("At playhead").clicked() {
                points.retain(|v| v.at != self.tick());
                points.push(Point {
                    at: self.tick(),
                    value: base,
                });
                points.sort_by_key(|p| p.at);
                changed = true
            }
        });
        if changed {
            let ops = lane_ops(
                &existing.map_or_else(|| fresh("lan"), |(s, _)| s.clone()),
                &Lane {
                    target: id,
                    param: param.into(),
                    points,
                },
                existing.map(|(_, lane)| lane),
            );
            if !ops.is_empty() {
                self.submit_at("lane_edit", revision, ops)
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replay_thinned_points_within_budget() {
        let src: Vec<_> = (0..4000)
            .map(|i| Point {
                at: i * 17,
                value: (i as f64 * 0.01).sin() * 40.,
            })
            .collect();
        for tolerance in [0.1, 0.01] {
            let dst = thin(&src, tolerance);
            assert!(dst.len() < 1000);
            for p in &src {
                assert!((val(&dst, p.at) - p.value).abs() <= tolerance)
            }
        }
    }
    #[test]
    fn device_and_master_automation_round_trip() {
        let p = blank();
        let id = tracks(&p)[3].clone();
        for (track, key) in [(&id[..], "cutoff"), ("master", "ceiling_db")] {
            let t = devices::automation_targets(&p, track, &Default::default())
                .into_iter()
                .find(|t| t.key == key)
                .unwrap();
            let l = Lane {
                target: t.id,
                param: key.into(),
                points: vec![
                    Point {
                        at: 0,
                        value: t.min,
                    },
                    Point {
                        at: BAR,
                        value: t.max,
                    },
                ],
            };
            let mut ops = lane_ops("lan_sweep", &l, None);
            let q = alujo_studio::ops::edit(&p, &mut ops, 1).unwrap();
            assert_eq!(q.lanes["lan_sweep"], l);
        }
    }
    #[test]
    fn curves_hit_anchors() {
        let a = Point {
            at: 23,
            value: -15.,
        };
        let b = Point {
            at: 1289,
            value: 3.,
        };
        for curve in [
            Curve::Linear,
            Curve::Smooth,
            Curve::Exponential,
            Curve::Step,
        ] {
            let s = shaped(&a, &b, curve);
            assert_eq!(s.last(), Some(&b));
            assert!(s.windows(2).all(|v| v[0].at < v[1].at))
        }
    }
}
