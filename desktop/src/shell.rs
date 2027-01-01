use super::*;
fn panel(fill: Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .inner_margin(7)
        .stroke(Stroke::new(1., BACK))
}
impl App {
    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            let (logo, _) = ui.allocate_exact_size(vec2(29., 26.), Sense::hover());
            for (x, h) in [(3., 5.), (10., 10.), (17., 6.), (24., 9.)] {
                let center = logo.left_center() + vec2(x, 0.);
                let d = vec2(h * 0.32, -h);
                ui.painter()
                    .line_segment([center - d, center + d], Stroke::new(4., MINT));
            }
            ui.label(RichText::new("alujo").strong().size(22.));
            ui.separator();
            let compact = ui.available_width() < 1030.;
            let project = self
                .client
                .project
                .name
                .chars()
                .take(if compact { 10 } else { 23 })
                .collect::<String>();
            let project = if self.client.branch == "main" {
                project
            } else {
                let branch: String = self
                    .client
                    .branch
                    .chars()
                    .take(if compact { 8 } else { 14 })
                    .collect();
                format!(
                    "{} · {branch}",
                    project
                        .chars()
                        .take(if compact { 3 } else { 9 })
                        .collect::<String>()
                )
            };
            ui.menu_button(format!("{project}   ⌄"), |ui| {
                ui.weak(format!("Branch · {}", self.client.branch));
                for id in [
                    "new",
                    "open",
                    "save",
                    "export",
                    "version",
                    "layout",
                    "diagnostics",
                ] {
                    let c = COMMANDS.iter().find(|c| c.id == id).unwrap();
                    if ui
                        .button(format!("{}    {}", c.title, label(self.prefs.binding(c))))
                        .clicked()
                    {
                        self.run(id);
                        ui.close()
                    }
                }
                ui.separator();
                if ui.button("Record audio…").clicked() {
                    self.recorder.open = true;
                    ui.close();
                }
                ui.separator();
                if ui.button("Audio and time editing…").clicked() {
                    self.audio_edit.open = true;
                    ui.close();
                }
                if ui.button("Project files…").clicked() {
                    self.media.open = true;
                    ui.close();
                }
                if ui.button("AI assistant…").clicked() {
                    self.assistant.open = true;
                    ui.close();
                }
                if ui.button("Comments…").clicked() {
                    self.open_comments();
                    ui.close();
                }
                if ui.button("Branches and mixer snapshots…").clicked() {
                    self.versions.open = true;
                    ui.close();
                }
                if ui.button("Model manager…").clicked() {
                    self.models.open = true;
                    ui.close();
                }
                if ui.button("Agent access and approvals…").clicked() {
                    self.agent_access.open = true;
                    ui.close();
                }
                ui.label("Recent projects");
                for path in self.prefs.recent.clone() {
                    if ui
                        .button(path.file_name().unwrap_or_default().to_string_lossy())
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        self.switch(path, false);
                        ui.close()
                    }
                }
            });
            ui.add_space(if compact {
                3.
            } else {
                (ui.available_width() * 0.12).max(10.)
            });
            for (id, title, tab) in [
                ("arrange", "Playlist", Editor::Hidden),
                ("rack", "Channel rack", Editor::Rack),
                ("piano", "Piano roll", Editor::Piano),
                ("mix", "Mixer", Editor::Mix),
            ] {
                self.button(ui, id, title, self.prefs.layout.editor == tab)
            }
            ui.with_layout(eframe::egui::Layout::right_to_left(Align::Center), |ui| {
                self.button(ui, "inspector", "Inspector", self.prefs.layout.inspector);
                self.button(ui, "browser", "Browser", self.prefs.layout.browser);
                if !compact {
                    self.button(ui, "agent", "Agent", false);
                    self.button(ui, "layout", "Workspace", false);
                }
                self.button(
                    ui,
                    "palette",
                    if compact {
                        "Find"
                    } else if cfg!(target_os = "macos") {
                        "Find    Cmd K"
                    } else {
                        "Find    Ctrl K"
                    },
                    false,
                );
            });
        });
    }
    fn transport(&mut self, ui: &mut Ui) {
        let p = self.client.project.clone();
        let tick = self.tick();
        let status = self.client.status.clone();
        let play = status["playing"] == true;
        ui.horizontal_centered(|ui| {
            let compact = ui.available_width() < 1060.;
            if !compact {
                self.button(ui, "undo", "↶", false);
                self.button(ui, "redo", "↷", false);
                ui.separator();
            }
            if ui
                .selectable_label(self.pattern, if self.pattern { "PAT" } else { "SONG" })
                .on_hover_text("Toggle pattern / song")
                .clicked()
            {
                self.pattern ^= true;
                let (a, b) = p
                    .clips
                    .get(&self.clip)
                    .map(|c| (c.at, c.at + c.loop_ticks.unwrap_or(c.length)))
                    .unwrap_or((0, BAR));
                self.client
                    .command(json!({"op":"loop","enabled":self.pattern,"start":a,"end":b}));
                if self.pattern {
                    self.client.command(json!({"op":"locate","tick":a}));
                }
            }
            if ui
                .add_sized(
                    [48., 32.],
                    Button::new(
                        RichText::new(if play { "Ⅱ" } else { "▶" })
                            .color(WELL)
                            .size(18.),
                    )
                    .fill(MINT),
                )
                .on_hover_text("Play or pause   Space")
                .clicked()
            {
                self.run("play")
            }
            self.button(ui, "stop", "Stop", false);
            self.button(ui, "loop", "Loop", status["loop"] == true);
            let (measure, beat, sub) = p.musical_position(tick);
            let meter = p.meter.iter().rev().find(|m| m.at <= tick).unwrap();
            let key = p.keys.iter().rev().find(|k| k.at <= tick).unwrap();
            let tempo = p.tempo.iter().rposition(|t| t.at <= tick).unwrap_or(0);
            let bpm = p.bpm_at(tick);
            Frame::new()
                .fill(WELL)
                .inner_margin(Margin::symmetric(11, 5))
                .corner_radius(5)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("{:03}:{:02}:{:02}", measure, beat, sub))
                            .monospace()
                            .size(19.)
                            .color(MINT),
                    );
                    ui.separator();
                    if let Some(b) = controls::number(ui, "Tempo", bpm, 10.0..=999., " bpm") {
                        let mut map = p.tempo.clone();
                        map[tempo].bpm = alujo_time::MicroBpm::from_bpm(b);
                        self.submit_command(
                            "tempo_edit",
                            vec![json!({"op":"tempo.write","value":map})],
                        )
                    }
                    if !compact {
                        ui.label(format!(
                            "  {}/{}   {} {}",
                            meter.numerator,
                            meter.denominator,
                            controls::NAMES[key.tonic as usize],
                            key.scale
                        ));
                    }
                });
            self.button(ui, "click", "Click", status["metronome"] == true);
            if !compact {
                ui.menu_button(
                    format!("Count-in  {}", status["count_in"].as_u64().unwrap_or(0)),
                    |ui| {
                        for n in [0, 1, 2, 4, 8] {
                            if ui.button(format!("{n} beats")).clicked() {
                                self.client.command(json!({"op":"count_in","beats":n}));
                                ui.close()
                            }
                        }
                    },
                );
            }
            ui.with_layout(eframe::egui::Layout::right_to_left(Align::Center), |ui| {
                let mut vol = status["volume"].as_f64().unwrap_or(0.65);
                if ui
                    .add(
                        Slider::new(&mut vol, 0.0..=1.)
                            .text("Out")
                            .show_value(false),
                    )
                    .changed()
                {
                    self.client.command(json!({"op":"volume","value":vol}))
                }
                let (b, _) = ui.allocate_exact_size(
                    vec2(if compact { 60. } else { 130. }, 15.),
                    Sense::hover(),
                );
                let mut bars = vec![];
                for (i, key) in ["left", "right"].iter().enumerate() {
                    let level = status["meters"]["master"][key].as_f64().unwrap_or(0.) as f32;
                    let r =
                        Rect::from_min_size(b.min + vec2(0., i as f32 * 9.), vec2(b.width(), 6.));
                    bars.push((r, WELL));
                    bars.push((
                        r.with_max_x(r.left() + r.width() * level.clamp(0., 1.).sqrt()),
                        if level >= 1. { RED } else { MINT },
                    ));
                }
                gpu::rects(ui, b, bars);
            });
        });
    }
    fn side(&mut self, ui: &mut Ui, right: bool, window: bool) {
        let title = if right { "Inspector" } else { "Browser" };
        ui.horizontal(|ui| {
            ui.strong(title);
            ui.with_layout(eframe::egui::Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .small_button("×")
                    .on_hover_text(format!("Close {title}"))
                    .clicked()
                {
                    if right {
                        self.prefs.layout.inspector = false
                    } else {
                        self.prefs.layout.browser = false
                    }
                }
                if ui
                    .small_button(if window { "Dock" } else { "↗" })
                    .on_hover_text(format!("Detach or dock {title}"))
                    .clicked()
                {
                    if right {
                        self.prefs.layout.detached_inspector ^= true
                    } else {
                        self.prefs.layout.detached_browser ^= true
                    }
                }
            });
        });
        ui.separator();
        if right {
            let selection = (self.track.clone(), self.clip.clone());
            ScrollArea::vertical().show(ui, |ui| ui.push_id(selection, |ui| self.inspector(ui)));
        } else {
            self.browser(ui)
        }
    }
    fn detached(&mut self, ctx: &Context, name: &str) {
        let size = match name {
            "Inspector" => [self.prefs.layout.width, 650.],
            "Browser" => [280., 670.],
            _ => [960., 460.],
        };
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of(name),
            ViewportBuilder::default()
                .with_title(format!("Alujo · {name}"))
                .with_inner_size(size),
            |ui, _| {
                if ui.input(|i| i.viewport().close_requested()) {
                    match name {
                        "Inspector" => self.prefs.layout.detached_inspector = false,
                        "Browser" => self.prefs.layout.detached_browser = false,
                        _ => self.prefs.layout.dock = Dock::Bottom,
                    }
                }
                CentralPanel::default().show(ui, |ui| match name {
                    "Inspector" => {
                        if let Some(size) = ui.input(|i| i.viewport().inner_rect.map(|r| r.width()))
                            && size.is_finite()
                            && size >= 205.0
                        {
                            self.prefs.layout.width = size.round().clamp(205., 600.);
                        }
                        self.side(ui, true, true)
                    }
                    "Browser" => self.side(ui, false, true),
                    _ => self.lower(ui),
                });
            },
        );
    }
    pub fn shell(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        Panel::top("title")
            .exact_size(48.)
            .frame(panel(DARK))
            .show(ui, |ui| self.header(ui));
        Panel::top("transport")
            .exact_size(58.)
            .frame(panel(PANEL))
            .show(ui, |ui| self.transport(ui));
        Panel::bottom("status")
            .exact_size(29.)
            .frame(
                Frame::new()
                    .inner_margin(Margin::symmetric(10, 3))
                    .fill(PANEL),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let c = &self.client;
                    ui.colored_label(
                        if c.connected { MINT } else { RED },
                        if !c.connected {
                            "Connecting".into()
                        } else if c.pending > 0 {
                            format!("Saving {}…", c.pending)
                        } else {
                            format!("Saved   r{}", c.revision)
                        },
                    );
                    let summary = format!(
                        "CPU {:.1}%    {:.1} ms    Audio",
                        c.status["load"].as_f64().unwrap_or(0.),
                        c.status["latency_ms"].as_f64().unwrap_or(0.)
                    );
                    let msg = c
                        .offline
                        .as_deref()
                        .filter(|_| !c.connected)
                        .or_else(|| c.status["error"].as_str().filter(|s| !s.is_empty()))
                        .unwrap_or(&self.message);
                    ui.add_sized(
                        [(ui.available_width() - 210.).max(100.), 21.],
                        Label::new(RichText::new(msg).small().color(DIM)).truncate(),
                    );
                    self.button(ui, "diagnostics", &summary, false);
                });
            });
        let l = self.prefs.layout.clone();
        if l.browser {
            if l.detached_browser {
                self.detached(&ctx, "Browser")
            } else {
                Panel::left("library")
                    .default_size(225.)
                    .min_size(163.)
                    .max_size(370.)
                    .resizable(true)
                    .frame(panel(DARK))
                    .show(ui, |ui| self.side(ui, false, false));
            }
        }
        if l.inspector {
            if l.detached_inspector {
                self.detached(&ctx, "Inspector")
            } else {
                let max = (ui.available_width() - 410.).clamp(205., 600.);
                let right = ui.available_rect_before_wrap().right();
                let response = Panel::right("inspector")
                    .exact_size(l.width.min(max))
                    .resizable(false)
                    .frame(panel(DARK))
                    .show(ui, |ui| self.side(ui, true, false));
                let edge = response.response.rect.left();
                let handle = ui
                    .interact(
                        response
                            .response
                            .rect
                            .with_max_x(edge + 4.)
                            .with_min_x(edge - 4.),
                        ui.scope_id().with("inspector width"),
                        Sense::click_and_drag(),
                    )
                    .on_hover_cursor(CursorIcon::ResizeHorizontal);
                handle.widget_info(|| {
                    WidgetInfo::slider(true, f64::from(l.width), "Inspector width")
                });
                if handle.dragged()
                    && let Some(x) = handle.interact_pointer_pos()
                {
                    self.prefs.layout.width = (right - x.x).round().clamp(205., max)
                }
                if handle.double_clicked() {
                    self.prefs.layout.width = 256.;
                }
                if handle.hovered() || handle.dragged() {
                    ui.painter().vline(
                        edge,
                        response.response.rect.y_range(),
                        Stroke::new(2., MINT),
                    );
                }
            }
        }
        let visible = l.editor != Editor::Hidden;
        if visible && l.dock == Dock::Window {
            self.detached(&ctx, "Editor")
        }
        if visible && l.dock == Dock::Bottom {
            Panel::bottom("editor")
                .min_size(180.)
                .default_size(306.)
                .resizable(true)
                .frame(panel(PANEL))
                .show(ui, |ui| self.lower(ui));
        }
        CentralPanel::default().frame(panel(DARK)).show(ui, |ui| {
            if visible && l.dock == Dock::Full {
                self.lower(ui);
                return;
            }
            let b = ui.available_rect_before_wrap();
            let mut playlist = b;
            if visible && l.dock == Dock::Float {
                let h = (b.height() * if l.editor == Editor::Rack { 0.39 } else { 0.54 }).max(194.);
                let w = (b.width() * 0.91).max(420.);
                let win = Window::new("Editor")
                    .id(Id::unique("floating_editor"))
                    .title_bar(false)
                    .frame(
                        Frame::window(ui.style())
                            .fill(PANEL)
                            .stroke(Stroke::new(1., EDGE)),
                    )
                    .default_pos(pos2(b.center().x - w / 2., b.bottom() - h - 18.))
                    .default_size([w, h])
                    .min_size([400., 155.])
                    .resizable(true)
                    .constrain_to(b)
                    .show(&ctx, |ui| {
                        ui.set_min_size(ui.available_size());
                        self.lower(ui);
                    });
                if let Some(win) = win {
                    let bottom = win.response.rect.top() - 5.;
                    if bottom > b.top() + 150. {
                        playlist.max.y = bottom;
                    }
                }
            }
            ui.scope_builder(UiBuilder::new().max_rect(playlist), |ui| {
                ui.shrink_clip_rect(playlist);
                self.timeline(ui);
            });
        });
    }
    fn lower(&mut self, ui: &mut Ui) {
        let ed = self.prefs.layout.editor;
        ui.horizontal(|ui| {
            ui.label(RichText::new("⁝⁝").color(DIM));
            for (id, name, tab) in [
                ("rack", "Channel rack", Editor::Rack),
                ("piano", "Piano roll", Editor::Piano),
                ("mix", "Mixer", Editor::Mix),
                ("devices", "Devices", Editor::Devices),
                ("automation", "Automation", Editor::Automation),
                ("history", "History", Editor::History),
            ] {
                if ui.available_width() > 210. || ed == tab {
                    self.button(ui, id, name, ed == tab)
                }
            }
            ui.with_layout(eframe::egui::Layout::right_to_left(Align::Center), |ui| {
                self.button(ui, "arrange", "×", false);
                self.button(ui, "expand", "⛶", false);
                self.button(ui, "detach", "↗", false);
                let dock = &mut self.prefs.layout.dock;
                if ui
                    .small_button(if *dock == Dock::Float {
                        "Dock"
                    } else {
                        "Float"
                    })
                    .clicked()
                {
                    *dock = if *dock == Dock::Float {
                        Dock::Bottom
                    } else {
                        Dock::Float
                    }
                }
            });
        });
        ui.separator();
        ui.push_id(ed as u8, |ui| match ed {
            Editor::Rack => self.rack(ui),
            Editor::Piano => {
                let p = self.client.project.clone();
                if !p.clips.contains_key(&self.clip) {
                    ui.label("Select a clip or create one here.");
                    self.button(ui, "clip", "+ Clip", false);
                    return;
                }
                let col = color(
                    tracks(&p)
                        .iter()
                        .position(|k| k == &self.track)
                        .unwrap_or(0),
                );
                self.piano.sync(
                    self.client.revision,
                    self.tick(),
                    self.client.status["playing"] == true,
                );
                let ops = self.piano.show(ui, &p, &self.clip, col, self.tick());
                if self.piano.editing() {
                    self.piano_base.get_or_insert(self.client.revision);
                }
                if let Some((key, velocity)) = self.piano.audition.take() {
                    self.client.command(
                        json!({"op":"audition","track":self.track,"key":key,"velocity":velocity}),
                    )
                }
                if !ops.is_empty() {
                    {
                        let base = self.piano_base.take().unwrap_or(self.client.revision);
                        self.submit_at("edit_notes", base, ops)
                    }
                }
                if !self.piano.editing() {
                    self.piano_base = None;
                }
            }
            Editor::Mix => self.mixer(ui),
            Editor::Automation => self.automation(ui),
            Editor::Devices => ScrollArea::vertical().show(ui, |ui| self.devices(ui)).inner,
            Editor::History => self.history(ui),
            Editor::Structure => self.structure(ui),
            Editor::Diagnostics => {
                ScrollArea::vertical().show(ui, |ui| {
                    if let Some(cmd) = live::diagnostics(ui, &self.client.status) {
                        self.client.command(cmd)
                    }
                });
            }
            Editor::Hidden => {}
        });
    }
}
impl App {
    pub fn dialogs(&mut self, ctx: &Context) {
        self.agent_access.show(ctx, &self.root, &mut self.client);
        self.assistant_dialog(ctx);
        self.comment_dialog(ctx);
        self.versions.show(
            ctx,
            &self.root,
            &mut self.client,
            self.recorder.busy() || self.plugins.busy() || self.delivery.busy(),
        );
        self.models.show(ctx, &self.client.status);
        self.delivery_dialogs(ctx);
        self.recording_dialog(ctx);
        self.audio_tools(ctx);
        self.media_dialog(ctx);
        if self.palette {
            let mut open = true;
            Window::new("Commands")
                .open(&mut open)
                .collapsible(false)
                .anchor(Align2::CENTER_TOP, [0., 90.])
                .default_width(430.)
                .show(ctx, |ui| {
                    let r = ui.add(
                        TextEdit::singleline(&mut self.query)
                            .hint_text("Find a command")
                            .desired_width(f32::INFINITY),
                    );
                    r.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Find a command"));
                    r.request_focus();
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    let mut first = true;
                    ScrollArea::vertical().max_height(380.).show(ui, |ui| {
                        for c in COMMANDS {
                            if !c.title.to_lowercase().contains(&self.query.to_lowercase()) {
                                continue;
                            }
                            let enabled = self.enabled(c.id);
                            let title =
                                format!("{}      {}", c.title, label(self.prefs.binding(c)));
                            if ui
                                .add_enabled(enabled, Button::new(title).selected(first && enabled))
                                .clicked()
                                || (first && enter && enabled)
                            {
                                self.palette = false;
                                r.surrender_focus();
                                self.run(c.id);
                                break;
                            }
                            if enabled {
                                first = false
                            }
                        }
                    });
                });
            self.palette &= open;
        }
        if self.settings {
            let mut show = true;
            Window::new("Workspace and shortcuts")
                .open(&mut show)
                .default_width(480.)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Scale");
                        if ui
                            .add(
                                Slider::new(&mut self.prefs.layout.zoom, 0.7..=2.0)
                                    .step_by(0.05)
                                    .suffix("×"),
                            )
                            .changed()
                        {
                            ctx.set_zoom_factor(self.prefs.layout.zoom)
                        }
                        if ui.button("Reset").clicked() {
                            self.prefs.layout = Default::default();
                            ctx.set_zoom_factor(1.);
                            ctx.memory_mut(|m| m.reset_areas())
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.prefs.layout.inspector, "Inspector");
                        ui.add(
                            Slider::new(&mut self.prefs.layout.width, 205.0..=600.0)
                                .text("Width")
                                .suffix(" pt"),
                        );
                    });
                    let mut grace = self.prefs.disconnect_grace.unwrap_or(2);
                    if ui
                        .add(
                            Slider::new(&mut grace, 0..=60)
                                .text("Keep playing after disconnect")
                                .suffix(" s"),
                        )
                        .changed()
                    {
                        self.prefs.disconnect_grace = Some(grace);
                        self.client
                            .command(json!({"op":"disconnect_grace","seconds":grace}));
                    }
                    ui.horizontal(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut self.layout_name).hint_text("Layout name"),
                        )
                        .widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Layout name"));
                        if ui
                            .add_enabled(
                                !self.layout_name.trim().is_empty(),
                                Button::new("Save layout"),
                            )
                            .clicked()
                        {
                            self.prefs
                                .saved
                                .insert(self.layout_name.trim().into(), self.prefs.layout.clone());
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (name, l) in &self.prefs.saved {
                            if ui.button(name).clicked() {
                                self.prefs.layout = l.clone();
                                ctx.set_zoom_factor(l.zoom);
                                ctx.memory_mut(|m| m.reset_areas());
                            }
                        }
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Shortcut preset");
                        for name in ["FL Studio", "Live", "Logic"] {
                            if ui.button(name).clicked() {
                                self.prefs.preset(name);
                                self.remap = None;
                            }
                        }
                    });
                    ui.label("Select a binding and press a key combination. Escape cancels.");
                    ScrollArea::vertical().max_height(360.).show(ui, |ui| {
                        Grid::new("bindings")
                            .min_col_width(160.)
                            .striped(true)
                            .show(ui, |ui| {
                                for c in COMMANDS {
                                    ui.label(c.title);
                                    let value = if self.remap.as_deref() == Some(c.id) {
                                        "Press keys…".to_string()
                                    } else {
                                        label(self.prefs.binding(c))
                                    };
                                    if ui.button(value).clicked() {
                                        self.remap = Some(c.id.into())
                                    }
                                    ui.end_row()
                                }
                            });
                    });
                    ui.label(&self.message);
                });
            self.settings &= show;
            if !show {
                self.remap = None
            }
        }
        if let Some(conflict) = self.client.conflict.clone() {
            Window::new("Concurrent change")
                .collapsible(false)
                .anchor(Align2::CENTER_CENTER, [0., 0.])
                .show(ctx, |ui| {
                    ui.label(conflict);
                    ui.horizontal(|ui| {
                        if ui.button("Keep mine").clicked() {
                            self.client.resolve(true)
                        }
                        if ui.button("Keep theirs").clicked() {
                            self.client.resolve(false)
                        }
                    });
                });
        }
        if self.recovery {
            Window::new("Recovered project")
                .collapsible(false)
                .show(ctx, |ui| {
                    for w in &self.client.warnings {
                        ui.label(w);
                    }
                    if ui.button("Review history").clicked() {
                        self.recovery = false;
                        self.editor(Editor::History)
                    }
                    if ui.button("Continue").clicked() {
                        self.recovery = false;
                    }
                });
        }
        if self
            .closing
            .is_some_and(|t| t.elapsed() > Duration::from_secs(4))
        {
            Window::new("Waiting for edits to finish").show(ctx, |ui| {
                if ui.button("Keep working").clicked() {
                    self.closing = None
                }
                if ui.button("Close with unsaved changes").clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Close)
                }
            });
        }
    }
    fn history(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("History");
            ui.add(
                TextEdit::singleline(&mut self.author)
                    .hint_text("Filter by author")
                    .desired_width(110.),
            )
            .widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Filter history by author"));
            ui.add(
                TextEdit::singleline(&mut self.version)
                    .hint_text("Name a version")
                    .desired_width(136.),
            )
            .widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Version name"));
            if ui.button("Save version").clicked() && !self.version.trim().is_empty() {
                self.client.version(self.version.trim());
                self.version.clear()
            }
            let p = self.client.project.clone();
            ui.menu_button("Restore", |ui| {
                if p.versions.is_empty() {
                    ui.label("No named versions yet");
                }
                for (name, rev) in &p.versions {
                    if ui.button(format!("{name} · r{rev}")).clicked() {
                        self.client.restore(name);
                        ui.close()
                    }
                }
            });
        });
        ScrollArea::vertical().show(ui, |ui| {
            for event in self.client.history.iter().rev().filter(|e| {
                e.author
                    .to_lowercase()
                    .contains(&self.author.to_lowercase())
            }) {
                ui.horizontal(|ui| {
                    ui.monospace(format!("#{:04}", event.revision));
                    ui.colored_label(MINT, &event.author);
                    ui.label(&event.title);
                });
            }
        });
    }
}
