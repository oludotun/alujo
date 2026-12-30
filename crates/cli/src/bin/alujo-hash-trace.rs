use alujo_kernel::{
    phase0::{NODES, Settings, render},
    trace::{Trace, compare},
};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Error, Result},
};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let usage = "record RATE FILE [simd] | compare FILE FILE [--dump RATE FILE [simd]]";
    let settings = |s: &str, simd: bool| -> Result<Settings> {
        let rate = s.parse().map_err(Error::other)?;
        if ![44100, 48000, 96000].contains(&rate) {
            return Err(Error::other("unsupported rate"));
        }
        Ok(Settings {
            rate,
            workers: 8,
            simd,
            device: 441,
        })
    };
    match args.first().map(String::as_str) {
        Some("record") if (3..=4).contains(&args.len()) => {
            let cfg = settings(&args[1], args.get(3).is_some_and(|s| s == "simd"))?;
            let mut trace = Trace {
                enabled: true,
                ..Default::default()
            };
            render(cfg, cfg.rate as usize * 60, &mut trace);
            trace.write(BufWriter::new(File::create_new(&args[2])?), NODES)
        }
        Some("compare")
            if args.len() == 3 || ((6..=7).contains(&args.len()) && args[3] == "--dump") =>
        {
            let open = |p: &str| File::open(p).map(BufReader::new);
            if let Some(t) = compare(open(&args[1])?, open(&args[2])?)? {
                if args.len() >= 6 {
                    let cfg = settings(&args[4], args.get(6).is_some_and(|s| s == "simd"))?;
                    if t.block >= (cfg.rate as usize * 60).div_ceil(64) || t.node >= NODES {
                        return Err(Error::other("target outside fixture"));
                    }
                    let mut trace = Trace {
                        target: Some(t),
                        ..Default::default()
                    };
                    render(cfg, (t.block + 1) * 64, &mut trace);
                    use std::io::Write;
                    writeln!(
                        File::create_new(&args[5])?,
                        "{cfg:?} {t:?}\n{}",
                        trace.dump.unwrap()
                    )?;
                }
                Err(Error::other(format!("first mismatch {t:?}")))
            } else {
                println!("identical");
                Ok(())
            }
        }
        _ => Err(Error::other(usage)),
    }
}
