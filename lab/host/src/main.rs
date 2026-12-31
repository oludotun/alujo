//! Run only against the known unity-gain examples built by fixtures.ps1.
mod direct;
mod ipc;
mod midcall;
mod player;
use plughost::{BlockContext, Chain, ChainSlot, Events, Layout, PluginRef, Scanner, SpawnOptions};
use std::{
    path::Path,
    process::ExitCode,
    time::{Duration, Instant},
};

#[repr(C)]
#[derive(Copy, Clone)]
struct Block {
    input: [[f32; 128]; 2],
    output: [[f32; 128]; 2],
}
impl Block {
    fn test() -> Self {
        Self {
            input: std::array::from_fn(|c| {
                std::array::from_fn(|i| (i as f32 - 64. + c as f32) / 512.)
            }),
            output: [[0.; 128]; 2],
        }
    }
    fn verify(&self, n: usize) {
        for channel in 0..2 {
            assert!(self.input[channel][..n].iter().any(|&s| s != 0.0));
            assert!(
                self.input[channel][..n]
                    .iter()
                    .zip(&self.output[channel][..n])
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "gain output mismatch on channel {channel}"
            );
        }
    }
}
trait Effect {
    fn process(&mut self, block: &mut Block, n: usize);
}
struct Hosted {
    chain: Chain,
    events: Events,
    produced: Events,
}
impl Hosted {
    fn load(reference: &PluginRef, n: usize, count: usize) -> Self {
        let slots: Vec<_> = (0..count)
            .map(|_| ChainSlot::new(reference.clone()))
            .collect();
        let mut chain = Chain::spawn(
            &std::env::current_exe().unwrap(),
            &slots,
            &SpawnOptions::default(),
        )
        .unwrap();
        let mut config = chain
            .main_bus_config(48000., n, Layout::Stereo, &vec![Layout::Stereo; count])
            .unwrap();
        config.mode = plughost::ProcessMode::Realtime;
        chain.prepare_audio(&config).unwrap();
        Self {
            chain,
            events: Events::default(),
            produced: Events::default(),
        }
    }
}
impl Hosted {
    fn try_process(&mut self, block: &mut Block, n: usize) -> Result<(), plughost::Error> {
        let [l, r] = &mut block.output;
        self.chain.process_audio_f32(
            &BlockContext::new(n),
            &[&block.input[0][..n], &block.input[1][..n]],
            &mut [&mut l[..n], &mut r[..n]],
            &[],
            &self.events,
            &mut self.produced,
        )?;
        Ok(())
    }
}
impl Effect for Hosted {
    fn process(&mut self, block: &mut Block, n: usize) {
        self.try_process(block, n).unwrap();
    }
}
enum Host {
    Direct(ipc::Remote),
    Plugin(Box<Hosted>),
}
impl Host {
    fn new(reference: &PluginRef, path: &Path, n: usize, count: usize, direct: bool) -> Self {
        if direct {
            Self::Direct(ipc::Remote::new(path, n, count))
        } else {
            Self::Plugin(Box::new(Hosted::load(reference, n, count)))
        }
    }
    fn kill(&mut self) {
        match self {
            Self::Direct(d) => d.kill(),
            Self::Plugin(h) => {
                let monitor = h.chain.helper_monitor();
                assert!(monitor.exit_status().is_none());
                h.chain.canceller().cancel();
                assert!(monitor.wait_for_exit(Duration::from_secs(5)).is_some());
            }
        }
    }
    fn process(&mut self, b: &mut Block, n: usize) {
        match self {
            Self::Direct(d) => d.process(b, n),
            Self::Plugin(h) => h.process(b, n),
        }
    }
}

fn run(stress: bool) {
    let exe = std::env::current_exe().unwrap();
    let fixtures = ["clap", "vst3"].map(|kind| {
        let path = std::fs::canonicalize(format!("target/gain.{kind}")).unwrap();
        let scan = Scanner::without_cache(&exe).retry(&path).unwrap();
        let reference = scan
            .plugins()
            .into_iter()
            .next()
            .unwrap_or_else(|| panic!("scan {path:?}: {:?}", scan.outcome))
            .0;
        (kind, path, reference)
    });
    for direct in [true, false] {
        let backend = if direct { "clack+vst3" } else { "plughost" };
        if stress {
            let audio = player::Playback::start(false, 60);
            for i in 0..100 {
                let (_, path, reference) = &fixtures[i % 2];
                let mut host = Host::new(reference, path, 128, 1, direct);
                let mut b = Block::test();
                for _ in 0..4 {
                    host.process(&mut b, 128);
                    b.verify(128);
                    audio.submit(&b.output);
                }
                audio.wait_for_mix();
                host.process(&mut b, 128);
                b.verify(128);
                audio.submit(&b.output);
                host.kill();
                audio.wait_for_mix();
                audio.wait_for_callback();
            }
            println!("{backend} 100 verified terminations");
            audio.finish(false);
        } else {
            for (kind, path, reference) in &fixtures {
                for n in [64, 128] {
                    for count in [1, 10, 50] {
                        let mut host = Host::new(reference, path, n, count, direct);
                        let mut times = Vec::with_capacity(1000);
                        for i in 0..1050 {
                            let mut b = Block::test();
                            b.input[0][0] = i as f32 / 2048.;
                            let sent = b.input;
                            let t = Instant::now();
                            host.process(&mut b, n);
                            let us = t.elapsed().as_secs_f64() * 1e6;
                            assert_eq!(b.input, sent);
                            b.verify(n);
                            if i >= 50 {
                                times.push(us);
                            }
                        }
                        times.sort_by(f64::total_cmp);
                        println!(
                            "{backend} {kind} {n} {count} {:.2} {:.2} {:.2}",
                            times[499], times[989], times[999]
                        );
                    }
                }
            }
        }
    }
}
fn main() -> ExitCode {
    if plughost_helper::started_as_helper() {
        return plughost_helper::run();
    }
    let args: Vec<_> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("child") => ipc::child(
            &args[2],
            Path::new(&args[3]),
            args[4].parse().unwrap(),
            args[5].parse().unwrap(),
        ),
        Some("midcall") if args.len() == 3 => midcall::run(Path::new(&args[2])),
        Some("bench") => run(false),
        Some("stress") => run(true),
        Some("play" | "capture") => player::Playback::start(args[1] == "play", 60).finish(true),
        _ => {
            eprintln!("bench | stress | midcall FIXTURES | capture (silent) | play (audible)");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_build_matches_core_reference() {
        // This test runs with the entire UI workspace selected in CI.
        use alujo_kernel::{pcm_hash, phase0::Live};
        let mut live = Live::new(48000, true);
        let mut pcm = vec![[0.; 2]; 48000 * 60];
        for dst in pcm.chunks_mut(441) {
            live.pull(dst);
        }
        let hash = pcm_hash(48000, &pcm);
        assert!(
            include_str!("../../../tests/golden/phase0/piece.txt")
                .lines()
                .any(|line| line == format!("48000 {hash}"))
        );
        assert_eq!(live.fault_mask(), 0);
    }

    #[test]
    fn native_block_matches_mapping_contract() {
        assert_eq!(size_of::<Block>(), 2048);
        let mut b = Block::test();
        b.output = b.input;
        b.verify(128);
        b.output[0][100] = f32::NAN;
        b.verify(64);
    }
    #[test]
    #[should_panic(expected = "gain output mismatch")]
    fn reject_a_one_bit_plugin_error() {
        let mut b = Block::test();
        b.output = b.input;
        b.output[1][29] = f32::from_bits(b.output[1][29].to_bits() ^ 1);
        b.verify(64);
    }
}
