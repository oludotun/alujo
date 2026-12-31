//! Repeatability is measured on fixed, synthetic input, in separate hosts.
//! A stable result is diagnostic. Verified exports always use frozen samples.
use super::*;
use serde_json::{Value, json};
const RATE: u32 = 48000;
const LEN: usize = 480000;

pub fn identity(e: &Entry, d: &Descriptor) -> String {
    blake3::hash(format!("v4/{}/{}/{}", e.format, e.hash, d.id).as_bytes())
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
fn probe(db: &Catalog, d: &Device, changed: bool, reset: bool) -> io::Result<Vec<Stereo>> {
    let (mut host, mut events, supports) = open(db, &home(), RATE, d, 512, Mode::Direct)?;
    let mut out = [0.; 1024];
    if changed && supports && reset {
        // Save the edited state, restore in a new instance without sending overrides.
        if host.process(&[0.; 1024], &events, &mut out, Instant::now() + TIMEOUT)?
            != Status::Processed
        {
            return Err(io::Error::other("Parameter edit failed"));
        }
        let state = host.save()?;
        host.restart(true, TIMEOUT)?;
        if host.save()? != state {
            return Err(io::Error::other("Serialized state changed on restore"));
        }
        events.clear();
    }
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
        if host.process(
            &input,
            &events,
            &mut out,
            deadline.min(Instant::now() + TIMEOUT),
        )? != Status::Processed
        {
            return Err(io::Error::other(
                "Processor stopped or missed offline deadline",
            ));
        }
        events.clear();
        result.extend((0..(LEN - first).min(512)).map(|i| [out[i], out[512 + i]]))
    }
    host.close()?;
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
    let (lag, _) = (-512..=512)
        .map(|n| (n, energy(n, 128)))
        .min_by(|x, y| x.1.total_cmp(&y.1))
        .unwrap();
    let rms = (energy(lag, 1) / (2 * (a.len() - lag.unsigned_abs() as usize)) as f64).sqrt();
    json!({"equal":false,"first":left,"second":right,"lag_frames":lag,"difference_dbfs":20.*rms.max(1e-15).log10()})
}
fn measure(e: &Entry, info: &Descriptor) -> io::Result<Value> {
    let db = Catalog::from([(e.path.clone(), e.clone())]);
    let mut d = device(e, info);
    let a = probe(&db, &d, false, false)?;
    let b = probe(&db, &d, false, false)?;
    let base = compare(&a, &b);
    let mut varies = base["equal"] != true;
    let mut change = Value::Null;
    let mut restore = Value::Null;
    if let Some(param) = info.params.first() {
        let value = if param.default > param.min {
            param.min
        } else {
            param.max
        };
        d.params.insert(param.id.to_string(), value);
        let a = probe(&db, &d, true, false)?;
        let b = probe(&db, &d, true, false)?;
        change = compare(&a, &b);
        varies |= change["equal"] != true;
        if info.state {
            let restored = probe(&db, &d, true, true)?;
            restore = compare(&a, &restored);
            if change["equal"] == true && restore["equal"] != true {
                return Err(io::Error::other(
                    "Restored audio differs from stable edited reference",
                ));
            }
        }
    } else if info.state {
        restore = compare(&a, &probe(&db, &d, true, true)?);
        if !varies && restore["equal"] != true {
            return Err(io::Error::other("Restored audio differs"));
        }
    }
    Ok(
        json!({"result":if varies{"Varies"}else{"Stable"},"baseline":base,"changed":change,"restore":restore,"frames":LEN,"rate":RATE}),
    )
}
pub fn test(e: &Entry, d: &Descriptor) -> Value {
    let key = identity(e, d);
    let mut report =
        measure(e, d).unwrap_or_else(|err| json!({"result":"Fails","error":err.to_string()}));
    report["plugin"] = json!({"name":d.name,"id":d.id,"format":e.format,"binary":e.hash,"vendor":d.vendor,"version":d.version,"arch":std::env::consts::ARCH});
    if fs::create_dir_all(home().join("repeatability")).is_ok() {
        let _ = atomic(&file(&key), &serde_json::to_vec_pretty(&report).unwrap());
    }
    report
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
            rows.push(json!({"result":"Blocked","error":error,"plugin":{"name":path.file_name().unwrap_or_default().to_string_lossy(),"format":e.format}}))
        }
        for effect in &e.effects {
            let mut row = test(&e, effect);
            row["plugin"]["file"] = json!(path.file_name().unwrap_or_default().to_string_lossy());
            rows.push(row)
        }
    }
    fs::create_dir_all(dest)?;
    let mut page = String::from(
        "<!doctype html><meta charset=utf-8><title>Alujo plugin checks</title><style>body{margin:5%;font:16px system-ui;color:#173331}td,th{padding:12px;text-align:left;border-bottom:1px solid #ccd}</style><h1>Plugin repeatability</h1><p>Offline synthetic tests only. Results apply to the tested builds. <a href=results.json>Measurements</a></p><table><tr><th>Plugin<th>File<th>Format<th>Version<th>Result",
    );
    for row in &rows {
        page.push_str("<tr>");
        for field in [
            &row["plugin"]["name"],
            &row["plugin"]["file"],
            &row["plugin"]["format"],
            &row["plugin"]["version"],
            &row["result"],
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
