use super::*;
use alujo_studio::{engine, store::atomic};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
};

#[derive(Default)]
pub(super) struct Browser {
    query: String,
    name: String,
    tags: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    name: String,
    device: Device,
    state: Option<Vec<u8>>,
}
fn clean(mut d: Device) -> Device {
    d.bypass = false;
    d.sidechain = None;
    d.frozen = None;
    d.pins = None;
    if let Some(r) = &mut d.plugin {
        r.bus = 0;
    }
    d
}
fn pack(root: &Path, d: Device, name: String) -> io::Result<Vec<u8>> {
    let state = d
        .plugin
        .as_ref()
        .and_then(|r| r.state.as_ref())
        .map(|key| plugins::state(root, key))
        .transpose()?;
    Ok(serde_json::to_vec(&File {
        version: 1,
        name,
        device: clean(d),
        state,
    })?)
}
fn unpack(root: &Path, bytes: &[u8]) -> io::Result<File> {
    if bytes.len() > 5 * 1024 * 1024 {
        return Err(io::Error::other("Preset too large"));
    }
    let mut p: File = serde_json::from_slice(bytes)?;
    if p.version != 1 {
        return Err(io::Error::other("Unknown preset version"));
    }
    let expected = p.device.plugin.as_ref().and_then(|r| r.state.as_deref());
    match (&p.state, expected) {
        (Some(data), Some(key))
            if data.len() <= alujo_plugin_bridge::MAX_STATE
                && blake3::hash(data).to_hex().as_str() == key =>
        {
            atomic(&root.join(format!("assets/{key}.plugin")), data).map_err(io::Error::other)?;
        }
        (None, None) => {}
        _ => return Err(io::Error::other("Preset state mismatch")),
    }
    p.device = clean(p.device);
    Ok(p)
}
impl App {
    pub(super) fn preset_browser(&mut self, ui: &mut Ui, selected: Option<&Device>) {
        ui.collapsing("Presets · search and audition", |ui| {
            let p = self.client.project.clone();
            let id = self.device.clone();
            let mut op = None;
            let browser = &mut self.plugins.presets;
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut browser.query)
                        .desired_width(170.)
                        .hint_text("Name, format or tag"),
                );
                ui.add(
                    TextEdit::singleline(&mut browser.name)
                        .desired_width(120.)
                        .hint_text("Preset name"),
                );
                ui.add(
                    TextEdit::singleline(&mut browser.tags)
                        .desired_width(110.)
                        .hint_text("Tags"),
                );
                let title = format!(
                    "{} {}",
                    browser.name.trim(),
                    browser
                        .tags
                        .split_whitespace()
                        .map(|s| format!("#{}", s.trim_start_matches('#')))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
                .trim()
                .to_string();
                if ui
                    .add_enabled(
                        selected.is_some()
                            && !browser.name.trim().is_empty()
                            && !p.presets.contains_key(&title),
                        Button::new("Save preset"),
                    )
                    .clicked()
                {
                    op = Some(json!({"op":"preset.save","id":id,"name":title}));
                }
                if let Some(d) = selected {
                    if ui.button("Export preset…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_file_name("Sound.alujopreset")
                            .save_file()
                    {
                        self.message = match pack(&self.root, d.clone(), title)
                            .and_then(|data| fs::File::create_new(path)?.write_all(&data))
                        {
                            Ok(()) => "Preset exported.".into(),
                            Err(e) => e.to_string(),
                        }
                    }
                    if ui.button("Load preset file…").clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("Alujo preset", &["alujopreset"])
                            .pick_file()
                    {
                        use std::io::Read;
                        let mut bytes = vec![];
                        match fs::File::open(path)
                            .and_then(|f| f.take(5 * 1024 * 1024 + 1).read_to_end(&mut bytes))
                            .and_then(|_| unpack(&self.root, &bytes))
                        {
                            Ok(file) => {
                                browser.name = file.name;
                                op = Some(json!({"op":"device.replace","id":id,"value":file.device}))
                            }
                            Err(e) => self.message = e.to_string(),
                        }
                    }
                }
                if ui.button("Stop audition").clicked() {
                    self.client.command(json!({"op":"preview_stop"}))
                }
            });
            let mut choices: Vec<_> = p
                .presets
                .iter()
                .map(|(name, d)| (name.clone(), clean(d.clone())))
                .collect();
            for (kind, list) in [("synth", engine::presets()), ("drums", engine::kits())] {
                for name in list {
                    choices.push((
                        name.clone(),
                        Device {
                            kind: kind.into(),
                            preset: Some(name),
                            ..Default::default()
                        },
                    ))
                }
            }
            for e in self.plugins.db.values() {
                for d in &e.effects {
                    choices.push((format!("{} · default", d.name), repeat::device(e, d)));
                    for param in &d.params {
                        for (name, v) in &param.programs {
                            let mut sound = repeat::device(e, d);
                            sound.params.insert(param.id.to_string(), *v);
                            choices.push((format!("{} · {name}", d.name), sound));
                        }
                    }
                }
            }
            ScrollArea::vertical().id_salt("preset choices").max_height(120.).show(ui, |ui| {
                for (name, d) in choices {
                    let label = format!(
                        "{} · {}",
                        name,
                        d.plugin.as_ref().map_or(&d.kind, |r| &r.format)
                    );
                    if !browser
                        .query
                        .split_whitespace()
                        .all(|w| label.to_lowercase().contains(&w.to_lowercase()))
                    {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Audition").clicked() {
                            self.client.command(
                                json!({"op":"audition","preset_device":d,"key":if d.kind=="drums"{36}else{60}}),
                            );
                        }
                        if ui
                            .add_enabled(selected.is_some(), Button::new("Replace selected"))
                            .clicked()
                        {
                            op = Some(json!({"op":"device.replace","id":id,"value":d}));
                        }
                        ui.label(label);
                    });
                }
            });
            if let Some(value) = op {
                self.submit_command("device_settings", vec![value])
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preset_assets_check_hash_and_strip_routing() {
        let dir = std::env::temp_dir().join(fresh("preset"));
        fs::create_dir_all(dir.join("assets")).unwrap();
        let state = b"fixture";
        let hash = blake3::hash(state).to_hex().to_string();
        fs::write(dir.join(format!("assets/{hash}.plugin")), state).unwrap();
        let d = Device {
            kind: "plugin".into(),
            plugin: Some(alujo_studio::model::PluginRef {
                state: Some(hash),
                bus: 1,
                ..Default::default()
            }),
            bypass: true,
            ..Default::default()
        };
        let bytes = pack(&dir, d, "Test #tag".into()).unwrap();
        let mut file = unpack(&dir, &bytes).unwrap();
        assert!(!file.device.bypass);
        assert_eq!(file.device.plugin.as_ref().unwrap().bus, 0);
        file.state.as_mut().unwrap()[0] ^= 1;
        assert!(unpack(&dir, &serde_json::to_vec(&file).unwrap()).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
