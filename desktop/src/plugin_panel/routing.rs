use super::*;
fn pair(ui: &mut Ui, label: &str, v: &mut u32, channels: u8) {
    ComboBox::from_label(label)
        .selected_text(format!("{}–{}", *v * 2 + 1, *v * 2 + 2))
        .show_ui(ui, |ui| {
            for i in 0..u32::from(channels / 2) {
                ui.selectable_value(v, i, format!("{}–{}", i * 2 + 1, i * 2 + 2));
            }
        });
}
pub(crate) fn send(ui: &mut Ui, p: &Project, id: &str) -> Option<Value> {
    let s = &p.sends[id];
    let mut edit = s.clone();
    ui.menu_button("Ports", |ui| {
        if ui.checkbox(&mut edit.before_fx, "Before effects").changed() && edit.before_fx {
            edit.source_pair = 0
        }
        if !edit.before_fx {
            pair(
                ui,
                "From",
                &mut edit.source_pair,
                p.tracks[&s.from].channels,
            )
        }
        pair(ui, "To", &mut edit.target_pair, p.tracks[&s.to].channels);
    });
    (edit != *s).then(|| json!({"op":"send.update","id":id,"value":edit}))
}
fn outputs(track: &str, d: &Device, count: usize) -> Vec<Value> {
    let mut ops = vec![json!({"op":"track.update","id":track,"value":{"channels":2*count}})];
    for bus in 1..count {
        let mut output = d.clone();
        let r = output.plugin.as_mut().unwrap();
        r.bus = bus as u32;
        let name = r.name.clone();
        output.pins = Some(Pins {
            output: bus as u32,
            ..Default::default()
        });
        output.frozen = None;
        let dest = fresh("trk");
        ops.push(json!({"op":"device.insert","id":fresh("dev"),"track":track,"index":bus,"value":output}));
        ops.push(json!({"op":"track.create","id":dest,"value":{"name":format!("{} · {}",name,bus+1),"kind":"return"}}));
        ops.push(json!({"op":"send.create","id":fresh("snd"),"value":{"from":track,"to":dest,"source_pair":bus}}));
    }
    ops
}
impl App {
    pub(super) fn routing(&mut self, ui: &mut Ui, d: Option<&Device>) {
        let p = self.client.project.clone();
        let track = &self.track;
        let id = &self.device;
        let mut ops = vec![];
        ui.menu_button("Channels & pins", |ui| {
            let channels = p.tracks.get(track).map_or(2, |t| t.channels);
            if track != "master" {
                ComboBox::from_label("Track channels")
                    .selected_text(channels.to_string())
                    .show_ui(ui, |ui| {
                        for n in (2..=64).step_by(2) {
                            if ui.selectable_label(n == channels, n.to_string()).clicked() {
                                ops.push(json!({"op":"track.update","id":track,"value":{"channels":n}}));
                            }
                        }
                    });
            }
            let Some(d) = d.filter(|d| !matches!(d.kind.as_str(), "synth" | "sampler" | "drums")) else {
                return;
            };
            let mut pins = d.pins.clone().unwrap_or_default();
            pair(ui, "Device input", &mut pins.input, channels);
            pair(ui, "Device output", &mut pins.output, channels);
            ui.checkbox(&mut pins.mid_side, "Encode and decode mid / side");
            if ui.button("Reset stereo").clicked() {
                pins = Pins::default()
            }
            if pins != d.pins.clone().unwrap_or_default() {
                ops.push(json!({"op":"device.update","id":id,"value":{"pins":(pins!=Pins::default()).then_some(pins)}}))
            }
            if let Some(r) = &d.plugin
                && let Some((_, info)) = plugins::find(&self.plugins.db, r)
                && info.outputs > 1
            {
                let mut changed = r.clone();
                pair(
                    ui,
                    "Plug-in output",
                    &mut changed.bus,
                    (2 * info.outputs) as u8,
                );
                if changed != *r {
                    ops.push(json!({"op":"device.update","id":id,"value":{"plugin":changed}}))
                }
                if r.instrument
                    && r.bus == 0
                    && channels == 2
                    && ui
                        .button("Create output tracks")
                        .on_hover_text("One isolated instance per bus, driven by the same clips")
                        .clicked()
                {
                    ops = outputs(track, d, info.outputs);
                }
            }
        });
        if !ops.is_empty() {
            self.submit_command("device_settings", ops)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_tracks_are_one_valid_batch() {
        let d = Device {
            kind: "plugin".into(),
            plugin: Some(alujo_studio::model::PluginRef {
                format: "clap".into(),
                instrument: true,
                binary: "a".repeat(64),
                id: "fixture".into(),
                name: "Drums".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let p = alujo_studio::ops::edit(
            &Project::default(),
            &mut [
                json!({"op":"track.create","id":"trk_source"}),
                json!({"op":"device.insert","track":"trk_source","id":"dev_voice","value":d}),
            ],
            1,
        )
        .unwrap();
        let mut batch = outputs("trk_source", &d, 4);
        let split = alujo_studio::ops::edit(&p, &mut batch, 2).unwrap();
        assert_eq!(split.tracks["trk_source"].channels, 8);
        assert_eq!(split.tracks.len(), 4);
        assert_eq!(split.sends.len(), 3);
        for send in split.sends.values() {
            let device =
                &split.devices[&split.tracks["trk_source"].chain[send.source_pair as usize]];
            assert_eq!(device.plugin.as_ref().unwrap().bus, send.source_pair);
            assert_eq!(device.pins.as_ref().unwrap().output, send.source_pair);
        }
    }
}
