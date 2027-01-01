//! The feeder asks the ordinary project graph for the next 128 frames.
//! The next pass through a loop is prepared on a separate control thread.
use super::*;
use alujo_time::{Frame, PPQ, TempoMap, Tick};
use output::{FRAMES, Packet};

#[derive(Clone, Default)]
pub struct Transport {
    pub repeat: bool,
    pub start: i64,
    pub end: i64,
    pub metro: bool,
    pub beats: u64,
}
impl Transport {
    pub fn bounds(&self, p: &Project) -> [i64; 2] {
        let end = p.end_tick();
        if !self.repeat || end < 1 {
            return [0, end];
        }
        let lo = self.start.clamp(0, end - 1);
        let hi = if self.end > lo {
            self.end.min(end)
        } else {
            end
        };
        [lo, hi]
    }
}
#[derive(Clone)]
struct Click {
    age: usize,
    frequency: f64,
    rate: u32,
    next_tick: i64,
    next: usize,
    step: i64,
}
impl Click {
    fn new(p: &Project, map: &TempoMap, tick: i64) -> Self {
        let m = &p.meter[p.meter.partition_point(|m| m.at <= tick) - 1];
        let step = 4 * PPQ / i64::from(m.denominator);
        let next_tick = m.at + ((tick - m.at + step - 1) / step) * step;
        Self {
            age: p.sample_rate as usize,
            frequency: 0.,
            rate: p.sample_rate,
            next_tick,
            next: map.frame_at(Tick(next_tick)).0 as usize,
            step,
        }
    }
    fn pulse(&mut self, strong: bool) {
        self.age = 0;
        self.frequency = if strong { 1600. } else { 1100. }
    }
    fn sample(&mut self) -> f32 {
        let n = self.age;
        self.age += 1;
        let len = self.rate as usize / 30;
        if n >= len {
            return 0.;
        }
        let phase = std::f64::consts::TAU * self.frequency * n as f64 / self.rate as f64;
        let envelope = 1. - n as f64 / len as f64;
        (0.22 * envelope * envelope * alujo_dsp::math::wide::sin(phase)) as f32
    }
    fn at(&mut self, map: &TempoMap, p: &Project, frame: usize) -> f32 {
        if frame >= self.next {
            let m = &p.meter[p.meter.partition_point(|m| m.at <= self.next_tick) - 1];
            self.step = 4 * PPQ / i64::from(m.denominator);
            self.pulse((self.next_tick - m.at) % p.bar_ticks(self.next_tick) == 0);
            let following = p
                .meter
                .iter()
                .find(|m| m.at > self.next_tick)
                .map_or(i64::MAX, |m| m.at);
            self.next_tick = (self.next_tick + self.step).min(following);
            self.next = map.frame_at(Tick(self.next_tick)).0 as usize;
        }
        self.sample()
    }
}
type Prepared = Result<(engine::Live, crate::plugins::Warnings), String>;
pub struct Player {
    #[cfg(feature = "rt-audit")]
    fixed_workers: bool,
    pub warnings: crate::plugins::Warnings,
    project: Arc<Project>,
    root: PathBuf,
    graph: engine::Live,
    clicks: VecDeque<Click>,
    mix_changed: bool,
    gestures: std::collections::BTreeMap<(String, String), (Instant, f64)>,
    map: TempoMap,
    bounds: [i64; 2],
    loop_request: [i64; 2],
    frame: usize,
    end_frame: usize,
    click: Click,
    count: usize,
    count_step: usize,
    prepare: Option<mpsc::Receiver<Prepared>>,
    /// Native frames buffered only for conversion when the driver rejects
    /// project rate. At matching rates no interpolation is performed.
    buffer: [Stereo; FRAMES],
    offset: usize,
    valid: usize,
    phase: u64,
    // Lookahead is persistent across both DSP and driver packet boundaries.
    current: Option<Stereo>,
    next: Option<Stereo>,
    pub latency: usize,
}
impl Player {
    // The graph already owns its worker pool. Change only how many
    // helpers to wake, without creating threads or changing mix order.
    pub fn refill_priority(&mut self, urgent: bool) {
        #[cfg(feature = "rt-audit")]
        if self.fixed_workers {
            return;
        }
        self.graph.set_workers(if urgent { 8 } else { 4 });
    }
    pub fn disk_dropouts(&self) -> usize {
        self.graph.disk_dropouts()
    }
    #[cfg(test)]
    fn new(
        project: Arc<Project>,
        root: &Path,
        pos: i64,
        t: &Transport,
        count_in: bool,
    ) -> Result<Self, String> {
        Self::prepare(project, root, pos, t, count_in, None)
    }
    pub fn prepare(
        project: Arc<Project>,
        root: &Path,
        pos: i64,
        t: &Transport,
        count_in: bool,
        cursor: Option<usize>,
    ) -> Result<Self, String> {
        let bounds = t.bounds(&project);
        if bounds[1] <= 0 {
            return Err("Add a clip or section before pressing Play.".into());
        }
        let pos = if pos < bounds[0] || pos >= bounds[1] {
            bounds[0]
        } else {
            pos
        };
        let map = project.tempo_map().map_err(|e| e.to_string())?;
        let end_frame = map.frame_at(Tick(bounds[1])).0 as usize;
        let lo = map.frame_at(Tick(bounds[0])).0 as usize;
        let frame = cursor.map_or_else(
            || map.frame_at(Tick(pos)).0 as usize,
            |v| if (lo..end_frame).contains(&v) { v } else { lo },
        );
        let pos = map.tick_at(Frame(frame as i64)).0;
        let click = Click::new(&project, &map, pos);
        let (mut graph, warnings) =
            crate::plugins::graph(&project, root, [pos, bounds[1]], cursor.map(|_| frame))?;
        graph.prepare_history(DEPTH, 48 * 1024 * 1024);
        graph.start_workers::<meters::Taps>();
        #[cfg(feature = "rt-audit")]
        let workers = std::env::var("ALUJO_AUDIT_WORKERS")
            .ok()
            .and_then(|s| s.parse::<usize>().ok());
        #[cfg(feature = "rt-audit")]
        if let Some(n) = workers {
            graph.set_workers(n.clamp(1, 64));
        }
        let count_step = (map.frame_at(Tick(pos + click.step)).0 as usize)
            .saturating_sub(frame)
            .max(1);
        let count = if count_in {
            count_step * t.beats.min(16) as usize
        } else {
            0
        };
        let prepare = if t.repeat {
            let (tx, rx) = mpsc::sync_channel(0);
            let p = project.clone();
            let path = root.to_path_buf();
            thread::spawn(move || {
                loop {
                    let mut next = crate::plugins::graph(&p, &path, bounds, None);
                    if let Ok((g, _)) = &mut next {
                        g.prepare_history(DEPTH, 48 * 1024 * 1024);
                        g.start_workers::<meters::Taps>();
                        #[cfg(feature = "rt-audit")]
                        if let Some(n) = workers {
                            g.set_workers(n.clamp(1, 64));
                        }
                    }
                    let fail = next.is_err();
                    if tx.send(next).is_err() || fail {
                        break;
                    }
                }
            });
            Some(rx)
        } else {
            None
        };
        Ok(Self {
            #[cfg(feature = "rt-audit")]
            fixed_workers: workers.is_some(),
            gestures: Default::default(),
            clicks: VecDeque::with_capacity(DEPTH),
            mix_changed: false,
            latency: graph.latency(),
            root: root.into(),
            project,
            graph,
            warnings,
            map,
            bounds,
            loop_request: [t.start, t.end],
            frame,
            end_frame,
            click,
            count,
            count_step,
            prepare,
            buffer: [[0.; 2]; FRAMES],
            offset: 0,
            valid: 0,
            phase: 0,
            current: None,
            next: None,
        })
    }
    pub fn remember(&mut self, enabled: bool) {
        // A packet crossing a count-in, a loop or a resampler boundary
        // cannot be rewound by subtracting 128 native samples.
        if !enabled
            || self.count != 0
            || self.offset != self.valid
            || self.graph.remaining() < FRAMES
        {
            self.graph.forget_history();
            self.clicks.clear();
            return;
        }
        self.graph.save_packet();
        if self.clicks.len() == DEPTH {
            self.clicks.pop_front();
        }
        self.clicks.push_back(self.click.clone());
    }
    pub fn history(&self) -> usize {
        self.graph.available_history().min(self.clicks.len())
    }
    pub fn rewind(&mut self, n: usize) {
        assert!(n > 0 && n <= self.history() && self.graph.rewind_packets(n));
        self.frame -= n * FRAMES;
        self.click = self.clicks[self.clicks.len() - n].clone();
        self.clicks.clear();
        self.valid = 0;
        self.offset = 0;
    }
    pub fn compatible_mix(&self, root: &Path, t: &Transport) -> bool {
        self.root == root
            && t.repeat == self.prepare.is_some()
            && (!t.repeat || [t.start, t.end] == self.loop_request)
    }
    pub fn project(&self) -> &Arc<Project> {
        &self.project
    }
    pub fn patch(&mut self, p: Arc<Project>) -> bool {
        if !self.graph.patch_mix(&p) {
            return false;
        }
        self.mix_changed = true;
        self.gestures.clear();
        self.project = p;
        true
    }
    pub fn chase(&mut self, frame: usize) -> bool {
        if !self.graph.align_to(frame) {
            return false;
        }
        self.frame = frame;
        self.click = Click::new(
            &self.project,
            &self.map,
            self.map.tick_at(Frame(frame as i64)).0,
        );
        true
    }
    pub fn align(&mut self, previous: &mut Self) -> Option<usize> {
        // An SRC packet can leave native samples in the lookahead or
        // partially consumed buffer. Align to the actual graph cursor and
        // carry those already-rendered frames through the handover.
        let frame = previous.frame();
        if frame < self.end_frame && frame >= self.map.frame_at(Tick(self.bounds[0])).0 as usize {
            // Handovers never run an unbounded catch-up on the producer.
            if frame < self.frame || frame - self.frame > FRAMES * 4 || !self.chase(frame) {
                return None;
            }
        }
        if frame == self.frame
            && self.project.tempo == previous.project.tempo
            && self.project.meter == previous.project.meter
        {
            self.click = previous.click.clone();
            self.count = previous.count;
            self.count_step = previous.count_step;
        }
        if frame == self.frame {
            self.phase = previous.phase;
            self.current = previous.current;
            self.next = previous.next;
            self.offset = previous.offset;
            self.valid = previous.valid;
            self.buffer = previous.buffer;
        }
        Some(self.graph.transfer_state(&mut previous.graph))
    }
    pub fn gesture(&mut self, track: &str, param: &str, value: f64) {
        if self.project.tracks.contains_key(track)
            && matches!(param, "gain_db" | "pan" | "pan_right")
        {
            self.gestures
                .insert((track.into(), param.into()), (Instant::now(), value));
            self.graph.gesture(track, param, value);
        }
    }
    fn expire(&mut self, now: Instant) {
        self.gestures.retain(|(track, param), (last, _)| {
            if now.saturating_duration_since(*last) < Duration::from_secs(2) {
                return true;
            }
            let t = &self.project.tracks[track];
            self.graph.end_gesture(
                track,
                param,
                match param.as_str() {
                    "gain_db" => t.gain_db,
                    "pan_right" => t.pan_right,
                    _ => t.pan,
                },
            );
            false
        })
    }
    pub fn tick(&self, frame: usize) -> i64 {
        self.map.tick_at(Frame(frame as i64)).0
    }
    pub fn position(&self) -> usize {
        if self.count > 0 {
            return self.frame;
        }
        self.frame.saturating_sub(
            self.valid - self.offset
                + usize::from(self.current.is_some())
                + usize::from(self.next.is_some()),
        )
    }
    pub fn frame(&self) -> usize {
        self.frame
    }
    fn refill(
        &mut self,
        metro: bool,
        taps: &mut meters::Taps,
        limit: usize,
    ) -> Result<bool, String> {
        if self.graph.remaining() == 0 {
            let Some(rx) = &self.prepare else {
                return Ok(false);
            };
            (self.graph, self.warnings) = rx.recv().map_err(|_| "Loop preparation stopped")??;
            // The prebuilt next loop can predate a fast fader update.
            if self.mix_changed {
                self.graph.patch_mix(&self.project);
            }
            for ((track, param), (_, value)) in &self.gestures {
                self.graph.gesture(track, param, *value)
            }
            self.frame = self.map.frame_at(Tick(self.bounds[0])).0 as usize;
            self.click = Click::new(&self.project, &self.map, self.bounds[0]);
        }
        self.offset = 0;
        if self.count > 0 {
            self.valid = self.count.min(limit);
            for sample in &mut self.buffer[..self.valid] {
                if self.count.is_multiple_of(self.count_step) {
                    self.click.pulse(self.count == self.count_step)
                }
                *sample = [self.click.sample(); 2];
                self.count -= 1;
            }
        } else {
            taps.range(self.frame, self.end_frame);
            let allocations = audit(|| {
                self.valid = self.graph.pull_monitored(&mut self.buffer[..limit], taps);
            });
            taps.dsp_allocations += allocations;
            if self.graph.fault_frame().is_some() {
                return Err("Non-finite output. Check device settings.".into());
            }
            if metro {
                for (i, sample) in self.buffer[..self.valid].iter_mut().enumerate() {
                    let v = self.click.at(&self.map, &self.project, self.frame + i);
                    sample[0] += v;
                    sample[1] += v;
                }
            }
            self.frame += self.valid;
        }
        Ok(self.valid > 0)
    }
    fn native(&mut self, metro: bool, taps: &mut meters::Taps) -> Result<Option<Stereo>, String> {
        if self.offset >= self.valid && !self.refill(metro, taps, FRAMES)? {
            return Ok(None);
        }
        let v = self.buffer[self.offset];
        self.offset += 1;
        Ok(Some(v))
    }
    pub fn fill(
        &mut self,
        packet: &mut Packet,
        rate: u32,
        metro: bool,
        taps: &mut meters::Taps,
    ) -> Result<(), String> {
        if !self.gestures.is_empty() {
            self.expire(Instant::now());
        }
        packet.count = 0;
        // A count-in or resampled driver has no one-to-one project position.
        packet.anchor =
            (self.count == 0 && rate == self.project.sample_rate).then(|| self.position());
        if rate == self.project.sample_rate {
            while packet.count < FRAMES {
                // A loop or count-in may split a packet. Finish just this
                // packet so the next checkpoint is at its exact first frame.
                if self.offset >= self.valid && !self.refill(metro, taps, FRAMES - packet.count)? {
                    break;
                }
                let n = (FRAMES - packet.count).min(self.valid - self.offset);
                packet.audio[packet.count..packet.count + n]
                    .copy_from_slice(&self.buffer[self.offset..self.offset + n]);
                self.offset += n;
                packet.count += n;
            }
            packet.last =
                self.graph.remaining() == 0 && self.offset >= self.valid && self.prepare.is_none();
        } else {
            if self.current.is_none() {
                self.current = self.native(metro, taps)?;
                self.next = self.native(metro, taps)?;
            }
            while packet.count < FRAMES {
                let Some(a) = self.current else { break };
                let b = self.next.unwrap_or(a); // Only clamp at true EOF.
                let fraction = self.phase as f32 / rate as f32;
                packet.audio[packet.count] = [
                    a[0] + (b[0] - a[0]) * fraction,
                    a[1] + (b[1] - a[1]) * fraction,
                ];
                packet.count += 1;
                self.phase += self.project.sample_rate as u64;
                while self.phase >= rate as u64 {
                    self.phase -= rate as u64;
                    self.current = self.next;
                    self.next = self.native(metro, taps)?;
                }
            }
            packet.last = self.current.is_none();
        }
        packet.end_frame = self.position();
        if packet
            .anchor
            .is_some_and(|a| a + packet.count != packet.end_frame)
        {
            packet.anchor = None;
        }
        Ok(())
    }
}

pub fn audition(p: &Project, root: &Path, cmd: &Value) -> Result<(u32, Vec<Stereo>), String> {
    let mut browser = Project {
        sample_rate: p.sample_rate,
        ..Default::default()
    };
    let (p, id) = if let Some(value) = cmd.get("preset_device") {
        let mut d: Device = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        d.frozen = None;
        d.sidechain = None;
        d.bypass = false;
        let mut chain = vec![];
        if !matches!(d.kind.as_str(), "synth" | "drums" | "sampler")
            && !d.plugin.as_ref().is_some_and(|r| r.instrument)
        {
            browser.devices.insert("dev_keys".into(), Device::default());
            chain.push("dev_keys".into());
        }
        chain.push("dev_browser".into());
        browser.devices.insert("dev_browser".into(), d);
        browser.tracks.insert(
            "trk_browser".into(),
            Track {
                chain,
                ..Default::default()
            },
        );
        browser.assets = p.assets.clone();
        (&browser, "trk_browser")
    } else if let Some(name) = cmd["preset"].as_str() {
        let kind = cmd["kind"].as_str().unwrap_or("synth");
        if !matches!(kind, "synth" | "drums") {
            return Err("Choose a synth or drum kit".into());
        }
        browser.tracks.insert(
            "trk_browser".into(),
            Track {
                chain: vec!["dev_browser".into()],
                ..Default::default()
            },
        );
        browser.devices.insert(
            "dev_browser".into(),
            Device {
                kind: kind.into(),
                preset: Some(name.into()),
                ..Default::default()
            },
        );
        (&browser, "trk_browser")
    } else {
        (p, cmd["track"].as_str().ok_or("Select a track")?)
    };
    let Some(track) = p.tracks.get(id) else {
        return Err("Select an instrument".into());
    };
    let mut track = track.clone();
    track.mute = false;
    track.solo = false;
    track.output = "master".into();
    track.parent = None;
    let mut song = Project {
        length: 2 * PPQ,
        sample_rate: p.sample_rate,
        ..Default::default()
    };
    for key in &track.chain {
        let Some(mut d) = p.devices.get(key).cloned() else {
            return Err("Missing device".into());
        };
        d.sidechain = None;
        for r in &d.regions {
            if let Some(asset) = p.assets.get(&r.asset) {
                song.assets.insert(r.asset.clone(), asset.clone());
            }
            if let Some(bus) = &r.bus {
                song.tracks.insert(
                    bus.clone(),
                    Track {
                        kind: "return".into(),
                        ..Default::default()
                    },
                );
            }
        }
        song.devices.insert(key.clone(), d);
    }
    song.tracks.insert(id.into(), track);
    let note = Note {
        key: cmd["key"].as_u64().unwrap_or(60).min(127) as u8,
        velocity: cmd["velocity"].as_f64().unwrap_or(0.75).clamp(0., 1.),
        length: PPQ / 2,
        ..Default::default()
    };
    song.contents.insert(
        "cnt_preview".into(),
        Content {
            notes: Map::from([("not_preview".into(), note)]),
            ..Default::default()
        },
    );
    song.clips.insert(
        "clp_preview".into(),
        Clip {
            track: id.into(),
            content: "cnt_preview".into(),
            length: 2 * PPQ,
            ..Default::default()
        },
    );
    if song.devices.values().any(|d| d.plugin.is_some()) {
        let (mut graph, warnings) = crate::plugins::graph(&song, root, [0, song.length], None)?;
        let mut pcm = vec![[0.; 2]; graph.remaining()];
        let count = graph.pull(&mut pcm);
        if let Some(warning) = warnings.message() {
            return Err(warning.to_string());
        }
        pcm.truncate(count);
        return Ok((song.sample_rate, pcm));
    }
    engine::render(&song, root, false)
        .map(|x| (song.sample_rate, x.master))
        .map_err(|e| e.to_string())
}
type Decoded = Result<(u32, Vec<Stereo>), String>;
struct Job {
    p: Arc<Project>,
    root: PathBuf,
    cmd: Value,
    reply: mpsc::Sender<Decoded>,
}
/// Browser requests supersede pending previews. A single decoder prevents
/// simultaneous large PCM reads while stepping rapidly through a directory.
pub struct Auditions {
    jobs: mpsc::Sender<Job>,
    pending: Option<(f64, mpsc::Receiver<Decoded>)>,
}
impl Auditions {
    pub fn new() -> Self {
        let (jobs, rx) = mpsc::channel::<Job>();
        thread::spawn(move || {
            while let Ok(mut job) = rx.recv() {
                for newer in rx.try_iter() {
                    job = newer;
                }
                let result = if job.cmd["op"] == "audition" {
                    audition(&job.p, &job.root, &job.cmd)
                } else if let Some(path) = job.cmd["path"].as_str() {
                    audio::read(Path::new(path))
                        .and_then(|(rate, pcm)| {
                            if job.cmd["stretch"] != true || pcm.is_empty() {
                                return Ok((rate, pcm));
                            }
                            let speed = job.cmd["speed"].as_f64().unwrap_or(1.).clamp(0.125, 8.);
                            let n = (pcm.len() as f64 / speed).round().max(1.) as usize;
                            let w = alujo_studio::model::Warp {
                                mode: "full".into(),
                                markers: vec![[0, 0], [pcm.len(), n]],
                                ..Default::default()
                            };
                            audio::warp::stretch(&pcm, rate, &w).map(|data| (rate, data))
                        })
                        .map_err(|e| e.to_string())
                } else {
                    Err("Choose an audio file".into())
                };
                let _ = job.reply.send(result);
            }
        });
        Self {
            jobs,
            pending: None,
        }
    }
    pub fn start(&mut self, p: Arc<Project>, root: PathBuf, cmd: Value) {
        let (reply, rx) = mpsc::channel();
        self.pending = Some((
            if cmd["stretch"] == true {
                1.
            } else {
                cmd["speed"].as_f64().unwrap_or(1.)
            },
            rx,
        ));
        let _ = self.jobs.send(Job {
            p,
            root,
            cmd,
            reply,
        });
    }
    pub fn cancel(&mut self) {
        self.pending = None;
    }
    pub fn poll(&mut self, rate: u32) -> Result<Option<Preview>, String> {
        let Some((speed, rx)) = &self.pending else {
            return Ok(None);
        };
        let data = match rx.try_recv() {
            Ok(data) => data.map(|data| Preview::new(data, rate, *speed)),
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err("Preview service disconnected".into()),
        };
        self.pending = None;
        data.map(Some)
    }
}
pub struct Preview {
    pair: Option<Pair>,
    blend: f32,
    target: f32,
    samples: Vec<Stereo>,
    position: f64,
    step: f64,
    rate: u32,
}
impl Preview {
    pub fn new(source: (u32, Vec<Stereo>), rate: u32, speed: f64) -> Self {
        Self {
            pair: None,
            blend: 0.,
            target: 0.,
            samples: source.1,
            position: 0.,
            rate,
            step: speed.clamp(0.125, 8.) * source.0 as f64 / rate as f64,
        }
    }
    pub fn output_rate(&mut self, rate: u32) {
        self.step *= self.rate as f64 / rate as f64;
        self.rate = rate;
    }
    pub fn comparison(pair: Pair, rate: u32, b: bool) -> Self {
        let target = if b { 1. } else { 0. };
        Self {
            blend: target,
            target,
            step: pair.rate as f64 / rate as f64,
            rate,
            position: 0.,
            samples: vec![],
            pair: Some(pair),
        }
    }
    pub fn is_pair(&self) -> bool {
        self.pair.is_some()
    }
    pub fn select(&mut self, pair: &Pair, b: bool) -> bool {
        if !self.pair.as_ref().is_some_and(|old| Arc::ptr_eq(old, pair)) {
            return false;
        }
        self.target = if b { 1. } else { 0. };
        true
    }
    pub fn overlay(&mut self, packet: &mut Packet) -> bool {
        if let Some(pair) = &self.pair {
            // One fractional clock drives both buffers, also when the driver
            // resamples. A five millisecond ramp avoids a discontinuity.
            let ramp = 200. / self.rate as f32;
            for (i, dst) in packet.audio.iter_mut().enumerate() {
                let j = self.position as usize;
                if j >= pair.a.len() {
                    return false;
                }
                let k = (j + 1).min(pair.a.len() - 1);
                let f = self.position.fract() as f32;
                self.blend += (self.target - self.blend).clamp(-ramp, ramp);
                for (c, sample) in dst.iter_mut().enumerate() {
                    let get = |v: &[Stereo]| v[j][c] + (v[k][c] - v[j][c]) * f;
                    *sample += 0.5 * ((1. - self.blend) * get(&pair.a) + self.blend * get(&pair.b));
                }
                self.position += self.step;
                packet.count = packet.count.max(i + 1);
            }
            return self.position < pair.a.len() as f64;
        }
        for (i, dst) in packet.audio.iter_mut().enumerate() {
            let index = self.position as usize;
            let Some(a) = self.samples.get(index) else {
                return false;
            };
            let b = self.samples.get(index + 1).unwrap_or(a);
            let frac = self.position.fract() as f32;
            for c in 0..2 {
                dst[c] += 0.5 * (a[c] + (b[c] - a[c]) * frac)
            }
            self.position += self.step;
            packet.count = packet.count.max(i + 1);
        }
        self.position < self.samples.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synchronized_comparison_changes_side_without_restarting_or_allocating() {
        let samples: Vec<_> = (0..4096).map(|i| [i as f32 / 4096.; 2]).collect();
        let pair = Arc::new(alujo_studio::versions::Comparison {
            rate: 48000,
            a: samples.clone(),
            b: samples.iter().map(|x| [-x[0]; 2]).collect(),
            report: Value::Null,
        });
        for rate in [48000, 96000] {
            let mut voice = Preview::comparison(pair.clone(), rate, false);
            let mut at = 0.;
            for block in 0..9 {
                if block == 2 {
                    assert!(voice.select(&pair, true));
                }
                let mut packet = Packet::default();
                assert_eq!(
                    audit(|| {
                        assert!(voice.overlay(&mut packet));
                    }),
                    0
                );
                for s in packet.audio {
                    if !(2..=6).contains(&block) {
                        assert_eq!(s[0], if block < 2 { at / 8192. } else { -at / 8192. });
                    }
                    at += 48000. / rate as f32;
                }
            }
        }
    }
    #[test]
    fn two_non_block_aligned_loops_chase_and_join_at_exact_sample() {
        let p = Arc::new(alujo_studio::song::generate(12, 2, 1, 48000).unwrap());
        let t = Transport {
            repeat: true,
            start: 3271,
            end: 19001,
            ..Default::default()
        };
        let root = Path::new(".");
        let mut player = Player::new(p.clone(), root, 0, &t, false).unwrap();
        let mut taps = meters::Taps::new(&p, String::new());
        let expected = engine::render_quick(&p, root, false, t.bounds(&p))
            .unwrap()
            .master;
        assert_ne!(expected.len() % FRAMES, 0);
        let mut at = 0;
        for _ in 0..(2 * expected.len()).div_ceil(FRAMES) {
            let mut packet = Packet::default();
            player.fill(&mut packet, 48000, false, &mut taps).unwrap();
            assert!(!packet.last);
            assert_eq!(taps.dsp_allocations, 0);
            for &s in &packet.audio {
                assert_eq!(s, expected[at % expected.len()]);
                at += 1
            }
        }
    }
    #[test]
    fn transient_mix_expires_and_leaves_project_unchanged() {
        let p = Arc::new(alujo_studio::song::generate(12, 2, 1, 48000).unwrap());
        let id = p.tracks.keys().next().unwrap();
        let prior = p.tracks[id].gain_db;
        let mut player =
            Player::new(p.clone(), Path::new("."), 0, &Transport::default(), false).unwrap();
        player.gesture(id, "gain_db", -30.);
        player.expire(Instant::now() + Duration::from_secs(1));
        assert_eq!(player.gestures.len(), 1);
        player.expire(Instant::now() + Duration::from_secs(2));
        assert!(player.gestures.is_empty());
        assert_eq!(p.tracks[id].gain_db, prior);
    }
    #[test]
    fn audition_uses_native_presets_before_tracks_are_created() {
        for (kind, preset, key) in [("synth", "keys", 60), ("drums", "studio", 36)] {
            let (_, audio) = audition(
                &Project::default(),
                Path::new("."),
                &json!({"kind":kind,"preset":preset,"key":key}),
            )
            .unwrap();
            assert!(audio.iter().flatten().any(|x| x.abs() > 0.001));
        }
    }
    #[test]
    fn src_is_continuous_in_both_directions() {
        for (source, rate) in [(44100, 48000), (48000, 44100), (96000, 44100)] {
            let p = Arc::new(alujo_studio::song::generate(12, 2, 1, source).unwrap());
            let expected = engine::render(&p, Path::new("."), false).unwrap().master;
            let mut taps = meters::Taps::new(&p, String::new());
            let mut player =
                Player::new(p, Path::new("."), 0, &Transport::default(), false).unwrap();
            let mut frame = 0usize;
            loop {
                let mut packet = Packet::default();
                player.fill(&mut packet, rate, false, &mut taps).unwrap();
                for v in &packet.audio[..packet.count] {
                    let n = frame * source as usize;
                    let i = n / rate as usize;
                    let fraction = (n % rate as usize) as f32 / rate as f32;
                    let a = expected[i];
                    let b = expected[(i + 1).min(expected.len() - 1)];
                    assert_eq!(
                        *v,
                        [
                            a[0] + (b[0] - a[0]) * fraction,
                            a[1] + (b[1] - a[1]) * fraction
                        ]
                    );
                    frame += 1;
                }
                if packet.last {
                    break;
                }
            }
            assert_eq!(
                frame,
                (expected.len() * rate as usize).div_ceil(source as usize)
            );
        }
    }
    #[test]
    fn rewind_resumes_after_a_partial_count_in_packet() {
        let p = Arc::new(alujo_studio::song::generate(12, 2, 1, 48000).unwrap());
        let mut taps = meters::Taps::new(&p, String::new());
        let mut player = Player::new(
            p,
            Path::new("."),
            0,
            &Transport {
                beats: 1,
                ..Default::default()
            },
            true,
        )
        .unwrap();
        player.count = 37;
        let mut packet = Packet::default();
        player.fill(&mut packet, 48000, true, &mut taps).unwrap();
        assert_eq!(player.position(), FRAMES - 37);
        player.remember(true);
        player.fill(&mut packet, 48000, true, &mut taps).unwrap();
        let expected = packet.audio;
        player.rewind(1);
        assert_eq!(player.position(), FRAMES - 37);
        player.fill(&mut packet, 48000, true, &mut taps).unwrap();
        assert_eq!(expected, packet.audio);
    }
    #[test]
    fn count_in_does_not_advance_timeline() {
        let mut song = alujo_studio::song::generate(32, 2, 1, 48000).unwrap();
        song.tempo = vec![Tempo::default()];
        song.meter = vec![Meter::default()];
        let p = Arc::new(song);
        let mut taps = meters::Taps::new(&p, String::new());
        let mut player = Player::new(
            p.clone(),
            Path::new("."),
            0,
            &Transport {
                beats: 1,
                ..Default::default()
            },
            true,
        )
        .unwrap();
        let mut intro = Vec::new();
        while intro.len() < 24000 + 128 {
            let mut packet = Packet::default();
            player.fill(&mut packet, 48000, false, &mut taps).unwrap();
            intro.extend(packet.audio)
        }
        assert!(intro[..24000].iter().any(|x| x[0] != 0.));
        assert_eq!(
            &intro[24000..24000 + 128],
            &engine::render(&p, Path::new("."), false).unwrap().master[..128]
        )
    }
}
