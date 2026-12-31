//! Background library scans and transactional edits for the Devices panel.
use super::*;
use alujo_desktop::plugins::{self, Catalog, Entry, repeat};
use std::{sync::mpsc, thread};

mod presets;
mod printing;
pub(crate) mod routing;
#[cfg(all(test, windows))]
mod scan_test;
enum Update {
    Batch(u64, Vec<Value>),
    Entry(Entry),
    Message(String),
    Commit(u64, String, Value),
}
#[derive(Default)]
pub struct Panel {
    sharing: plugins::sharing::Sharing,
    pub(super) db: Catalog,
    results: BTreeMap<String, Value>,
    check: Option<thread::JoinHandle<(String, Value)>>,
    queue: std::collections::VecDeque<(Entry, alujo_plugin_bridge::Descriptor)>,
    rx: Option<mpsc::Receiver<Update>>,
    editing: bool,
    message: String,
    filter: String,
    presets: presets::Browser,
    tail: i64,
}
impl Panel {
    pub fn load() -> Self {
        match plugins::catalog() {
            Ok(db) => {
                let mut panel = Self {
                    sharing: plugins::sharing::Sharing::load(),
                    ..Default::default()
                };
                for entry in db.into_values() {
                    panel.install(entry, false)
                }
                panel
            }
            Err(e) => Self {
                message: e.to_string(),
                ..Self::default()
            },
        }
    }
    fn install(&mut self, e: Entry, update: bool) {
        let replaced = update && self.db.get(&e.path).is_some_and(|old| old.hash != e.hash);
        for d in &e.effects {
            let key = repeat::identity(&e, d);
            if let Some(report) = repeat::cached(&key) {
                self.results.insert(key, report);
            } else if replaced {
                self.queue.push_back((e.clone(), d.clone()))
            }
        }
        self.db.insert(e.path.clone(), e);
    }
    fn check_pending(&mut self) {
        if self.check.as_ref().is_some_and(|job| job.is_finished())
            && let Ok((key, report)) = self.check.take().unwrap().join()
        {
            self.results.insert(key, report);
        }
        if self.check.is_none()
            && let Some((e, d)) = self.queue.pop_front()
        {
            self.check = Some(thread::spawn(move || {
                (repeat::identity(&e, &d), repeat::test(&e, &d))
            }));
        }
    }
    pub fn busy(&self) -> bool {
        self.editing
    }
    fn start(
        &mut self,
        edit: bool,
        job: impl FnOnce(&mpsc::Sender<Update>) -> std::io::Result<()> + std::marker::Send + 'static,
    ) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.editing = edit;
        self.message = if edit {
            "Checking plugin state…"
        } else {
            "Scanning… "
        }
        .into();
        thread::spawn(move || {
            if let Err(e) = job(&tx) {
                let _ = tx.send(Update::Message(e.to_string()));
            }
        });
    }
    fn scan(&mut self, paths: Vec<PathBuf>, retry: bool) {
        self.start(false, move |tx| {
            let mut db = plugins::catalog()?;
            let mut files = vec![];
            for path in paths {
                plugins::discover(&path, 0, &mut files)?
            }
            let mut failed = 0;
            let mut skipped = 0;
            let mut reason = String::new();
            for file in &files {
                match plugins::scan(file, &mut db, retry) {
                    Ok(e) => {
                        failed += usize::from(e.blocked.is_some());
                        if tx.send(Update::Entry(e)).is_err() {
                            return Ok(());
                        }
                    }
                    Err(e) => {
                        skipped += 1;
                        if reason.is_empty() {
                            reason = format!(" · {} · {e}", file.display())
                        }
                    }
                }
            }
            let _ = tx.send(Update::Message(format!(
                "{} files · {failed} blocked · {skipped} unreadable{reason}",
                files.len()
            )));
            Ok(())
        })
    }
    fn browse(&mut self, ui: &mut Ui) -> Option<Device> {
        let mut retry = None;
        let mut retest = None;
        let mut insert = None;
        ui.collapsing("Plug-ins  ·  CLAP / VST3", |ui| {
            ui.weak("Scan trusted effects only. Plug-ins run with your account permissions.");
            ui.horizontal_wrapped(|ui| {
                if ui.button("Scan files…").clicked()
                    && let Some(paths) = rfd::FileDialog::new()
                        .add_filter("Effects", &["clap", "vst3"])
                        .pick_files()
                {
                    self.scan(paths, false)
                }
                if ui.button("Scan folder…").clicked()
                    && let Some(path) = rfd::FileDialog::new().pick_folder()
                {
                    self.scan(vec![path], false)
                }
                ui.add(
                    TextEdit::singleline(&mut self.filter)
                        .hint_text("Name or maker")
                        .desired_width(165.),
                );
            });
            let query = self.filter.to_lowercase();
            ScrollArea::vertical()
                .id_salt("catalog")
                .max_height(132.)
                .show(ui, |ui| {
                    for e in self.db.values() {
                        let path = e.path.display().to_string();
                        if let Some(reason) = &e.blocked {
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("Try again").clicked() {
                                    retry = Some(e.path.clone())
                                }
                                ui.label(format!("Blocked · {path} · {reason}"));
                            });
                        }
                        for d in &e.effects {
                            if !format!("{} {}", d.name, d.vendor)
                                .to_lowercase()
                                .contains(&query)
                            {
                                continue;
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .button(format!("+ {}", d.name))
                                    .on_hover_text(&path)
                                    .clicked()
                                {
                                    insert = Some(repeat::device(e, d));
                                    if !self.results.contains_key(&repeat::identity(e, d)) {
                                        retest = Some((e.clone(), d.clone()))
                                    }
                                }
                                let key = repeat::identity(e, d);
                                let state = self
                                    .results
                                    .get(&key)
                                    .and_then(|v| v["result"].as_str())
                                    .unwrap_or("Untested");
                                ui.weak(format!(
                                    "{} {} · {} · {} · {} · {state}",
                                    d.vendor,
                                    d.version,
                                    e.format.to_uppercase(),
                                    std::env::consts::ARCH,
                                    if d.instrument { "Instrument" } else { "Effect" }
                                ));
                                if ui
                                    .small_button("Test")
                                    .on_hover_text(
                                        "Compare independent ten-second renders and state recall",
                                    )
                                    .clicked()
                                {
                                    retest = Some((e.clone(), d.clone()))
                                }
                            });
                        }
                    }
                });
        });
        if let Some(pair) = retest {
            self.queue.push_back(pair)
        }
        if let Some(path) = retry {
            self.scan(vec![path], true)
        }
        insert
    }
    fn controls(&self, ui: &mut Ui, d: &Device) -> Option<Device> {
        let r = d.plugin.as_ref()?;
        ui.strong(format!("{} · {}", r.name, r.format.to_uppercase()));
        let Some((entry, info)) = plugins::find(&self.db, r) else {
            ui.label("Unavailable. Scan the original version to recover this effect. Its settings are preserved.");
            return None;
        };
        if let Some(result) = self.results.get(&repeat::identity(entry, info)) {
            ui.label(format!(
                "Repeatability · {}  {}",
                result["result"].as_str().unwrap_or("Unknown"),
                result["error"].as_str().unwrap_or("")
            ));
        }
        ui.weak(if r.state.is_some() {
            "State saved in project"
        } else {
            "Parameter recall only"
        });
        let mut edit = None;
        ScrollArea::vertical()
            .id_salt(("parameters", &self.filter, &r.id))
            .max_height(128.)
            .show(ui, |ui| {
                for p in &info.params {
                    let key = p.id.to_string();
                    let value = d.params.get(&key).copied().unwrap_or(p.default);
                    ui.push_id(p.id, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(&p.name).on_hover_text(format!(
                                "Parameter {} · Default {} {}",
                                p.id, p.display, p.unit
                            ));
                            let v = controls::number(ui, &p.name, value, p.min..=p.max, "");
                            let reset = ui
                                .small_button("Reset")
                                .on_hover_text(format!("Reset {}", p.name))
                                .clicked();
                            if let Some(v) = if reset { Some(p.default) } else { v } {
                                let mut next = d.clone();
                                let v = if p.step > 0. {
                                    p.min + ((v - p.min) / p.step).round() * p.step
                                } else {
                                    v
                                };
                                next.params.insert(key, v.clamp(p.min, p.max));
                                edit = Some(next);
                            }
                        })
                    });
                }
            });
        edit
    }
}
impl App {
    pub fn plugin_updates(&mut self) {
        self.plugins.check_pending();
        if let Some(rx) = &self.plugins.rx {
            match rx.try_recv() {
                Ok(Update::Entry(e)) => {
                    self.plugins.install(e, true);
                }
                Ok(Update::Message(msg)) => {
                    self.message = msg.clone();
                    self.plugins.message = msg
                }
                Ok(Update::Batch(base, ops)) => {
                    self.plugins.message.clear();
                    if self.client.revision != base {
                        self.message = "Project changed while rendering. Retry.".into()
                    } else if ops.is_empty() {
                        self.message = "Already frozen.".into()
                    } else {
                        self.submit_at("device_settings", base, ops)
                    }
                }
                Ok(Update::Commit(base, id, op)) => {
                    self.plugins.message.clear();
                    if self.client.revision != base {
                        self.message = "Project changed during plugin edit. Retry the edit.".into()
                    } else {
                        self.device = id;
                        self.submit_at("device_settings", base, vec![op]);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.plugins.rx = None;
                    self.plugins.editing = false
                }
                Err(_) => {}
            }
        }
    }
    pub fn plugin_editor(&mut self, ui: &mut Ui, index: usize, selected: Option<&Device>) {
        let ready = self.plugins.rx.is_none() && self.client.pending == 0;
        let mut action = None;
        let mut editor = false;
        ui.add_enabled_ui(ready, |ui| {
            ui.menu_button("Host sharing", |ui| {
                use plugins::sharing::{Policy, Sharing};
                ui.weak("Applies to adjacent direct effects on next graph load. Routed and automated effects stay isolated.");
                let mut prefs = self.plugins.sharing.clone();
                let choices = [
                    (Policy::Type, "By plug-in type"),
                    (Policy::Instance, "Separate instances"),
                    (Policy::Maker, "By maker"),
                    (Policy::Together, "Together"),
                ];
                for (value, label) in choices {
                    ui.radio_value(&mut prefs.default, value, label);
                }
                if let Some(r) = selected.and_then(|d| d.plugin.as_ref()) {
                    ui.separator();
                    ui.label(&r.name);
                    let key = Sharing::key(r);
                    let mut policy = prefs.overrides.get(&key).copied();
                    ui.radio_value(&mut policy, None, "Use default");
                    for (value, label) in choices {
                        ui.radio_value(&mut policy, Some(value), label);
                    }
                    if let Some(p) = policy {
                        prefs.overrides.insert(key, p);
                    } else {
                        prefs.overrides.remove(&key);
                    }
                }
                if prefs != self.plugins.sharing {
                    match prefs.save() {
                        Ok(()) => self.plugins.sharing = prefs,
                        Err(e) => self.message = e.to_string(),
                    }
                }
            });
            self.routing(ui, selected);
            self.prints(ui, selected);
            self.preset_browser(ui, selected);
            if let Some(new) = self.plugins.browse(ui) {
                action = Some((fresh("dev"), new, true))
            }
            if let Some(d) = selected.filter(|d| d.plugin.is_some()) {
                if let Some(err) = self.client.status["error"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    ui.label(err);
                }
                if ui
                    .button("Restart from saved state")
                    .on_hover_text("Reload the live graph at the playhead")
                    .clicked()
                {
                    self.client
                        .command(json!({"op":"locate","tick":self.tick()}))
                }
                if cfg!(windows) && ui.button("Open plug-in window…").on_hover_text("Edit in a separate host. Close within 30 minutes to apply changes as one undoable edit.").clicked(){
                    editor=true;
                    action=Some((self.device.clone(),d.clone(),false));
                }
                if let Some(next) = self.plugins.controls(ui, d) {
                    action = Some((self.device.clone(), next, false))
                }
            }
        });
        if self.plugins.check.is_some() {
            ui.weak("Checking plug-in repeatability…");
        }
        if !self.plugins.message.is_empty() {
            ui.weak(&self.plugins.message);
        }
        if let Some((id, d, insert)) = action {
            let root = self.root.clone();
            let rate = self.client.project.sample_rate;
            let base = self.client.revision;
            let track = self.track.clone();
            self.plugins.start(true, move |tx| {
                let d = plugins::edit_plugin(&root, rate, d,editor)?;
                let index=if d.plugin.as_ref().is_some_and(|p|p.instrument){0}else{index};
                let op = if insert {
                    json!({"op":"device.insert","track":track,"index":index,"id":id,"value":d})
                } else {
                    json!({"op":"device.update","id":id,"value":{"plugin":d.plugin,"params":d.params}})
                };
                let _ = tx.send(Update::Commit(base, id, op));
                Ok(())
            })
        }
    }
}
