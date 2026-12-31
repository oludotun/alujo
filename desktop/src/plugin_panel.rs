//! Background library scans and transactional edits for the Devices panel.
use super::*;
use alujo_desktop::plugins::{self, Catalog, Entry};
use std::{sync::mpsc, thread};

enum Update {
    Entry(Entry),
    Message(String),
    Commit(u64, String, Value),
}
#[derive(Default)]
pub struct Panel {
    db: Catalog,
    rx: Option<mpsc::Receiver<Update>>,
    editing: bool,
    message: String,
    filter: String,
}
impl Panel {
    pub fn load() -> Self {
        match plugins::catalog() {
            Ok(db) => Self {
                db,
                ..Self::default()
            },
            Err(e) => Self {
                message: e.to_string(),
                ..Self::default()
            },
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
            for file in &files {
                match plugins::scan(file, &mut db, retry) {
                    Ok(e) => {
                        failed += usize::from(e.blocked.is_some());
                        if tx.send(Update::Entry(e)).is_err() {
                            return Ok(());
                        }
                    }
                    Err(e) => {
                        return Err(std::io::Error::other(format!("{} · {e}", file.display())));
                    }
                }
            }
            let _ = tx.send(Update::Message(format!(
                "{} files checked · {failed} blocked",
                files.len()
            )));
            Ok(())
        })
    }
    fn browse(&mut self, ui: &mut Ui) -> Option<Device> {
        let mut retry = None;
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
                                    insert = Some(Device {
                                        kind: "plugin".into(),
                                        plugin: Some(PluginRef {
                                            format: e.format.clone(),
                                            id: d.id.clone(),
                                            name: d.name.clone(),
                                            binary: e.hash.clone(),
                                            state: None,
                                        }),
                                        ..Default::default()
                                    })
                                }
                                ui.weak(format!(
                                    "{} {} · {} · {} · compatible · reproducibility untested",
                                    d.vendor,
                                    d.version,
                                    e.format.to_uppercase(),
                                    std::env::consts::ARCH
                                ));
                            });
                        }
                    }
                });
        });
        if let Some(path) = retry {
            self.scan(vec![path], true)
        }
        insert
    }
    fn controls(&self, ui: &mut Ui, d: &Device) -> Option<Device> {
        let r = d.plugin.as_ref()?;
        ui.strong(format!("{} · {}", r.name, r.format.to_uppercase()));
        let Some((_, info)) = plugins::find(&self.db, r) else {
            ui.label("Unavailable. Scan the original version to recover this effect. Its settings are preserved.");
            return None;
        };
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
                            ui.label(&p.name)
                                .on_hover_text(format!("Parameter {}", p.id));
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
        if let Some(rx) = &self.plugins.rx {
            match rx.try_recv() {
                Ok(Update::Entry(e)) => {
                    self.plugins.db.insert(e.path.clone(), e);
                }
                Ok(Update::Message(msg)) => {
                    self.message = msg.clone();
                    self.plugins.message = msg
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
        ui.add_enabled_ui(ready, |ui| {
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
                if let Some(next) = self.plugins.controls(ui, d) {
                    action = Some((self.device.clone(), next, false))
                }
            }
        });
        if !self.plugins.message.is_empty() {
            ui.weak(&self.plugins.message);
        }
        if let Some((id, d, insert)) = action {
            let root = self.root.clone();
            let rate = self.client.project.sample_rate;
            let base = self.client.revision;
            let track = self.track.clone();
            self.plugins.start(true, move |tx| {
                let d = plugins::checkpoint(&root, rate, d)?;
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
