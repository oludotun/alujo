//! Only collapse adjacent, serial, zero-latency inserts. Routing boundaries,
//! scheduled automation and freeze taps must stay individually addressable.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Policy {
    #[default]
    Type,
    Instance,
    Maker,
    Together,
}
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sharing {
    pub default: Policy,
    pub overrides: BTreeMap<String, Policy>,
}
impl Sharing {
    pub fn load() -> Self {
        fs::read(home().join("sharing.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(home())?;
        atomic(&home().join("sharing.json"), &serde_json::to_vec(self)?).map_err(io::Error::other)
    }
    pub fn key(r: &PluginRef) -> String {
        format!("{}:{}", r.format, r.id)
    }
    fn group(&self, db: &Catalog, d: &Device) -> Option<String> {
        let r = d.plugin.as_ref()?;
        if d.bypass
            || d.pins.is_some()
            || d.buffered
            || d.latency != 0
            || r.instrument
            || d.frozen.is_some()
        {
            return None;
        }
        let key = Self::key(r);
        match self.overrides.get(&key).unwrap_or(&self.default) {
            Policy::Instance => None,
            Policy::Type => Some(key),
            Policy::Together => Some("all".into()),
            Policy::Maker => {
                let maker = find(db, r)?.1.vendor.trim();
                (!maker.is_empty()).then(|| format!("maker:{maker}"))
            }
        }
    }
    pub(super) fn runs(&self, p: &Project, db: &Catalog) -> BTreeMap<String, Vec<String>> {
        let mut runs = BTreeMap::new();
        let Ok(map) = p.tempo_map() else { return runs };
        for chain in p.tracks.values().map(|t| &t.chain).chain([&p.master]) {
            let mut remaining = &chain[..];
            while let Some((id, rest)) = remaining.split_first() {
                remaining = rest;
                let Some(d) = p.devices.get(id) else { continue };
                let Some(key) = self.group(db, d) else {
                    continue;
                };
                if !engine::device_lanes(p, &map, id).is_empty() {
                    continue;
                }
                let mut count = d.params.len();
                let mut ids = vec![id.clone()];
                while let Some((next, tail)) = remaining.split_first() {
                    let Some(d) = p.devices.get(next) else { break };
                    count += d.params.len();
                    if ids.len() == 100
                        || count > MAX_EVENTS
                        || self.group(db, d).as_ref() != Some(&key)
                        || !engine::device_lanes(p, &map, next).is_empty()
                    {
                        break;
                    }
                    ids.push(next.clone());
                    remaining = tail;
                }
                if ids.len() > 1 {
                    runs.insert(id.clone(), ids);
                }
            }
        }
        runs
    }
}
pub(super) fn grouped(
    db: &Catalog,
    root: &Path,
    p: &Project,
    ids: &[String],
    failed: Arc<AtomicBool>,
    skip: &mut BTreeSet<String>,
) -> io::Result<Insert> {
    let mut chain = vec![];
    let mut initial = vec![];
    for (i, id) in ids.iter().enumerate() {
        let (plugin, mut params, _) = resolve(db, &p.devices[id])?;
        for e in &mut params {
            e.stage = i as u32
        }
        initial.extend(params);
        chain.push(plugin)
    }
    let mut host = Host::start(
        &helper()?,
        Plan {
            rate: p.sample_rate,
            frames: N,
            channels: 2,
            chain,
        },
        Mode::Direct,
        TIMEOUT,
    )?;
    for (i, id) in ids.iter().enumerate() {
        if let Some(key) = &p.devices[id].plugin.as_ref().unwrap().state {
            host.restore_stage(i, &state(root, key)?)?
        }
    }
    skip.extend(ids[1..].iter().cloned());
    Ok(Insert {
        host: Mutex::new(host),
        initial,
        events: Vec::with_capacity(MAX_EVENTS),
        notes: vec![],
        held: vec![],
        chase: false,
        automation: vec![],
        failed,
        printing: false,
        budget: Duration::from_secs_f64(N as f64 / p.sample_rate as f64),
    })
}
