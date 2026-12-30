//! Entirely generated parser fixtures. No external sample library or music.
use super::*;
use alujo_time::PPQ;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().canonicalize().unwrap();
        let path = base.join(format!(
            "alujo-format-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        if self.0.parent() == std::env::temp_dir().canonicalize().ok().as_deref()
            && !self.0.is_symlink()
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn smf() -> Vec<u8> {
    let track = [
        0, 255, 3, 4, b'T', b'e', b's', b't', 0, 255, 0x51, 3, 0x09, 0x27,
        0xc0, // 600,000 µs per beat
        0, 255, 0x58, 4, 3, 2, 24, 8, 0, 255, 0x59, 2, 0xff, 1, 0, 255, 6, 1, b'A', 0, 0xc2, 42, 0,
        0xb2, 1, 71, 0, 0x92, 60, 100, 0, 64, 80, // running status
        0x83, 0x60, 60, 0, // one beat, running note-on with velocity zero
        0, 0x82, 64, 50, 0, 255, 47, 0,
    ];
    let mut buf = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk".to_vec();
    buf.extend((track.len() as u32).to_be_bytes());
    buf.extend(track);
    buf
}

#[test]
fn midi_import_export_and_diagnostics() -> Result<()> {
    let tmp = Scratch::new();
    let root = &tmp.0;
    let path = root.join("test.mid");
    fs::write(&path, smf())?;
    let mut p = Project::default();
    let report = import(root, &mut p, &path)?;
    assert_eq!(report["ignored"], json!({"program change":1}));
    assert_eq!(
        fs::read(root.join(report["original"].as_str().unwrap()))?,
        smf()
    );
    assert_eq!(p.tempo[0].bpm.as_bpm(), 100.);
    assert_eq!(p.meter[0].numerator, 3);
    assert_eq!((p.keys[0].tonic, p.keys[0].scale.as_str()), (2, "minor"));
    assert_eq!(p.markers.values().next().unwrap().name, "A");
    let c = p.contents.values().next().unwrap();
    assert_eq!(c.cc["1"][0].value, 71. / 127.);
    assert_eq!(c.notes.len(), 2);
    for n in c.notes.values() {
        assert_eq!(n.at, 0);
        assert_eq!(n.length, PPQ);
        assert_eq!(
            n.release_velocity,
            if n.key == 60 { 0. } else { 50. / 127. }
        );
    }
    let target = root.join("saved.mid");
    midi(&p, &target)?;
    assert_eq!(fs::read(&target)?[9], 0);
    let mut q = Project::default();
    let report = import(root, &mut q, &target)?;
    assert_eq!(report["ignored"], json!({}));
    assert_eq!(q.tempo, p.tempo);
    assert_eq!(q.keys, p.keys);
    assert_eq!(q.meter, p.meter);
    let notes = |p: &Project| {
        p.contents
            .values()
            .flat_map(|c| c.notes.values())
            .map(|n| ((n.at, n.key), (n.length, n.velocity, n.release_velocity)))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(notes(&q), notes(&p));
    let clip = q.clips.values_mut().next().unwrap();
    clip.at = PPQ;
    clip.length = 3 * PPQ;
    clip.loop_ticks = Some(PPQ);
    clip.transpose = 12;
    let c = clip.content.clone();
    q.tracks.insert("trk_second".into(), Track::default());
    q.clips.insert(
        "clp_second".into(),
        Clip {
            track: "trk_second".into(),
            content: c,
            ..Default::default()
        },
    );
    let second = root.join("second.mid");
    midi(&q, &second)?;
    assert_eq!(fs::read(&second)?[9], 1);
    let mut multi = Project::default();
    import(root, &mut multi, &second)?;
    assert_eq!(multi.tracks.len(), 2);
    let expanded = notes(&multi);
    assert_eq!(expanded.len(), 8);
    assert_eq!(expanded[&(3 * PPQ, 72)].0, PPQ);
    assert_eq!(expanded[&(0, 64)].1, 80. / 127.);
    Ok(())
}

#[test]
fn audio_is_resampled_hashed_and_deduplicated() -> Result<()> {
    let tmp = Scratch::new();
    let root = &tmp.0;
    let path = root.join("source.wav");
    let mut source = vec![[0.; 2]; 2400];
    source[100] = [0.5, -0.5];
    audio::write(&path, 24000, &source, 32, 0)?;
    let mut p = Project::default();
    let report = import(root, &mut p, &path)?;
    let hash = report["assets"][0].as_str().unwrap();
    let (rate, pcm) = audio::read(&root.join(format!("assets/{hash}.wav")))?;
    assert_eq!((rate, pcm.len()), (48000, 4800));
    assert_eq!(pcm_hash(rate, &pcm).to_string(), hash);
    assert_eq!(p.end_tick(), PPQ / 5);
    import(root, &mut p, &path)?;
    assert_eq!(p.assets.len(), 1);
    assert_eq!(p.clips.len(), 2);
    Ok(())
}

// A single synthetic held note with caller-selected key and velocity.
// Exercise the actual sampler, including velocity selection and loop points.
fn audition(root: &Path, p: &Project, key: u8, velocity: u8, times: usize) -> Result<Vec<Stereo>> {
    let mut p = p.clone();
    let track = p.tracks.keys().next().unwrap().clone();
    let mut data = Content::default();
    for i in 0..times {
        data.notes.insert(
            format!("not_{i}"),
            Note {
                at: i as i64 * PPQ / 4,
                key,
                length: PPQ / 8,
                velocity: f64::from(velocity) / 127.,
                ..Default::default()
            },
        );
    }
    p.contents.insert("cnt_trigger".into(), data);
    p.clips.insert(
        "clp_trigger".into(),
        Clip {
            track,
            content: "cnt_trigger".into(),
            length: times as i64 * PPQ / 4,
            ..Default::default()
        },
    );
    p.validate()?;
    Ok(crate::engine::render(&p, root, false)?.master)
}

#[test]
fn sfz_scopes_paths_and_diagnostics() -> Result<()> {
    let tmp = Scratch::new();
    let root = &tmp.0;
    let source = root.join("sub");
    fs::create_dir(&source)?;
    let path = root.join("bank.sfz");
    audio::write(&source.join("soft key.wav"), 24000, &[[0.2; 2]; 512], 32, 0)?;
    fs::write(&path,br#"
        <control> default_path=sub/
        <global> volume=-6 ampeg_attack=0.001 ampeg_release=0.25 omitted=1
        <group> key=C4 lovel=1 hivel=100 seq_length=2
        <region> sample=soft key.wav seq_position=1
        <region> sample="soft key.wav" tune=12 volume=-12 seq_position=2 unhandled=99
        <group> lokey=61 hikey=75
        <region> sample=soft key.wav pitch_keycenter=C#4 loop_mode=loop_sustain loop_start=8 loop_end=255
        "#)?;
    let mut p = Project::default();
    let report = import(root, &mut p, &path)?;
    assert_eq!(report["ignored"], json!({"omitted":1,"unhandled":1}));
    assert_eq!(report["regions"], 3);
    assert_eq!(p.assets.len(), 1);
    let r = &p.devices.values().next().unwrap().regions;
    assert_eq!(
        (r[0].lo, r[0].hi, r[0].root, r[0].vel_hi),
        (60, 60, 60, 100)
    );
    assert_eq!(r[1].tune, 12.);
    assert_eq!(r[1].round_robin, 2);
    assert_eq!(
        (r[2].lo, r[2].hi, r[2].root, r[2].vel_hi),
        (61, 75, 61, 127)
    );
    assert!(r[2].loop_sustain);
    assert_eq!((r[2].loop_start, r[2].loop_end), (Some(16), Some(512)));
    for region in r {
        assert_eq!((region.attack_ms, region.release_ms), (1., 250.));
    }
    assert_eq!((r[0].gain_db, r[1].gain_db, r[2].gain_db), (-6., -12., -6.));
    let pcm = audition(root, &p, 60, 90, 2)?;
    // The two sequence positions use the same sample with a 6 dB level change.
    assert!(pcm[400][0] > 0.01 && (1.97..2.02).contains(&(pcm[400][0] / pcm[6400][0])));
    assert!(
        audition(root, &p, 60, 110, 1)?
            .iter()
            .flatten()
            .all(|v| *v == 0.)
    );
    let looped = audition(root, &p, 61, 100, 1)?;
    assert!(looped[2000][0] > 0.01);
    assert_eq!(looped[5000], [0., 0.]);
    for invalid in [
        "../bad.wav",
        r"..\outside.wav",
        r"C:\bad.wav",
        "/etc/path.wav",
        "http:bad.wav",
    ] {
        fs::write(&path, format!("<region> sample={invalid}"))?;
        let before = p.hash();
        let err = import(root, &mut p, &path).unwrap_err();
        assert_eq!(err.code, "E_PERMISSION");
        assert_eq!(p.hash(), before);
    }
    Ok(())
}

fn riff(id: &[u8; 4], data: Vec<u8>) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    if !out.len().is_multiple_of(2) {
        out.push(0);
    }
    out
}

fn bank() -> Vec<u8> {
    let list = |tag: &[u8; 4], chunks: Vec<Vec<u8>>| {
        let mut body = tag.to_vec();
        body.extend(chunks.concat());
        riff(b"LIST", body)
    };
    let table = |tag: &[u8; 4], values: &[u16]| {
        riff(tag, values.iter().flat_map(|v| v.to_le_bytes()).collect())
    };
    let mut phdr = vec![0; 38 * 2];
    phdr[..4].copy_from_slice(b"Test");
    phdr[20] = 3;
    phdr[38..41].copy_from_slice(b"EOP");
    phdr[38 + 24] = 2;
    let mut inst = vec![0; 22 * 2];
    inst[..4].copy_from_slice(b"Keys");
    inst[22..25].copy_from_slice(b"EOI");
    inst[22 + 20] = 3;
    let mut shdr = vec![0; 46 * 3];
    let mut smpl = Vec::new();
    for (j, amplitude) in [8192_i16, -8192].into_iter().enumerate() {
        let start = j as u32 * 558;
        let head = &mut shdr[j * 46..][..46];
        head[0] = b'A' + j as u8;
        for (i, v) in [start, start + 512, start + 64, start + 448, 48000]
            .into_iter()
            .enumerate()
        {
            head[20 + 4 * i..24 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        head[40] = 60;
        head[44] = 1;
        for _ in 0..512 {
            smpl.extend(amplitude.to_le_bytes());
        }
        smpl.extend([0; 92]);
    }
    shdr[92..95].copy_from_slice(b"EOS");
    let info = list(
        b"INFO",
        vec![
            table(b"ifil", &[2, 4]),
            riff(b"isng", b"EMU8000\0".to_vec()),
            riff(b"INAM", b"Test\0\0".to_vec()),
        ],
    );
    let samples = list(b"sdta", vec![riff(b"smpl", smpl)]);
    let ranges = |a: u8, b: u8| u16::from_le_bytes([a, b]);
    let meta = list(
        b"pdta",
        vec![
            riff(b"phdr", phdr),
            table(b"pbag", &[0, 0, 1, 0, 3, 0]),
            table(b"pmod", &[0; 5]),
            table(b"pgen", &[48, 30, 43, ranges(50, 70), 41, 0, 0, 0]),
            riff(b"inst", inst),
            table(b"ibag", &[0, 0, 1, 1, 5, 1, 9, 1]),
            table(b"imod", &[129, 52, 50, 0, 0, 0, 0, 0, 0, 0]),
            table(
                b"igen",
                &[
                    48,
                    30,
                    43,
                    ranges(48, 62),
                    44,
                    ranges(1, 63),
                    54,
                    1,
                    53,
                    0,
                    43,
                    ranges(60, 72),
                    44,
                    ranges(64, 127),
                    54,
                    3,
                    53,
                    1,
                    0,
                    0,
                ],
            ),
            riff(b"shdr", shdr),
        ],
    );
    riff(b"RIFF", [b"sfbk".to_vec(), info, samples, meta].concat())
}

#[test]
fn sf2_preset_instrument_intersection_and_pcm() -> Result<()> {
    let tmp = Scratch::new();
    let root = &tmp.0;
    let path = root.join("keys.sf2");
    fs::write(&path, bank())?;
    let mut p = Project::default();
    let report = import(root, &mut p, &path)?;
    assert_eq!(report["ignored"], json!({}));
    assert_eq!(report["regions"], 2);
    assert_eq!(p.assets.len(), 2);
    let r = &p.devices.values().next().unwrap().regions;
    assert_eq!(
        (r[0].lo, r[0].hi, r[0].vel_lo, r[0].vel_hi),
        (50, 62, 1, 63)
    );
    assert_eq!(
        (r[1].lo, r[1].hi, r[1].vel_lo, r[1].vel_hi),
        (60, 70, 64, 127)
    );
    for (i, v) in r.iter().enumerate() {
        assert_eq!(v.gain_db, -6.);
        assert_eq!(v.wheel_tune, 50.);
        assert_eq!(v.loop_start, Some(64));
        assert_eq!(v.loop_end, Some(448));
        assert_eq!(v.loop_sustain, i == 1);
        let (_, pcm) = audio::read(&root.join(format!("assets/{}.wav", v.asset)))?;
        assert_eq!(pcm, vec![[if i == 0 { 0.25 } else { -0.25 }; 2]; 512]);
    }
    // Both regions loop well beyond their 512-frame samples. Their opposite
    // polarities distinguish the two sides of the velocity split.
    for (key, velocity, sign) in [(50, 1, 1.), (60, 63, 1.), (60, 64, -1.), (70, 127, -1.)] {
        let pcm = audition(root, &p, key, velocity, 1)?;
        assert!(pcm[2048][0] * sign > 0.0001, "{key} {velocity}");
    }
    for (key, velocity) in [(49, 63), (71, 127), (61, 0), (69, 10)] {
        assert!(
            audition(root, &p, key, velocity, 1)?
                .iter()
                .flatten()
                .all(|x| *x == 0.)
        );
    }
    Ok(())
}

#[test]
fn truncated_and_malformed_inputs() {
    let mut m = smf();
    let mut font = bank();
    for n in 0..m.len() {
        assert!(midi::parse(&m[..n], &mut Report::default()).is_err());
    }
    for n in 0..font.len() {
        assert!(sf2::parse(&font[..n], &mut Report::default()).is_err());
    }
    for b in [&mut m, &mut font] {
        for i in 0..b.len() {
            b[i] ^= 0xff;
            exercise_loaders(b);
            b[i] ^= 0xff;
        }
    }
    for bad in [
        "<region>key=z sample=x",
        "<region>sample=x lovel=129",
        "<region>sample=x tune=inf",
        "<region>",
        "<region>sample=\"x",
        "<region>sample=x seq_length=2 seq_position=3",
    ] {
        assert!(sfz::parse(bad.as_bytes(), &mut Report::default()).is_err());
    }
}

#[test]
fn cache_shares_pcm_and_collect_detaches_without_changing_the_song() -> Result<()> {
    let tmp = Scratch::new();
    let a = tmp.0.join("a");
    let b = tmp.0.join("b");
    let shared = tmp.0.join("user-cache");
    let input = tmp.0.join("source.wav");
    audio::write(&input, 48000, &[[0.25, -0.25]; 256], 32, 0)?;
    let source_bytes = fs::read(&input)?;
    let mut first = Project::default();
    let mut second = Project::default();
    let report = import_with_cache(&a, &mut first, &input, Some(&shared))?;
    import_with_cache(&b, &mut second, &input, Some(&shared))?;
    let name = format!("{}.wav", report["assets"][0].as_str().unwrap());
    let one = a.join("assets").join(&name);
    let two = b.join("assets").join(&name);
    let cached = shared.join(&name);
    assert_eq!(fs::read_dir(&shared)?.count(), 1);
    let size = cached.metadata()?.len();
    // Probe link identity portably using a temporary extra byte in the isolated
    // fixture. The external source and retained original must stay untouched.
    let probe = |one_expected| -> Result<()> {
        let mut file = fs::File::options().append(true).open(&cached)?;
        file.write_all(&[0])?;
        drop(file);
        assert_eq!(one.metadata()?.len(), one_expected);
        assert_eq!(two.metadata()?.len(), size + 1);
        assert_eq!(fs::read(&input)?, source_bytes);
        assert_eq!(
            fs::read(a.join(report["original"].as_str().unwrap()))?,
            source_bytes
        );
        fs::File::options()
            .write(true)
            .open(&cached)?
            .set_len(size)?;
        Ok(())
    };
    probe(size + 1)?;
    let identity = first.hash();
    let summary = cache::collect_with_cache(&a, &first, Some(&shared))?;
    assert_eq!(
        summary,
        json!({"assets":1,"originals":1,"restored":0,"bytes":size})
    );
    assert_eq!(first.hash(), identity);
    probe(size)?;
    fs::remove_file(&cached)?;
    fs::remove_file(&input)?;
    let moved = tmp.0.join("moved");
    fs::rename(&a, &moved)?;
    assert_eq!(collect(&moved, &first)?["assets"], 1);
    assert_eq!(collect(&b, &second)?["assets"], 1);
    let pcm = crate::engine::render(&first, &moved, false)?.master;
    assert_eq!(pcm, crate::engine::render(&second, &b, false)?.master);
    assert!(pcm.iter().flatten().any(|v| *v != 0.));
    Ok(())
}

#[test]
fn collect_restores_only_missing_verified_assets() -> Result<()> {
    let tmp = Scratch::new();
    let root = tmp.0.join("song");
    let shared = tmp.0.join("cache");
    let input = tmp.0.join("test.wav");
    audio::write(&input, 48000, &[[0.125; 2]; 256], 32, 0)?;
    let mut p = Project::default();
    let report = import_with_cache(&root, &mut p, &input, Some(&shared))?;
    let name = format!("{}.wav", report["assets"][0].as_str().unwrap());
    let cached = shared.join(&name);
    let local = root.join("assets").join(&name);
    let good = fs::read(&cached)?;
    fs::remove_file(&local)?;
    assert_eq!(collect(&root, &p).unwrap_err().code, "E_ASSET_MISSING");
    assert_eq!(
        cache::collect_with_cache(&root, &p, Some(&shared))?["restored"],
        1
    );
    assert_eq!(fs::read(&local)?, good);
    audio::write(&local, 48000, &[[0.; 2]; 256], 32, 0)?;
    let changed = fs::read(&local)?;
    assert_eq!(
        cache::collect_with_cache(&root, &p, Some(&shared))
            .unwrap_err()
            .code,
        "E_CONFLICT"
    );
    assert_eq!(fs::read(&local)?, changed);
    assert_eq!(fs::read(&cached)?, good);
    fs::remove_file(&local)?;
    fs::write(&cached, &changed)?;
    assert_eq!(
        cache::collect_with_cache(&root, &p, Some(&shared))
            .unwrap_err()
            .code,
        "E_CONFLICT"
    );
    assert!(!local.exists());
    assert_eq!(fs::read_dir(root.join("assets"))?.count(), 0);
    // A bad shared entry cannot poison a new import or be overwritten by it.
    import_with_cache(&root, &mut p, &input, Some(&shared))?;
    assert_eq!(fs::read(&local)?, good);
    assert_eq!(fs::read(&cached)?, changed);
    Ok(())
}

#[test]
fn unavailable_cache_and_invalid_original_paths() -> Result<()> {
    let tmp = Scratch::new();
    let root = tmp.0.join("song");
    let blocked = tmp.0.join("not-a-directory");
    fs::write(&blocked, b"untouched")?;
    let input = tmp.0.join("source.wav");
    audio::write(&input, 48000, &[[0.125; 2]; 256], 32, 0)?;
    let mut p = Project::default();
    let report = import_with_cache(&root, &mut p, &input, Some(&blocked))?;
    assert_eq!(fs::read(&blocked)?, b"untouched");
    assert_eq!(collect(&root, &p)?["originals"], 1);
    let mut traversal = p.clone();
    traversal.assets.values_mut().next().unwrap().original = "originals/../../source.wav".into();
    assert_eq!(collect(&root, &traversal).unwrap_err().code, "E_VERIFY");
    fs::write(root.join(report["original"].as_str().unwrap()), b"altered")?;
    assert_eq!(collect(&root, &p).unwrap_err().code, "E_VERIFY");
    Ok(())
}
