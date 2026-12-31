//! Mid-call containment trial. Only the disposable instrumented gain
//! plugins built by lab/midcall_fixtures.py are valid inputs.
use super::{Block, Host, Scanner, player};
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

const TRIALS: usize = 200;

fn interrupt(
    host: &mut Host,
    progress: &player::Progress,
    mut trigger: Block,
) -> (u32, usize, usize, usize, i32) {
    let pid = match host {
        Host::Direct(d) => d.id(),
        Host::Plugin(h) => h.chain.helper_monitor().process_id(),
    };
    let dir = std::env::temp_dir().join(format!("alujo-midcall-{pid}"));
    fs::create_dir(&dir).expect("must have a fresh per-child directory");
    let marker = dir.join("entered");
    trigger.input[0][63] = 0.8125;
    let mut blocked = (0, 0);
    let entered = || {
        let deadline = Instant::now() + Duration::from_secs(4);
        while !marker.is_file() {
            assert!(
                Instant::now() < deadline,
                "no plugin-side entry signal for {pid}"
            );
            thread::sleep(Duration::from_millis(1));
        }
        blocked = (progress.callbacks(), progress.advance());
    };
    let status = match host {
        Host::Direct(d) => d.interrupt(trigger, entered),
        Host::Plugin(h) => {
            let monitor = h.chain.helper_monitor();
            let cancel = h.chain.canceller();
            thread::scope(|scope| {
                let controller = scope.spawn(move || {
                    let mut entered = entered;
                    entered();
                    assert!(monitor.exit_status().is_none());
                    cancel.cancel();
                    monitor
                        .wait_for_exit(Duration::from_secs(3))
                        .expect("helper still running")
                });
                let result = h.try_process(&mut trigger, 128);
                let exit = controller.join().unwrap();
                assert!(
                    matches!(result, Err(plughost::Error::Cancelled { .. })),
                    "expected cancelled process call, got {result:?}"
                );
                exit
            })
        }
    };
    let exit = status.code().expect("Windows child exit code");
    assert!(
        !status.success() && !matches!(exit, 87 | 88),
        "helper not force-terminated: {status}"
    );
    let after = progress.advance();
    assert!(blocked.0 < blocked.1 && blocked.1 < after);
    fs::remove_file(marker).unwrap();
    fs::remove_dir(dir).unwrap();
    (pid, blocked.0, blocked.1, after, exit)
}

pub fn run(directory: &Path) {
    let exe = std::env::current_exe().unwrap();
    let fixtures = ["clap", "vst3"].map(|kind| {
        let path = directory
            .join(format!("gain.{kind}"))
            .canonicalize()
            .unwrap();
        let scan = Scanner::without_cache(&exe).retry(&path).unwrap();
        let reference = scan.plugins().into_iter().next().expect("gain fixture").0;
        (kind, path, reference)
    });
    for direct in [true, false] {
        let backend = if direct { "direct" } else { "plughost" };
        let audio = player::Playback::start(false, 60);
        let progress = audio.progress();
        for trial in 0..TRIALS {
            let (format, path, reference) = &fixtures[trial % 2];
            let mut host = Host::new(reference, path, 128, 1, direct);
            let mut b = Block::test();
            b.input[1][0] = (trial + 1) as f32 / 1024.;
            host.process(&mut b, 128);
            b.verify(128);
            audio.submit(&b.output);
            audio.wait_for_mix();
            let (pid, start, during, after, code) = interrupt(&mut host, &progress, b);
            println!(
                "kill,{backend},{},{format},{pid},{start},{during},{after},{code}",
                trial + 1
            );
        }
        audio.finish(false);
        println!("verified {backend} {TRIALS} mid-call terminations");
    }
}
