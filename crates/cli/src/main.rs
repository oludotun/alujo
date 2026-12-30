use alujo_kernel::{pcm_hash, probe};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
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
            "Alujo phase 0\n\nUsage: alujo probe\n  Hash a one-second diagnostic signal at three sample rates."
        );
        return ExitCode::SUCCESS;
    }
    eprintln!("Unknown arguments. Run alujo --help for usage.");
    ExitCode::FAILURE
}
