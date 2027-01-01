use super::*;
use alujo_studio::{Error, Result, engine, formats, ops};

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Track,
    Through,
    All,
    Bounce,
    Consolidate,
    Resample,
}
fn prepare(
    root: &Path,
    p: &Project,
    track: &str,
    device: &str,
    action: Action,
    tail: i64,
) -> Result<Vec<Value>> {
    let mut work = p.clone();
    if action == Action::All {
        return Ok(plugins::freeze_ops(p, &plugins::freeze_all(root, p)?));
    }
    if action == Action::Through {
        return Ok(plugins::freeze_ops(
            p,
            &plugins::freeze(root, p, &BTreeSet::from([device.to_owned()]))?,
        ));
    }
    let chain = if track == "master" {
        &p.master
    } else {
        &p.tracks
            .get(track)
            .ok_or_else(|| Error::new("E_UNKNOWN_ID", track, "Select a track"))?
            .chain
    };
    if action == Action::Track {
        if p.tracks.get(track).is_some_and(|t| t.channels > 2) {
            // One stereo asset cannot represent every destination. Keep
            // every stage so a later bus tap needs no installed plugin.
            let ids: BTreeSet<_> = chain
                .iter()
                .filter(|id| {
                    let d = &p.devices[*id];
                    !d.bypass && !matches!(d.kind.as_str(), "synth" | "sampler" | "drums")
                })
                .cloned()
                .collect();
            if !ids.is_empty() {
                return Ok(plugins::freeze_ops(p, &plugins::freeze(root, p, &ids)?));
            }
        }
        if let Some(id) = chain.iter().rev().find(|id| {
            !p.devices[*id].bypass
                && !matches!(p.devices[*id].kind.as_str(), "synth" | "drums" | "sampler")
        }) {
            return prepare(root, p, track, id, Action::Through, 0);
        }
        let id = fresh("dev");
        let mut ops = vec![
            json!({"op":"device.insert","track":track,"id":id,"index":chain.len(),"value":{"kind":"utility"}}),
        ];
        work = ops::edit(p, &mut ops, 1)?;
        let printed = plugins::freeze(root, &work, &BTreeSet::from([id]))?;
        ops.extend(plugins::freeze_ops(&work, &printed));
        return Ok(ops);
    }
    let resample = action == Action::Resample;
    if !resample
        && (track == "master"
            || p.tracks[track].channels != 2
            || p.tracks.values().any(|t| t.output == track)
            || p.sends.values().any(|s| s.to == track)
            || p.devices
                .values()
                .any(|d| d.regions.iter().any(|r| r.bus.as_deref() == Some(track))))
    {
        return Err(Error::new(
            "E_IN_USE",
            track,
            "Use resample for a bus with incoming signals",
        ));
    }
    let mut edits = vec![];
    let length = p
        .end_tick()
        .checked_add(tail)
        .ok_or_else(|| Error::new("E_RANGE", track, "Render length"))?;
    if tail > 0 {
        work.length = length;
    }
    let voice = chain.first().filter(|id| {
        let d = &p.devices[*id];
        !d.bypass && d.plugin.as_ref().is_some_and(|r| r.instrument)
    });
    let audio = if let Some(id) = voice.filter(|_| action == Action::Consolidate) {
        // A hosted instrument is the first insert. The dry stem has no notes
        // rendered by that instrument yet. Print its output before later FX.
        let printed = plugins::freeze(root, &work, &BTreeSet::from([id.clone()]))?;
        let key = &printed.devices[id].frozen.as_ref().unwrap().pcm;
        let n = p.tempo_map()?.frame_at(alujo_time::Tick(length)).0 as usize;
        engine::read_freeze(root, key, n)?
    } else if action == Action::Bounce {
        let id = fresh("dev");
        work = ops::edit(
            &work,
            &mut [
                json!({"op":"device.insert","track":track,"id":id,"index":chain.len(),"value":{"kind":"utility"}}),
            ],
            1,
        )?;
        let printed = plugins::freeze(root, &work, &BTreeSet::from([id.clone()]))?;
        let key = &printed.devices[&id].frozen.as_ref().unwrap().pcm;
        let n = p.tempo_map()?.frame_at(alujo_time::Tick(length)).0 as usize;
        engine::read_freeze(root, key, n)?
    } else {
        let printed = plugins::freeze_all(root, &work)?;
        let mut mix = engine::render(&printed, root, true)?;
        if track == "master" {
            mix.master
        } else if resample {
            mix.stems.remove(track).unwrap()
        } else {
            mix.dry.remove(track).unwrap()
        }
    };
    let title = format!(
        "{} print",
        p.tracks.get(track).map_or("Master", |t| &t.name)
    );
    let hash = formats::stage_pcm(root, &mut work, title.clone(), &audio)?;
    if !p.assets.contains_key(&hash) {
        edits.push(json!({"op":"asset.register","id":hash,"value":work.assets[&hash]}))
    }
    let method = match action {
        Action::Resample => "resample",
        Action::Consolidate => "consolidate",
        _ => "bounce",
    };
    edits.push(json!({"op":"asset.derive","id":hash,"track":track,"method":method}));
    let target = if resample {
        let id = fresh("trk");
        edits.push(
            json!({"op":"track.create","id":id,"value":{"name":title,"kind":"audio","mute":true}}),
        );
        id
    } else {
        for (id, _) in p.clips.iter().filter(|(_, c)| c.track == track) {
            edits.push(json!({"op":"clip.delete","id":id}))
        }
        for id in chain {
            if action == Action::Bounce
                || Some(id) == voice
                || matches!(p.devices[id].kind.as_str(), "synth" | "sampler" | "drums")
            {
                edits.push(json!({"op":"device.remove","id":id}))
            }
        }
        edits.push(json!({"op":"track.update","id":track,"value":{"kind":"audio"}}));
        track.to_owned()
    };
    let content = fresh("cnt");
    edits.push(json!({"op":"content.create","id":content,"value":{"asset":hash}}));
    edits.push(json!({"op":"clip.create","id":fresh("clp"),"value":{"track":target,"content":content,"length":length,"name":title}}));
    Ok(edits)
}
impl App {
    pub(super) fn prints(&mut self, ui: &mut Ui, d: Option<&Device>) {
        let mut job = None;
        let base = self.client.revision;
        let id = self.device.clone();
        ui.horizontal_wrapped(|ui| {
            if let Some(d) = d {
                if let Some(f) = &d.frozen {
                    let key = ui.scope_id().with(("freeze", &self.root));
                    let current = ui.data_mut(|m| {
                        let entry = m.get_temp_mut_or_insert_with(key, || {
                            (base, self.client.project.freeze_key())
                        });
                        if entry.0 != base {
                            *entry = (base, self.client.project.freeze_key())
                        }
                        entry.1.clone()
                    });
                    ui.label(if current == f.key {
                        "Frozen"
                    } else {
                        "Freeze outdated"
                    });
                    if ui.button("Unfreeze").clicked() {
                        self.submit_at(
                            "device_settings",
                            base,
                            plugins::unfreeze_ops(&self.client.project, &id),
                        );
                    }
                }
                if d.plugin.is_some() {
                    let mut buffered = d.buffered;
                    if ui
                        .checkbox(&mut buffered, "Buffered")
                        .on_hover_text("Adds one compensated period of playback delay")
                        .changed()
                    {
                        self.submit_at(
                            "device_settings",
                            base,
                            vec![
                                json!({"op":"device.update","id":id,"value":{"buffered":buffered}}),
                            ],
                        );
                    }
                }
            }
            ui.menu_button("Freeze / bounce", |ui| {
                for (action, label) in [
                    (Action::Track, "Freeze track"),
                    (Action::Through, "Freeze through selected insert"),
                    (Action::All, "Freeze all active plug-ins"),
                ] {
                    if ui
                        .add_enabled(
                            action != Action::Through
                                || d.is_some_and(|d| {
                                    !d.bypass
                                        && !matches!(d.kind.as_str(), "synth" | "drums" | "sampler")
                                }),
                            Button::new(label),
                        )
                        .clicked()
                    {
                        job = Some((action, 0));
                        ui.close();
                    }
                }
                ui.separator();
                ui.add(Slider::new(&mut self.plugins.tail, 0..=16).text("Tail in beats"));
                ui.weak("Bounce and consolidate replace this track’s clips in one undoable edit.");
                for (action, label) in [
                    (Action::Bounce, "Bounce in place · include effects"),
                    (Action::Consolidate, "Consolidate · keep insert chain"),
                    (Action::Resample, "Resample to muted audio track"),
                ] {
                    if ui
                        .add_enabled(
                            action == Action::Resample || self.track != "master",
                            Button::new(label),
                        )
                        .clicked()
                    {
                        job = Some((action, self.plugins.tail * PPQ));
                        ui.close();
                    }
                }
            });
        });
        if let Some((action, tail)) = job {
            let p = self.client.project.clone();
            let root = self.root.clone();
            let track = self.track.clone();
            self.plugins.start(true, move |tx| {
                let edits =
                    prepare(&root, &p, &track, &id, action, tail).map_err(std::io::Error::other)?;
                let _ = tx.send(Update::Batch(base, edits));
                Ok(())
            });
            self.plugins.message = "Printing audio…".into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn print_actions_preserve_audio_and_undo() {
        let temp = std::env::temp_dir().join(fresh("print"));
        let root = temp.join("source");
        std::fs::create_dir_all(&temp).unwrap();
        let mut s = Store::create(&root, Project::default()).unwrap();
        s.apply(json!([
      {"op":"track.create","id":"trk_test"},
      {"op":"device.insert","track":"trk_test","id":"dev_voice","value":{"kind":"synth"}},
      {"op":"content.create","id":"cnt_test"},
      {"op":"notes.add","id":"cnt_test","notes":[{"key":60,"at":0,"length":480}]},
      {"op":"clip.create","id":"clp_test","value":{"track":"trk_test","content":"cnt_test","length":960}}
   ]),false).unwrap();
        let render = |p: &Project| engine::render(p, &root, false).unwrap().master;
        let dry = render(&s.project);
        assert!(dry.iter().any(|s| s[0] != 0.));
        for action in [
            Action::Track,
            Action::Consolidate,
            Action::Bounce,
            Action::Resample,
        ] {
            let ops = prepare(&root, &s.project, "trk_test", "dev_voice", action, 0).unwrap();
            s.apply(json!(ops), false).unwrap();
            assert_eq!(render(&s.project), dry);
            let index = alujo_studio::provenance::Index::new(&s.project).unwrap();
            assert!(
                index
                    .origins
                    .values()
                    .all(|v| v["contains_original_recording"] == false)
            );
            if action == Action::Track {
                assert!(index.freezes.values().any(|ids| !ids.is_empty()));
                let copy = temp.join("portable");
                crate::library::verified(
                    &root,
                    s.project.clone(),
                    &copy,
                    &alujo_studio::export::Settings {
                        verified: true,
                        ..Default::default()
                    },
                )
                .unwrap();
                alujo_studio::export::verify(&copy.join("receipt.json")).unwrap();
            } else {
                assert_eq!(s.project.assets.len(), 1);
                let record = index
                    .origins
                    .values()
                    .find(|v| v["kind"] == "derived")
                    .unwrap();
                assert_eq!(record["parents"].as_array().unwrap().len(), 1);
            }
            s.apply(json!([{"op":"history.undo"}]), false).unwrap();
            assert!(s.project.clips.contains_key("clp_test"));
            assert_eq!(s.project.tracks.len(), 1);
            assert_eq!(render(&s.project), dry);
        }
        drop(s);
        std::fs::remove_dir_all(temp).unwrap();
    }
}
