use alujo_cli::mcp;
#[cfg(any(windows, target_os = "macos", feature = "playback"))]
mod playback;
mod studio;
mod theory;
use alujo_kernel::{pcm_hash, probe};
use serde_json::json;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    if args == [alujo_ai::WORKER_FLAG] {
        return if alujo_ai::serve().is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let machine = args.iter().any(|s| s == "--json");
    args.retain(|s| s != "--json");
    let mut records = vec![];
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
                        if machine {
                            records.push(json!({"rate":rate,"workers":workers,"simd":simd,"device":device,"pcm_hash":hash.to_string()}));
                        } else {
                            println!("{rate} {workers} {simd} {device} {hash}");
                        }
                        assert_eq!(*reference.get_or_insert(hash), hash, "{settings:?}");
                    }
                }
            }
        }
        if machine {
            println!("{}", json!(records));
        }
        return ExitCode::SUCCESS;
    }
    if args == ["probe"] {
        for rate in [44100, 48000, 96000] {
            let pcm = probe(rate, 441);
            if machine {
                records.push(json!({"rate":rate,"frames":pcm.len(),"pcm_hash":pcm_hash(rate,&pcm).to_string()}));
                continue;
            }
            println!(
                "{rate} Hz  stereo  {} frames  b3:{}",
                pcm.len(),
                pcm_hash(rate, &pcm)
            );
        }
        if machine {
            println!("{}", json!(records));
        }
        return ExitCode::SUCCESS;
    }
    if args.is_empty() || args == ["--help"] || args == ["-h"] {
        if machine {
            println!("{}", json!({"help":studio::USAGE}));
        } else {
            println!("{}", studio::USAGE);
        }
        return ExitCode::SUCCESS;
    }
    if !machine
        && args[0] == "ops"
        && args.len() == 2
        && args[1] != "--schema"
        && let Ok(help) = alujo_studio::schema::help(&args[1])
    {
        print!("{help}");
        return ExitCode::SUCCESS;
    }
    let result = if args[0] == "mcp" && args.len() == 3 && args[2] == "--connect" {
        mcp::connect(std::path::Path::new(&args[1])).map(|_| serde_json::Value::Null)
    } else if args[0] == "mcp" && args.len() == 2 {
        mcp::serve(std::path::Path::new(&args[1])).map(|_| serde_json::Value::Null)
    } else {
        studio::run(&args)
    };
    match result {
        Ok(v) => {
            if args[0] != "mcp" {
                if machine {
                    println!("{v}");
                } else {
                    println!("{}", serde_json::to_string_pretty(&v).unwrap());
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            if machine {
                println!("{}", json!(e));
            } else {
                eprintln!("{e}\n{}", e.hint);
            }
            ExitCode::from(match e.code.as_str() {
                "E_BUSY" | "E_CONFLICT" => 2,
                "E_VERIFY" | "E_ASSET_MISSING"
                    if matches!(args[0].as_str(), "verify" | "replay" | "check-backup") =>
                {
                    3
                }
                "E_IO" => 4,
                _ => 1,
            })
        }
    }
}
