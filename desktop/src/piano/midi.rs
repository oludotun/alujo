//! One MPE member channel per note. The MIDI callback only queues messages.
//! The take is an uncommitted preview until the user presses Finish.
use super::*;
use crossbeam_queue::ArrayQueue;
use midir::{MidiInput, MidiInputConnection};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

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
    fn finish(mut self, t: i64) -> Vec<Note> {
        self.done.extend(self.active.into_values().map(|mut n| {
            n.length = (t - n.at).max(1);
            n
        }));
        self.done
    }
}

struct Capture {
    socket: Option<MidiInputConnection<()>>,
    queue: Arc<ArrayQueue<(u64, [u8; 3])>>,
    lost: Arc<AtomicBool>,
    first: Option<u64>,
    started: Option<std::time::Instant>,
    take: Take,
    bend: f64,
}
#[derive(Default)]
pub(super) struct Midi {
    capture: Option<Capture>,
    ports: Vec<String>,
    error: String,
    two: bool,
}
impl Midi {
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
                move |stamp, bytes, _| {
                    if bytes.len() >= 2
                        && bytes[0] < 240
                        && writer
                            .push((
                                stamp,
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
            first: None,
            started: None,
            take: Take::default(),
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
                ui.label("One take from the first key press");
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
        let (start, end) = bounds(c);
        let base = map.frame_at(alujo_time::Tick(c.at)).0;
        let pos = |us: u64| {
            let frame =
                base + (us.min(86_400_000_000) * u64::from(p.sample_rate) / 1_000_000) as i64;
            (map.tick_at(alujo_time::Frame(frame)).0 - c.at + start).clamp(start, end)
        };
        if capture.lost.load(Ordering::Acquire) {
            ui.colored_label(egui::Color32::LIGHT_RED, "MIDI queue overflow");
        }
        let finish = ui
            .button(format!("Finish • {}", capture.take.done.len()))
            .clicked();
        let mut capture = self.capture.take().unwrap();
        if finish {
            capture.socket.take().unwrap().close();
        }
        while let Some((stamp, bytes)) = capture.queue.pop() {
            let on = bytes[0] >> 4 == 9 && bytes[2] > 0;
            if on {
                capture.first.get_or_insert(stamp);
                capture.started.get_or_insert_with(std::time::Instant::now);
                *audition = Some((bytes[1], f64::from(bytes[2]) / 127.));
            }
            let t = pos(stamp.saturating_sub(capture.first.unwrap_or(stamp)));
            if t < end {
                capture.take.event(t, bytes, capture.bend);
            }
        }
        if finish {
            let now = capture
                .started
                .map_or(0, |at| at.elapsed().as_micros() as u64);
            let notes = capture.take.finish(pos(now));
            if !notes.is_empty() {
                return vec![add(&c.content, &notes)];
            }
        } else if !ui.button("Discard").clicked() {
            self.capture = Some(capture);
        }
        vec![]
    }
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
