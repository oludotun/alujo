use super::*;
use std::collections::BTreeMap;

fn tone(rate: u32, hz: f64, level: f64, n: usize) -> Vec<Stereo> {
    let gain = amplitude(level);
    (0..n)
        .map(|i| [(gain * sin(2. * PI * hz * i as f64 / rate as f64)) as f32; 2])
        .collect()
}

#[test]
fn fft_matches_analytic_tone_and_inverts() {
    let n = 4096;
    let mut data: Vec<_> = (0..n)
        .map(|i| {
            let phase = 2. * PI * 313. * i as f64 / n as f64;
            [cos(phase), sin(phase)]
        })
        .collect();
    let original = data.clone();
    fft(&mut data, false).unwrap();
    for (i, &[r, im]) in data.iter().enumerate() {
        let error = r / n as f64 - if i == 313 { 1. } else { 0. };
        assert!(db(error * error + im * im / (n * n) as f64) < -120.);
    }
    fft(&mut data, true).unwrap();
    let mse = data
        .iter()
        .flatten()
        .zip(original.iter().flatten())
        .map(|(x, y)| (x - y) * (x - y))
        .sum::<f64>()
        / n as f64;
    assert!(db(mse) < -120.);
    assert!(fft(&mut [[0.; 2]; 3], true).is_err());
}

#[test]
fn loudness_dynamics_and_normalization() {
    let mut signal = tone(48000, 1000., -23., 48000 * 4);
    let measured = measure(48000, &signal);
    for name in ["lufs_i", "lufs_s_max", "lufs_m_max"] {
        assert!(
            magnitude(measured[name].as_f64().unwrap() + 23.) < 0.1,
            "{measured}"
        );
    }
    let result = normalize(48000, &mut signal, -14., -1.).unwrap();
    assert_eq!(result["target_met"], true);
    assert!(magnitude(result["lufs_i"].as_f64().unwrap() + 14.) < 0.2);
    signal[1024] = [1.9, -1.7];
    let result = normalize(48000, &mut signal, -14., -1.).unwrap();
    assert!(result["true_peak_dbtp"].as_f64().unwrap() <= -1.);
    assert!(result["rounds"].as_u64().unwrap() <= 4);
    let silence = normalize(48000, &mut [[0.; 2]; 1024], -14., -1.).unwrap();
    assert_eq!(silence["target_met"], false);
}

#[test]
fn true_peak_sees_between_samples() {
    let data: Vec<_> = (0..8000)
        .map(|i| {
            let fade = i.min(7999 - i).min(400) as f64 / 400.;
            [(fade * sin(i as f64 * PI / 2. + PI / 4.)) as f32; 2]
        })
        .collect();
    let m = measure(48000, &data);
    assert!(magnitude(m["peak_dbfs"].as_f64().unwrap() + 3.0103) < 0.01);
    assert!(magnitude(m["true_peak_dbtp"].as_f64().unwrap()) < 0.1);
}

#[test]
fn findings_locate_planted_faults() {
    let a = tone(48000, 1000., -9., 12000);
    let tracks = BTreeMap::from([("a".into(), a.clone()), ("b".into(), a.clone())]);
    let mut pcm: Vec<_> = a.into_iter().map(|[l, r]| [l, -r]).collect();
    pcm[365] = [1.1, -1.1];
    let report = analyze(48000, &pcm, &tracks);
    let findings = report["findings"].as_array().unwrap();
    for name in ["clipping", "phase", "masking"] {
        assert!(
            findings.iter().any(|f| f["finding"] == name),
            "{findings:?}"
        );
    }
    assert_eq!(findings[0]["frame"], 365);
    let max = report["spectrum"]
        .as_array()
        .unwrap()
        .iter()
        .max_by(|a, b| {
            a["dbfs"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["dbfs"].as_f64().unwrap())
        })
        .unwrap();
    assert_eq!(max["center_hz"], 1000.);
    assert!(max["width"].as_f64().unwrap() > 0.99);
}

fn test_path(suffix: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("alujo-audio-{}-{suffix}", std::process::id()))
}

#[test]
fn pcm_round_trips_and_rejects_short_headers() {
    let pcm = tone(44100, 997., -14., 1019);
    for ext in ["wav", "aiff", "rf64", "flac"] {
        for bits in [16, 24, 32] {
            if matches!(ext, "aiff" | "flac") && bits == 32 {
                continue;
            }
            let path = test_path(&format!("pcm.{ext}"));
            write(&path, 44100, &pcm, bits, 19).unwrap();
            let (rate, decoded) = read(&path).unwrap();
            assert_eq!(rate, 44100);
            assert_eq!(decoded, quantize(&pcm, bits, 19).unwrap());
            // A second encode of exact PCM must not add dither again.
            write(&path, rate, &decoded, bits, 665).unwrap();
            assert_eq!(read(&path).unwrap().1, decoded);
            if ext == "wav" {
                let bytes = std::fs::read(&path).unwrap();
                for n in 0..bytes.len() {
                    assert!(decode_wav(&bytes[..n]).is_err());
                }
            }
            std::fs::remove_file(&path).unwrap();
        }
    }
    assert_ne!(
        quantize(&pcm, 16, 19).unwrap(),
        quantize(&pcm, 16, 20).unwrap()
    );
    assert!(quantize(&[[0., f32::INFINITY]], 16, 19).is_err());
}

#[test]
#[ignore = "requires FFmpeg with FLAC, MP3 and Vorbis"]
fn compressed_round_trips() {
    let pcm = tone(48000, 997., -14., 48000);
    for bits in [16, 24] {
        let source = test_path("lossless-source.wav");
        let path = test_path("compressed.flac");
        let reference = test_path("lossless-reference.wav");
        let expected = quantize(&pcm, bits, 23).unwrap();
        for rate in [48000, 192000] {
            write(&source, rate, &pcm, bits, 23).unwrap();
            // Independent encoder -> Alujo decoder, then the converse.
            for (input, output) in [(&source, &path), (&path, &reference)] {
                if input == &path {
                    write(&path, rate, &pcm, bits, 23).unwrap();
                }
                let mut command = std::process::Command::new("ffmpeg");
                command
                    .args(["-nostdin", "-v", "error", "-xerror", "-y", "-i"])
                    .arg(input);
                if output == &reference {
                    command.args(["-c:a", "pcm_f32le"]);
                }
                assert!(command.arg(output).status().unwrap().success());
                let (decoded_rate, decoded) = read(output).unwrap();
                assert_eq!(decoded_rate, rate);
                assert_eq!(decoded, expected);
            }
        }
        std::fs::remove_file(source).unwrap();
        std::fs::remove_file(reference).unwrap();
        std::fs::remove_file(path).unwrap();
    }
    let source = test_path("compressed.wav");
    write(&source, 48000, &pcm, 32, 0).unwrap();
    for ext in ["ogg", "mp3"] {
        let dst = test_path(&format!("compressed.{ext}"));
        assert!(
            std::process::Command::new("ffmpeg")
                .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(&source)
                .arg(&dst)
                .status()
                .unwrap()
                .success()
        );
        let (rate, decoded) = read(&dst).unwrap();
        assert_eq!(rate, 48000);
        assert!((46000..=51000).contains(&decoded.len()));
        assert!(magnitude(measure(rate, &decoded)["lufs_i"].as_f64().unwrap() + 14.) < 1.);
        std::fs::remove_file(dst).unwrap();
    }
    std::fs::remove_file(source).unwrap();
}

#[test]
fn signed_extremes_and_atomic_replacement() {
    let path = test_path("atomic.aiff");
    let pcm = [[-1., -1. / 8388608.], [1. / 8388608., 8388607. / 8388608.]];
    write(&path, 96000, &pcm, 24, 3).unwrap();
    assert_eq!(read(&path).unwrap().1, pcm);
    assert!(write(&path, 96000, &[[0., 0.]], 32, 0).is_err());
    assert_eq!(read(&path).unwrap().1, pcm);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn rejects_invalid_sizes_and_encodings() {
    let path = test_path("header.wav");
    write(&path, 44100, &[[0., 0.]], 32, 0).unwrap();
    let mut data = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    for i in [4, 16, 20, 22, 24, 32, 34, 40] {
        let mut changed = data.clone();
        changed[i..i + 4].fill(0xff);
        assert!(decode_wav(&changed).is_err(), "offset {i}");
    }
    data[44..48].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(decode_wav(&data).is_err());
}

#[test]
#[ignore = "requires FFmpeg"]
fn independent_pcm_decoders_agree() {
    for ext in ["wav", "rf64", "aiff", "flac"] {
        let path = test_path(&format!("interop.{ext}"));
        let pcm = tone(48000, 997., -14., 2048);
        write(&path, 48000, &pcm, 24, 0).unwrap();
        let output = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
            .arg(&path)
            .args(["-f", "f32le", "pipe:1"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let expected: Vec<_> = quantize(&pcm, 24, 0)
            .unwrap()
            .into_iter()
            .flatten()
            .flat_map(f32::to_le_bytes)
            .collect();
        assert_eq!(output.stdout.len(), expected.len());
        assert_eq!(output.stdout, expected);
        std::fs::remove_file(path).unwrap();
    }
}

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/audio/fixtures")
        .join(name)
}

#[test]
fn native_lossy_imports() {
    let (rate, mono) = read(&fixture("mono.mp3")).unwrap();
    assert_eq!(rate, 44100);
    assert_eq!(mono.len(), 8820);
    assert!(mono.iter().all(|f| f[0] == f[1]));
    let (rate, stereo) = read(&fixture("stereo.ogg")).unwrap();
    assert_eq!(rate, 48000);
    assert_eq!(stereo.len(), 12000);
    for (decoded, rate, channel, hz, expected) in [
        (&mono, 44100., 0, 997., 0.119),
        (&stereo, 48000., 0, 997., 0.2),
        (&stereo, 48000., 1, 619., 0.1),
    ] {
        let mut projection = [0., 0.];
        for (i, frame) in decoded.iter().enumerate() {
            let phase = 2. * PI * hz * i as f64 / rate;
            projection[0] += frame[channel] as f64 * sin(phase);
            projection[1] += frame[channel] as f64 * cos(phase);
        }
        let energy = (projection[0] * projection[0] + projection[1] * projection[1]) * 4.
            / (decoded.len() * decoded.len()) as f64;
        assert!(
            magnitude(energy - expected * expected) < 0.003,
            "{hz} Hz: {energy}"
        );
    }
}

#[test]
fn native_flac_boundaries_and_corruption() {
    let path = test_path("boundaries.flac");
    let mut signal = tone(48000, 997., -1., 16383);
    for (i, frame) in signal.iter_mut().enumerate() {
        frame[1] = ((i as i32 * 7919) % 65536 - 32768) as f32 / 32768.;
    }
    signal[0] = [-1., 1.];
    for (rate, n) in [
        (8000, 1),
        (44100, 15),
        (48000, 4096),
        (96000, 4097),
        (192000, 16383),
    ] {
        for bits in [16, 24] {
            write(&path, rate, &signal[..n], bits, 47).unwrap();
            let (actual_rate, actual) = read(&path).unwrap();
            assert_eq!(rate, actual_rate);
            assert_eq!(actual, quantize(&signal[..n], bits, 47).unwrap());
        }
    }
    let bytes = std::fs::read(&path).unwrap();
    assert!(write(&path, 48000, &signal, 32, 0).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    for cut in [1, 42, bytes.len() / 2, bytes.len() - 1] {
        std::fs::write(&path, &bytes[..cut]).unwrap();
        assert!(read(&path).is_err(), "cut at {cut}");
    }
    let mut bad_checksum = bytes.clone();
    bad_checksum[26] ^= 1;
    std::fs::write(&path, &bad_checksum).unwrap();
    assert!(read(&path).is_err());
    std::fs::remove_file(path).unwrap();
}

#[test]
#[ignore = "independent FFmpeg decoder for the bundled test signals"]
fn independent_lossy_decoders_agree() {
    for file in ["mono.mp3", "stereo.ogg"] {
        let path = fixture(file);
        let (_, decoded) = read(&path).unwrap();
        let output = std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(&path)
            .args(["-f", "f32le", "pipe:1"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let channels = if file.ends_with(".mp3") { 1 } else { 2 };
        let reference = output
            .stdout
            .chunks_exact(4)
            .map(|v| f32::from_le_bytes(v.try_into().unwrap()));
        let n = reference.len() / channels;
        let mut peak = 0.;
        let mut mse = 0.;
        for (index, v) in reference.take(decoded.len() * channels).enumerate() {
            let diff = (decoded[index / channels][index % channels] - v) as f64;
            peak = max(peak, magnitude(diff));
            mse += diff * diff;
        }
        let error = db(mse / (n.min(decoded.len()) * channels) as f64);
        eprintln!(
            "{file}: Alujo {} frames, FFmpeg {n}, max error {peak:.9}, RMS {error:.2} dBFS",
            decoded.len()
        );
        assert!(n.abs_diff(decoded.len()) <= 128 && peak < 0.0001 && error < -95.);
    }
}

#[test]
fn random_ranges_match_import_at_cache_boundaries_and_eof() {
    let pcm: Vec<_> = (0..62007)
        .map(|i| [(i % 251) as f32 / 256., -((i % 71) as f32) / 128.])
        .collect();
    for ext in ["wav", "rf64"] {
        for bits in [16, 24, 32] {
            let path = test_path(&format!("seek.{ext}"));
            write(&path, 48000, &pcm, bits, 41).unwrap();
            let (_, expected) = read(&path).unwrap();
            let mut src = ClipReader::open(&path).unwrap();
            assert_eq!((src.rate(), src.frames()), (48000, 62007));
            for (start, len) in [
                (9598, 9),
                (33595, 22),
                (60000, 4500),
                (12, 40000),
                (62007, 1),
                (0, 62007),
            ] {
                let mut block = vec![[42.; 2]; len];
                let n = src.read(start as u64, &mut block).unwrap();
                assert_eq!(n, len.min(expected.len() - start));
                assert_eq!(&block[..n], &expected[start..start + n]);
                assert!(block[n..].iter().all(|x| *x == [0.; 2]));
            }
            assert_eq!(src.read(u64::MAX, &mut [[1.; 2]]).unwrap(), 0);
            drop(src);
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[test]
fn invalid_and_truncated_mono_takes_fail_without_large_reads() {
    let path = test_path("take.wav");
    for frames in [1, u32::MAX as u64] {
        let mut bytes = vec![];
        take_header(&mut bytes, 48000, frames).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        assert!(ClipReader::open(&path).is_err());
        assert!(decode_wav(&bytes).is_err());
    }
    let mut bytes = vec![];
    take_header(&mut bytes, 48000, 1).unwrap();
    bytes.extend(f32::NAN.to_le_bytes());
    std::fs::write(&path, &bytes).unwrap();
    assert!(ClipReader::open(&path).is_err());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn independent_clip_cursors_match_memory() {
    // A correctness fixture with a shared backing file, not a disk throughput test.
    let path = test_path("cursors.wav");
    let pcm: Vec<_> = (0..48000)
        .map(|i| [i as f32 / 65536., -((i % 197) as f32) / 256.])
        .collect();
    write(&path, 48000, &pcm, 32, 0).unwrap();
    let mut readers: Vec<_> = (0..200).map(|_| ClipReader::open(&path).unwrap()).collect();
    let mut out = [[0.; 2]; 128];
    for base in [0, 9500, 33500, 47000, 8150] {
        for (i, reader) in readers.iter_mut().enumerate() {
            let start = base + i * 3;
            assert_eq!(reader.read(start as u64, &mut out).unwrap(), out.len());
            assert_eq!(out, pcm[start..start + 128]);
        }
    }
    drop(readers);
    std::fs::remove_file(path).unwrap();
}
