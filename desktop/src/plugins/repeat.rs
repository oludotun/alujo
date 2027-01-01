//! Repeatability is measured on fixed, synthetic input, in separate hosts.
//! A stable result is diagnostic. Verified exports always use frozen samples.
use super::*;
use alujo_plugin_bridge::ParamInfo;
use serde_json::{Value, json};
const RATE: u32 = 48000;
const LEN: usize = 480000;

pub fn identity(e: &Entry, d: &Descriptor) -> String {
    blake3::hash(format!("v5/{}/{}/{}", e.format, e.hash, d.id).as_bytes())
        .to_hex()
        .to_string()
}
fn file(key: &str) -> PathBuf {
    home().join("repeatability").join(format!("{key}.json"))
}
pub fn cached(key: &str) -> Option<Value> {
    serde_json::from_slice(&fs::read(file(key)).ok()?).ok()
}
pub fn device(e: &Entry, d: &Descriptor) -> Device {
    Device {
        kind: "plugin".into(),
        latency: d.latency,
        plugin: Some(PluginRef {
            format: e.format.clone(),
            instrument: d.instrument,
            id: d.id.clone(),
            name: d.name.clone(),
            binary: e.hash.clone(),
            ..Default::default()
        }),
        ..Default::default()
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Start {
    Cold,
    Prepared,
    Restore,
    PreparedRestore,
    PreparedOverride,
}

fn fingerprint(bytes: &[u8]) -> Value {
    json!({"bytes":bytes.len(),"blake3":blake3::hash(bytes).to_hex().to_string()})
}

fn state_digest(bytes: &[u8], format: &str) -> Value {
    let mut digest = fingerprint(bytes);
    if format.eq_ignore_ascii_case("vst3") {
        // The VST adapter prefixes the component with its little-endian length.
        if let Some((size, rest)) = bytes.split_first_chunk::<4>()
            && let Some((component, controller)) =
                rest.split_at_checked(u32::from_le_bytes(*size) as usize)
        {
            digest["component"] = fingerprint(component);
            digest["controller"] = fingerprint(controller);
        } else {
            digest["invalid_envelope"] = json!(true);
        }
    }
    digest
}

fn processed(status: Status, first: usize, started: Instant, trace: &mut Value) -> io::Result<()> {
    if status != Status::Processed {
        trace["status"] = json!(format!("{status:?}"));
        trace["frame"] = json!(first);
        trace["elapsed_ms"] = json!(started.elapsed().as_millis());
        return Err(io::Error::other(format!(
            "Processor returned {status:?} at frame {first} after {} ms",
            started.elapsed().as_millis()
        )));
    }
    Ok(())
}

fn probe(
    db: &Catalog,
    d: &Device,
    start: Start,
    trace: &mut Value,
    checkpoint: &mut Option<Vec<u8>>,
) -> io::Result<Vec<Stereo>> {
    let started = Instant::now();
    trace["stage"] = json!("open");
    trace["helper_pid"] = Value::Null;
    let (mut host, mut events, supports) = open(db, &home(), RATE, d, 512, Mode::Direct)?;
    trace["helper_pid"] = json!(host.pid());
    let mut out = [0.; 1024];
    let plugin = d.plugin.as_ref().unwrap();
    if matches!(
        start,
        Start::PreparedRestore | Start::Restore | Start::Prepared
    ) {
        trace["stage"] = json!("prepare edit");
        processed(
            host.process(&[0.; 1024], &events, &mut out, Instant::now() + TIMEOUT)?,
            0,
            started,
            trace,
        )?;
        events.clear();
    }
    if matches!(
        start,
        Start::Restore | Start::PreparedRestore | Start::PreparedOverride
    ) {
        if !supports {
            return Err(io::Error::other("State unavailable"));
        }
        // Both recall arms load the same bytes into fresh hosts. Only the
        // override control keeps its events for the silent preparation block.
        let state = if start == Start::PreparedOverride {
            trace["stage"] = json!("restore checkpoint");
            let saved = checkpoint
                .take()
                .ok_or_else(|| io::Error::other("Missing prepared checkpoint"))?;
            trace["saved"] = state_digest(&saved, &plugin.format);
            host.restore(&saved)?;
            saved
        } else {
            trace["stage"] = json!("save");
            let saved = host.save()?;
            trace["saved"] = state_digest(&saved, &plugin.format);
            trace["stage"] = json!("restart and restore");
            trace["helper_pid"] = Value::Null;
            host.restart(true, TIMEOUT)?;
            trace["helper_pid"] = json!(host.pid());
            saved
        };
        trace["stage"] = json!("immediate save");
        let immediate = host.save()?;
        trace["immediate"] = state_digest(&immediate, &plugin.format);
        trace["immediate_equal"] = json!(immediate == state);
        if start == Start::Restore && immediate != state {
            return Err(io::Error::other("Serialized state changed on restore"));
        }
        if start != Start::Restore {
            trace["stage"] = json!("prepare restored");
            processed(
                host.process(&[0.; 1024], &events, &mut out, Instant::now() + TIMEOUT)?,
                0,
                started,
                trace,
            )?;
            events.clear();
            trace["stage"] = json!("post-process save");
            let after = host.save()?;
            trace["after_block"] = state_digest(&after, &plugin.format);
            trace["after_block_equal"] = json!(after == state);
            if start == Start::PreparedRestore {
                *checkpoint = Some(state);
            }
        }
    }
    trace["stage"] = json!("process");
    let mut result = Vec::with_capacity(LEN);
    let instrument = d.plugin.as_ref().unwrap().instrument;
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut phase = 0.;
    for first in (0..LEN).step_by(512) {
        let mut input = [0.; 1024];
        for i in 0..512 {
            let frame = first + i;
            if instrument {
                let beat = frame % 24000;
                if beat == 0 || beat == 16000 {
                    events.push(Parameter::note(
                        i as u32,
                        48 + ((frame / 24000) % 12) as u8,
                        beat == 0,
                        0.6,
                        (frame / 24000) as u32,
                    ))
                }
            } else {
                phase += std::f64::consts::TAU
                    * (40. + 16000. * (frame as f64 / LEN as f64).powi(2))
                    / RATE as f64;
                let attack = (frame % 12000) as f64;
                input[i] = (0.15 * phase.sin()
                    + 0.3 * (-attack / 850.).exp() * (attack * 0.023).sin())
                    as f32;
                input[512 + i] = if frame % 6000 == 0 {
                    0.25
                } else {
                    input[i] * 0.75
                };
            }
        }
        let status = host
            .process(
                &input,
                &events,
                &mut out,
                deadline.min(Instant::now() + TIMEOUT),
            )
            .map_err(|e| {
                io::Error::other(format!(
                    "Frame {first} after {} ms: {e}",
                    started.elapsed().as_millis()
                ))
            })?;
        processed(status, first, started, trace)?;
        events.clear();
        result.extend((0..(LEN - first).min(512)).map(|i| [out[i], out[512 + i]]))
    }
    trace["stage"] = json!("close");
    host.close()?;
    trace["stage"] = json!("complete");
    Ok(result)
}
fn compare(a: &[Stereo], b: &[Stereo]) -> Value {
    let hash = |x: &[Stereo]| alujo_dsp::pcm_hash(RATE, x).to_string();
    let (left, right) = (hash(a), hash(b));
    if left == right {
        return json!({"equal":true,"hash":left});
    }
    let energy = |lag: i32, stride: usize| {
        let x = &a[lag.max(0) as usize..];
        let y = &b[(-lag).max(0) as usize..];
        x.iter()
            .zip(y)
            .step_by(stride)
            .map(|(l, r)| (l[0] as f64 - r[0] as f64).powi(2) + (l[1] as f64 - r[1] as f64).powi(2))
            .sum::<f64>()
    };
    let radius = 512.min(a.len() - 1) as i32;
    let (lag, _) = (-radius..=radius)
        .map(|n| (n, energy(n, 128)))
        .min_by(|x, y| x.1.total_cmp(&y.1).then(x.0.abs().cmp(&y.0.abs())))
        .unwrap();
    let rms = (energy(lag, 1) / (2 * (a.len() - lag.unsigned_abs() as usize)) as f64).sqrt();
    let raw_rms = (energy(0, 1) / (2 * a.len()) as f64).sqrt();
    let split = a.len().min(512);
    let differences = || a.iter().zip(b);
    json!({"equal":false,"first":left,"second":right,"lag_frames":lag,"difference_dbfs":20.*rms.max(1e-15).log10(),
        "unaligned_difference_dbfs":20.*raw_rms.max(1e-15).log10(),
        "first_unequal_frame":differences().position(|(l,r)|l!=r),
        "last_unequal_frame":differences().rposition(|(l,r)|l!=r),
        "first_block":[hash(&a[..split]), hash(&b[..split])],
        "remainder":[hash(&a[split..]),hash(&b[split..])]})
}

pub(super) fn continuous(params: &[ParamInfo]) -> Option<&ParamInfo> {
    params.iter().find(|p| {
        let label = p.name.to_ascii_lowercase();
        p.max > p.min
            && p.step == 0.
            && p.programs.is_empty()
            && !["bypass", "preset", "program"]
                .iter()
                .any(|word| label.contains(word))
    })
}

fn select(d: &mut Device, param: &ParamInfo, value: f64) -> Value {
    d.params.clear();
    d.params.insert(param.id.to_string(), value);
    json!({"id":param.id,"name":param.name,"default":param.default,"value":value})
}

// Run two fresh references so a variable processor cannot be mistaken for
// deterministic state loss. These diagnostics never change the strict result.
fn settled(run_probe: &mut Probe<'_>, d: &Device, parameter: Value) -> Value {
    let mut data = json!({"parameter":parameter,"preparation_frames":512});
    let mut run = || -> io::Result<()> {
        data["trial"] = json!("reference");
        let a = run_probe(d, Start::Prepared, &mut data)?;
        data["trial"] = json!("repeat");
        let b = run_probe(d, Start::Prepared, &mut data)?;
        data["reference"] = compare(&a, &b);
        data["trial"] = json!("restore");
        let restored = run_probe(d, Start::PreparedRestore, &mut data)?;
        data["restore"] = compare(&a, &restored);
        if data["restore"]["equal"] == false
            && data["reference"]["equal"] == true
            && !d.params.is_empty()
        {
            let mut retry = json!({});
            match run_probe(d, Start::PreparedOverride, &mut retry) {
                Ok(reapplied) => retry["audio"] = compare(&a, &reapplied),
                Err(e) => retry["error"] = json!(e.to_string()),
            }
            data["with_override"] = retry;
        }
        Ok(())
    };
    if let Err(err) = run() {
        data["error"] = json!(err.to_string());
    }
    data
}

type Probe<'a> = dyn FnMut(&Device, Start, &mut Value) -> io::Result<Vec<Stereo>> + 'a;

fn measure(
    run_probe: &mut Probe<'_>,
    d: &mut Device,
    info: &Descriptor,
    report: &mut Value,
) -> io::Result<()> {
    report["trial"] = json!("baseline");
    let mut reference = run_probe(d, Start::Cold, report)?;
    let b = run_probe(d, Start::Cold, report)?;
    report["baseline"] = compare(&reference, &b);
    let mut stable = report["baseline"]["equal"] == true;
    let mut varies = !stable;
    if let Some(param) = info.params.first() {
        let value = if param.default > param.min {
            param.min
        } else {
            param.max
        };
        report["parameter"] = select(d, param, value);
        report["trial"] = json!("changed");
        let edited = run_probe(d, Start::Cold, report)?;
        let b = run_probe(d, Start::Cold, report)?;
        report["changed"] = compare(&edited, &b);
        stable = report["changed"]["equal"] == true;
        varies |= !stable;
        if !varies {
            report["edit_changes_audio"] = json!(reference != edited);
        }
        reference = edited;
    }
    if info.state {
        report["trial"] = json!("restore");
        let restored = run_probe(d, Start::Restore, report)?;
        report["stage"] = json!("compare");
        report["restore"] = compare(&reference, &restored);
        if stable && report["restore"]["equal"] != true {
            return Err(io::Error::other(if info.params.is_empty() {
                "Restored audio differs"
            } else {
                "Restored audio differs from stable edited reference"
            }));
        }
    }
    report["stage"] = json!("complete");
    report["result"] = json!(if varies { "Varies" } else { "Stable" });
    Ok(())
}

fn assess(run_probe: &mut Probe<'_>, mut device: Device, d: &Descriptor) -> Value {
    let mut report =
        json!({"probe_version":5,"frames":LEN,"rate":RATE,"changed":null,"restore":null});
    if let Err(err) = measure(run_probe, &mut device, d, &mut report) {
        report["result"] = json!("Fails");
        report["error"] = json!(err.to_string());
    }
    if report["immediate_equal"] == false || report["restore"]["equal"] == false {
        report["settled"] = settled(run_probe, &device, report["parameter"].clone());
        if let Some(p) = continuous(&d.params) {
            let parameter = select(&mut device, p, p.min + (p.max - p.min) * 0.375);
            report["continuous"] = settled(run_probe, &device, parameter);
        }
    }
    report
}

pub fn test(e: &Entry, d: &Descriptor) -> Value {
    let key = identity(e, d);
    let db = Catalog::from([(e.path.clone(), e.clone())]);
    let mut checkpoint = None;
    let mut report = assess(
        &mut |dev, start, trace| probe(&db, dev, start, trace, &mut checkpoint),
        device(e, d),
        d,
    );
    report["plugin"] = json!({"name":d.name,"id":d.id,"format":e.format,"binary":e.hash,"vendor":d.vendor,"version":d.version,"arch":std::env::consts::ARCH});
    if fs::create_dir_all(home().join("repeatability")).is_ok() {
        let _ = atomic(&file(&key), &serde_json::to_vec_pretty(&report).unwrap());
    }
    report
}

fn prepared_audio(data: &Value) -> &'static str {
    match (&data["reference"]["equal"], &data["restore"]["equal"]) {
        _ if data["error"].is_string() => "Error",
        (Value::Bool(false), _) => "Variable reference",
        (Value::Bool(true), Value::Bool(true)) => "Matched",
        (Value::Bool(true), Value::Bool(false)) => "Different",
        _ => "-",
    }
}

/// Unattended runner. Only scan directories supplied explicitly by the caller.
pub fn report(folder: &Path, dest: &Path) -> io::Result<()> {
    let mut paths = vec![];
    discover(folder, 0, &mut paths)?;
    paths.sort();
    if paths.is_empty() {
        return Err(io::Error::other("No fixtures found"));
    }
    let mut db = catalog()?;
    let mut rows = vec![];
    for path in paths {
        let e = scan(&path, &mut db, true)?;
        if let Some(error) = &e.blocked {
            rows.push(json!({"result":"Blocked","stage":"scan","error":error,"plugin":{"name":path.file_name().unwrap_or_default().to_string_lossy(),"format":e.format,"binary":e.hash,"arch":std::env::consts::ARCH}}))
        }
        for effect in &e.effects {
            let mut row = test(&e, effect);
            row["plugin"]["file"] = json!(path.file_name().unwrap_or_default().to_string_lossy());
            rows.push(row)
        }
    }
    fs::create_dir_all(dest)?;
    let mut page = String::from(
        "<!doctype html><meta charset=utf-8><title>Alujo plugin checks</title><style>body{margin:5%;font:16px system-ui;color:#173331}td,th{padding:12px;text-align:left;border-bottom:1px solid #ccd}</style><h1>Plugin repeatability</h1><p>Offline synthetic tests only. Results apply to the tested builds. <a href=results.json>Measurements</a></p><table><tr><th>Plugin<th>File<th>Format<th>Version<th>Strict result<th>Trial<th>Stage<th>Control<th>Error<th>Prepared audio<th>Continuous control<th>Prepared continuous audio",
    );
    for row in &rows {
        page.push_str("<tr>");
        for field in [
            &row["plugin"]["name"],
            &row["plugin"]["file"],
            &row["plugin"]["format"],
            &row["plugin"]["version"],
            &row["result"],
            &row["trial"],
            &row["stage"],
            &row["parameter"]["name"],
            &row["error"],
            &json!(prepared_audio(&row["settled"])),
            &row["continuous"]["parameter"]["name"],
            &json!(prepared_audio(&row["continuous"])),
        ] {
            page.push_str("<td>");
            page.push_str(
                &field
                    .as_str()
                    .unwrap_or("–")
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;"),
            );
        }
    }
    page.push_str("</table>");
    fs::write(dest.join("index.html"), page)?;
    fs::write(dest.join("results.json"), serde_json::to_vec_pretty(&rows)?)?;
    println!(
        "{} checks, {} blocked or failed",
        rows.len(),
        rows.iter()
            .filter(|r| r["result"] == "Fails" || r["result"] == "Blocked")
            .count()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_and_persistent_mismatches_stay_strict() {
        let a = vec![[0.; 2]; 1024];
        let mut b = a.clone();
        b[0][0] = -0.;
        assert_eq!(compare(&a, &b)["equal"], true);
        b[0][0] = 1.;
        let impulse = compare(&b, &a);
        assert_eq!(impulse["first_unequal_frame"], 0);
        assert!(impulse["unaligned_difference_dbfs"].as_f64().unwrap() > -34.);
        b[0][0] = 0.;
        b[2][0] = -0.5;
        b[511][1] = 0.1;
        let early = compare(&a, &b);
        assert_eq!(early["equal"], false);
        assert_eq!(early["first_unequal_frame"], 2);
        assert_eq!(early["last_unequal_frame"], 511);
        assert_ne!(early["first_block"][0], early["first_block"][1]);
        assert_eq!(early["remainder"][0], early["remainder"][1]);
        b[512][0] = 0.1;
        let late = compare(&a, &b);
        assert_eq!(late["last_unequal_frame"], 512);
        assert_ne!(late["remainder"][0], late["remainder"][1]);
    }

    #[test]
    fn component_and_controller_are_separate_and_opaque() {
        let a = state_digest(&[1, 0, 0, 0, 42, 1], "vst3");
        let b = state_digest(&[1, 0, 0, 0, 42, 2], "vst3");
        assert_eq!(a["component"], b["component"]);
        assert_ne!(a["controller"], b["controller"]);
        assert_eq!(a["component"]["bytes"], 1);
        assert_eq!(
            state_digest(&[8, 0, 0, 0], "vst3")["invalid_envelope"],
            true
        );
        assert_eq!(
            state_digest(&[1, 0, 0, 0, 42, 1], "clap")["component"],
            Value::Null
        );
    }

    #[test]
    fn continuous_control_excludes_switches_and_unmarked_programs() {
        let mut params: Vec<ParamInfo> = [
            "Bypass",
            "Factory Presets",
            "Current Program",
            "Switch",
            "Gain",
        ]
        .into_iter()
        .enumerate()
        .map(|(id, name)| {
            serde_json::from_value(json!({
                "name":name,"id":id,"min":0,"max":1,"default":0,"step":0
            }))
            .unwrap()
        })
        .collect();
        params[3].step = 1.;
        assert_eq!(continuous(&params).unwrap().id, 4);
        params[4].programs.push(("Init".into(), 0.));
        assert!(continuous(&params).is_none());
    }

    #[test]
    fn prepared_and_override_controls_cannot_promote_strict_failure() {
        let info: Descriptor = serde_json::from_value(
            json!({"id":"test","name":"test","version":"1","vendor":"fixture","state":true,
                "params":[{"name":"Bypass","id":6,"min":0,"max":1,"step":1,"default":0},
                          {"name":"Gain","id":7,"min":0,"max":1,"step":0,"default":0}]
            }),
        )
        .unwrap();
        let mut simulate = |d: &Device, start: Start, _: &mut Value| {
            let mut audio = vec![[0.; 2]; 1024];
            if start == Start::Cold && d.params.contains_key("6") {
                audio[511][0] = 0.1;
            }
            if start == Start::PreparedRestore && d.params.contains_key("7") {
                assert_eq!(d.params.len(), 1);
                assert_eq!(d.params["7"], 0.375);
                audio[512][1] = 0.1;
            }
            Ok(audio)
        };
        let report = assess(&mut simulate, Device::default(), &info);
        assert_eq!(report["result"], "Fails");
        assert_eq!(report["restore"]["last_unequal_frame"], 511);
        assert_eq!(prepared_audio(&report["settled"]), "Matched");
        assert_eq!(report["continuous"]["restore"]["equal"], false);
        assert_eq!(
            report["continuous"]["with_override"]["audio"]["equal"],
            true
        );
        let report = assess(
            &mut |_, start, trace| {
                if start == Start::Restore {
                    trace["immediate_equal"] = json!(false);
                    return Err(io::Error::other("changed state"));
                }
                Ok(vec![[0.; 2]; 512])
            },
            Device::default(),
            &info,
        );
        assert_eq!(report["result"], "Fails");
        assert_eq!(report["baseline"]["equal"], true);
        assert_eq!(prepared_audio(&report["settled"]), "Matched");
        assert!(report["restore"].is_null());
    }

    #[test]
    fn processor_failures_identify_status_and_frame() {
        let e = processed(Status::Missed(1), 1024, Instant::now(), &mut json!({}))
            .unwrap_err()
            .to_string();
        assert!(e.contains("Missed(1)") && e.contains("1024"));
    }
}
