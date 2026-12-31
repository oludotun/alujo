//! One control worker owns compilation, chase and disposal. Superseded
//! revisions collapse to the latest full snapshot. An edit never flushes
//! the driver's queue or rebases playback on the lagging display clock.
use super::*;
use reports::Bank;
use std::sync::atomic::AtomicUsize;
type Ready = Result<Plan, String>;
struct Job {
    previous: Option<Arc<Project>>,
    project: Arc<Project>,
    root: PathBuf,
    transport: Transport,
    tick: i64,
    count: bool,
    selected: Arc<str>,
    revision: usize,
    cursor: Arc<AtomicUsize>,
    allow_mix: bool,
    submitted: Instant,
    reply: mpsc::Sender<Ready>,
}
pub struct Plans {
    jobs: mpsc::Sender<Job>,
    pending: Option<mpsc::Receiver<Ready>>,
    retire: mpsc::Sender<Retired>,
    pub cursor: Arc<AtomicUsize>,
}
enum Retired {
    Graph(Box<Old>),
    Project(Arc<Project>),
}
pub struct Old {
    pub player: Box<Player>,
    pub taps: Bank,
    pub remaining: usize,
}
pub struct Plan {
    pub project: Arc<Project>,
    pub revision: usize,
    pub submitted: Instant,
    pub new: Option<Box<Old>>,
}
fn mix_only(a: &Project, b: &Project) -> bool {
    // Compare only sound-affecting fields. This traversal intentionally runs
    // off the DSP thread, even for a one-fader edit on a large project.
    a.id == b.id
        && a.seed == b.seed
        && a.length == b.length
        && a.tempo == b.tempo
        && a.meter == b.meter
        && a.sample_rate == b.sample_rate
        && a.end_tick() == b.end_tick()
        && a.devices == b.devices
        // A send, bus or master print can embed these strip controls. Do not
        // patch the old PCM after the content key has changed.
        && (!a.devices.values().any(|d| d.frozen.is_some())
            || a.freeze_key() == b.freeze_key())
        && a.sends == b.sends
        && a.assets == b.assets
        && a.master == b.master
        && a.lanes == b.lanes
        && a.clips == b.clips
        && a.contents == b.contents
        && a.tracks.len() == b.tracks.len()
        && a.tracks.iter().all(|(id, x)| {
            b.tracks.get(id).is_some_and(|y| {
                x.chain == y.chain
                    && x.output == y.output
                    && x.kind == y.kind
                    && x.parent == y.parent
                    && x.channels == y.channels
                    && x.solo == y.solo
                    && x.solo_safe == y.solo_safe
            })
        })
}
impl Job {
    fn prepare(&self) -> Ready {
        let p = self.project.clone();
        let mix = self.allow_mix && self.previous.as_ref().is_some_and(|old| mix_only(old, &p));
        let new = if mix {
            None
        } else {
            let cursor = self.previous.as_ref().map(|_| self.cursor.load(Acquire));
            let mut player = Box::new(Player::prepare(
                p.clone(),
                &self.root,
                self.tick,
                &self.transport,
                self.count,
                cursor,
            )?);
            let bank = Bank::new(&p, &self.selected);
            if cursor.is_some() {
                // Catch up to packets emitted during compilation, off thread.
                for _ in 0..3 {
                    let latest = self.cursor.load(Acquire);
                    if latest == player.frame() || !player.chase(latest) {
                        break;
                    }
                }
            }
            Some(Box::new(Old {
                player,
                taps: bank,
                remaining: 0,
            }))
        };
        Ok(Plan {
            project: p,
            revision: self.revision,
            submitted: self.submitted,
            new,
        })
    }
}
impl Plans {
    pub fn new() -> Self {
        let (jobs, rx) = mpsc::channel::<Job>();
        let (retire, reaper) = mpsc::channel::<Retired>();
        let feeder = thread::current();
        thread::spawn(move || {
            while let Ok(mut job) = rx.recv() {
                for newer in rx.try_iter() {
                    job = newer
                }
                let result = job.prepare();
                let _ = job.reply.send(result);
                feeder.unpark();
            }
        });
        thread::spawn(move || {
            while let Ok(old) = reaper.recv() {
                match old {
                    Retired::Graph(g) => drop(g),
                    Retired::Project(p) => drop(p),
                }
            }
        });
        Self {
            jobs,
            pending: None,
            retire,
            cursor: Arc::default(),
        }
    }
    pub fn submit(f: &mut Feeder, allow_mix: bool) -> Result<(), String> {
        f.plans.cursor.store(f.edit_cursor(), Release);
        let (reply, rx) = mpsc::channel();
        let job = Job {
            project: f.project.clone(),
            previous: f.graph.as_ref().map(|g| g.project().clone()),
            root: f.root.clone(),
            transport: f.settings.clone(),
            count: f.count,
            tick: f.tick,
            selected: f.selected.clone(),
            revision: f.revision,
            cursor: f.plans.cursor.clone(),
            submitted: f.submitted,
            reply,
            allow_mix,
        };
        f.plans
            .jobs
            .send(job)
            .map_err(|_| "Project compiler disconnected")?;
        f.plans.pending = Some(rx);
        Ok(())
    }
    pub fn cancel(&mut self) {
        self.pending = None
    }
    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }
    pub fn poll(&mut self) -> Result<Option<Plan>, String> {
        let Some(rx) = &self.pending else {
            return Ok(None);
        };
        let result = match rx.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
            Err(_) => Err("Project compiler stopped".into()),
        };
        self.pending = None;
        result.map(Some)
    }
    pub fn dispose(&self, old: Box<Old>) {
        let _ = self.retire.send(Retired::Graph(old));
    }
    pub fn release(&self, old: Arc<Project>) {
        let _ = self.retire.send(Retired::Project(old));
    }
}
// Blend linear amplitudes (unchanged audio must stay at unity). Consume
// both plans at matching output positions over exactly 10 ms.
pub(super) fn crossfade(packet: &mut Packet, old: &Packet, remaining: &mut usize, total: usize) {
    let n = old.count.min(packet.count).min(*remaining);
    for i in 0..n {
        let a = ((*remaining - 1) as f32) / (total.saturating_sub(1).max(1) as f32);
        for channel in 0..2 {
            let next = packet.audio[i][channel];
            packet.audio[i][channel] = next + (old.audio[i][channel] - next) * a;
        }
        *remaining -= 1;
    }
    if old.last {
        *remaining = 0
    }
}

#[test]
fn crossfade_endpoints_and_duration() {
    let old = Packet {
        count: FRAMES,
        audio: [[1.; 2]; FRAMES],
        ..Default::default()
    };
    let mut left = 480;
    let mut all = vec![];
    for _ in 0..4 {
        let mut next = Packet {
            count: FRAMES,
            ..Default::default()
        };
        crossfade(&mut next, &old, &mut left, 480);
        all.extend(next.audio)
    }
    assert_eq!(left, 0);
    assert_eq!(all[0], [1.; 2]);
    assert!(all[478][0] > 0.);
    assert!(all[479..].iter().all(|x| *x == [0.; 2]));
    assert!(all.windows(2).all(|w| (w[0][0] - w[1][0]).abs() < 0.0021));
}

#[cfg(test)]
#[path = "../../../crates/studio/examples/support/fifty.rs"]
pub(super) mod fifty;

#[test]
fn mix_patch_and_future_note_swap_keep_the_live_source_running() {
    for rate in [48000, 44100] {
        swap_and_check(rate);
    }
}
#[cfg(test)]
fn swap_and_check(rate: u32) {
    let p = Arc::new(fifty::fixture(false));
    let mut changed = (*p).clone();
    let strip = changed.tracks.get_mut("trk_00").unwrap();
    strip.gain_db = -21.;
    strip.mute = true;
    assert!(mix_only(&p, &changed));
    let mut frozen = (*p).clone();
    let key = frozen.freeze_key();
    frozen.devices.values_mut().next().unwrap().frozen = Some(alujo_studio::model::Freeze {
        key,
        pcm: "b".repeat(64),
    });
    let mut moved = frozen.clone();
    moved.tracks.get_mut("trk_00").unwrap().gain_db = -21.;
    assert!(!mix_only(&frozen, &moved));
    let changed = Arc::new(changed);
    let root = Path::new(".");
    let mut player =
        Player::prepare(p.clone(), root, 0, &Transport::default(), false, None).unwrap();
    let mut taps = meters::Taps::new(&p, String::new());
    for _ in 0..5 {
        player
            .fill(&mut Packet::default(), rate, false, &mut taps)
            .unwrap();
    }
    assert!(player.patch(changed.clone()));
    for _ in 0..5 {
        player
            .fill(&mut Packet::default(), rate, false, &mut taps)
            .unwrap();
    }
    let mut future = (*changed).clone();
    future.contents.get_mut("cnt_02").unwrap().notes.insert(
        "not_future".into(),
        Note {
            at: alujo_time::PPQ,
            ..Default::default()
        },
    );
    assert!(!mix_only(&changed, &future));
    let mut next = Player::prepare(
        Arc::new(future),
        root,
        0,
        &Transport::default(),
        false,
        Some(player.frame()),
    )
    .unwrap();
    player
        .fill(&mut Packet::default(), rate, false, &mut taps)
        .unwrap();
    assert_eq!(next.align(&mut player), Some(100));
    for _ in 0..5 {
        let mut prior = Packet::default();
        let mut fresh = Packet::default();
        player.fill(&mut prior, rate, false, &mut taps).unwrap();
        next.fill(&mut fresh, rate, false, &mut taps).unwrap();
        assert_eq!(prior.end_frame, fresh.end_frame);
        assert!(fresh.audio.iter().any(|v| v[0] != 0.));
        assert!(
            prior.audio == fresh.audio,
            "future edit changed sustained output at {}",
            prior.end_frame
        );
    }
    assert_eq!(taps.dsp_allocations, 0);
}
