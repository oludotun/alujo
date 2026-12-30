//! Seeded, local-only mutation soak. Keeps a reproducer for the current input.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]
use alujo_dsp::random::philox;
use alujo_studio::{audio, formats, model::Project, ops};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};
fn main() {
    let mut args = std::env::args().skip(1);
    let seconds: u64 = args.next().expect("seconds").parse().unwrap();
    let out = PathBuf::from(args.next().expect("new output directory"));
    fs::create_dir_all(&out).unwrap();
    let mut log = fs::File::create_new(out.join("progress.txt")).unwrap();
    let p = Project::default();
    let mut seeds=vec![
        b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x0c\0\x90\x3c\x60\x20\x80\x3c\0\0\xff\x2f\0".to_vec(),
        b"<group> lokey=36 <region> sample=x.wav key=60 loop_mode=loop_continuous".to_vec(),
        b"RIFF\x20\0\0\0sfbkLIST\x14\0\0\0pdta".to_vec(),
        b"C3+E3:h A4:h~ | A4:q r:h r:q".to_vec(),
        br#"[{"op":"track.create","id":"trk_a","value":{"name":"keys"}}]"#.to_vec(),
        serde_json::to_vec(&p).unwrap(),
        b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data\x04\0\0\0\0\0\0\0".to_vec(),
        b"FORM\0\0\0\x12AIFFCOMM\0\0\0\x12\0\x02".to_vec()];
    for file in args {
        seeds.push(fs::read(file).unwrap());
    }
    let mut n = 0u64;
    let start = Instant::now();
    let mut report = 0;
    let failure = out.join("failure.bin");
    while start.elapsed().as_secs() < seconds {
        for _ in 0..1024 {
            let mut data = seeds[n as usize % seeds.len()].clone();
            for j in 0..1 + n % 8 {
                let [a, b, c, d] = philox(19, 37, n, j);
                let i = a as usize % data.len().max(1);
                match b % 8 {
                    0 => data.truncate(i),
                    1 => data.insert(i, c as u8),
                    2 => data.extend_from_slice(&d.to_be_bytes()),
                    _ if !data.is_empty() => data[i] ^= c as u8,
                    _ => (),
                }
            }
            let run = std::panic::catch_unwind(|| {
                formats::exercise_loaders(&data);
                audio::exercise_loaders(&data);
                if let Ok(doc) = serde_json::from_slice::<Project>(&data) {
                    let _ = doc.validate();
                }
                if let Ok(mut batch) = serde_json::from_slice::<Vec<serde_json::Value>>(&data) {
                    let _ = ops::edit(&p, &mut batch, 1);
                }
            });
            if let Err(panic) = run {
                fs::write(failure, data).unwrap();
                writeln!(log, "failed iteration {n}").unwrap();
                std::panic::resume_unwind(panic);
            }
            n += 1;
        }
        let now = start.elapsed().as_secs();
        if now >= report {
            writeln!(log, "{now}s {n} cases").unwrap();
            log.sync_data().unwrap();
            report = now + 60;
        }
        // Bound CPU consumption on a shared development laptop.
        std::thread::sleep(Duration::from_millis(30));
    }
    writeln!(log, "complete {}s {n} cases", start.elapsed().as_secs()).unwrap();
}
