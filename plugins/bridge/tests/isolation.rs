//! Standalone test executable doubles as a disposable peer. These fault
//! switches never ship in the plugin host or the bridge.
// Control, worker and test deadlines are outside the deterministic graph.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
use alujo_plugin_bridge::*;
use std::{
    io, thread,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(4);
struct Echo;
impl Processor for Echo {
    fn render(
        &mut self,
        audio: &mut [f32],
        input: &[Parameter],
        events: &mut Vec<Parameter>,
    ) -> io::Result<()> {
        match audio[0] as i32 {
            9 => std::process::exit(92),
            8 => thread::sleep(Duration::from_secs(10)),
            7 => thread::sleep(Duration::from_millis(80)),
            6 => audio[0] = f32::NAN,
            _ => (),
        }
        events.extend_from_slice(input);
        Ok(())
    }
}

fn plan() -> Plan {
    Plan {
        rate: 48000,
        frames: 128,
        channels: 2,
        chain: vec![Plugin {
            bus: 0,
            expected_latency: None,
            path: std::env::current_exe().unwrap(),
            id: "echo".into(),
        }],
    }
}

fn session(mode: Mode) -> Host {
    Host::start(&std::env::current_exe().unwrap(), plan(), mode, WAIT).unwrap()
}

fn run(host: &mut Host, value: f32, timeout: Duration) -> (Status, [f32; 256]) {
    let mut out = [-1.; 256];
    let status = host
        .process(&[value; 256], &[], &mut out, Instant::now() + timeout)
        .unwrap();
    (status, out)
}
#[cfg(windows)]
fn parent_exit_test() -> io::Result<()> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    };
    use std::process::{Command, Stdio};
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::*};
    if std::env::args().nth(1).as_deref() == Some("--owner") {
        let mut child = session(Mode::Direct);
        assert_eq!(
            run(&mut child, 8., Duration::from_millis(100)).0,
            Status::Missed(1)
        );
        println!("{}", child.pid().unwrap());
        io::stdout().flush()?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        std::process::exit(93); // deliberately skip the supervisor's destructor
    }
    let mut parent = Command::new(std::env::current_exe()?)
        .arg("--owner")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut line = String::new();
    BufReader::new(parent.stdout.take().unwrap()).read_line(&mut line)?;
    let pid = line.trim().parse().expect("owned helper PID");
    // SAFETY: only wait rights. The dedicated parent keeps the child alive
    // until we open a stable handle and let the parent exit.
    let handle = unsafe {
        let raw = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        assert!(!raw.is_null());
        OwnedHandle::from_raw_handle(raw)
    };
    drop(parent.stdin.take());
    assert_eq!(parent.wait()?.code(), Some(93));
    // SAFETY: valid synchronizable process handle held for the entire wait.
    assert_eq!(
        unsafe { WaitForSingleObject(handle.as_raw_handle(), 2000) },
        WAIT_OBJECT_0
    );
    println!("Parent exited without destructors, hung child reaped by private Windows job");
    Ok(())
}

fn main() -> io::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--session") {
        return serve(|p| {
            if p.chain[0].id == "stall" {
                thread::sleep(Duration::from_secs(10))
            }
            Ok(Echo)
        });
    }
    #[cfg(windows)]
    parent_exit_test()?;
    let mut bad = plan();
    bad.chain[0].id = "stall".to_string();
    let started = Instant::now();
    let launch = Host::start(
        &std::env::current_exe()?,
        bad,
        Mode::Direct,
        Duration::from_millis(80),
    );
    assert!(matches!(launch,Err(e) if e.kind()==io::ErrorKind::TimedOut));
    assert!(started.elapsed() < WAIT);
    let mut b = session(Mode::Buffered);
    assert_eq!(b.latency_frames(), 128);
    assert_eq!(run(&mut b, 1., WAIT), (Status::Priming, [0.; 256]));
    assert_eq!(run(&mut b, 2., WAIT), (Status::Processed, [1.; 256]));
    assert_eq!(run(&mut b, 3., WAIT), (Status::Processed, [2.; 256]));
    b.close()?;

    let mut h = session(Mode::Direct);
    assert_ne!(h.pid(), Some(std::process::id()));
    let event = Parameter {
        stage: 0,
        frame: 127,
        id: 2,
        value: 0.125,
    };
    let mut out = [0.; 256];
    assert_eq!(
        h.process(&[0.5; 256], &[event], &mut out, Instant::now() + WAIT)?,
        Status::Processed
    );
    assert_eq!(h.parameters(), &[event]);
    assert_eq!(out, [0.5; 256]);
    let short = Duration::from_millis(5);
    let (status, fade) = run(&mut h, 7., short);
    assert_eq!(status, Status::Missed(1));
    assert!(h.parameters().is_empty());
    assert!(fade[..128].windows(2).all(|p| p[0] > p[1]));
    assert_eq!(fade[127], 0.);
    assert_eq!(&fade[..128], &fade[128..]);
    thread::sleep(Duration::from_millis(180));
    assert_eq!(
        run(&mut h, 2., WAIT),
        (Status::Processed, [2.; 256]),
        "late result leaked"
    );
    assert!(
        h.process(&[1.; 255], &[], &mut out, Instant::now() + WAIT)
            .is_err()
    );
    assert!(
        h.process(
            &[1.; 256],
            &[Parameter {
                frame: 128,
                ..event
            }],
            &mut out,
            Instant::now() + WAIT
        )
        .is_err()
    );
    assert_eq!(out, [0.; 256]);
    assert_eq!(run(&mut h, 8., short).0, Status::Missed(1));
    for n in 2..8 {
        assert_eq!(run(&mut h, 1., short), (Status::Missed(n), [0.; 256]))
    }
    assert_eq!(run(&mut h, 1., short), (Status::Suspended, [0.; 256]));
    assert_eq!(run(&mut h, 1., WAIT).0, Status::Suspended);
    h.restart(true, WAIT)?;
    assert_eq!(run(&mut h, 1., WAIT), (Status::Processed, [1.; 256]));
    for i in 0..3 {
        assert_eq!(run(&mut h, 9., WAIT).0, Status::Crashed);
        if i < 2 {
            h.restart(false, WAIT)?
        }
    }
    assert!(h.restart(false, WAIT).is_err());
    h.restart(true, WAIT)?;
    assert_eq!(run(&mut h, 6., WAIT), (Status::InvalidReply, [0.; 256]));
    h.restart(true, WAIT)?;
    assert_eq!(run(&mut h, 3., WAIT), (Status::Processed, [3.; 256]));
    h.close()?;

    let mut config = plan();
    config.frames = 1024;
    let (control, mut port) =
        Host::start(&std::env::current_exe()?, config, Mode::Direct, WAIT)?.into_buffered()?;
    let mut buffer = [0.; 2048];
    assert_eq!(port.latency_frames(), 1024);
    assert_eq!(
        port.cycle(&[1.; 2048], &[event], &mut buffer),
        Status::Priming
    );
    thread::sleep(Duration::from_millis(45));
    let usage = allocation_counter::measure(|| {
        assert_eq!(port.cycle(&[8.; 2048], &[], &mut buffer), Status::Processed);
        assert_eq!(buffer, [1.; 2048]);
        assert_eq!(port.parameters(), &[event]);
    });
    assert_eq!(usage.count_total, 0);
    thread::sleep(Duration::from_millis(5));
    let usage = allocation_counter::measure(|| {
        for n in 1..8 {
            assert_eq!(port.cycle(&[1.; 2048], &[], &mut buffer), Status::Missed(n));
            if n > 1 {
                assert_eq!(buffer, [0.; 2048])
            }
        }
        assert_eq!(port.cycle(&[1.; 2048], &[], &mut buffer), Status::Suspended);
    });
    assert_eq!(usage.count_total, 0);
    drop(control);
    println!("No callback allocations for the buffered return, misses or suspension");
    let mut wide = plan();
    wide.frames = MAX_FRAMES;
    wide.channels = MAX_CHANNELS;
    let mut host = Host::start(&std::env::current_exe()?, wide, Mode::Direct, WAIT)?;
    let data: Vec<_> = (0..MAX_FRAMES * MAX_CHANNELS)
        .map(|i| i as f32 / 65536.)
        .collect();
    let mut target = vec![0.; data.len()];
    let events = vec![event; MAX_EVENTS];
    assert_eq!(
        host.process(&data, &events, &mut target, Instant::now() + WAIT)?,
        Status::Processed
    );
    assert_eq!(target, data);
    assert_eq!(host.parameters(), events);
    host.close()?;
    println!(
        "Passed startup timeout, direct and buffered delivery, stale result, fade, suspension, exit, restart limit, nonfinite rejection and 64 x 4096 audio with 256 events"
    );
    Ok(())
}
