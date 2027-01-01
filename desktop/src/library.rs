//! Project copies get a new journal. Never remove media needed for source undo.
use super::*;
use alujo_studio::{Error, Result, formats};
use std::{fs, io::Write, thread};
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Collect,
    Compact,
    Template,
}
fn problem(msg: impl ToString) -> Error {
    Error::new("E_VERIFY", "media", msg)
}
fn snapshot(mut p: Project, kind: Kind) -> Result<Project> {
    p.id = fresh("prj");
    p.versions.clear();
    // Pruning even an unused asset changes the conservative freeze key. Keep
    // the entire dependency set. Never certify an old print under a new key.
    if kind == Kind::Compact && p.devices.values().any(|d| d.frozen.is_some()) {
        let key = p.freeze_key();
        if p.devices
            .values()
            .any(|d| !d.bypass && d.frozen.as_ref().is_some_and(|f| f.key != key))
        {
            return Err(problem(
                "Stale frozen audio. Refresh or remove stale prints before compacting.",
            ));
        }
        return Ok(p);
    }
    if kind == Kind::Template {
        for device in p.devices.values_mut().chain(p.presets.values_mut()) {
            device.frozen = None;
        }
        p.name = "Untitled".into();
        p.clips.clear();
        p.lanes.clear();
        p.markers.clear();
        p.comments.clear();
        p.pins.clear();
        p.length = 0;
        for track in p.tracks.values_mut() {
            track.armed = false;
            track.monitor = "off".into();
        }
    }
    if kind != Kind::Collect {
        let contents: BTreeSet<_> = p.clips.values().map(|c| &c.content).collect();
        p.contents.retain(|id, _| contents.contains(id));
        let assets: BTreeSet<_> = p
            .contents
            .values()
            .filter_map(|d| d.asset.as_ref())
            .chain(
                p.devices
                    .values()
                    .chain(p.presets.values())
                    .flat_map(|d| d.regions.iter().map(|r| &r.asset)),
            )
            .collect();
        p.assets.retain(|key, _| assets.contains(key));
        // A remaining bounce can depend on a recording with no remaining
        // clip of its own. Preserve the whole parent chain in compact copies.
        if let Ok(index) = alujo_studio::provenance::Index::new(&p) {
            let ids = p
                .assets
                .keys()
                .filter_map(|key| index.assets.get(key))
                .chain(p.contents.keys().filter_map(|key| index.contents.get(key)))
                .flatten()
                .cloned()
                .collect();
            let keep = index.ancestors(ids);
            p.origins.retain(|id, _| keep.contains(id));
        }
    }
    Ok(p)
}
fn copy_file(from: &Path, to: &Path) -> Result<()> {
    if from.parent().is_some_and(Path::is_symlink) || from.is_symlink() || !from.is_file() {
        return Err(problem(format!(
            "Missing or linked media {}",
            from.display()
        )));
    }
    let mut out = fs::File::create_new(to)?;
    std::io::copy(&mut fs::File::open(from)?, &mut out)?;
    out.flush()?;
    out.sync_all()?;
    Ok(())
}
fn save(root: &Path, p: Project, dest: &Path, kind: Kind) -> Result<String> {
    save_as(root, p, dest, kind, None)
}
pub fn verified(
    root: &Path,
    p: Project,
    dest: &Path,
    settings: &alujo_studio::export::Settings,
) -> Result<String> {
    save_as(root, p, dest, Kind::Collect, Some(settings))
}
fn save_as(
    root: &Path,
    p: Project,
    dest: &Path,
    kind: Kind,
    verify: Option<&alujo_studio::export::Settings>,
) -> Result<String> {
    if dest.try_exists()? || dest.is_symlink() {
        return Err(problem("Choose a new project name"));
    }
    let parent = dest
        .parent()
        .ok_or_else(|| problem("Missing destination"))?;
    if parent.canonicalize()?.starts_with(root.canonicalize()?) {
        return Err(problem("Choose a folder outside the current project"));
    }
    let p = snapshot(p, kind)?;
    let dir = parent.join(fresh("stage"));
    fs::create_dir(&dir)?;
    let result = (|| -> Result<String> {
        alujo_studio::provenance::Index::new(&p)?;
        let store = Store::create(&dir, p)?;
        let p = &store.project;
        for key in p
            .devices
            .values()
            .chain(p.presets.values())
            .filter_map(|d| d.plugin.as_ref()?.state.as_deref())
            .collect::<BTreeSet<_>>()
        {
            let assets = root.join("assets");
            if key.len() != 64
                || !key.bytes().all(|b| b.is_ascii_hexdigit())
                || assets.is_symlink()
                || assets.join(format!("{key}.plugin")).is_symlink()
            {
                return Err(problem("Invalid or linked plugin state"));
            }
            let data = alujo_desktop::plugins::state(root, key).map_err(problem)?;
            alujo_studio::store::atomic(&dir.join(format!("assets/{key}.plugin")), &data)?;
        }
        for key in p
            .devices
            .values()
            .chain(p.presets.values())
            .filter_map(|d| d.frozen.as_ref().map(|f| &f.pcm))
            .collect::<BTreeSet<_>>()
        {
            if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(problem("Invalid frozen asset"));
            }
            let name = format!("assets/{key}.freeze");
            copy_file(&root.join(&name), &dir.join(&name))?;
        }
        for key in p.assets.keys() {
            let name = format!("assets/{key}.wav");
            copy_file(&root.join(&name), &dir.join(&name))?;
        }
        let mut media = formats::media::Inventory::default();
        media.include(p)?;
        for file in media.originals() {
            copy_file(&root.join(file), &dir.join(file))?;
        }
        let count = p.assets.len();
        if let Some(settings) = verify {
            alujo_studio::export::export(&store, settings, None)?;
        }
        drop(store);
        Store::open(&dir, true)?.check_assets()?;
        if verify.is_some() {
            alujo_studio::export::verify(&dir.join("receipt.json"))?;
        }
        fs::rename(&dir, dest)?;
        Ok(format!(
            "Saved and verified {count} assets in {}",
            dest.display()
        ))
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    result
}
fn relink(root: &Path, project: &Project, hash: &str, source: &Path) -> Result<String> {
    let asset = project
        .assets
        .get(hash)
        .ok_or_else(|| problem("Unknown asset"))?;
    let (rate, pcm) = alujo_studio::audio::read(source)?;
    if rate != asset.rate
        || pcm.len() != asset.frames
        || alujo_dsp::pcm_hash(rate, &pcm).to_string() != hash
    {
        return Err(problem(
            "The selected file does not match the expected sample rate, duration and PCM digest",
        ));
    }
    let mut copy = project.clone();
    formats::stage_pcm(root, &mut copy, asset.name.clone(), &pcm)?;
    Ok(format!("Restored {}", asset.name))
}

#[derive(Default)]
pub struct Media {
    pub open: bool,
    job: Option<thread::JoinHandle<Result<String>>>,
    message: String,
}
impl Media {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}
impl App {
    pub fn media_dialog(&mut self, ctx: &Context) {
        let state = &mut self.media;
        if state.job.as_ref().is_some_and(|j| j.is_finished()) {
            state.message = match state.job.take().unwrap().join() {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => e.to_string(),
                Err(_) => "Media worker stopped".into(),
            };
            self.message = state.message.clone();
        }
        if !state.open {
            return;
        }
        let mut open = true;
        Window::new("Project files").open(&mut open).default_width(460.).vscroll(true).show(ctx, |ui| {
            if state.job.is_some() {
                ui.label("Preparing and verifying media…");
                return;
            }
            let project = &self.client.project;
            ui.label("Save a separate project from the current revision. Each copy starts a fresh history. Raw take folders stay with the source.");
            if !self.client.connected || self.client.pending > 0 {
                ui.label("Waiting for the latest revision…");
                return;
            }
            if project.clips.contains_key(&self.clip) && ui.button("Trace selected clip").clicked(){
                let p=project.clone();
                let id=self.clip.clone();
                let revision=self.client.revision;
                state.job=Some(thread::spawn(move || {
                    let index=alujo_studio::provenance::Index::new(&p)?;
                    let mut details=vec![format!("Clip {id} at revision {revision}")];
                    for origin in index.ancestors(index.clips[&id].clone()){
                        let v=&index.origins[&origin];
                        let kind=v["kind"].as_str().unwrap_or_default();
                        let model=v["model"].as_str().map_or(String::new(),|s|format!(" from {s}"));
                        let original=if v["contains_original_recording"]==true{" (contains original recording)"}else{""};
                        details.push(format!("{kind}{model}{original} · {origin}"));
                    }
                    Ok(details.join("\n"))
                }));
                return;
            }
            for (name, kind) in [
                ("Collect and save copy", Kind::Collect),
                ("Save compact copy", Kind::Compact),
                ("Save track and mixer template", Kind::Template),
            ] {
                if ui.button(name).clicked()
                    && let Some(dest) = rfd::FileDialog::new().set_title("New project folder").save_file()
                {
                    let root = self.root.clone();
                    let p = project.clone();
                    state.job = Some(thread::spawn(move || save(&root, (*p).clone(), &dest, kind)));
                    return;
                }
            }
            ui.small("Compact keeps the full library when devices have frozen audio.");
            ui.small("Templates omit frozen audio but retain sampler media and plugin state. Review before sharing.");
            ui.small("Open a template with the project menu, then save a copy before editing it.");
            ui.separator();
            ui.strong("Missing PCM files");
            let mut missing = 0;
            for (hash, asset) in &project.assets {
                if self.root.join("assets").join(format!("{hash}.wav")).is_file() {
                    continue;
                }
                missing += 1;
                if ui.button(format!("Relink {}  ·  {}", asset.name, &hash[..8])).clicked()
                    && let Some(path) = rfd::FileDialog::new().pick_file()
                {
                    let key = hash.clone();
                    let root = self.root.clone();
                    let p = project.clone();
                    state.job = Some(thread::spawn(move || relink(&root, &p, &key, &path)));
                    break;
                }
            }
            if missing == 0 {
                ui.label("All registered audio files are present.");
            }
            ui.label(&state.message);
        });
        state.open = open;
    }
}
#[test]
fn portable_template_compact_and_relink() {
    let parent = std::env::temp_dir().join(fresh("media"));
    let root = parent.join("song");
    let mut store = Store::create(&root, Project::default()).unwrap();
    let mut p = store.project.clone();
    let source = parent.join("source.wav");
    alujo_studio::audio::write(&source, 48000, &[[0.5; 2]; 1200], 32, 0).unwrap();
    let report = formats::import(&root, &mut p, &source).unwrap();
    let hash = p.assets.keys().next().unwrap().clone();
    formats::stage_pcm(&root, &mut p, "unused".into(), &[[0.1; 2]; 100]).unwrap();
    store.imported(p.clone(), report).unwrap();
    fs::remove_file(root.join("assets").join(format!("{hash}.wav"))).unwrap();
    assert!(relink(&root, &p, &hash, &root.join("ops.jsonl")).is_err());
    relink(&root, &p, &hash, &source).unwrap();
    for (i, kind) in [Kind::Collect, Kind::Compact, Kind::Template]
        .into_iter()
        .enumerate()
    {
        let dest = parent.join(format!("project-{i}"));
        save(&root, p.clone(), &dest, kind).unwrap();
        let copy = Store::open(&dest, true).unwrap();
        assert_eq!(copy.project.assets.len(), 2 - i);
        assert_eq!(copy.project.tracks.len(), 1);
        assert_eq!(copy.project.clips.is_empty(), i == 2);
    }
    assert_eq!(store.project.hash(), p.hash());
    drop(store);
    fs::rename(&root, parent.join("unavailable")).unwrap();
    fs::remove_file(source).unwrap();
    let moved = parent.join("relocated");
    fs::rename(parent.join("project-0"), &moved).unwrap();
    let standalone = Store::open(&moved, true).unwrap();
    standalone.check_assets().unwrap();
    assert_eq!(standalone.project.clips, p.clips);
    drop(standalone);
    fs::remove_dir_all(parent).unwrap();
}

#[cfg(test)]
mod audit;
