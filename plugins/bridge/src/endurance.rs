//! Opt-in wall-clock test. No audio device, process enumeration or PID-based kills.
use super::*;
use crate::Plugin;
use alujo_kernel::phase0::Live;
use std::thread;

const FRAMES: usize = 1920;
const PERIOD: Duration = Duration::from_millis(40);
const LOAD: Duration = Duration::from_secs(5);
const MINUTE: u32 = 1500;

fn tick(start: Instant, n: u32) -> Instant {
    let target = start + PERIOD * n;
    thread::sleep(target.saturating_duration_since(Instant::now()));
    target + PERIOD
}

// Separate delayed dispatch from work after waking, and retain the block number
// for correlation with the other two threads. Only print after the run.
#[derive(Default)]
struct Timing {
    worst: Duration,
    worst_block: u32,
    max_wake: Duration,
    max_work: Duration,
    late: Vec<(u32, Duration, Duration)>,
}
impl Timing {
    fn record(&mut self, n: u32, deadline: Instant, woke: Instant) {
        let finished = Instant::now();
        let target = deadline - PERIOD;
        let elapsed = finished.duration_since(target);
        if elapsed > self.worst {
            self.worst = elapsed;
            self.worst_block = n;
        }
        self.max_wake = self.max_wake.max(woke.duration_since(target));
        self.max_work = self.max_work.max(finished.duration_since(woke));
        if finished > deadline {
            self.late.push((
                n,
                woke.duration_since(target),
                finished.duration_since(woke),
            ));
        }
    }
    fn report(&self, name: &str) -> usize {
        println!(
            "timing,{name},worst_block={},max_wake_us={},max_work_us={}",
            self.worst_block,
            self.max_wake.as_micros(),
            self.max_work.as_micros()
        );
        for (n, wake, work) in &self.late {
            println!(
                "late,{name},block={n},wake_us={},work_us={}",
                wake.as_micros(),
                work.as_micros()
            );
        }
        self.late.len()
    }
}

fn open(file: &str) -> Host {
    let path = |k| {
        PathBuf::from(std::env::var_os(k).unwrap())
            .canonicalize()
            .unwrap()
    };
    let exe = path("ALUJO_TEST_HOST");
    let path = path(file);
    let d = Host::scan(&exe, &path).unwrap().remove(0);
    assert!(d.state);
    let p = Plan {
        rate: 48000,
        frames: FRAMES,
        channels: 2,
        chain: vec![Plugin {
            path,
            id: d.id,
            bus: 0,
            expected_latency: Some(0),
        }],
    };
    Host::start(&exe, p, Mode::Direct, LOAD).unwrap()
}

fn exercise(mut h: Host, lane: u8, start: Instant, victims: &[u8], step: u32) -> usize {
    let mut out = [0.; FRAMES * 2];
    let mut saved = vec![];
    let mut saved_at = start;
    let mut gain = 0.;
    let mut kills = 0;
    let mut timing = Timing::default();
    for n in 0..step * victims.len() as u32 {
        let deadline = tick(start, n);
        let woke = Instant::now();
        let input = [(n % 127 + 1) as f32 / 128.; FRAMES * 2];
        let change = n % 175 == 0;
        if change {
            gain = ((n / 175 + lane as u32) % 7 + 1) as f32 / 8.;
        }
        let edit = change.then_some(Parameter {
            stage: 0,
            frame: 0,
            id: 1 - u32::from(lane),
            value: gain.into(),
        });
        // Use the scheduled playout deadline in the supervisor too. A delayed
        // wake must not grant the helper another full period.
        let status = h
            .process(&input, edit.as_slice(), &mut out, deadline)
            .unwrap();
        assert_eq!(
            status,
            Status::Processed,
            "lane={lane},block={n},wake_us={},work_us={}",
            woke.duration_since(deadline - PERIOD).as_micros(),
            woke.elapsed().as_micros()
        );
        assert!(out.iter().all(|&x| x == input[0] * gain));
        if change {
            let prev = std::mem::replace(&mut saved, h.save().unwrap());
            assert!(!saved.is_empty() && prev != saved);
            saved_at = Instant::now();
        }
        timing.record(n, deadline, woke);
        if n % step != step / 2 + 1 || victims[(n / step) as usize] != lane {
            continue;
        }
        let child = &mut h.session.as_mut().unwrap().child;
        let pid = child.id();
        let killed = Instant::now();
        let age = killed.duration_since(saved_at);
        assert!(age < Duration::from_secs(10));
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        let probe = |h: &mut Host, out: &mut [f32]| {
            h.process(&input, &[], out, Instant::now() + LOAD).unwrap()
        };
        assert_eq!(probe(&mut h, &mut out), Status::Crashed);
        h.restart(false, LOAD).unwrap();
        assert_eq!(probe(&mut h, &mut out), Status::Processed);
        assert!(out.iter().all(|&x| x == input[0] * gain));
        assert_eq!(h.save().unwrap(), saved);
        kills += 1;
        println!(
            "kill,{},lane={lane},pid={pid},at_ms={},age_ms={},recovered_us={}",
            n / step + 1,
            killed.duration_since(start).as_millis(),
            age.as_millis(),
            killed.elapsed().as_micros()
        );
    }
    h.close().unwrap();
    let late = timing.report(if lane == 0 { "clap" } else { "vst3" });
    println!(
        "lane={lane},kills={kills},late={late},worst_us={}",
        timing.worst.as_micros()
    );
    late
}

fn run(victims: &[u8], step: u32) {
    let a = open("ALUJO_TEST_CLAP");
    let b = open("ALUJO_TEST_VST_STATE");
    let mut expected = vec![[0.; 2]; 48000];
    Live::new(48000, false).pull(&mut expected);
    assert!(expected.iter().any(|s| *s != [0.; 2]));
    let mut native = Live::new(48000, true);
    let mut pcm = [[0.; 2]; FRAMES];
    let start = Instant::now() + Duration::from_millis(250);
    let blocks = step * victims.len() as u32;
    thread::scope(|scope| {
        let clap = scope.spawn(|| exercise(a, 0, start, victims, step));
        let vst = scope.spawn(|| exercise(b, 1, start, victims, step));
        let mut timing = Timing::default();
        for n in 0..blocks {
            let deadline = tick(start, n);
            let woke = Instant::now();
            let first = n as usize % 25 * FRAMES;
            if first == 0 {
                native = Live::new(48000, true);
            }
            native.pull(&mut pcm);
            assert_eq!(native.fault_mask(), 0);
            assert!(pcm == expected[first..first + FRAMES]);
            timing.record(n, deadline, woke);
        }
        let other = clap.join().unwrap() + vst.join().unwrap();
        tick(start, blocks);
        let late = timing.report("native");
        println!(
            "native_frames={},late={late},worst_us={},elapsed_ms={}",
            blocks as usize * FRAMES,
            timing.worst.as_micros(),
            start.elapsed().as_millis()
        );
        assert_eq!(late + other, 0, "software period deadlines exceeded");
    });
}

#[test]
#[ignore = "requires pinned Windows CLAP and stateful VST3 gain fixtures"]
fn crash_smoke() {
    run(&[0, 1], 50);
}

#[test]
#[ignore = "one kill per second for a minute, separate from the hour gate"]
fn crash_burst() {
    let victims: [u8; 60] = std::array::from_fn(|i| (i % 2) as u8);
    run(&victims, 25);
}

#[test]
#[ignore = "one wall-clock hour, private Windows gain fixtures only"]
fn crash_hour() {
    let mut victims = [0u8; 60];
    getrandom::fill(&mut victims).unwrap();
    for lane in &mut victims {
        *lane &= 1;
    }
    run(&victims, MINUTE);
}
