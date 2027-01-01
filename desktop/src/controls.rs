use super::*;
use eframe::egui;
pub const NAMES: [&str; 12] = [
    "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
];
/// Retain the edit locally, and publish one value on pointer release / Return.
pub fn number(
    ui: &mut Ui,
    label: &str,
    initial: f64,
    range: std::ops::RangeInclusive<f64>,
    suffix: &str,
) -> Option<f64> {
    let cache = ui.next_auto_id().with(("number", label));
    let mut value = ui.data(|d| d.get_temp::<f64>(cache)).unwrap_or(initial);
    let speed = ((*range.end() - *range.start()) / 400.).clamp(0.001, 10.);
    let r = ui
        .add(
            DragValue::new(&mut value)
                .range(range)
                .clamp_existing_to_range(false)
                .speed(speed)
                .suffix(suffix)
                .max_decimals(4),
        )
        .on_hover_text(label);
    r.widget_info(|| WidgetInfo::slider(r.enabled(), value, label));
    let cancel = ui.input(|i| i.key_pressed(Key::Escape));
    let edited = ui.data(|d| d.get_temp::<f64>(cache).is_some());
    if !cancel && (r.dragged() || r.has_focus()) {
        if r.changed() {
            ui.data_mut(|d| d.insert_temp(cache, value));
        }
        return None;
    }
    ui.data_mut(|d| d.remove::<f64>(cache));
    (!cancel && (r.changed() || edited) && value != initial).then_some(value)
}
impl App {
    fn knob(
        &mut self,
        ui: &mut Ui,
        track: &str,
        field: &str,
        value: f64,
        col: Color32,
        range: std::ops::RangeInclusive<f64>,
    ) {
        let (min, max) = (*range.start(), *range.end());
        let id = if field == "pan" { "Pan" } else { "Volume" };
        let (b, r) = ui.allocate_exact_size(vec2(22., 22.), Sense::click_and_drag());
        let r = r.on_hover_text(format!("{id}   {value:.2}"));
        r.widget_info(|| WidgetInfo::slider(r.enabled(), value, id));
        let key = r.id.with("knob");
        let revision = key.with("base");
        let cancelled = key.with("cancelled");
        if r.drag_started() {
            ui.data_mut(|d| {
                d.insert_temp(revision, self.client.revision);
                d.remove::<bool>(cancelled)
            });
        }
        let mut v = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(value);
        v = (v + f64::from(r.drag_delta().x - r.drag_delta().y) * (max - min) / 150.)
            .clamp(min, max);
        let a = (v - min) / (max - min);
        ui.painter().circle_filled(b.center(), 9., WELL);
        let angle = |t: f32| b.center() + Vec2::angled(2.32 + 4.78 * t) * 9.;
        ui.painter().add(Shape::line(
            (0..=15).map(|i| angle(i as f32 / 15. * a as f32)).collect(),
            Stroke::new(2., col),
        ));
        ui.painter()
            .line_segment([b.center(), angle(a as f32)], Stroke::new(1.5, FG));
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            ui.data_mut(|d| {
                d.remove::<f64>(key);
                d.insert_temp(cancelled, true)
            });
            return;
        }
        if ui.data(|d| d.get_temp::<bool>(cancelled)).unwrap_or(false) && !r.double_clicked() {
            return;
        }
        if r.dragged() {
            ui.data_mut(|d| d.insert_temp(key, v));
            self.client
                .command(json!({"op":"gesture","track":track,"param":field,"value":v}));
        }
        if r.drag_stopped() {
            ui.data_mut(|d| d.remove::<f64>(key));
            let base = ui
                .data(|d| d.get_temp::<u64>(revision))
                .unwrap_or(self.client.revision);
            self.submit_at(
                "track_properties",
                base,
                vec![json!({"op":"track.update","id":track,"value":{(field):v}})],
            );
        }
        if r.double_clicked() {
            self.update_track(track, json!({(field):0.}));
        }
    }
}
fn drum_key(t: &Track) -> u8 {
    let n = t.name.to_lowercase();
    if n.contains("hat") {
        42
    } else if n.contains("snare") {
        38
    } else if n.contains("clap") {
        39
    } else {
        36
    }
}
impl App {
    pub fn rack(&mut self, ui: &mut Ui) {
        let p = self.client.project.clone();
        let rows = tracks(&p);
        let tick = self.tick();
        let count = rows
            .iter()
            .filter(|t| matches!(p.tracks[*t].kind.as_str(), "instrument" | "midi"))
            .count();
        let row_h = ((ui.available_height() - 32.) / count.max(1) as f32 - 3.).clamp(20., 34.);
        let mut active_key = self.step_key;
        ui.horizontal(|ui| {
            ui.colored_label(DIM, "CHANNELS");
            self.button(ui, "add", "+", false);
            ui.label("Note");
            ui.add(DragValue::new(&mut active_key).range(0..=127).prefix("MIDI "));
            ui.colored_label(DIM, "16 steps");
            if let Some(c) = p.clips.get(&self.clip) {
                let period = c.loop_ticks.unwrap_or(c.length);
                let bar = p.bar_ticks(c.at);
                ui.menu_button(
                    format!("Pattern   {} {}", period as f32 / bar as f32, if period == bar { "bar" } else { "bars" }),
                    |ui| {
                        for n in [1, 2, 4, 8, 16] {
                            if ui.button(if n == 1 { "1 bar".into() } else { format!("{n} bars") }).clicked() {
                                self.submit_command("clip_settings",vec![
                                    json!({"op":"clip.update","id":self.clip,"value":{"loop_ticks":bar*n,"length":c.length.max(bar*n)}}),
                                ]);
                                ui.close()
                            }
                        }
                    },
                );
            }
        });
        self.step_key = active_key;
        ScrollArea::vertical().id_salt("steps").show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(4., 3.);
            ui.spacing_mut().interact_size = vec2(18., 20.);
            for (n, id) in rows.iter().enumerate() {
                let t = &p.tracks[id];
                if !matches!(t.kind.as_str(), "instrument" | "midi") {
                    continue;
                }
                let col = color(n);
                let preset = t.chain.first().and_then(|k| p.devices.get(k));
                let key = if preset.is_some_and(|d| d.kind == "drums") {
                    drum_key(t)
                } else {
                    self.step_key
                };
                let current = p
                    .clips
                    .iter()
                    .filter(|(_, c)| c.track == *id)
                    .min_by_key(|(k, c)| (*k != &self.clip, !(c.at <= tick && c.at + c.length > tick), c.at));
                ui.push_id(id, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().button_padding = vec2(4., 1.);
                        if ui
                            .small_button(RichText::new("●").color(if t.mute { DIM } else { MINT }))
                            .on_hover_text(format!("Mute {}", t.name))
                            .clicked()
                        {
                            self.update_track(id, json!({"mute":!t.mute}))
                        }
                        self.knob(ui, id, "pan", t.pan, col, -1.0..=1.0);
                        self.knob(ui, id, "gain_db", t.gain_db, col, -48.0..=6.0);
                        let label = t.name.chars().take(14).collect::<String>();
                        let b = ui.add_sized(
                            [112., row_h - 1.],
                            Button::new(RichText::new(label).color(FG))
                                .fill(PANEL.lerp_to_gamma(col, if *id == self.track { 0.38 } else { 0.15 })),
                        );
                        if b.clicked() {
                            self.pick_track(id);
                            self.client.command(json!({"op":"audition","track":id,"key":key,"velocity":0.7}))
                        }
                        if b.double_clicked() {
                            self.editor(Editor::Devices)
                        }
                        let Some((cid, c)) = current else {
                            if ui.button("Create pattern").clicked() {
                                self.track = id.clone();
                                self.create(tick)
                            }
                            return;
                        };
                        let period = c.loop_ticks.unwrap_or(c.length);
                        let bar = p.bar_ticks(c.at);
                        let base = (tick - c.at).max(0) % period / bar * bar;
                        let len = (bar / 16).max(1);
                        let width = ((ui.available_width() - 41.) / 16. - 4.).max(6.);
                        let content = &p.contents[&c.content];
                        if content.notes.values().any(|note| note.key != key || note.at % len != 0) && preset.is_none_or(|d| d.kind != "drums") {
                            let (box_, response) =
                                ui.allocate_exact_size(vec2((ui.available_width() - 35.).max(70.), row_h - 3.), Sense::click());
                            let mut bars = vec![(box_, WELL)];
                            for k in 1..16 {
                                bars.push((
                                    Rect::from_min_size(pos2(box_.left() + box_.width() * k as f32 / 16., box_.top()), vec2(1., box_.height())),
                                    PANEL,
                                ))
                            }
                            timeline::draw_pattern(
                                &mut bars,
                                box_.shrink(2.),
                                box_,
                                &Clip {
                                    length: period,
                                    offset: 0,
                                    ..c.clone()
                                },
                                content,
                                col,
                            );
                            gpu::rects(ui, box_, bars);
                            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Open {} notes", t.name)));
                            if response.clicked() {
                                self.pick(cid, false);
                                self.editor(Editor::Piano)
                            }
                        } else {
                            for i in 0..16 {
                                let at = i * len + base;
                                let filled = content.notes.values().any(|v| v.at == at && v.key == key);
                                let here = self.client.status["playing"] == true
                                    && tick >= c.at
                                    && tick < c.at + c.length
                                    && (tick - c.at) % period / len == at / len;
                                let name = format!("{} · note {} · step {}", t.name, key, i + 1);
                                let mut paint = if filled {
                                    col
                                } else if i % 8 >= 4 {
                                    EDGE.lerp_to_gamma(col, 0.16)
                                } else {
                                    EDGE
                                };
                                if t.mute {
                                    paint = paint.gamma_multiply(0.5)
                                }
                                let b = Button::new("")
                                    .fill(paint)
                                    .stroke(Stroke::new(if here { 2. } else { 1. }, if here { FG } else { WELL }));
                                let r = ui.add_sized([width, row_h - 3.], b).on_hover_text(&name);
                                r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, filled, &name));
                                if r.clicked() && at < period {
                                    self.pick(cid, false);
                                    self.submit_command("edit_notes",step(&p, c, at, key));
                                    if !filled {
                                        self.client.command(json!({"op":"audition","track":id,"key":key,"velocity":0.7}))
                                    }
                                }
                            }
                        }
                        if ui.small_button("♫").on_hover_text("Edit notes").clicked() {
                            self.pick(cid, false);
                            self.editor(Editor::Piano)
                        }
                    });
                });
            }
        });
    }
    pub fn inspector(&mut self, ui: &mut Ui) {
        let p = self.client.project.clone();
        let id = self.track.clone();
        let Some(t) = p.tracks.get(&id) else {
            ui.label("Select a track or clip.");
            return;
        };
        let col = color(tracks(&p).iter().position(|k| k == &id).unwrap_or(0));
        let gesture = ui.scope_id().with("inspect revision");
        if ui.input(|i| i.pointer.any_pressed())
            || !ui.ctx().egui_wants_keyboard_input()
                && !ui.input(|i| i.pointer.any_down() || i.pointer.any_released())
        {
            ui.data_mut(|d| d.insert_temp(gesture, self.client.revision));
        }
        let rev = ui
            .data(|d| d.get_temp::<u64>(gesture))
            .unwrap_or(self.client.revision);
        ui.horizontal(|ui| {
            ui.colored_label(col, RichText::new(&t.name).size(17.).strong());
            self.button(ui, "mute", "M", t.mute);
            self.button(ui, "solo", "S", t.solo);
        });
        ui.label(
            RichText::new(format!(
                "{}   ·   {}",
                t.kind,
                t.chain
                    .first()
                    .and_then(|k| p.devices[k].preset.as_deref())
                    .unwrap_or(&t.role)
            ))
            .small()
            .color(DIM),
        );
        let mut name = ui
            .data(|d| d.get_temp::<String>(Id::unique(("rename", &id))))
            .unwrap_or_else(|| t.name.clone());
        let r = ui.add(
            TextEdit::singleline(&mut name)
                .hint_text("Track name")
                .desired_width(f32::INFINITY),
        );
        r.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Track name"));
        let cache = Id::unique(("rename", &id));
        if r.gained_focus() {
            ui.data_mut(|d| d.insert_temp(cache.with("base"), self.client.revision));
        }
        if r.has_focus() && r.changed() {
            ui.data_mut(|d| d.insert_temp(cache, name.clone()));
        }
        if r.lost_focus() {
            ui.data_mut(|d| d.remove::<String>(cache));
            if name != t.name && !name.is_empty() && !ui.input(|i| i.key_pressed(Key::Escape)) {
                let base = ui
                    .data(|d| d.get_temp::<u64>(cache.with("base")))
                    .unwrap_or(self.client.revision);
                self.submit_at(
                    "track_properties",
                    base,
                    vec![json!({"op":"track.update","id":id,"value":{"name":name}})],
                )
            }
        }
        ui.separator();
        Grid::new("track settings")
            .min_col_width(75.)
            .show(ui, |ui| {
                for (label, field, v, lo, hi, unit) in [
                    ("Volume", "gain_db", t.gain_db, -144., 48., " dB"),
                    ("Pan", "pan", t.pan, -1., 1., ""),
                ] {
                    ui.label(label);
                    if let Some(n) = number(ui, label, v, lo..=hi, unit) {
                        self.submit_at(
                            "track_properties",
                            rev,
                            vec![json!({"op":"track.update","id":id,"value":{(field):n}})],
                        )
                    }
                    ui.end_row()
                }
            });
        if let Some(c) = p.clips.get(&self.clip) {
            ui.separator();
            ui.colored_label(DIM, "SELECTED CLIP");
            let links = p.clips.values().filter(|a| a.content == c.content).count();
            let name = if c.name.is_empty() {
                "Pattern"
            } else {
                &c.name
            };
            if links > 1 {
                ui.colored_label(col, format!("{name}    ·    {links} linked"));
            } else {
                ui.colored_label(col, name);
            }
            let origin = p.bar_position(c.at);
            Grid::new("clip fields").min_col_width(72.).show(ui, |ui| {
                for (label, field, value, offset) in [
                    ("Start bar", "at", c.at, 1.),
                    ("Length", "length", c.length, 0.),
                    ("Pattern", "loop_ticks", c.loop_ticks.unwrap_or(c.length), 0.),
                ] {
                    ui.label(label);
                    if let Some(v) = number(
                        ui,
                        label,
                        if offset==1. {origin+1.} else {p.bar_position(c.at+value)-origin},
                        if offset == 0. { 0.001 } else { 1. }..=10000.,
                        if offset == 1. { "" } else if value == p.bar_at(c.at).2 { " bar" } else { " bars" },
                    ) {
                        self.submit_at("clip_settings",
                            rev,
                            vec![json!({"op":"clip.update","id":self.clip,"value":{(field):if offset==1. {p.bar_tick(v-1.)} else {(p.bar_tick(origin+v)-c.at).max(1)}}})],
                        )
                    }
                    ui.end_row()
                }
            });
            ui.horizontal_wrapped(|ui| {
                self.button(ui, "piano", "Piano roll", false);
                if links > 1 {
                    self.button(ui, "unique", "Make unique", false);
                }
                if c.loop_ticks.is_some() && ui.button("Unloop").clicked() {
                    self.submit_command(
                        "clip_settings",
                        vec![
                            json!({"op":"clip.update","id":self.clip,"value":{"loop_ticks":null}}),
                        ],
                    )
                }
            });
        }
        ui.separator();
        ui.colored_label(DIM, "DEVICES");
        for k in &t.chain {
            let d = &p.devices[k];
            if ui
                .add_sized(
                    [ui.available_width(), 28.],
                    Button::new(format!(
                        "●   {}     ›",
                        d.preset.as_ref().unwrap_or(&d.kind)
                    )),
                )
                .clicked()
            {
                self.device = k.clone();
                self.editor(Editor::Devices)
            }
        }
        self.button(ui, "devices", "Edit chain", false);
        ui.separator();
        ui.colored_label(DIM, "OUTPUT");
        ui.label(p.tracks.get(&t.output).map_or("Master", |v| &v.name));
        self.button(ui, "mix", "Open mixer", false);
    }
}
impl App {
    pub fn structure(&mut self, ui: &mut Ui) {
        let p = self.client.project.clone();
        let tick = self.tick();
        let bar = p.bar_ticks(tick);
        ScrollArea::vertical().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("Song structure");
                if ui.button("+ Section").clicked() {
                    self.submit_command("song_map",vec![
                        json!({"op":"section.create","value":{"at":tick,"length":p.bar_tick(p.bar_position(tick)+4.)-tick,"name":format!("Part {}",p.sections.len()+1)}}),
                    ])
                }
                if ui.button("+ Marker").clicked() {
                    self.submit_command("song_map",vec![
                        json!({"op":"marker.create","value":{"at":tick,"name":format!("Cue {}",p.markers.len()+1)}}),
                    ])
                }
                ui.checkbox(&mut self.move_tempo, "Move tempo and meter");
            });
            let mut sections: Vec<_> = p.sections.iter().collect();
            sections.sort_by_key(|(_, s)| s.at);
            ui.horizontal_wrapped(|ui| {
                for (id, s) in sections {
                    if ui
                        .selectable_label(&self.section_key == id, format!("{}  ·  bar {}", s.name, 1 + p.bar_at(s.at).0))
                        .clicked()
                    {
                        self.section_key = id.clone();
                        self.section_at = p.bar_at(s.at).0+1;
                    }
                }
            });
            if let Some(s) = p.sections.get(&self.section_key) {
                ui.horizontal(|ui| {
                    ui.label("Move to bar");
                    ui.add(DragValue::new(&mut self.section_at).range(1..=10000));
                    if ui.button("Move section").clicked() {
                        let dst = alujo_studio::ops::arrangement::destination(&p, s, self.section_at, self.move_tempo);
                        let ops = section(&p, &self.section_key, dst, self.move_tempo);
                        if !ops.is_empty() {
                            self.submit_command("song_map",ops)
                        }
                    }
                    if let Some(n) = number(ui, "Section length", p.bar_position(s.at+s.length)-p.bar_position(s.at), 1.0..=10000., " bars") {
                        self.submit_command("song_map",vec![
                            json!({"op":"section.update","id":self.section_key,"value":{"length":p.bar_tick(p.bar_position(s.at)+n)-s.at}}),
                        ])
                    }
                    if ui.button("Remove label").clicked() {
                        self.submit_command("song_map",vec![json!({"op":"section.delete","id":self.section_key})])
                    }
                });
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label("At playhead");
                ui.menu_button("Key", |ui| {
                    for (n, name) in NAMES.iter().enumerate() {
                        ui.menu_button(*name, |ui| {
                            egui::ScrollArea::vertical().max_height(330.).show(ui, |ui| {
                                for &(scale, _) in alujo_studio::theory::SCALES {
                                    if ui.button(format!("{name} {scale}")).clicked() {
                                        let mut keys = p.keys.clone();
                                        keys.retain(|k| k.at != tick);
                                        keys.push(alujo_studio::model::Key {
                                            at: tick,
                                            tonic: n as u8,
                                            scale: scale.into(),
                                        });
                                        keys.sort_by_key(|k| k.at);
                                        self.submit_command("song_map",vec![json!({"op":"key.write","value":keys})]);
                                        ui.close_kind(egui::UiKind::Menu)
                                    }
                                }
                            });
                        });
                    }
                });
                ui.menu_button("Chord", |ui| {
                    for (n, name) in NAMES.iter().enumerate() {
                        ui.menu_button(*name, |ui| {
                            egui::ScrollArea::vertical().max_height(330.).show(ui, |ui| {
                                for &(quality, _) in alujo_studio::theory::chords() {
                                    if ui.button(format!("{name} {quality}")).clicked() {
                                        let mut list = p.chords.clone();
                                        list.retain(|c| c.at != tick);
                                        list.push(Chord {
                                            at: tick,
                                            root: n as u8,
                                            length: bar,
                                            quality: quality.into(),
                                            ..Default::default()
                                        });
                                        list.sort_by_key(|c| c.at);
                                        self.submit_command("song_map",vec![json!({"op":"chord.write","value":list})]);
                                        ui.close_kind(egui::UiKind::Menu)
                                    }
                                }
                            });
                        });
                    }
                });
                ui.menu_button("Meter", |ui| {
                    for (numerator, denominator) in [(2, 4), (3, 4), (4, 4), (5, 4), (6, 8), (7, 8), (12, 8)] {
                        if ui.button(format!("{numerator}/{denominator}")).clicked() {
                            let mut m = p.meter.clone();
                            m.retain(|v| v.at != tick);
                            m.push(Meter {
                                at: tick,
                                numerator,
                                denominator,
                            });
                            m.sort_by_key(|v| v.at);
                            self.submit_command("song_map",vec![json!({"op":"meter.write","value":m})]);
                            ui.close()
                        }
                    }
                });
                if ui.button("+ Tempo change").clicked() {
                    let mut t = p.tempo.clone();
                    t.retain(|v| v.at != tick);
                    t.push(Tempo {
                        at: tick,
                        ..Default::default()
                    });
                    t.sort_by_key(|v| v.at);
                    self.submit_command("song_map",vec![json!({"op":"tempo.write","value":t})])
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Tempo");
                for (i, t) in p.tempo.iter().enumerate() {
                    ui.label(format!("Bar {}", p.bar_at(t.at).0 + 1));
                    if let Some(v) = number(ui, "Tempo", t.bpm.as_bpm(), 10.0..=999., " bpm") {
                        let mut list = p.tempo.clone();
                        list[i].bpm = alujo_time::MicroBpm::from_bpm(v);
                        self.submit_command("song_map",vec![json!({"op":"tempo.write","value":list})])
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Chords");
                for ch in &p.chords {
                    if ui
                        .button(format!("{} {} · {}", NAMES[ch.root as usize], ch.quality, p.bar_at(ch.at).0+1))
                        .clicked()
                    {
                        self.client.command(json!({"op":"locate","tick":ch.at}))
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Markers");
                for (k, m) in &p.markers {
                    if ui.button(&m.name).clicked() {
                        self.client.command(json!({"op":"locate","tick":m.at}))
                    }
                    if ui.small_button("×").clicked() {
                        self.submit_command("song_map",vec![json!({"op":"marker.delete","id":k})])
                    }
                }
            });
        });
    }
}
