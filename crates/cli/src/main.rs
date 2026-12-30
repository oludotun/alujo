use alujo_kernel::{pcm_hash, probe};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["matrix"] {
        for rate in [44100, 48000, 96000] {
            let mut reference = None;
            for workers in [1, 2, 8, 24] {
                for simd in [false, true] {
                    for device in [64, 128, 441, 1024] {
                        let settings = alujo_kernel::phase0::Settings {
                            rate,
                            workers,
                            simd,
                            device,
                        };
                        let pcm = alujo_kernel::phase0::render(
                            settings,
                            rate as usize * 60,
                            &mut Default::default(),
                        );
                        let hash = pcm_hash(rate, &pcm);
                        println!("{rate} {workers} {simd} {device} {hash}");
                        assert_eq!(*reference.get_or_insert(hash), hash, "{settings:?}");
                    }
                }
            }
        }
        return ExitCode::SUCCESS;
    }
    if args == ["probe"] {
        for rate in [44100, 48000, 96000] {
            let pcm = probe(rate, 441);
            println!(
                "{rate} Hz  stereo  {} frames  b3:{}",
                pcm.len(),
                pcm_hash(rate, &pcm)
            );
        }
        return ExitCode::SUCCESS;
    }
    if args.is_empty() || args == ["--help"] || args == ["-h"] {
        println!(
            "Alujo phase 0\n\nUsage: alujo probe | matrix\n  probe   One-second diagnostic at three rates\n  matrix  All 96 full renders (60 seconds each)"
        );
        return ExitCode::SUCCESS;
    }
    eprintln!("Unknown arguments. Run alujo --help for usage.");
    ExitCode::FAILURE
}
