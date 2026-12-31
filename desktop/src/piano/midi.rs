//! One MPE member channel per note. The MIDI callback only queues messages.
//! The take is an uncommitted preview until the user presses Finish.
use super::*;
use alujo_time::{Frame, TempoMap, Tick};
use crossbeam_queue::ArrayQueue;
use midir::{MidiInput, MidiInputConnection};
use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

#[derive(Default)]
struct Take {
    active: Map<Note>,
    done: Vec<Note>,
    channels: [Map<f64>; 16],
}
impl Take {
    fn event(&mut self, t: i64, msg: [u8; 3], bend: f64) {
        let [status, a, b] = msg;
        let ch = usize::from(status & 15);
        let chan = &mut self.channels[ch];
        let id = format!("{ch}/{a}");
        let norm = |x: u8| f64::from(x) / 127.;
        let (lane, value, key) = match status >> 4 {
            9 if b > 0 => {
                let mut note = Note {
                    key: a,
                    at: t,
                    velocity: norm(b),
                    length: 1,
                    ..Note::default()
                };
                for (name, v) in chan.iter() {
                    note.expr
                        .insert(name.clone(), vec![Point { at: 0, value: *v }]);
                }
                if let Some(mut old) = self.active.insert(id, note) {
                    old.length = (t - old.at).max(1);
                    self.done.push(old)
                }
                return;
            }
            8 | 9 => {
                if let Some(mut n) = self.active.remove(&id) {
                    n.length = (t - n.at).max(1);
                    n.release_velocity = norm(b);
                    self.done.push(n);
                }
                return;
            }
            10 => ("pressure", norm(b), Some(a)),
            11 if a == 74 => ("timbre", norm(b), None),
            13 => ("pressure", norm(a), None),
            14 => (
                "pitch",
                bend * ((i32::from(a) + i32::from(b) * 128 - 8192) as f64) / 8192.,
                None,
            ),
            _ => return,
        };
        if key.is_none() {
            chan.insert(lane.to_string(), value);
        }
        let prefix = format!("{ch}/");
        for (id, n) in &mut self.active {
            if id.starts_with(&prefix) && key.is_none_or(|k| k == n.key) {
                let points = n.expr.entry(lane.to_string()).or_default();
                if points.is_empty() && t > n.at {
                    points.push(Point {
                        at: 0,
                        value: if lane == "timbre" { 0.5 } else { 0. },
                    });
                }
                set_point(points, (t - n.at).max(0), value);
            }
        }
    }
    #[cfg(test)]
    fn finish(mut self, t: i64) -> Vec<Note> {
        self.release(t);
        self.done
    }
    fn release(&mut self, t: i64) {
        self.done
            .extend(std::mem::take(&mut self.active).into_values().map(|mut n| {
                n.length = (t - n.at).max(1);
                n
            }));
    }
}

#[derive(Clone, Copy)]
struct Anchor {
    when: Instant,
    tick: i64,
    playing: bool,
}
impl Anchor {
    // Playback reports and MIDI arrivals share one monotonic clock.
    // Never subtract a platform MIDI driver timestamp from a UI timestamp.
    fn position(self, map: &TempoMap, rate: u32, when: Instant) -> i64 {
        if !self.playing {
            return self.tick;
        }
        let seconds = when.saturating_duration_since(self.when).as_secs_f64();
        let frame = map.frame_at(Tick(self.tick)).0 + (seconds * rate as f64).round() as i64;
        map.tick_at(Frame(frame)).0
    }
}
#[derive(Default)]
struct Recording {
    anchor: Option<Anchor>,
    last: Option<(i64, i64)>,
    take: Take,
    free: bool,
}
impl Recording {
    fn observe(
        &mut self,
        map: &TempoMap,
        rate: u32,
        c: &Clip,
        when: Instant,
        bytes: Option<[u8; 3]>,
        bend: f64,
    ) {
        let on = bytes.is_some_and(|b| b[0] >> 4 == 9 && b[2] > 0);
        if self.free && self.anchor.is_none() && on {
            self.anchor = Some(Anchor {
                when,
                tick: c.at,
                playing: true,
            });
        }
        let Some(clock) = self.anchor.filter(|a| a.playing && when >= a.when) else {
            return;
        };
        let mut tick = clock.position(map, rate, when);
        // A fresh transport snapshot can trail our interpolation by one
        // report interval. Do not release held notes on ordinary clock jitter.
        if let Some((last, _)) = self.last
            && tick < last
            && map.frame_at(Tick(last)).0 - map.frame_at(Tick(tick)).0 < i64::from(rate) / 20
        {
            tick = last;
        }
        let (_, end) = bounds(c);
        let at = position(c, tick);
        let inside = (c.at..c.at + c.length).contains(&tick);
        if let Some((last_tick, last_pos)) = self.last
            && (tick < last_tick
                || at < last_pos
                || !inside
                || c.loop_ticks.is_some_and(|len| tick - last_tick >= len))
        {
            // Close held notes at a loop boundary. Do not extend an
            // earlier note backwards through a locate or transport stop.
            self.take
                .release(if tick < last_tick { last_pos } else { end });
        }
        self.last = inside.then_some((tick, at));
        if inside && let Some(bytes) = bytes {
            self.take.event(at, bytes, bend);
        }
    }
    fn reanchor(&mut self, clock: Option<Anchor>) {
        if self.free {
            return;
        }
        if let Some(clock) = clock {
            if !clock.playing
                && let Some((_, at)) = self.last.take()
            {
                self.take.release(at);
            }
            self.anchor = Some(clock);
        }
    }
    fn finish(mut self) -> Vec<Note> {
        self.take.release(self.last.map_or(0, |(_, at)| at));
        self.take.done
    }
}

struct Capture {
    socket: Option<MidiInputConnection<()>>,
    queue: Arc<ArrayQueue<(Instant, [u8; 3])>>,
    lost: Arc<AtomicBool>,
    recording: Recording,
    history: VecDeque<(Instant, [u8; 3])>,
    bend: f64,
}
#[derive(Default)]
pub(super) struct Midi {
    mode: usize,
    seconds: u32,
    guesses: Vec<(u32, usize)>,
    capture: Option<Capture>,
    ports: Vec<String>,
    error: String,
    two: bool,
    clock: Option<Anchor>,
    free: bool,
}
impl Midi {
    pub(super) fn sync(&mut self, tick: i64, playing: bool) {
        if self
            .clock
            .is_none_or(|a| a.tick != tick || a.playing != playing)
        {
            self.clock = Some(Anchor {
                tick,
                playing,
                when: Instant::now(),
            });
        }
    }
    // Re-check after closing the port. A last callback can overflow the
    // queue between drawing the button and draining the final messages.
    fn hold_incomplete_replace(&mut self, capture: &mut Capture) -> bool {
        if self.mode != 1 || !capture.lost.load(Ordering::Acquire) {
            return false;
        }
        capture
            .recording
            .take
            .release(capture.recording.last.map_or(0, |(_, at)| at));
        self.mode = 0;
        true
    }
    pub fn active(&self) -> bool {
        self.capture.is_some()
    }
    pub fn cancel(&mut self) {
        self.capture = None;
    }
    fn open(&mut self, index: usize) -> Result<(), String> {
        let input = MidiInput::new("Alujo").map_err(|e| e.to_string())?;
        let port = input
            .ports()
            .get(index)
            .cloned()
            .ok_or("Port disconnected")?;
        if input.port_name(&port).ok().as_ref() != self.ports.get(index) {
            return Err("Rescan MIDI inputs".into());
        }
        let queue = Arc::new(ArrayQueue::new(16384));
        let lost = Arc::new(AtomicBool::new(false));
        let writer = queue.clone();
        let warn = lost.clone();
        let socket = input
            .connect(
                &port,
                "Alujo MPE",
                move |_, bytes, _| {
                    if bytes.len() >= 2
                        && bytes[0] < 240
                        && writer
                            .push((
                                Instant::now(),
                                [bytes[0], bytes[1], bytes.get(2).copied().unwrap_or(0)],
                            ))
                            .is_err()
                    {
                        warn.store(true, Ordering::Release);
                    }
                },
                (),
            )
            .map_err(|e| e.to_string())?;
        self.capture = Some(Capture {
            socket: Some(socket),
            queue,
            lost,
            history: VecDeque::new(),
            recording: Recording {
                free: self.free,
                anchor: if self.free { None } else { self.clock },
                ..Default::default()
            },
            bend: if self.two { 2. } else { 48. },
        });
        Ok(())
    }
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        c: &Clip,
        audition: &mut Option<(u8, f64)>,
    ) -> Vec<Value> {
        if !self.active() {
            ui.menu_button("MPE", |ui| {
                for (i, label) in [
                    "Overdub",
                    "Replace clip range",
                    "Step input",
                    "Retrospective capture",
                ]
                .iter()
                .enumerate()
                {
                    ui.selectable_value(&mut self.mode, i, *label);
                }
                if self.mode == 3 {
                    if self.seconds == 0 {
                        self.seconds = 1800;
                    }
                    ui.add(egui::Slider::new(&mut self.seconds, 1..=1800).text("MIDI history (s)"));
                }
                if self.mode < 2 {
                    ui.checkbox(&mut self.free, "Free take from first key press");
                }
                if !self.free {
                    ui.label("Arm, then play. Records only inside the selected clip.");
                }
                ui.checkbox(&mut self.two, "±2 semitones instead of ±48");
                if ui.button("Scan MIDI inputs").clicked() {
                    self.error.clear();
                    match MidiInput::new("Alujo") {
                        Ok(input) => {
                            self.ports = input
                                .ports()
                                .iter()
                                .filter_map(|port| input.port_name(port).ok())
                                .collect();
                            if self.ports.is_empty() {
                                self.error = "No MIDI inputs found".into()
                            }
                        }
                        Err(e) => self.error = e.to_string(),
                    }
                }
                for i in 0..self.ports.len() {
                    if ui
                        .button(format!("Record from {}", self.ports[i]))
                        .clicked()
                    {
                        match self.open(i) {
                            Ok(()) => ui.close(),
                            Err(e) => self.error = e,
                        }
                    }
                }
                if !self.error.is_empty() {
                    ui.colored_label(egui::Color32::LIGHT_RED, &self.error);
                }
            });
            return vec![];
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(10));
        let capture = self.capture.as_mut().unwrap();
        let Ok(map) = p.tempo_map() else {
            return vec![];
        };
        if self.mode < 2 && !capture.recording.free && !self.clock.is_some_and(|a| a.playing) {
            ui.label("Armed · waiting for playback");
        }
        if capture.lost.load(Ordering::Acquire) {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                if capture.socket.is_none() {
                    "Input overflow. Replacement cancelled. Overdub the partial take or discard it."
                } else {
                    "MIDI queue overflow"
                },
            );
        }
        if self.mode == 3 {
            if ui.button("Estimate tempo").clicked() {
                let events = note_times(&capture.history, p.sample_rate);
                self.guesses = alujo_studio::audio::warp::tempo_guesses(&events, p.sample_rate);
            }
            for (bpm, start) in &self.guesses {
                ui.label(format!(
                    "{bpm} BPM • beat at {:.3}s",
                    *start as f64 / p.sample_rate as f64
                ));
            }
        }
        let finish = ui
            .button(format!(
                "{} • {}",
                if capture.socket.is_none() {
                    "Overdub partial take"
                } else if self.mode == 3 {
                    "Capture"
                } else {
                    "Finish"
                },
                if self.mode >= 2 {
                    capture.history.len()
                } else {
                    capture.recording.take.done.len()
                }
            ))
            .clicked();
        let mut capture = self.capture.take().unwrap();
        let finished_at = Instant::now();
        if finish && let Some(socket) = capture.socket.take() {
            socket.close();
        }
        while let Some((stamp, bytes)) = capture.queue.pop() {
            if bytes[0] >> 4 == 9 && bytes[2] > 0 {
                *audition = Some((bytes[1], f64::from(bytes[2]) / 127.));
            }
            if self.mode >= 2 {
                capture.history.push_back((stamp, bytes));
                if capture.history.len() > 1_000_000 {
                    capture.history.pop_front();
                    capture.lost.store(true, Ordering::Release);
                }
                continue;
            }
            if let Some(clock) = self.clock
                && stamp >= clock.when
            {
                capture.recording.reanchor(Some(clock));
            }
            capture
                .recording
                .observe(&map, p.sample_rate, c, stamp, Some(bytes), capture.bend);
        }
        if self.mode == 3 {
            while capture.history.front().is_some_and(|(t, _)| {
                finished_at.saturating_duration_since(*t).as_secs() >= self.seconds as u64
            }) {
                capture.history.pop_front();
            }
        }
        capture.recording.reanchor(self.clock);
        capture
            .recording
            .observe(&map, p.sample_rate, c, finished_at, None, capture.bend);
        if finish {
            if self.mode >= 2 {
                return history_ops(
                    c,
                    &map,
                    p.sample_rate,
                    &capture.history,
                    self.mode == 2,
                    capture.bend,
                );
            }
            if self.hold_incomplete_replace(&mut capture) {
                self.capture = Some(capture);
                return vec![];
            }
            let notes = capture.recording.finish();
            if !notes.is_empty() {
                if self.mode == 1 {
                    let (a, b) = bounds(c);
                    let mut relative = notes;
                    for n in &mut relative {
                        n.at -= a;
                    }
                    return vec![
                        json!({"op":"notes.write","id":c.content,"at":a,"length":b-a,"notes":relative}),
                    ];
                }
                return vec![add(&c.content, &notes)];
            }
        } else if !ui.button("Discard").clicked() {
            self.capture = Some(capture);
        }
        vec![]
    }
}
#[test]
fn overflow_blocks_range_replacement_and_retains_partial_midi() {
    let mut midi = Midi {
        mode: 1,
        ..Default::default()
    };
    let mut capture = Capture {
        socket: None,
        queue: Arc::new(ArrayQueue::new(1)),
        lost: Arc::default(),
        recording: Recording::default(),
        history: VecDeque::new(),
        bend: 48.,
    };
    capture.recording.take.event(10, [0x91, 65, 100], 48.);
    capture.recording.last = Some((120, 120));
    assert!(!midi.hold_incomplete_replace(&mut capture));
    capture.lost.store(true, Ordering::Release);
    assert!(midi.hold_incomplete_replace(&mut capture));
    assert_eq!(midi.mode, 0);
    assert!(!midi.hold_incomplete_replace(&mut capture));
    assert_eq!(capture.recording.finish()[0].length, 110);
}
#[test]
fn independent_member_channels() {
    let mut take = Take::default();
    for (t, msg) in [
        (0, [0x91, 60, 88]),
        (0, [0x92, 60, 99]),
        (10, [0xe1, 0, 96]),
        (20, [0xb1, 74, 127]),
        (30, [0xd2, 127, 0]),
        (90, [0x81, 60, 12]),
        (120, [0x82, 60, 21]),
    ] {
        take.event(t, msg, 48.);
    }
    let notes = take.finish(150);
    assert_eq!(notes[0].expr["pitch"][1].value, 24.);
    assert_eq!(notes[0].expr["timbre"][1].at, 20);
    assert!(!notes[0].expr.contains_key("pressure"));
    assert_eq!(notes[1].expr["pressure"][1].value, 1.);
    assert_eq!(notes[1].length, 120);
    assert_eq!(notes[1].release_velocity, 21. / 127.);
}

#[test]
fn two_member_recording_round_trips_through_live_playback() {
    use alujo_studio::{engine, model::Track, ops};
    let mut take = Take::default();
    for (tick, bytes) in [
        (0, [0x91, 60, 95]),
        (0, [0x92, 64, 100]),
        (PPQ / 16, [0xe1, 0, 80]),
        (PPQ / 8, [0xd2, 120, 0]),
        (PPQ / 4, [0xb2, 74, 80]),
        (PPQ / 2, [0x81, 60, 40]),
        (PPQ / 2, [0x82, 64, 35]),
    ] {
        take.event(tick, bytes, 48.);
    }
    let mut p = Project::default();
    p.tracks.insert("trk_test".into(), Track::default());
    p.contents.insert("cnt_take".into(), Content::default());
    p.clips.insert(
        "clp_take".into(),
        Clip {
            track: "trk_test".into(),
            content: "cnt_take".into(),
            length: PPQ,
            ..Clip::default()
        },
    );
    let q = ops::edit(&p, &mut [add("cnt_take", &take.finish(PPQ))], 1).unwrap();
    let (id, n) = q.contents["cnt_take"]
        .notes
        .iter()
        .find(|(_, n)| n.key == 60)
        .unwrap();
    assert!(!n.expr.contains_key("pressure"));
    let mut edited = n.clone();
    Lane::Pitch.set(&mut edited, PPQ / 8, 0.43);
    let r = ops::edit(&q, &mut [update("cnt_take", id, &edited)], 2).unwrap();
    let root = std::path::Path::new(".");
    let before = engine::render(&q, root, false).unwrap().master;
    let after = engine::render(&r, root, false).unwrap().master;
    assert!(before != after);
    let mut live = engine::Live::prepare(&r, root).unwrap();
    let mut output = vec![[0.; 2]; after.len()];
    for block in output.chunks_mut(128) {
        live.pull(block);
    }
    assert!(output == after);
}

#[test]
fn transport_take_keeps_playhead_offset_and_held_note_end() {
    use std::time::Duration;
    let p = Project::default();
    let map = p.tempo_map().unwrap();
    let c = Clip {
        at: 4 * PPQ,
        offset: PPQ,
        length: 6 * PPQ,
        ..Default::default()
    };
    let now = Instant::now();
    let stamp = |ms| now + Duration::from_millis(ms);
    let mut take = Recording::default();
    let press = Some([0x91, 65, 90]);
    take.reanchor(Some(Anchor {
        when: now,
        tick: 5 * PPQ,
        playing: false,
    }));
    take.observe(&map, p.sample_rate, &c, stamp(20), press, 48.);
    assert!(take.take.active.is_empty());
    take.reanchor(Some(Anchor {
        when: stamp(100),
        tick: 5 * PPQ,
        playing: true,
    }));
    take.observe(&map, p.sample_rate, &c, stamp(350), press, 48.);
    // A 10 ms stale clock report should not be mistaken for loop-back.
    take.reanchor(Some(Anchor {
        when: stamp(360),
        tick: 5 * PPQ + PPQ / 2 - PPQ / 50,
        playing: true,
    }));
    take.observe(&map, p.sample_rate, &c, stamp(360), None, 48.);
    assert_eq!(take.take.active.len(), 1);
    take.reanchor(Some(Anchor {
        when: stamp(600),
        tick: 6 * PPQ,
        playing: true,
    }));
    take.observe(&map, p.sample_rate, &c, stamp(850), None, 48.);
    let notes = take.finish();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].at, 2 * PPQ + PPQ / 2);
    assert_eq!(notes[0].length, PPQ);
}

#[test]
fn transport_closes_held_notes_at_pattern_wrap() {
    let p = Project::default();
    let map = p.tempo_map().unwrap();
    let c = Clip {
        at: 4 * PPQ,
        loop_ticks: Some(2 * PPQ),
        length: 8 * PPQ,
        ..Default::default()
    };
    let now = Instant::now();
    let mut r = Recording::default();
    r.reanchor(Some(Anchor {
        tick: 6 * PPQ - PPQ / 2,
        when: now,
        playing: true,
    }));
    r.observe(&map, p.sample_rate, &c, now, Some([0x91, 67, 100]), 48.);
    r.observe(
        &map,
        p.sample_rate,
        &c,
        now + std::time::Duration::from_millis(300),
        Some([0x81, 67, 0]),
        48.,
    );
    let notes = r.finish();
    assert_eq!(notes[0].at, PPQ + PPQ / 2);
    assert_eq!(notes[0].length, PPQ / 2);
}

fn note_times(messages: &VecDeque<(Instant, [u8; 3])>, rate: u32) -> Vec<usize> {
    let Some((first, _)) = messages.front() else {
        return vec![];
    };
    messages
        .iter()
        .filter(|(_, b)| b[0] >> 4 == 9 && b[2] > 0)
        .map(|(t, _)| (t.duration_since(*first).as_secs_f64() * rate as f64).round() as usize)
        .collect()
}
fn history_ops(
    c: &Clip,
    map: &TempoMap,
    rate: u32,
    messages: &VecDeque<(Instant, [u8; 3])>,
    step: bool,
    bend: f64,
) -> Vec<Value> {
    let Some((first, _)) = messages.iter().find(|(_, b)| b[0] >> 4 == 9 && b[2] > 0) else {
        return vec![];
    };
    let mut take = Take::default();
    let (begin, end) = bounds(c);
    let mut cursor = begin;
    let origin = map.frame_at(Tick(c.at)).0;
    for &(stamp, b) in messages {
        if step {
            if b[0] >> 4 == 9 && b[2] > 0 && cursor < end {
                take.done.push(Note {
                    key: b[1],
                    velocity: f64::from(b[2]) / 127.,
                    at: cursor,
                    length: (PPQ / 4).min(end - cursor),
                    ..Default::default()
                });
                cursor += PPQ / 4;
            }
        } else {
            let samples = (stamp.saturating_duration_since(*first).as_secs_f64() * rate as f64)
                .round() as i64;
            let at = begin + map.tick_at(Frame(origin + samples)).0 - c.at;
            if at >= end {
                break;
            }
            take.event(at, b, bend);
        }
    }
    take.release(end);
    if take.done.is_empty() {
        vec![]
    } else {
        vec![add(&c.content, &take.done)]
    }
}
#[test]
fn retrospective_and_step_capture_preserve_note_order() {
    let p = Project::default();
    let map = p.tempo_map().unwrap();
    let c = Clip {
        content: "cnt_keys".into(),
        ..Default::default()
    };
    let t = Instant::now();
    let mut h = VecDeque::new();
    for i in 0..4 {
        h.push_back((
            t + std::time::Duration::from_millis(i * 500),
            [0x90, 64, 90],
        ));
        h.push_back((
            t + std::time::Duration::from_millis(i * 500 + 250),
            [0x80, 64, 0],
        ));
    }
    let steps = history_ops(&c, &map, 48000, &h, true, 48.);
    let regular = history_ops(&c, &map, 48000, &h, false, 48.);
    assert_eq!(steps[0]["notes"][1]["at"], PPQ / 4);
    assert_eq!(regular[0]["notes"][1]["at"], PPQ);
    assert_eq!(regular[0]["notes"][0]["length"], PPQ / 2);
    assert!(
        alujo_studio::audio::warp::tempo_guesses(&note_times(&h, 48000), 48000)
            .iter()
            .any(|g| g.0 == 120)
    );
}
