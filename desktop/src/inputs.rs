use super::*;
use alujo_desktop::recording::{
    self, Input, Recorder, monitor,
    sessions::{self, Placement, Session},
};

#[derive(Default)]
pub struct PanelState {
    pub open: bool,
    scan: Option<std::thread::JoinHandle<Vec<Input>>>,
    devices: Vec<Input>,
    selected: Option<usize>,
    armed: BTreeSet<usize>,
    job: Option<Recorder>,
    stopping: bool,
    sessions: Vec<Session>,
    listing: Option<std::thread::JoinHandle<Vec<Session>>>,
    picked: String,
    archive: bool,
    initial: bool,
    ready: bool,
    pos: Placement,
    monitor: u8,
    routes: BTreeMap<usize, String>,
    limit: f64,
    inserts: bool,
    seconds: u32,
    buffered: bool,
    cable: Option<std::thread::JoinHandle<Result<i64, String>>>,
    calibration: Option<std::thread::JoinHandle<Result<i64, String>>>,
    message: String,
}

impl PanelState {
    pub fn new(root: &Path) -> Self {
        let mut s = Self {
            initial: true,
            seconds: 300,
            limit: 3.,
            ..Default::default()
        };
        s.refresh(root);
        s
    }
    fn refresh(&mut self, root: &Path) {
        let root = root.to_path_buf();
        self.listing = Some(std::thread::spawn(move || sessions::list(&root)));
    }
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.cable.is_some()
    }
    pub fn stop(&mut self) {
        if let Some(job) = &self.job {
            self.stopping = true;
            job.stop();
        }
    }
    pub fn poll(&mut self, root: &Path, status: &Value, project: Option<&Project>) {
        if let Some(job) = &self.job {
            job.playing(status["playing"] == true);
            job.follow(status);
        }
        if self.cable.as_ref().is_some_and(|j| j.is_finished()) {
            self.message = match self.cable.take().unwrap().join() {
                Ok(Ok(n)) => format!("Saved round trip of {n} frames for matching takes."),
                Ok(Err(e)) => e,
                Err(_) => "Calibration failed".into(),
            };
        }
        if self.listing.as_ref().is_some_and(|j| j.is_finished()) {
            self.picked.clear();
            self.sessions = self.listing.take().unwrap().join().unwrap_or_default();
            self.ready = true;
        }
        if self.calibration.as_ref().is_some_and(|j| j.is_finished()) {
            match self
                .calibration
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("Calibration failed".into()))
            {
                Ok(n) => {
                    if !self.picked.is_empty() {
                        self.pos.latency = n;
                    }
                    self.message =
                        format!("Measured {n} frames. Saved for this device and period.");
                }
                Err(e) => self.message = e,
            }
        }
        if self.initial
            && self.ready
            && let Some(project) = project
        {
            if self.sessions.iter().any(|s| {
                s.recovery.is_some()
                    && !project.origins.contains_key(&format!("ori_{}", &s.id[5..]))
            }) {
                self.open = true;
                self.message = "A recording needs review. Check inputs and placement below.".into();
            }
            self.initial = false;
        }
        if self.scan.as_ref().is_some_and(|j| j.is_finished()) {
            self.devices = self.scan.take().unwrap().join().unwrap_or_default();
            if self.devices.is_empty() {
                self.message = "No compatible inputs found at the project rate.".into();
            }
        }
        if let Some(result) = self.job.as_mut().and_then(Recorder::poll) {
            self.job = None;
            self.stopping = false;
            match result {
                Ok(saved) => {
                    self.picked.clear();
                    self.message = format!(
                        "Saved {} frames on {} inputs. {}",
                        saved.frames,
                        saved.inputs.len(),
                        saved.issue.unwrap_or("")
                    );
                    self.refresh(root);
                }
                Err(e) => {
                    self.message =
                        format!("Recording failed. Check the project’s recording folder. {e}")
                }
            }
        }
    }
    fn scan(&mut self, rate: u32, asio: bool) {
        self.selected = None;
        self.armed.clear();
        self.routes.clear();
        self.devices.clear();
        self.message.clear();
        self.scan = Some(std::thread::spawn(move || recording::inputs(rate, asio)));
    }
    fn controls(&mut self, ui: &mut Ui, project: &Project, root: &Path, tick: i64, status: &Value) {
        if self.cable.is_some() {
            ui.label("Measuring loopback…");
            return;
        }
        let rate = project.sample_rate;
        if let Some(job) = &self.job {
            let (frames, left) = job.progress();
            ui.colored_label(
                RED,
                if self.stopping {
                    "Finishing…"
                } else if frames == 0 {
                    "Starting input…"
                } else if self.buffered {
                    "Buffering input"
                } else {
                    "Recording"
                },
            );
            ui.label(format!("{:.2} s recorded", frames as f64 / rate as f64));
            if !self.buffered && !self.stopping && frames > 0 {
                let marks = job.marked();
                if let Some([at, head, length]) = marks
                    && length > 0
                {
                    ui.label(format!(
                        "Punch at tick {at} · frames {head}–{}",
                        head + length
                    ));
                } else {
                    let pressed = ui.input(|input| {
                        input.events.iter().any(|ev| {
                            matches!(
                                ev,
                                Event::Key {
                                    key: Key::F2,
                                    pressed: true,
                                    repeat: false,
                                    modifiers: Modifiers::NONE,
                                    ..
                                }
                            )
                        })
                    });
                    if ui
                        .button(if marks.is_some() {
                            "Punch out · F2"
                        } else {
                            "Punch in · F2"
                        })
                        .clicked()
                        || pressed
                    {
                        job.punch(tick);
                    }
                    ui.small("Marks use the current playhead and writer position. Review timing after recording.");
                }
            }
            if left > 0 {
                ui.label(format!("{} min of disk space left", left / 60));
            }
            if ui
                .add_enabled(
                    !self.stopping,
                    Button::new(if self.buffered {
                        "Capture and stop"
                    } else {
                        "Stop and save"
                    }),
                )
                .clicked()
            {
                self.stop();
            }
            if self.buffered
                && ui.button("Discard buffer").clicked()
                && let Some(job) = &self.job
            {
                self.stopping = true;
                job.discard();
            }
            return;
        }
        ui.label("Capture dry inputs. Review the take before placing it in the project.");
        if self.scan.is_some() {
            ui.label("Scanning inputs…");
            return;
        }
        ui.horizontal(|ui| {
            if ui.button("Scan inputs").clicked() {
                self.scan(rate, false);
            }
            #[cfg(all(windows, feature = "asio"))]
            if self.scan.is_none() && ui.button("Scan including ASIO").clicked() {
                self.scan(rate, true);
            }
        });
        for (i, device) in self.devices.iter().enumerate() {
            if ui
                .selectable_label(self.selected == Some(i), &device.label)
                .clicked()
            {
                self.selected = Some(i);
                self.armed.clear();
                self.routes.clear();
            }
        }
        if let Some(device) = self.selected.and_then(|i| self.devices.get(i)) {
            if device.rate() != rate {
                ui.label("Project rate changed. Scan again.");
                return;
            }
            ui.separator();
            ui.label("Arm inputs");
            ui.horizontal_wrapped(|ui| {
                for i in 0..device.channels() {
                    let mut armed = self.armed.contains(&i);
                    if ui
                        .checkbox(&mut armed, format!("Input {}", i + 1))
                        .changed()
                    {
                        if armed {
                            self.armed.insert(i);
                        } else {
                            self.armed.remove(&i);
                        }
                    }
                }
            });
            for &ch in self.armed.iter().take(32) {
                let dest = self.routes.entry(ch).or_default();
                if !project.tracks.contains_key(dest) {
                    dest.clear();
                }
                ComboBox::from_label(format!("Route input {}", ch + 1))
                    .selected_text(project.tracks.get(dest).map_or("New track", |t| &t.name))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(dest, String::new(), "New track");
                        for (id, t) in project.tracks.iter().filter(|(_, t)| t.kind == "audio") {
                            ui.selectable_value(dest, id.clone(), &t.name);
                        }
                    });
            }
            let routes: Vec<_> = self
                .armed
                .iter()
                .take(32)
                .map(|ch| self.routes[ch].clone())
                .collect();
            let used: BTreeSet<_> = routes.iter().filter(|s| !s.is_empty()).collect();
            let distinct = used.len() == routes.iter().filter(|s| !s.is_empty()).count();
            if !distinct {
                ui.colored_label(RED, "Choose distinct destination tracks.");
            }
            ui.horizontal(|ui| {
                ui.label("Monitor");
                for (i, label) in ["Off", "Auto", "Always"].iter().enumerate() {
                    ui.selectable_value(&mut self.monitor, i as u8, *label);
                }
            });
            if self.monitor != 0 {
                ui.checkbox(&mut self.inserts, "Monitor through destination inserts");
                if self.inserts {
                    ui.add(
                        Slider::new(&mut self.limit, 0.0..=10.).text("Maximum insert latency (ms)"),
                    );
                }
            }
            let mut plan = monitor::Plan::from_tracks(project, &routes, self.limit);
            if self.monitor != 0 && self.inserts {
                ui.small(format!("Default output · {} frames of insert delay · 64 frame total budget. Use headphones.", plan.delay));
                for label in &plan.bypassed {
                    ui.small(format!("Bypassed · {label}"));
                }
            } else if self.monitor != 0 {
                ui.small(
                    "Default output • all effects bypassed. Use headphones to avoid feedback.",
                );
            }
            if !self.inserts {
                plan.dry();
            }
            if !self.armed.is_empty()
                && let Ok(space) = fs2::available_space(root)
            {
                let minutes = space / (4 * rate as u64 * self.armed.len() as u64 * 60);
                ui.small(format!(
                    "{minutes} min of dry recording space · stops below 2 min"
                ));
            }
            if let Some(&ch) = self.armed.first() {
                ui.collapsing("Measure cable loopback", |ui| {
                    ui.label(format!(
                        "Connect default output 1 to input {}. Disconnect speakers, lower gain and turn off direct monitoring. A short sweep will play.",
                        ch + 1
                    ));
                    let ready = status["playing"] == false && status["preview"] == false && status["driver_open"] == true && status["rate"] == rate && status["buffer"].as_u64().unwrap_or(0) > 0;
                    if !ready {
                        ui.small("Play then stop on the default output at the project rate.");
                    }
                    if ui.add_enabled(ready && self.calibration.is_none(), Button::new("Play test sweep and measure")).clicked() {
                        let input = device.clone();
                        let output = status["device"].as_str().unwrap_or_default().to_owned();
                        let buffer = status["buffer"].as_u64().unwrap();
                        let events=status["shared_event_output"]==true;
                        self.message.clear();
                        self.cable = Some(std::thread::spawn(move || {
                            let label = input.label.clone();
                            let (period, delay) = monitor::calibrate(input, ch, &output, buffer,events)?;
                            let file = profile_path(&label, rate, period, &output, buffer,events);
                            alujo_studio::store::atomic(&file, delay.to_string().as_bytes()).map_err(|e| e.to_string())?;
                            Ok(delay)
                        }));
                    }
                });
                if self.cable.is_some() {
                    return;
                }
            }
            ui.checkbox(&mut self.buffered, "Retrospective capture");
            if self.buffered {
                ui.add(Slider::new(&mut self.seconds, 1..=300).text("Seconds in memory"));
                ui.label(format!(
                    "{:.1} MiB",
                    self.seconds as f64 * rate as f64 * self.armed.len() as f64 / 262144.
                ));
            }
            if ui
                .add_enabled(
                    distinct && (1..=32).contains(&self.armed.len()),
                    Button::new(if self.buffered {
                        "Start buffering"
                    } else {
                        "Start recording"
                    }),
                )
                .clicked()
            {
                self.message.clear();
                match Recorder::configured(
                    root.into(),
                    device.clone(),
                    self.armed.iter().copied().collect(),
                    if self.buffered { self.seconds } else { 0 },
                    self.monitor,
                    plan,
                ) {
                    Ok(job) => {
                        self.job = Some(job);
                        self.archive = false;
                    }
                    Err(e) => self.message = e,
                }
            }
        }
    }
}

impl App {
    pub fn recording_dialog(&mut self, ctx: &Context) {
        let tick = self.tick();
        let state = &mut self.recorder;
        if !state.open {
            return;
        }
        let rate = self.client.project.sample_rate;
        let mut open = true;
        let mut window = Window::new(format!("Record audio · {rate} Hz"))
            .default_width(410.)
            .collapsible(false)
            .vscroll(true);
        if !state.busy() {
            window = window.open(&mut open);
        }
        window.show(ctx, |ui| {
            state.controls(ui, &self.client.project, &self.root, tick, &self.client.status);
            if !state.message.is_empty() {
                ui.colored_label(RED, &state.message);
            }
            if state.busy() {
                return;
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.strong("Takes and recovery");
                if ui.button("Refresh").clicked() {
                    state.refresh(&self.root);
                }
            });
            let project = &self.client.project;
            let free = state.calibration.is_none();
            for s in &state.sessions {
                let committed = project.origins.contains_key(&format!("ori_{}", &s.id[5..]));
                let badge = if committed {
                    "In project"
                } else if s.recovery.is_some() {
                    "Recover"
                } else {
                    "Saved"
                };
                let label = format!("{badge}   {}   {} inputs   {:.2} s", s.id, s.inputs.len(), s.frames as f64 / s.rate as f64);
                if ui.add_enabled(free, Button::new(label).selected(s.id == state.picked)).clicked() {
                    state.picked = s.id.clone();
                    state.archive = false;
                    state.pos = Placement {
                        at: tick.max(0),
                        tracks: (0..s.inputs.len())
                            .map(|i| s.routes.get(i).filter(|id| project.tracks.get(*id).is_some_and(|t| t.kind == "audio")).cloned().unwrap_or_default())
                            .collect(),
                        ..Default::default()
                    };
                    if let Some([tick, head, length]) = s.punch {
                        state.pos.at = tick as i64;
                        state.pos.preroll = head;
                        state.pos.length = length;
                    }
                    if !s.timing_valid {
                        state.message = "Choose start tick and latency manually.".into();
                        continue;
                    }
                    let path = profile(s, &self.client.status);
                    let measured = std::fs::read_to_string(path).ok().and_then(|v| v.parse::<i64>().ok()).filter(|v| (0..=i64::from(s.rate)).contains(v));
                    let estimate = s.latency as i64
                        + s.alignment
                            .as_ref()
                            .map_or_else(|| (self.client.status["latency_ms"].as_f64().unwrap_or(0.) * rate as f64 / 1000.).round() as i64, |a| a.output_latency);
                    if s.punch.is_none()
                        && let Some(a) = &s.alignment
                        && let Ok(map) = project.tempo_map()
                    {
                        state.pos.follow(a, &map, s.frames, false);
                    }
                    state.pos.latency = measured.unwrap_or(estimate);
                    state.message = if measured.is_some() {
                        "Saved loopback calibration"
                    } else {
                        "Estimated latency. Inspect alignment."
                    }
                    .into();
                }
            }
            let Some(s) = state.sessions.iter().find(|s| s.id == state.picked) else {
                return;
            };
            ui.label(format!("{}   {} Hz   {} frames", s.device, s.rate, s.frames));
            if !s.warning.is_empty() {
                ui.colored_label(RED, &s.warning);
            }
            if ui
                .add_enabled(
                    free && self.client.pending == 0,
                    Button::new(if state.archive { "Confirm archive (keep files)" } else { "Archive take…" }),
                )
                .clicked()
            {
                if state.archive {
                    match sessions::archive(&self.root, &s.id) {
                        Ok(()) => {
                            state.picked.clear();
                            state.refresh(&self.root);
                            return;
                        }
                        Err(e) => state.message = e.to_string(),
                    }
                } else {
                    state.archive = true;
                }
            }
            if s.frames == 0 {
                return;
            }
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::hover());
            ui.painter().rect_filled(rect, 2., WELL);
            for (i, &peak) in s.peaks.iter().enumerate() {
                let center = pos2(rect.left() + rect.width() * (i as f32 + 0.5) / 96., rect.center().y);
                let d = vec2(0., peak.clamp(0.025, 1.) * 20.);
                ui.painter().line_segment([center - d, center + d], Stroke::new(2., MINT));
            }
            let pos = &mut state.pos;
            for (&ch, dst) in s.inputs.iter().zip(&mut pos.tracks) {
                ComboBox::from_label(format!("Input {ch}"))
                    .selected_text(project.tracks.get(dst).map_or("New track", |t| &t.name))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(dst, String::new(), "New track");
                        for (id, t) in project.tracks.iter().filter(|(_, t)| t.kind == "audio") {
                            ui.selectable_value(dst, id.clone(), &t.name);
                        }
                    });
            }
            if let Some(a) = &s.alignment
                && let Ok(map) = project.tempo_map()
            {
                ui.small(format!("Estimated callback position {} frames · {}", a.frame, a.device));
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Follow recorded transport").clicked() {
                        pos.follow(a, &map, s.frames, false);
                    }
                    if a.cycle.is_some() && ui.button("Align loop passes").clicked() && !pos.follow(a, &map, s.frames, true) {
                        state.message = "No complete loop after latency compensation.".into();
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.add(DragValue::new(&mut pos.at).range(0..=2_000_000_000).prefix("Start tick "));
                if ui.button("At playhead").clicked() {
                    pos.at = tick.max(0);
                    pos.offset = 0;
                }
                if ui.button("Song start").clicked() {
                    pos.at = 0;
                    pos.offset = 0;
                    pos.latency = 0;
                }
            });
            ui.horizontal(|ui| {
                ui.add(DragValue::new(&mut pos.preroll).range(0..=s.frames - 1).prefix("Skip frames "));
                ui.add(DragValue::new(&mut pos.length).range(0..=s.frames).prefix("Punch length "));
            });
            ui.checkbox(&mut pos.loops, "Split repeating punch range into grouped takes");
            ui.small("Zero length uses the rest of the recording. First pass plays until you comp another.");
            ui.horizontal(|ui| {
                ui.add(DragValue::new(&mut pos.latency).range(0..=rate * 10).prefix("Latency frames "));
                ui.add(DragValue::new(&mut pos.offset).range(-(rate as i64)..=rate as i64).prefix("Offset "));
            });
            ui.collapsing("Loopback calibration", |ui| {
                ui.label("Export the sweep and load a return WAV aligned to sweep start, with a delay under one second.");
                if ui.button("Save reference WAV").clicked()
                    && let Some(path) = rfd::FileDialog::new().set_file_name("reference.wav").save_file()
                {
                    state.message = match alujo_studio::audio::write(&path, s.rate, &monitor::sweep(s.rate), 32, 0) {
                        Ok(()) => "Reference saved".into(),
                        Err(e) => e.to_string(),
                    };
                }
                if ui.add_enabled(free, Button::new("Measure return WAV")).clicked()
                    && let Some(path) = rfd::FileDialog::new().add_filter("Wave", &["wav"]).pick_file()
                {
                    let rate = s.rate;
                    let profile = profile(s, &self.client.status);
                    state.calibration = Some(std::thread::spawn(move || {
                        let mut reader = alujo_studio::audio::ClipReader::open(&path).map_err(|e| e.to_string())?;
                        if reader.rate() != rate {
                            return Err("Rate mismatch".into());
                        }
                        let mut block = vec![[0.; 2]; rate as usize + 2048];
                        let n = reader.read(0, &mut block).map_err(|e| e.to_string())?;
                        let delay = monitor::latency(rate, &block[..n])?;
                        alujo_studio::store::atomic(&profile, delay.to_string().as_bytes()).map_err(|e| e.to_string())?;
                        Ok(delay)
                    }));
                }
            });
            let committed = project.origins.contains_key(&format!("ori_{}", &s.id[5..]));
            if let Some(review) = &s.recovery {
                let mut confirmed = pos.recovery.as_ref() == Some(review);
                if ui.checkbox(&mut confirmed, "I reviewed the warnings, available inputs and placement").changed() {
                    pos.recovery = confirmed.then(|| review.clone());
                }
            } else {
                ui.small("Input checksums will be verified during placement.");
            }
            if ui
                .add_enabled(
                    pos.recovery == s.recovery && !committed && free && s.rate == rate && self.client.pending == 0 && self.client.connected,
                    Button::new("Place available inputs in one edit"),
                )
                .clicked()
            {
                self.client.commit_take(&s.id, pos);
            }
        });
        state.open = open || state.busy();
    }
}
fn profile(s: &Session, status: &Value) -> PathBuf {
    if let Some(a) = &s.alignment {
        profile_path(
            &s.device,
            s.rate,
            s.period,
            &a.device,
            a.buffer,
            a.shared_event_output,
        )
    } else {
        profile_path(
            &s.device,
            s.rate,
            s.period,
            status["device"].as_str().unwrap_or_default(),
            status["buffer"].as_u64().unwrap_or_default(),
            status["shared_event_output"] == true,
        )
    }
}
fn profile_path(
    input: &str,
    rate: u32,
    period: u64,
    output: &str,
    buffer: u64,
    events: bool,
) -> PathBuf {
    let mut key = json!([input, rate, period, output, buffer]).to_string();
    if events {
        key.push_str("/wasapi-shared-events");
    }
    home().join(format!("latency-{}.txt", blake3::hash(key.as_bytes())))
}
