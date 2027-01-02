//! Export and verify against a fresh render and the actual decoded deliverables.
use crate::{
    Error, Result, audio, credentials, engine,
    model::*,
    provenance::Index,
    store::{Store, atomic},
};
use alujo_dsp::math::wide::max;
use alujo_kernel::{Stereo, pcm_hash};
use alujo_time::{PPQ, Tick};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub bits: u16,
    pub format: String,
    pub lufs: Option<f64>,
    pub tp: f64,
    pub range: Option<[i64; 2]>,
    pub tracks: Vec<String>,
    pub stems: bool,
    pub dry: bool,
    pub quick: bool,
    pub verified: bool,
    pub through_master: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub c2pa: bool,
}
fn is_false(v: &bool) -> bool {
    !*v
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            bits: 24,
            format: "wav".into(),
            lufs: None,
            tp: -1.,
            range: None,
            tracks: vec![],
            stems: false,
            dry: false,
            quick: false,
            verified: false,
            through_master: false,
            c2pa: false,
        }
    }
}

pub fn tick(project: &Project, s: &str) -> Result<i64> {
    let bad = || Error::new("E_RANGE", "range", "Expected a tick or bar.beat.tick");
    let nums: Vec<i64> = s
        .split('.')
        .map(|x| x.parse().map_err(|_| bad()))
        .collect::<Result<_>>()?;
    match nums.as_slice() {
        [t] if (0..=2_000_000_000).contains(t) => Ok(*t),
        [bar, beat, sub] if (1..=100000).contains(bar) && (1..=255).contains(beat) && *sub >= 0 => {
            let start = project.bar_tick((*bar - 1) as f64);
            let meter = project
                .meter
                .iter()
                .rev()
                .find(|m| m.at <= start)
                .ok_or_else(bad)?;
            let unit = PPQ * 4 / i64::from(meter.denominator);
            if *beat > meter.numerator as i64
                || *sub >= unit
                || (beat - 1) * unit + sub >= project.bar_at(start).2
            {
                return Err(bad());
            }
            Ok(start + (beat - 1) * unit + sub)
        }
        _ => Err(bad()),
    }
}

fn verify_err(msg: impl ToString) -> Error {
    Error::new("E_VERIFY", "receipt", msg)
}
fn hash(rate: u32, x: &[Stereo]) -> String {
    pcm_hash(rate, x).to_string()
}

fn mix(s: &Store, opt: &Settings) -> Result<engine::Render> {
    render_selection(&s.root, &s.project, opt)
}
pub fn render_selection(root: &Path, project: &Project, opt: &Settings) -> Result<engine::Render> {
    let p = project;
    let routing = engine::ExportRouting::new(project, &opt.tracks)?;
    if opt.verified && opt.quick {
        return Err(Error::new(
            "E_SCHEMA",
            "quick",
            "Verified export requires exact mode",
        ));
    }
    if !matches!(
        opt.format.as_str(),
        "wav" | "aiff" | "aif" | "rf64" | "flac"
    ) || ![16, 24, 32].contains(&opt.bits)
    {
        return Err(Error::new(
            "E_RANGE",
            "format",
            "Expected WAV, AIFF, RF64 or FLAC with supported bit depth",
        ));
    }
    let timeline = p.tempo_map()?;
    let range = opt.range.unwrap_or([0, p.end_tick()]);
    if range[0] < 0 || range[0] >= range[1] || range[1] > p.end_tick() {
        return Err(Error::new(
            "E_RANGE",
            "range",
            "Require 0 <= start < end <= project end",
        ));
    }
    let frames = if opt.quick {
        timeline.frame_at(Tick(range[1])).0 - timeline.frame_at(Tick(range[0])).0
    } else {
        timeline.frame_at(Tick(p.end_tick())).0
    };
    let buffers = if opt.stems || opt.dry {
        2 * routing.stem_count() + 2
    } else {
        2
    };
    if frames <= 0 || frames as u64 > 500_000_000 / buffers as u64 {
        return Err(Error::new(
            "E_RANGE",
            "length",
            "Empty project or output exceeds the in-memory render budget",
        ));
    }
    let quick = opt.quick.then_some(range);
    let mut mix = routing.render(root, opt.stems || opt.dry, quick)?;
    if opt.through_master && opt.stems {
        for (id, pcm) in &mut mix.stems {
            if !routing.heard(id) || p.tracks.get(id).is_some_and(|t| t.mute) {
                continue;
            }
            *pcm = routing.stem(id)?.render(root, false, quick)?.master;
        }
    }
    if let Some([a, b]) = opt.range.filter(|_| !opt.quick) {
        let (lo, hi) = (
            timeline.frame_at(Tick(a)).0 as usize,
            timeline.frame_at(Tick(b)).0 as usize,
        );
        for data in std::iter::once(&mut mix.master)
            .chain(mix.stems.values_mut())
            .chain(mix.dry.values_mut())
        {
            if hi > data.len() || lo >= hi {
                return Err(Error::new(
                    "E_RANGE",
                    "range",
                    "Range outside rendered data",
                ));
            }
            data.copy_within(lo..hi, 0);
            data.truncate(hi - lo);
        }
    }
    Ok(mix)
}
pub fn analyze(s: &Store) -> Result<Value> {
    s.check_current_assets()?;
    let mix = mix(
        s,
        &Settings {
            stems: true,
            ..Default::default()
        },
    )?;
    let mut data = audio::analyze(s.project.sample_rate, &mix.master, &mix.stems);
    crate::inspect::notes(&s.project, &mut data);
    Ok(data)
}
pub struct Disclosures<'a> {
    project: &'a Project,
    routing: engine::ExportRouting<'a>,
    index: Index,
    opt: &'a Settings,
    project_hash: String,
}
impl<'a> Disclosures<'a> {
    pub fn new(project: &'a Project, opt: &'a Settings) -> Result<Self> {
        Ok(Self {
            project,
            routing: engine::ExportRouting::new(project, &opt.tracks)?,
            index: Index::new(project)?,
            opt,
            project_hash: project.hash(),
        })
    }
    pub fn output(&self, name: &str, pcm_hash: &str) -> Value {
        let target = name.strip_prefix("dry_").unwrap_or(name);
        let dry = name.starts_with("dry_");
        let sources = if !dry
            && self.opt.through_master
            && self.opt.stems
            && self.routing.heard(target)
            && self.project.tracks.get(target).is_some_and(|t| !t.mute)
        {
            self.routing
                .stem(target)
                .map(|path| path.contributors("master", false))
                .unwrap_or_default()
        } else {
            self.routing.contributors(target, dry)
        };
        let mut data = self
            .index
            .routed_disclosure(self.project, target, self.opt.range, &sources);
        data["output"] = json!(name);
        data["project_hash"] = json!(self.project_hash);
        data["pcm_hash"] = json!(pcm_hash);
        data["sample_rate"] = json!(self.project.sample_rate);
        data["format"] = json!(self.opt.format);
        data["bits"] = json!(self.opt.bits);
        data["quick"] = json!(self.opt.quick);
        data
    }
}
pub fn publish_master(
    project: &Project,
    opt: &Settings,
    dest: &Path,
    pcm: &[Stereo],
) -> Result<Value> {
    let rate = project.sample_rate;
    let q = audio::quantize(pcm, opt.bits, project.seed)?;
    let record = Disclosures::new(project, opt)?.output("master", &hash(rate, &q));
    credentials::publish(dest, rate, pcm, opt.bits, project.seed, &record, opt.c2pa)
}

fn run(
    s: &Store,
    opt: &Settings,
    verify: bool,
    output: Option<&Path>,
    legacy: bool,
) -> Result<Value> {
    let _guard = alujo_dsp::environment::AudioFp::enter();
    s.check_current_assets()?;
    let rate = s.project.sample_rate;
    let seed = s.project.seed;
    let mut mix = mix(s, opt)?;
    let mut normalization = Value::Null;
    if let Some(lufs) = opt.lufs {
        normalization = audio::normalize(rate, &mut mix.master, lufs, opt.tp)?;
    }
    let disclosures = if legacy {
        None
    } else {
        Some(Disclosures::new(&s.project, opt)?)
    };
    let mut original = Map::new();
    let mut models = std::collections::BTreeSet::new();
    let mut outputs = vec![];
    // A previous full export can contain private stems. Never mix a
    // selection into that directory or remove files from earlier deliveries.
    let mut folder = String::from("exports");
    let mut outdir = s.root.join(&folder);
    if output.is_none() {
        let root = s.root.canonicalize()?;
        let ensure_dir = |path: &Path, relative: &str| -> Result<()> {
            if !verify && !path.exists() {
                fs::create_dir(path)?;
            }
            if path.is_symlink() || !path.is_dir() || path.canonicalize()? != root.join(relative) {
                return Err(Error::new(
                    "E_PERMISSION",
                    "exports",
                    "Expected a local output directory",
                ));
            }
            Ok(())
        };
        ensure_dir(&outdir, &folder)?;
        if !opt.tracks.is_empty() {
            let key = crate::rules::digest(json!([s.project.hash(), opt]));
            folder.push_str(&format!("/selection-{key}"));
            outdir = s.root.join(&folder);
            ensure_dir(&outdir, &folder)?;
            // A repeated selection reuses this directory. Refuse stray
            // files on both write and replay rather than shipping or deleting them.
            let mut allowed = std::collections::BTreeSet::new();
            let mut include = |name: &str| {
                let file = format!("{name}.{}", opt.format);
                allowed.insert(format!("{file}.provenance.json"));
                if opt.c2pa {
                    allowed.insert(format!("{file}.c2pa"));
                }
                allowed.insert(file);
            };
            include("master");
            for id in &opt.tracks {
                if opt.stems {
                    include(id);
                }
                if opt.dry {
                    include(&format!("dry_{id}"));
                }
            }
            for entry in fs::read_dir(&outdir)? {
                let entry = entry?;
                if !entry.file_type()?.is_file()
                    || !entry
                        .file_name()
                        .to_str()
                        .is_some_and(|name| allowed.contains(name))
                {
                    return Err(Error::new(
                        if verify { "E_VERIFY" } else { "E_IN_USE" },
                        "exports",
                        "Unexpected file in selected delivery. Preserve it separately before exporting again.",
                    ));
                }
            }
        }
    }
    let mut sum = if opt.stems {
        vec![[0f64; 2]; mix.master.len()]
    } else {
        vec![]
    };
    let mut save = |name: &str, pcm: &[Stereo], add: bool| -> Result<()> {
        let filename = format!("{name}.{}", opt.format);
        let path = if name == "master" && output.is_some() {
            output.unwrap_or(&outdir).to_path_buf()
        } else {
            outdir.join(&filename)
        };
        if path.is_symlink() {
            return Err(Error::new(
                "E_PERMISSION",
                "file",
                "Symbolic link output refused",
            ));
        }
        let q = audio::quantize(pcm, opt.bits, seed)?;
        let expected = hash(rate, &q);
        let mut metadata = Value::Null;
        if let Some(index) = &disclosures {
            let record = index.output(name, &expected);
            for (id, origin) in record["origins"].as_object().unwrap() {
                if origin["contains_original_recording"] == true {
                    original.insert(id.clone(), origin.clone());
                }
                if let Some(model) = origin["model"].as_str() {
                    models.insert(model.to_owned());
                }
            }
            let status = if verify {
                credentials::check(&path, &record, opt.c2pa)?
            } else {
                credentials::publish(&path, rate, pcm, opt.bits, seed, &record, opt.c2pa)?
            };
            metadata = json!({"hash":crate::rules::digest(record.clone()),"generated":record["generated"],"original_recordings":record["original_recordings"]});
            if opt.c2pa {
                metadata["manifest_hash"] = status["manifest_hash"].clone();
            }
        }
        if opt.verified || verify {
            let (actual_rate, actual) = audio::read(&path).map_err(verify_err)?;
            if actual_rate != rate || hash(rate, &actual) != expected {
                return Err(verify_err(format!("Output mismatch for {filename}")));
            }
        }
        if add {
            for (a, b) in sum.iter_mut().zip(&q) {
                for i in 0..2 {
                    a[i] += b[i] as f64;
                }
            }
        }
        let mut entry = json!({"name":name,"file":if output.is_some(){path.to_string_lossy().into_owned()}else{format!("{folder}/{filename}")},"frames":pcm.len(),"pcm_hash":expected});
        if !legacy {
            let file = entry["file"].as_str().unwrap().to_owned();
            metadata["file"] = json!(format!("{file}.provenance.json"));
            if opt.c2pa {
                metadata["c2pa"] = json!(format!("{file}.c2pa"));
            }
            entry["provenance"] = metadata;
        }
        if name == "master" {
            entry["measurements"] = audio::measure(rate, &q);
        }
        outputs.push(entry);
        Ok(())
    };
    save("master", &mix.master, false)?;
    if opt.stems {
        for (id, pcm) in &mix.stems {
            let leaf = s
                .project
                .tracks
                .get(id)
                .is_some_and(|t| !matches!(t.kind.as_str(), "group" | "return"));
            // Full exports include overlapping buses and their children.
            // For a selection, measure the actual delivered set instead.
            save(id, pcm, leaf || !opt.tracks.is_empty())?;
        }
    }
    if opt.dry {
        for (id, pcm) in &mix.dry {
            save(&format!("dry_{id}"), pcm, false)?;
        }
    }
    let mut residual = 0.;
    if opt.stems {
        for (x, y) in sum.iter().flatten().zip(
            audio::quantize(&mix.master, opt.bits, seed)?
                .iter()
                .flatten(),
        ) {
            let d = *x - *y as f64;
            residual = max(residual, max(d, -d));
        }
    }
    let mut receipt = json!({"format":1,"engine":"0.2.0","project_hash":s.project.hash(),
        "log_head":s.revision(),"log_checksum":s.entries.last().unwrap().checksum,"rate":rate,
        "settings":opt,"outputs":outputs,"stored_inputs":s.project.assets.keys().collect::<Vec<_>>(),
        "normalization":normalization,"unverified":[],"models":[],"original_recordings":s.project.origins,
        "stem_sum_max_error":if opt.stems{Some(residual)}else{None}});
    if !legacy {
        receipt["format"] = json!(2);
        receipt["original_recordings"] = json!(original);
        receipt["models"] = json!(models);
    }
    if s.project.devices.values().any(|d| d.frozen.is_some()) {
        let key = s.project.freeze_key();
        let frozen: Map<_> = s
            .project
            .devices
            .iter()
            .filter_map(|(id, d)| {
                let f = d.frozen.as_ref().filter(|f| f.key == key && !d.bypass)?;
                Some((
                    id.clone(),
                    json!({"key":f.key,"pcm":f.pcm,"plugin":d.plugin}),
                ))
            })
            .collect();
        receipt["freezes"] = json!(frozen);
        receipt["plugins"] = json!(
            s.project
                .devices
                .iter()
                .filter(|(_, d)| d.plugin.is_some() && !d.bypass)
                .map(|(id, d)| (id, &d.plugin))
                .collect::<std::collections::BTreeMap<_, _>>()
        );
    }
    Ok(receipt)
}
pub fn export(s: &Store, opt: &Settings, output: Option<&Path>) -> Result<Value> {
    if output.is_some() && (opt.verified || opt.stems || opt.dry) {
        return Err(Error::new(
            "E_SCHEMA",
            "output",
            "Use the project exports directory for verified or multi-file output",
        ));
    }
    let receipt = run(s, opt, false, output, false)?;
    let mut reply = receipt["outputs"][0].clone();
    reply["normalization"] = receipt["normalization"].clone();
    reply["approximate"] = opt.quick.into();
    reply["outputs"] = receipt["outputs"].clone();
    reply["models"] = receipt["models"].clone();
    reply["stem_sum_max_error"] = receipt["stem_sum_max_error"].clone();
    if opt.verified {
        let dir = s.root.join("receipts");
        fs::create_dir_all(&dir)?;
        if dir.is_symlink() || !dir.canonicalize()?.starts_with(s.root.canonicalize()?) {
            return Err(Error::new(
                "E_PERMISSION",
                "receipts",
                "Expected a local receipt directory",
            ));
        }
        let data = serde_json::to_vec_pretty(&receipt)?;
        let name = format!("r{}-{}.json", s.revision(), blake3::hash(&data));
        let archived = dir.join(&name);
        if !archived.exists() {
            atomic(&archived, &data)?;
        } else if archived.is_symlink() || fs::read(&archived)? != data {
            return Err(verify_err("Conflicting receipt archive"));
        }
        atomic(&s.root.join("receipt.json"), &data)?;
        reply["receipt"] = json!(format!("receipts/{name}"));
    }
    Ok(reply)
}
pub fn verify(receipt: &Path) -> Result<Value> {
    let expected: Value = serde_json::from_slice(&fs::read(receipt)?).map_err(verify_err)?;
    let settings: Settings =
        serde_json::from_value(expected["settings"].clone()).map_err(verify_err)?;
    if !settings.verified || settings.quick {
        return Err(verify_err("Unverified settings"));
    }
    let dir = receipt.parent().unwrap_or(Path::new("."));
    let root = if dir.file_name().is_some_and(|name| name == "receipts")
        && !dir.join("ops.jsonl").exists()
    {
        dir.parent().unwrap_or(dir)
    } else {
        dir
    };
    let s = Store::open(root, true)?;
    if expected["format"] == 1 && settings.c2pa {
        return Err(verify_err("Legacy receipt cannot claim C2PA"));
    }
    let mut fresh = run(&s, &settings, true, None, expected["format"] == 1)?;
    // Legacy exports must still pass full PCM and journal verification.
    if expected["engine"] == "0.1.0" {
        fresh["engine"] = expected["engine"].clone();
    }
    if fresh != expected {
        return Err(verify_err("Replay, settings or receipt metadata differs"));
    }
    Ok(
        json!({"verified":true,"project_hash":s.project.hash(),"pcm_hash":fresh["outputs"][0]["pcm_hash"],"files":fresh["outputs"].as_array().unwrap().len()}),
    )
}
