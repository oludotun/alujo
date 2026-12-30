//! Observations made by the render feeder, never by the device callback.
//! Full Phase 1 analysis runs on its own thread on half-second PCM slices.
use super::*;
use std::collections::{BTreeMap, VecDeque};
#[derive(Default)]
struct Level {
    left: f32,
    right: f32,
    power: f64,
    n: usize,
    render: Duration,
    source: Duration,
}
impl Level {
    fn read(&mut self, frames: &[Stereo]) {
        self.n += frames.len();
        for &[l, r] in frames {
            self.left = self.left.max(l.abs());
            self.right = self.right.max(r.abs());
            self.power += f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r);
        }
    }
}
struct Window {
    rate: u32,
    key: String,
    master: Vec<Stereo>,
    selection: Vec<Stereo>,
}
impl Window {
    fn new(rate: u32, key: String) -> Self {
        Self {
            rate,
            key,
            master: Vec::with_capacity(rate as usize / 2),
            selection: Vec::with_capacity(rate as usize / 2),
        }
    }
    fn process(&self) -> Value {
        let mut out = json!({"master":analyse(self.rate,&self.master)});
        if !self.key.is_empty() && self.key != "master" && !self.selection.is_empty() {
            out[&self.key] = analyse(self.rate, &self.selection)
        }
        out
    }
}
fn analyse(rate: u32, samples: &[Stereo]) -> Value {
    let a = audio::analyze(rate, samples, &Default::default());
    let spectrum: Vec<_> = a["spectrum"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v["dbfs"].clone())
        .collect();
    json!({"lufs":a["lufs_i"],"true_peak":a["true_peak_dbtp"],"correlation":a["stereo"]["correlation"],"spectrum":spectrum})
}
pub struct Analysis {
    tx: mpsc::SyncSender<Window>,
    rx: mpsc::Receiver<Value>,
    pub value: Value,
}
impl Analysis {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel::<Window>(1);
        let (back, receive) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(window) = rx.recv() {
                if back.send(window.process()).is_err() {
                    break;
                }
            }
        });
        Self {
            tx,
            rx: receive,
            value: json!({}),
        }
    }
    pub fn poll(&mut self) {
        while let Ok(v) = self.rx.try_recv() {
            self.value = v
        }
    }
}
pub struct Taps {
    levels: BTreeMap<String, Level>,
    fx: BTreeMap<String, Duration>,
    parallel: bool,
    start: Instant,
    insert: Instant,
    range: std::ops::Range<usize>,
    window: Window,
    pub dsp_allocations: u64,
    pub levels_json: Value,
    pub devices_json: Value,
    pub worst: VecDeque<(Instant, usize, String)>,
}
impl Taps {
    pub fn new(p: &Project, key: String) -> Self {
        Self {
            levels: p
                .tracks
                .keys()
                .map(|id| (id.clone(), Level::default()))
                .chain([("master".into(), Level::default())])
                .collect(),
            fx: p
                .devices
                .keys()
                .map(|id| (id.clone(), Duration::ZERO))
                .collect(),
            parallel: false,
            start: Instant::now(),
            insert: Instant::now(),
            range: 0..usize::MAX,
            window: Window::new(p.sample_rate, key),
            dsp_allocations: 0,
            levels_json: json!({}),
            devices_json: json!({}),
            worst: VecDeque::new(),
        }
    }
    pub fn range(&mut self, start: usize, end: usize) {
        self.range = start..end
    }
    pub fn drain(&mut self, spare: &mut Self, key: &str) {
        std::mem::swap(&mut self.levels, &mut spare.levels);
        std::mem::swap(&mut self.fx, &mut spare.fx);
        if spare.window.key == key
            && (self.window.key != key || self.window.master.len() >= self.window.rate as usize / 2)
        {
            std::mem::swap(&mut self.window, &mut spare.window)
        }
    }
    pub fn publish(&mut self, p: &Project, key: &str, analysis: &mut Analysis) {
        let rate = p.sample_rate;
        let mut n = 0;
        let mut max = Duration::ZERO;
        let mut slow = String::new();
        for (id, level) in &mut self.levels {
            if level.n == 0 {
                continue;
            }
            n = n.max(level.n);
            let load = level.render.as_secs_f64() * 100. * rate as f64 / level.n as f64;
            let rms = (level.power / (2. * level.n as f64)).sqrt();
            self.levels_json[id] = json!({"left":level.left,"right":level.right,"rms":rms,"peak":level.left.max(level.right),"load":load});
            if let Some(instrument) =
                p.tracks.get(id).and_then(|t| t.chain.first()).filter(|k| {
                    matches!(p.devices[*k].kind.as_str(), "synth" | "drums" | "sampler")
                })
                && let Some(fx) = self.fx.get_mut(instrument)
            {
                *fx += level.source;
            }
            *level = Level::default();
        }
        if n > 0 {
            for (id, time) in &mut self.fx {
                let Some(device) = p.devices.get(id) else {
                    continue;
                };
                self.devices_json[id] =
                    json!({"load":time.as_secs_f64()*100.*rate as f64/n as f64,"kind":device.kind});
                if *time > max {
                    max = *time;
                    slow = id.clone();
                }
                *time = Duration::ZERO;
            }
            self.worst
                .push_back((Instant::now(), max.as_micros() as usize, slow));
            while self
                .worst
                .front()
                .is_some_and(|x| x.0.elapsed().as_secs() >= 60)
            {
                self.worst.pop_front();
            }
        }
        if key != self.window.key {
            self.window = Window::new(rate, key.into());
            analysis.value = json!({})
        } else if self.window.master.len() >= rate as usize / 2 {
            let next = Window::new(rate, key.into());
            let _ = analysis
                .tx
                .try_send(std::mem::replace(&mut self.window, next));
        }
        analysis.poll()
    }
}
impl engine::Monitor for Taps {
    fn worker_start() {
        priority::promote();
    }
    fn clock() -> u64 {
        static BASE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        BASE.get_or_init(Instant::now).elapsed().as_nanos() as u64
    }
    fn timings(&mut self, id: &str, render_ns: u64, source_ns: u64) {
        self.parallel = true;
        if let Some(l) = self.levels.get_mut(id) {
            l.render += Duration::from_nanos(render_ns);
            l.source += Duration::from_nanos(source_ns);
        }
    }
    fn insert_time(&mut self, id: &str, ns: u64) {
        if let Some(v) = self.fx.get_mut(id) {
            *v += Duration::from_nanos(ns);
        }
    }
    fn begin(&mut self, id: &str) {
        self.parallel = false;
        if self.levels.contains_key(id) {
            self.start = Instant::now()
        } else {
            self.insert = Instant::now()
        }
    }
    fn source(&mut self, track: &str) {
        if let Some(l) = self.levels.get_mut(track) {
            l.source += self.start.elapsed()
        }
    }
    fn insert(&mut self, id: &str) {
        if let Some(time) = self.fx.get_mut(id) {
            *time += self.insert.elapsed()
        }
    }
    fn end(&mut self, id: &str, start: usize, delay: usize, samples: &[Stereo]) {
        let lo = (self.range.start + delay)
            .saturating_sub(start)
            .min(samples.len());
        let hi = self
            .range
            .end
            .saturating_add(delay)
            .saturating_sub(start)
            .min(samples.len());
        let slice = &samples[lo..hi];
        if let Some(l) = self.levels.get_mut(id) {
            if !self.parallel {
                l.render += self.start.elapsed();
            }
            l.read(slice)
        }
        let target = if id == "master" {
            &mut self.window.master
        } else if id == self.window.key {
            &mut self.window.selection
        } else {
            return;
        };
        let n = (self.window.rate as usize / 2 - target.len()).min(slice.len());
        target.extend_from_slice(&slice[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identifies_an_artificially_expensive_device() {
        let p = alujo_studio::song::generate(188, 2, 1, 48000).unwrap();
        let mut taps = Taps::new(&p, String::new());
        let key = p.devices.keys().next().unwrap();
        taps.fx.insert(key.clone(), Duration::from_millis(10));
        taps.levels.get_mut("master").unwrap().n = 128;
        taps.publish(&p, "", &mut Analysis::new());
        assert!(taps.devices_json[key]["load"].as_f64().unwrap() > 100.);
        assert_eq!(taps.worst.back().unwrap().2, *key);
    }
    #[test]
    fn active_and_master_match_phase_one() {
        let p = alujo_studio::song::generate(188, 2, 1, 48000).unwrap();
        let path = Path::new(".");
        let key = p.tracks.keys().next().unwrap().clone();
        let expected = engine::render(&p, path, true).unwrap();
        let mut taps = Taps::new(&p, key.clone());
        let mut graph = engine::Live::prepare(&p, path).unwrap();
        let mut buffer = [[0.; 2]; 128];
        while graph.remaining() > 0 {
            graph.pull_monitored(&mut buffer, &mut taps);
        }
        for (id, data) in [("master", &expected.master), (&*key, &expected.stems[&key])] {
            let samples = &data[..24000];
            let measured = audio::analyze(48000, samples, &Default::default());
            let actual = taps.window.process();
            assert_eq!(actual[id]["lufs"], measured["lufs_i"]);
            assert_eq!(actual[id]["true_peak"], measured["true_peak_dbtp"]);
            assert_eq!(actual[id]["correlation"], measured["stereo"]["correlation"]);
            assert_eq!(actual[id]["spectrum"][0], measured["spectrum"][0]["dbfs"]);
            let energy = data
                .iter()
                .map(|f| f64::from(f[0]).powi(2) + f64::from(f[1]).powi(2))
                .sum::<f64>();
            let expected = (energy / (data.len() * 2) as f64).sqrt();
            let l = &taps.levels[id];
            assert!(((l.power / (2 * l.n) as f64).sqrt() - expected).abs() < 1e-8)
        }
    }
}
