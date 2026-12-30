use super::*;
impl App {
    pub fn editor(&mut self, e: Editor) {
        let l = &mut self.prefs.layout;
        if e == Editor::Mix && l.dock != Dock::Window {
            l.dock = Dock::Full
        } else if l.dock == Dock::Full && l.editor != e {
            l.dock = Dock::Float
        }
        l.editor = e;
    }
    pub fn pick_track(&mut self, id: &str) {
        let tick = self.tick();
        let p = &self.client.project;
        let key = p
            .clips
            .iter()
            .filter(|(_, c)| c.track == id)
            .min_by_key(|(_, c)| (!(c.at <= tick && c.at + c.length > tick), c.at))
            .map(|(id, _)| id.clone());
        if let Some(key) = key {
            self.pick(&key, false)
        } else {
            self.track = id.to_string();
            self.clip.clear();
            self.selected.clear();
            self.client.command(json!({"op":"select","track":id}));
        }
    }
    pub fn pick(&mut self, id: &str, extend: bool) {
        let Some(c) = self.client.project.clips.get(id) else {
            return;
        };
        if !extend {
            self.selected.clear()
        }
        self.selected.insert(id.to_owned());
        self.track = c.track.clone();
        self.clip = id.to_owned();
        self.client
            .command(json!({"op":"select","track":self.track}))
    }
    fn submit_command(&mut self, id: &str, ops: Vec<Value>) {
        if !declared_edit(id, &ops) {
            self.message = format!("Blocked undeclared edit for {id}");
            return;
        }
        self.client.edit(ops)
    }
    fn after_create(&mut self, command: &str, id: String, ops: Vec<Value>) {
        self.clip = id;
        self.selected.clear();
        if !self.clip.is_empty() {
            self.selected.insert(self.clip.clone());
        }
        self.submit_command(command, ops)
    }
    pub fn create(&mut self, at: i64) {
        if !self.client.project.tracks.contains_key(&self.track) {
            self.new_track("keys", "instrument");
            return;
        }
        let (id, ops) = add_clip(&self.track, at, self.client.project.bar_ticks(at));
        self.after_create("clip", id, ops)
    }
    pub fn new_track(&mut self, name: &str, kind: &str) {
        let (track, clip, ops) = add_track(name, kind, self.client.project.tracks.len());
        self.track = track;
        self.after_create("add", clip, ops)
    }
    pub fn update_track(&mut self, id: &str, value: Value) {
        self.client
            .edit(vec![json!({"op":"track.update","id":id,"value":value})]);
    }
    pub fn split(&mut self, id: &str, at: i64) {
        if self
            .client
            .project
            .clips
            .get(id)
            .is_some_and(|c| c.at < at && at < c.at + c.length)
        {
            self.submit_command("split", vec![json!({"op":"clip.split","id":id,"at":at})]);
        } else {
            self.message = "Place the playhead inside a clip to split it.".into()
        }
    }
    fn navigate(&mut self, id: &str) {
        let extend = id.starts_with("extend_");
        let dir = id.trim_start_matches("extend_");
        let p = &self.client.project;
        let n = if matches!(dir, "up" | "previous") {
            -1
        } else {
            1
        };
        if matches!(dir, "up" | "down") {
            let ids = tracks(p);
            let i = ids.iter().position(|k| k == &self.track).unwrap_or(0);
            if let Some(k) = ids.get(i.saturating_add_signed(n)) {
                let old = self.selected.clone();
                self.pick_track(k);
                if extend {
                    self.selected.extend(old)
                }
            }
        } else {
            let mut ids = p
                .clips
                .iter()
                .filter(|(_, c)| c.track == self.track)
                .collect::<Vec<_>>();
            ids.sort_by_key(|(_, c)| c.at);
            let i = ids.iter().position(|(k, _)| *k == &self.clip);
            if let Some((k, _)) = ids.get(i.map_or(0, |i| i.saturating_add_signed(n))) {
                self.pick(&(*k).clone(), extend)
            }
        }
    }
    pub fn enabled(&self, id: &str) -> bool {
        if matches!(id, "clip" | "add" | "save" | "undo" | "redo" | "version") {
            return self.client.connected;
        }
        if matches!(id, "mute" | "solo") {
            return self.client.project.tracks.contains_key(&self.track);
        }
        if matches!(
            id,
            "copy"
                | "unique"
                | "linked"
                | "split"
                | "delete"
                | "earlier"
                | "later"
                | "above"
                | "below"
                | "shorter"
                | "longer"
                | "note"
        ) {
            return self.client.project.clips.contains_key(&self.clip);
        }
        true
    }
    pub fn button(&mut self, ui: &mut Ui, id: &str, title: &str, active: bool) {
        let c = COMMANDS.iter().find(|c| c.id == id).unwrap();
        let b = Button::new(RichText::new(title).color(if active { MINT } else { FG }))
            .selected(active);
        let name = format!("{}   {}", c.title, label(self.prefs.binding(c)));
        let r = ui.add_enabled(self.enabled(id), b).on_hover_text(&name);
        r.widget_info(|| WidgetInfo::labeled(Role::Button, r.enabled(), &name));
        if r.clicked() {
            self.run(id)
        }
    }
    pub fn run(&mut self, id: &str) {
        if !self.enabled(id) {
            self.message = "Select a clip or track first.".into();
            return;
        }
        let p = self.client.project.clone();
        let status = &self.client.status;
        let tick = self.tick();
        let grid = self.time.grid;
        let mut ops = vec![];
        match id {
            "palette" => {
                self.palette = true;
                self.query.clear()
            }
            "new" | "open" => {
                let dialog = rfd::FileDialog::new().set_title(if id == "new" {
                    "Select an empty folder for your project"
                } else {
                    "Select the Alujo project folder"
                });
                if let Some(dir) = dialog.pick_folder() {
                    self.switch(dir, id == "new")
                }
            }
            "save" => self.client.checkpoint(),
            "layout" => self.settings = true,
            "browser" => self.prefs.layout.browser ^= true,
            "inspector" => self.prefs.layout.inspector ^= true,
            "arrange" => self.editor(Editor::Hidden),
            "rack" => self.editor(Editor::Rack),
            "piano" => self.editor(Editor::Piano),
            "mix" => self.editor(Editor::Mix),
            "history" | "version" | "agent" => {
                self.author = if id == "agent" {
                    "agent".into()
                } else {
                    String::new()
                };
                self.editor(Editor::History)
            }
            "devices" => self.editor(Editor::Devices),
            "automation" => self.editor(Editor::Automation),
            "structure" => self.editor(Editor::Structure),
            "diagnostics" => self.editor(Editor::Diagnostics),
            "expand" => {
                self.prefs.layout.dock = if self.prefs.layout.dock == Dock::Full {
                    Dock::Float
                } else {
                    Dock::Full
                }
            }
            "detach" => {
                self.prefs.layout.dock = if self.prefs.layout.dock == Dock::Window {
                    Dock::Bottom
                } else {
                    Dock::Window
                }
            }
            "play" => self
                .client
                .command(json!({"op":if status["playing"]==true{"pause"}else{"play"}})),
            "stop" => self.client.command(json!({"op":"stop"})),
            "click" => self
                .client
                .command(json!({"op":"metronome","enabled":status["metronome"]!=true})),
            "loop" => {
                let (start, end) = p
                    .clips
                    .get(&self.clip)
                    .map(|c| (c.at, c.at + c.length))
                    .unwrap_or((0, p.end_tick().max(BAR)));
                self.client.command(
                    json!({"op":"loop","enabled":status["loop"]!=true,"start":start,"end":end}),
                );
            }
            "undo" | "redo" => ops.push(json!({"op":format!("history.{id}"),"by_author":true})),
            "add" => self.new_track("keys", "instrument"),
            "clip" => self.create(tick / grid * grid),
            "note" => {
                ops = self.piano.step(&p, &self.clip, self.step_key);
                self.editor(Editor::Piano)
            }
            "mute" | "solo" => {
                let t = &p.tracks[&self.track];
                ops.push(json!({"op":"track.update","id":self.track,"value":{(id):if id=="mute"{!t.mute}else{!t.solo}}}))
            }
            "copy" | "linked" | "earlier" | "later" | "above" | "below" | "shorter" | "longer" => {
                let clips = self
                    .selected
                    .iter()
                    .filter_map(|k| p.clips.get(k))
                    .collect::<Vec<_>>();
                let span = clips.iter().map(|c| c.at + c.length).max().unwrap_or(0)
                    - clips.iter().map(|c| c.at).min().unwrap_or(0);
                let (action, dt, dy) = match id {
                    "copy" => (Action::Copy, span, 0),
                    "linked" => (Action::Link, span, 0),
                    "earlier" => (Action::Move, -grid, 0),
                    "later" => (Action::Move, grid, 0),
                    "above" => (Action::Move, 0, -1),
                    "below" => (Action::Move, 0, 1),
                    "shorter" => (Action::Resize, -grid, 0),
                    _ => (Action::Resize, grid, 0),
                };
                (ops, self.selected) = transform(&p, &self.selected, action, dt, dy);
                self.clip = self.selected.first().cloned().unwrap_or_default();
            }
            "unique" | "delete" => {
                for key in &self.selected {
                    ops.push(
                        json!({"op":if id=="unique"{"clip.unlink"}else{"clip.delete"},"id":key}),
                    )
                }
            }
            "all" => {
                self.selected = p.clips.keys().cloned().collect();
                if let Some(k) = self.selected.first() {
                    self.clip = k.clone()
                }
            }
            "split" => self.split(&self.clip.clone(), tick),
            "in" | "out" => {
                timeline::zoom(&mut self.time, if id == "in" { 1.4 } else { 1. / 1.4 }, 0.5)
            }
            "fit" | "fitall" => {
                let clips = p
                    .clips
                    .iter()
                    .filter(|(k, _)| id == "fit" && self.selected.contains(*k))
                    .map(|(_, c)| c);
                let start = clips.clone().map(|c| c.at).min().unwrap_or(0);
                let end = clips.map(|c| c.at + c.length).max().unwrap_or(p.end_tick());
                self.time.offset = start as f32 / p.bar_ticks(0) as f32;
                self.time.span = ((end - start) as f32 / p.bar_ticks(0) as f32).clamp(1., 512.)
            }
            _ => self.navigate(id),
        }
        if !ops.is_empty() {
            self.submit_command(id, ops)
        }
    }
    pub fn shortcuts(&mut self, ctx: &Context) {
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = ev
            else {
                continue;
            };
            if key == Key::Escape {
                self.palette = false;
                self.settings = false;
                self.remap = None;
                self.time.drag = None;
                self.time.marquee = None;
                self.piano.cancel();
                self.piano_base = None;
                self.mix.cancel();
                ctx.memory_mut(|m| m.stop_text_input());
                return;
            }
            let s = chord(key, modifiers);
            if let Some(id) = self.remap.take() {
                if let Some(other) = COMMANDS
                    .iter()
                    .find(|c| c.id != id && self.prefs.binding(c) == s)
                {
                    self.message = format!("Already assigned to {}", other.title)
                } else {
                    self.prefs.keys.insert(id, s);
                }
                return;
            }
            if self.palette || self.settings {
                continue;
            }
            if ctx.egui_wants_keyboard_input()
                && !modifiers.alt
                && !matches!(
                    key,
                    Key::F4
                        | Key::F5
                        | Key::F6
                        | Key::F7
                        | Key::F8
                        | Key::F9
                        | Key::F10
                        | Key::F11
                        | Key::F12
                )
                && (!modifiers.command || matches!(key, Key::A | Key::Z | Key::Y))
            {
                continue;
            }
            if let Some(c) = COMMANDS.iter().find(|c| self.prefs.binding(c) == s) {
                self.run(c.id)
            }
        }
    }
}
