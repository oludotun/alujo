//! Project menu owner controls. All RPC, rendering and metering stay off
//! the UI thread. A review belongs to one source and one journal revision.
use super::*;
use std::thread::{self, JoinHandle};

#[derive(Default)]
pub struct Panel {
    pub open: bool,
    data: Value,
    review: Value,
    choices: Value,
    job: Option<JoinHandle<alujo_studio::Result<Value>>>,
    message: String,
    name: String,
    agent: String,
    branch: String,
    snapshot: String,
    fields: BTreeSet<String>,
    devices: BTreeSet<String>,
    tracks: BTreeSet<String>,
    blind: bool,
    pair: Value,
    labels: [String; 2],
    confirm: String,
}
fn option(ui: &mut Ui, selected: &mut BTreeSet<String>, id: &str, label: &str) {
    let mut on = selected.contains(id);
    if ui.checkbox(&mut on, label).changed() {
        if on {
            selected.insert(id.to_owned());
        } else {
            selected.remove(id);
        }
    }
}
fn picker(
    ui: &mut Ui,
    label: &str,
    selection: &mut BTreeSet<String>,
    items: impl FnOnce(&mut Ui, &mut BTreeSet<String>),
) {
    let count = if selection.is_empty() {
        "All".to_owned()
    } else {
        selection.len().to_string()
    };
    ui.menu_button(format!("{label} · {count}"), |ui| {
        if ui.button("Select all").clicked() {
            selection.clear()
        }
        ScrollArea::vertical()
            .max_height(260.)
            .show(ui, |ui| items(ui, selection));
    });
}
impl Panel {
    fn request(&mut self, root: &Path, mut args: Value) {
        if self.job.is_some() {
            return;
        }
        let root = root.to_owned();
        args["base"] = self.data["revision"].clone();
        let old = self.pair["id"].clone();
        if matches!(args["action"].as_str(), Some("prepare" | "list")) {
            self.pair = Value::Null
        }
        self.message.clear();
        self.job = Some(thread::spawn(move || {
            if !old.is_null() && args["action"] == "list" {
                let _ = shared::version_request(&root, json!({"action":"release","id":old}));
            }
            let mut result = shared::version_request(&root, args.clone())?;
            while result["rendering"] == true {
                thread::sleep(Duration::from_millis(200));
                result = shared::version_request(
                    &root,
                    json!({"action":"poll","id":result["id"],"base":args["base"]}),
                )?;
            }
            Ok(result)
        }))
    }
    fn clear_review(&mut self) {
        self.review = Value::Null;
        self.choices = json!({});
        self.confirm.clear();
    }
    fn poll(&mut self) {
        if !self.job.as_ref().is_some_and(|j| j.is_finished()) {
            return;
        }
        match self.job.take().unwrap().join() {
            Ok(Ok(v)) if v["branches"].is_object() => {
                self.data = v;
                self.clear_review();
                self.pair = Value::Null;
                if self.data["branches"].get(&self.branch).is_none()
                    || self.branch == self.data["active"]
                {
                    self.branch = self.data["branches"]
                        .as_object()
                        .unwrap()
                        .keys()
                        .find(|k| **k != self.data["active"])
                        .cloned()
                        .unwrap_or_default()
                }
                if self.data["snapshots"].get(&self.snapshot).is_none() {
                    self.snapshot = self.data["snapshots"]
                        .as_object()
                        .unwrap()
                        .keys()
                        .next()
                        .cloned()
                        .unwrap_or_default()
                }
            }
            Ok(Ok(v)) if v["conflicts"].is_array() => self.review = v,
            Ok(Ok(v)) => self.pair = v,
            Ok(Err(e)) => self.message = e.to_string(),
            Err(_) => self.message = "Version worker stopped".into(),
        }
    }
    fn prepare(&mut self, root: &Path, kind: &str, n: String, mut args: Value) {
        self.labels = if kind == "merge" {
            ["Prefer current".into(), "Prefer incoming".into()]
        } else {
            [
                self.data["active"].as_str().unwrap_or_default().to_owned(),
                n.clone(),
            ]
        };
        args["action"] = json!("prepare");
        args["kind"] = json!(kind);
        args["name"] = json!(n);
        args["blind"] = json!(self.blind);
        self.request(root, args)
    }
    fn remove(&mut self, ui: &mut Ui, root: &Path, action: &str, n: &str) {
        let key = format!("{action}/{n}");
        if self.confirm == key {
            if ui.button(format!("Confirm removal of {n}")).clicked() {
                self.request(root, json!({"action":action,"name":n}));
                self.confirm.clear()
            }
            if ui.button("Cancel").clicked() {
                self.confirm.clear()
            }
        } else if ui.button("Remove…").clicked() {
            self.confirm = key
        }
    }
    fn branches(&mut self, ui: &mut Ui, root: &Path) {
        ui.strong("Branches");
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.name)
                    .desired_width(180.)
                    .hint_text("New name"),
            );
            let available = !self.name.trim().is_empty();
            if ui
                .add_enabled(available, Button::new("Create branch"))
                .clicked()
            {
                self.request(
                    root,
                    json!({"action":"branch.create","name":self.name.trim()}),
                )
            }
            if ui
                .add_enabled(available, Button::new("Save mixer snapshot"))
                .clicked()
            {
                let mut args = json!({"action":"mixer.save","name":self.name.trim()});
                if !self.devices.is_empty() {
                    args["devices"] = json!(self.devices)
                }
                self.request(root, args)
            }
        });
        ui.collapsing("Bring in a private agent branch",|ui|{
            ui.label("Creates and switches to a separate branch using the new name above.");
            ui.horizontal(|ui|{
                ui.add(TextEdit::singleline(&mut self.agent).hint_text("Agent grant ID"));
                if ui.button("Bring in").clicked(){self.request(root,json!({"action":"branch.adopt","agent":self.agent.trim(),"name":self.name.trim()}))}
            });
        });
        let previous = self.branch.clone();
        ui.horizontal_wrapped(|ui| {
            ComboBox::from_id_salt("source")
                .selected_text(if self.branch.is_empty() {
                    "No other branches"
                } else {
                    &self.branch
                })
                .show_ui(ui, |ui| {
                    if let Some(map) = self.data["branches"].as_object() {
                        for (n, r) in map {
                            if *n != self.data["active"] {
                                ui.selectable_value(
                                    &mut self.branch,
                                    n.clone(),
                                    format!("{n} · r{r}"),
                                );
                            }
                        }
                    }
                });
            if self.branch != previous {
                self.clear_review()
            }
            let n = self.branch.clone();
            if n.is_empty() {
                return;
            }
            if ui.button("Switch").clicked() {
                self.request(root, json!({"action":"branch.switch","name":n}))
            }
            if ui.button("Compare").clicked() {
                self.prepare(root, "branch", n.clone(), json!({}))
            }
            if ui.button("Review merge").clicked() {
                self.request(
                    root,
                    json!({"action":"branch.review","name":n,"choices":self.choices}),
                )
            }
            if n != "main" {
                self.remove(ui, root, "branch.discard", &n)
            }
        });
        if let Some(conflicts) = self.review["conflicts"].as_array() {
            ui.label(format!(
                "Merge {} into {} from r{} · {} conflicts",
                self.branch,
                self.data["active"].as_str().unwrap_or_default(),
                self.review["base"],
                conflicts.len()
            ));
            let mut complete = true;
            for item in conflicts {
                let path = item["path"].as_str().unwrap_or_default();
                ui.label(path);
                if let Some(error) = item["error"].as_str() {
                    ui.colored_label(RED, format!("{error} · choose one complete project"));
                }
                ui.horizontal_wrapped(|ui| {
                    for (key, title) in [("ours", "Current"), ("theirs", "Incoming")] {
                        let text = if item[format!("{key}_deleted")] == true {
                            "deleted".into()
                        } else {
                            item[key].to_string()
                        };
                        let short: String = text.chars().take(54).collect();
                        let label = if path == "/project" {
                            title.into()
                        } else {
                            format!("{title} · {short}")
                        };
                        if ui
                            .selectable_label(self.choices[path] == key, label)
                            .on_hover_text(text)
                            .clicked()
                        {
                            self.choices[path] = if self.choices[path] == key {
                                Value::Null
                            } else {
                                json!(key)
                            };
                            self.choices
                                .as_object_mut()
                                .unwrap()
                                .retain(|_, v| !v.is_null());
                        }
                    }
                });
                complete &= !self.choices[path].is_null();
            }
            ui.horizontal(|ui| {
                if ui.button("Compare merge choices").on_hover_text("Hear both alternatives for unresolved conflicts. Selected choices apply to both.").clicked() {
                    self.prepare(
                        root,
                        "merge",
                        self.branch.clone(),
                        json!({"choices":self.choices}),
                    )
                }
                if ui
                    .add_enabled(complete, Button::new("Merge into current"))
                    .clicked()
                {
                    self.request(
                        root,
                        json!({"action":"branch.merge","name":self.branch,"choices":self.choices}),
                    )
                }
            });
        }
    }
    fn mixer(&mut self, ui: &mut Ui, root: &Path, project: &Project) {
        ui.strong("Mixer snapshots");
        ui.weak("Track and control choices limit recall and comparison. Device selection also applies when saving.");
        self.tracks
            .retain(|id| id == "master" || project.tracks.contains_key(id));
        self.devices.retain(|id| project.devices.contains_key(id));
        ui.horizontal_wrapped(|ui| {
            picker(ui, "Tracks", &mut self.tracks, |ui, items| {
                option(ui, items, "master", "Master");
                for (id, t) in &project.tracks {
                    option(ui, items, id, &format!("{}  ·  {id}", t.name))
                }
            });
            picker(ui, "Controls", &mut self.fields, |ui, items| {
                for (key, label) in [
                    ("level", "Level"),
                    ("pan", "Pan"),
                    ("mute", "Mute"),
                    ("solo", "Solo"),
                    ("sends", "Sends"),
                    ("devices", "Device settings"),
                    ("bypass", "Bypass"),
                ] {
                    option(ui, items, key, label)
                }
                let keys: BTreeSet<_> = project
                    .devices
                    .values()
                    .flat_map(|d| d.params.keys())
                    .collect();
                if !keys.is_empty() {
                    ui.separator();
                    ui.weak("Individual parameters");
                }
                for key in keys {
                    option(ui, items, &format!("param.{key}"), key)
                }
            });
            picker(ui, "Devices", &mut self.devices, |ui, items| {
                for (id, d) in &project.devices {
                    let label = d.plugin.as_ref().map_or(&d.kind, |r| &r.name);
                    option(ui, items, id, &format!("{label}  ·  {id}"))
                }
            });
        });
        ui.horizontal_wrapped(|ui|{
            ComboBox::from_id_salt("snap").selected_text(if self.snapshot.is_empty(){"No snapshots"}else{&self.snapshot}).show_ui(ui,|ui|{
                if let Some(map)=self.data["snapshots"].as_object(){
                    for n in map.keys(){ui.selectable_value(&mut self.snapshot,n.clone(),n);}
                }
            });
            let n=self.snapshot.clone();
            if n.is_empty(){return}
            let mut args=json!({"action":"mixer.recall","name":n,"fields":self.fields,"devices":self.devices});
            args["tracks"]=json!(self.tracks);
            if ui.button("Compare mix").clicked(){self.prepare(root,"snapshot",n.clone(),args.clone())}
            if ui.button("Recall").clicked(){self.request(root,args)}
            self.remove(ui,root,"mixer.delete",&n)
        });
    }
    /// Use the existing synchronized comparison transport for an exact,
    /// unapproved batch. Never install its project as the live song.
    pub fn proposal(&mut self, ui: &mut Ui, root: &Path, client: &mut shared::Client, id: &str) {
        self.poll();
        if self.job.is_some() {
            ui.spinner();
            return;
        }
        if !self.message.is_empty() {
            ui.colored_label(RED, &self.message);
        }
        if self.pair["ready"] == true && self.data["proposal"] == id {
            self.listen(ui, root, client);
        } else if ui.button("Prepare before / after").clicked() {
            self.data = json!({"revision":client.revision,"proposal":id});
            self.labels = ["Before".into(), "After".into()];
            self.request(
                root,
                json!({"action":"prepare","kind":"proposal","name":id,"blind":false}),
            );
        }
    }
    pub fn end_proposal(&mut self, root: &Path) {
        self.poll();
        if self.job.is_none() && !self.pair["id"].is_null() {
            self.request(root, json!({"action":"release","id":self.pair["id"]}));
        }
    }
    fn listen(&mut self, ui: &mut Ui, root: &Path, client: &mut shared::Client) {
        if self.pair["ready"] != true {
            return;
        }
        let id = self.pair["id"].clone();
        ui.separator();
        ui.label(format!(
            "Matched within {:.3} LU",
            self.pair["difference_lu"].as_f64().unwrap_or_default()
        ));
        ui.horizontal_wrapped(|ui| {
            for (i, side) in ["A", "B"].iter().enumerate() {
                let index = i ^ usize::from(self.pair["swapped"] == true);
                let label = if self.pair["blind"] == true {
                    format!("Play {side}")
                } else {
                    format!("{side} · {}", self.labels[index])
                };
                if ui.button(label).clicked() {
                    self.request(root, json!({"action":"listen","side":side,"id":id}))
                }
            }
            if ui.button("Stop comparison").clicked() {
                client.command(json!({"op":"compare_stop"}))
            }
            if self.pair["blind"] == true && ui.button("Reveal").clicked() {
                self.request(root, json!({"action":"reveal","id":id}))
            }
        });
    }
    pub fn show(&mut self, ctx: &Context, root: &Path, client: &mut shared::Client, busy: bool) {
        self.poll();
        if !self.open {
            if self.job.is_none() && !self.pair["id"].is_null() {
                self.request(root, json!({"action":"release","id":self.pair["id"]}))
            }
            return;
        }
        let mut open = true;
        if self.data.is_null() && self.job.is_none() && self.message.is_empty() && client.connected
        {
            self.request(root, json!({"action":"list"}));
        }
        Window::new("Branches and mixer snapshots")
            .default_width(610.)
            .open(&mut open)
            .vscroll(true)
            .show(ctx, |ui| {
                let fresh = self.data["revision"] == client.revision;
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!(
                        "Current · {} · r{}",
                        self.data["active"].as_str().unwrap_or("…"),
                        client.revision
                    ));
                    if ui
                        .add_enabled(self.job.is_none(), Button::new("Refresh"))
                        .clicked()
                    {
                        self.request(root, json!({"action":"list"}))
                    }
                    ui.checkbox(&mut self.blind, "Blind next comparison");
                    if self.job.is_some() {
                        ui.spinner();
                        ctx.request_repaint_after(Duration::from_millis(80));
                    }
                });
                if !fresh && self.job.is_none() {
                    ui.label("Refresh after edits to review the latest version.");
                }
                if busy {
                    ui.label("Finish recording or printing before comparing or changing versions.");
                }
                if !self.message.is_empty() {
                    ui.colored_label(RED, &self.message);
                }
                ui.add_enabled_ui(
                    fresh && !busy && self.job.is_none() && client.pending == 0 && client.connected,
                    |ui| {
                        self.branches(ui, root);
                        ui.separator();
                        self.mixer(ui, root, &client.project);
                        self.listen(ui, root, client)
                    },
                );
            });
        self.open = open;
    }
}
