use super::*;
use alujo_studio::{audio, formats, model::Project, store::Store};

pub(super) fn scratch() -> PathBuf {
    std::env::temp_dir().join(format!("alujo-record-{:016x}", getrandom::u64().unwrap()))
}

fn signal(index: usize, channel: usize) -> f32 {
    ((index * 32 + channel) as f32) / 8388608.
}

fn numbered<const N: usize>(rate: u32) {
    let root = scratch();
    let armed: Vec<_> = (0..N).rev().collect();
    validate(rate, N, &armed).unwrap();
    let ring = Ring::<N>::new(Arc::default(), N, armed.clone(), rate as usize * 10);
    let mut files = disk::Takes::create(&root, "test driver", rate, &armed).unwrap();
    let mut index = 0;
    let total = rate as usize;
    for period in [1, 17, 127, 128, 441, 480, 1056].into_iter().cycle() {
        let end = (index + period).min(total);
        let block: Vec<_> = (index..end)
            .flat_map(|i| (0..N).map(move |ch| signal(i, ch)))
            .collect();
        let allocations = allocation_counter::measure(|| ring.push(&block));
        assert_eq!(allocations.count_total, 0);
        ring.drain(&mut files).unwrap();
        if index < total / 2 && end >= total / 2 {
            files.checkpoint().unwrap();
        }
        index = end;
        if end == total {
            break;
        }
    }
    ring.seal();
    ring.push(&[0f32; N]);
    assert!(ring.frames.is_empty());
    assert_eq!(ring.status.issue(), None);
    assert_eq!(ring.status.frames.load(Acquire), total as u64);
    let dir = files.finish(None).unwrap();
    for ch in 0..N {
        let path = dir.join(format!("input-{:02}.wav", ch + 1));
        let mut source = audio::ClipReader::open(&path).unwrap();
        assert_eq!((source.rate(), source.frames()), (rate, total as u64));
        let mut block = vec![[0.; 2]; total];
        assert_eq!(source.read(0, &mut block).unwrap(), total);
        for (i, &v) in block.iter().enumerate() {
            assert_eq!(v, [signal(i, ch); 2]);
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn variable_callbacks_route_32_inputs_at_48k() {
    numbered::<32>(48000);
}
#[test]
fn variable_callbacks_route_8_inputs_at_192k() {
    numbered::<8>(192000);
}

#[test]
fn punch_marks_follow_capture_even_when_the_writer_has_not_drained() {
    let ring = Ring::<2>::new(Arc::default(), 2, vec![0, 1], 512);
    let recorder = Recorder {
        rate: 48000,
        status: ring.status.clone(),
        worker: None,
    };
    ring.push(&[0f32; 256]);
    recorder.punch(100);
    ring.push(&[0f32; 512]);
    recorder.punch(120);
    assert_eq!(recorder.progress().0, 0);
    assert_eq!(recorder.marked(), Some([100, 128, 256]));
    ring.push(&[0f32; 512]);
    assert_eq!(ring.status.captured.load(Acquire), 512);
}
#[test]
fn capture_clock_is_monotonic_and_rejects_missing_anchors() {
    let a = clock_ns();
    std::thread::sleep(Duration::from_millis(2));
    assert!(a > 0 && clock_ns() > a);
    let s = serde_json::json!({"playing":true,"rate":48000,"callback_anchor":[0,1000],
        "buffer":128,"device":"fixture","device_ms":4.});
    assert!(Alignment::new(100, 48000, &s).is_none());
    for rate in [44100, 48000, 96000, 192000] {
        assert_eq!(
            elapsed_frames(a, a + 3_600_000_000_000, rate),
            3600 * i64::from(rate)
        );
        assert_eq!(
            elapsed_frames(a + 3_600_000_000_000, a, rate),
            -3600 * i64::from(rate)
        );
    }
}
#[test]
fn overflow_retains_only_a_contiguous_prefix_on_all_inputs() {
    let ring = Ring::<2>::new(Arc::default(), 3, vec![2, 0], 2);
    ring.push(&[1i16, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(ring.status.fault.load(Acquire), OVERFLOW);
    assert_eq!(ring.frames.pop(), Some([3. / 32768., 1. / 32768.]));
    ring.push(&[10i16, 11, 12]);
    assert_eq!(ring.frames.pop(), Some([6. / 32768., 4. / 32768.]));
    assert!(ring.frames.is_empty());
}

#[test]
fn reject_bad_routes_partial_frames_and_nonfinite_input() {
    for bad in [&[][..], &[1, 1], &[2]] {
        assert!(validate(48000, 2, bad).is_err());
    }
    for block in [&[0.1f32][..], &[f32::NAN, 0.]] {
        let ring = Ring::<1>::new(Arc::default(), 2, vec![0], 8);
        ring.push(block);
        assert!(ring.frames.is_empty());
        assert_eq!(ring.status.fault.load(Acquire), INVALID);
    }
    assert_eq!(disk::seconds_left(48000 * 4 * 32 * 120 - 1, 48000, 32), 119);
}

#[test]
fn checkpoint_opens_and_final_take_imports_and_replays() {
    let root = scratch();
    let mut store = Store::create(&root, Project::default()).unwrap();
    let mut takes = disk::Takes::create(&root, "simulated", 48000, &[1]).unwrap();
    let dir = std::fs::read_dir(root.join("recording"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let path = dir.join("input-02.wav");
    for _ in 0..15360 {
        takes.append(&[0.25]).unwrap();
    }
    takes.checkpoint().unwrap();
    assert_eq!(audio::read(&path).unwrap().1, vec![[0.25; 2]; 15360]);
    takes.append(&[-0.5]).unwrap();
    takes.finish(None).unwrap();
    let mut project = store.project.clone();
    let report = formats::import(&root, &mut project, &path).unwrap();
    store.imported(project, report).unwrap();
    drop(store);
    let store = Store::open(&root, true).unwrap();
    assert_eq!(store.project.clips.len(), 1);
    let asset = store.project.assets.values().next().unwrap();
    assert_eq!(asset.frames, 15361);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn interrupted_tail_is_excluded_from_import_and_range_reads() {
    let root = scratch();
    let mut files = disk::Takes::create(&root, "interrupted", 48000, &[0]).unwrap();
    for _ in 0..9600 {
        files.append(&[0.125]).unwrap();
    }
    files.checkpoint().unwrap();
    for _ in 0..142 {
        files.append(&[-0.375]).unwrap();
    }
    // BufWriter flushes more PCM on drop without advancing the RF64 lengths.
    drop(files);
    let dir = std::fs::read_dir(root.join("recording"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(!dir.join("result.json").exists());
    let path = dir.join("input-01.wav");
    assert_eq!(path.metadata().unwrap().len(), 80 + 9742 * 4);
    assert_eq!(audio::ClipReader::open(&path).unwrap().frames(), 9600);
    assert_eq!(audio::read(&path).unwrap().1, vec![[0.125; 2]; 9600]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn grouped_loop_commit_undo_replay_and_recovery() {
    let root = scratch();
    let mut store = Store::create(&root, Project::default()).unwrap();
    let mut files = disk::Takes::create(&root, "virtual", 48000, &[0, 2]).unwrap();
    for i in 0..9700 {
        files.append(&[signal(i, 0), signal(i, 2)]).unwrap();
    }
    files.checkpoint().unwrap();
    let marks = Punch::default();
    marks.mark(100, alujo_time::PPQ);
    marks.mark(580, alujo_time::PPQ + 100);
    marks.mark(700, alujo_time::PPQ + 200);
    let alignment = Alignment {
        frame: 12345,
        cycle: Some([0, 48000]),
        device: "output".into(),
        buffer: 256,
        shared_event_output: false,
        output_latency: 94,
    };
    files
        .timing(128, 73, marks.timing(), Some(&alignment), &[])
        .unwrap();
    assert!(sessions::list(&root).is_empty());
    drop(files);
    let id = sessions::list(&root)[0].id.clone();
    let session = &sessions::list(&root)[0];
    assert!(session.interrupted);
    assert_eq!(session.punch, Some([alujo_time::PPQ as u64, 100, 480]));
    let a = session.alignment.as_ref().unwrap();
    assert_eq!((a.frame, a.cycle, a.buffer), (12345, Some([0, 48000]), 256));
    let pos = sessions::Placement {
        at: alujo_time::PPQ,
        recovery: session.recovery.clone(),
        latency: 73,
        offset: 3,
        preroll: 100,
        length: 480,
        loops: true,
        ..Default::default()
    };
    sessions::commit(&mut store, &id, pos.clone(), 0).unwrap();
    assert_eq!(store.entries[1].ops[0]["op"], "record.commit");
    assert_eq!(store.project.clips.len(), 42);
    assert_eq!(store.project.clips.values().filter(|c| !c.mute).count(), 2);
    assert!(sessions::commit(&mut store, &id, pos, 1).is_err());
    for c in store.project.clips.values() {
        let a = c.audio.as_ref().unwrap();
        let content = &store.project.contents[&c.content];
        assert_eq!(content.start_frame, 100 + 480 * (a.take as usize - 1));
        assert_eq!(
            store
                .project
                .tempo_map()
                .unwrap()
                .frame_at(alujo_time::Tick(c.at))
                .0
                + i64::from(a.delay),
            23930
        );
    }
    drop(store);
    let mut store = Store::open(&root, true).unwrap();
    assert_eq!(store.project.clips.len(), 42);
    store
        .apply(
            serde_json::json!({"author":"desktop","base":1,"ops":[{"op":"history.undo"}]}),
            false,
        )
        .unwrap();
    assert!(store.project.clips.is_empty() && store.project.assets.is_empty());
    sessions::archive(&root, &id).unwrap();
    assert!(sessions::list(&root).is_empty());
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn kill_writer_child() {
    let Some(dir) = std::env::var_os("ALUJO_TEST_WRITER_DIR") else {
        return;
    };
    let root = std::path::Path::new(&dir);
    let mut f = disk::Takes::create(root, "kill", 48000, &[0, 1]).unwrap();
    for i in 0..9600 {
        f.append(&[signal(i, 0), signal(i, 1)]).unwrap();
    }
    f.checkpoint().unwrap();
    let tail = std::env::var("ALUJO_TEST_TAIL")
        .unwrap()
        .parse::<usize>()
        .unwrap();
    for i in 9600..9600 + tail {
        f.append(&[signal(i, 0), signal(i, 1)]).unwrap();
    }
    std::fs::write(root.join("ready"), []).unwrap();
    thread::sleep(Duration::from_secs(10));
}

#[test]
#[ignore = "force-terminates 200 disposable writer children"]
fn kill_recovery_200() {
    for _ in 0..200 {
        interrupt_writer();
    }
}
fn interrupt_writer() {
    let root = scratch();
    let tail = getrandom::u64().unwrap() % 9600;
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "recording::tests::kill_writer_child"])
        .env("ALUJO_TEST_WRITER_DIR", &root)
        .env("ALUJO_TEST_TAIL", tail.to_string())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !root.join("ready").exists() {
        assert!(start.elapsed() < Duration::from_secs(8) && child.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(3));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let session = sessions::list(&root).pop().unwrap();
    assert!(session.interrupted);
    assert_eq!(session.frames, 9600);
    assert!(9600 + tail - session.frames <= 12000);
    for ch in 0..2 {
        let path = root
            .join("recording")
            .join(&session.id)
            .join(format!("input-0{}.wav", ch + 1));
        let (_, pcm) = audio::read(&path).unwrap();
        for (i, v) in pcm.iter().enumerate() {
            assert_eq!(*v, [signal(i, ch); 2]);
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// Produce continuously while the consumer rotates files, verifies the previous
/// take, edits a separate track and interrupts independent writer processes.
fn endurance_segment<const N: usize>(
    root: &Path,
    store: &mut Store,
    log: &mut std::fs::File,
    rate: usize,
    seconds: usize,
    rotate: usize,
) {
    use std::io::Write;
    let armed: Vec<_> = (0..N).collect();
    let ring = Arc::new(Ring::<N>::new(Arc::default(), N, armed.clone(), rate * 10));
    let input = ring.clone();
    let mut files = disk::Takes::create(root, "numbered", rate as u32, &armed).unwrap();
    let clock = Instant::now();
    let producer = thread::spawn(move || {
        let mut block = vec![0f32; N * rate / 100];
        for period in 0..seconds * 100 {
            let head = period * rate / 100;
            for (j, s) in block.iter_mut().enumerate() {
                *s = signal((head + j / N) % 262144, j % N);
            }
            thread::sleep(
                Duration::from_millis((period as u64 + 1) * 10).saturating_sub(clock.elapsed()),
            );
            input.push(&block);
            assert_eq!(input.status.issue(), None);
        }
    });
    let mut start = 0;
    let mut last = Instant::now();
    let mut interrupts = 0;
    let mut edits = 0;
    loop {
        ring.drain(&mut files).unwrap();
        let end = ring.status.frames.load(Acquire) as usize;
        assert!(!producer.is_finished() || end == seconds * rate || !ring.frames.is_empty());
        if last.elapsed() >= Duration::from_millis(200) {
            assert!(files.checkpoint().unwrap() >= 120);
            last = Instant::now();
        }
        if end - start >= rotate * rate || end == seconds * rate {
            let folder = files.finish(None).unwrap();
            let done = end == seconds * rate;
            let next = (!done)
                .then(|| disk::Takes::create(root, "numbered", rate as u32, &armed).unwrap());
            let mut buf = vec![[0.; 2]; 8192];
            for ch in 0..N {
                let mut reader =
                    audio::ClipReader::open(&folder.join(format!("input-{:02}.wav", ch + 1)))
                        .unwrap();
                assert_eq!(reader.frames() as usize, end - start);
                let mut i = start;
                while i < end {
                    let n = reader.read((i - start) as u64, &mut buf).unwrap();
                    assert!(n > 0);
                    for &s in &buf[..n] {
                        assert_eq!(s, [signal(i % 262144, ch); 2], "channel {ch}, frame {i}");
                        i += 1;
                    }
                }
            }
            std::fs::remove_dir_all(folder).unwrap();
            writeln!(log,"{}",serde_json::json!({"channels":N,"rate":rate,"frames_verified":end,
                "seconds":clock.elapsed().as_secs_f64(),"edits":edits,"interrupts":interrupts,"final":false})).unwrap();
            log.sync_data().unwrap();
            let Some(f) = next else { break };
            files = f;
            start = end;
        }
        if end >= edits * rotate * rate + rate / 2 {
            store
                .apply(
                    serde_json::json!({"author":"desktop","ops":[{"op":"track.update",
                "id":"trk_test","value":{"gain_db":-1-(edits%10) as i32}}]}),
                    false,
                )
                .unwrap();
            edits += 1;
            if edits % 10 == 1 {
                interrupt_writer();
                interrupts += 1;
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    producer.join().unwrap();
    assert!(edits > 0 && interrupts > 0);
    assert_eq!(ring.status.issue(), None);
}

#[test]
#[ignore = "requires ALUJO_PHASE3_SOAK pointing to a new test folder"]
fn endurance() {
    use std::io::Write;
    let Some(dest) = std::env::var_os("ALUJO_PHASE3_SOAK") else {
        return;
    };
    let root = PathBuf::from(dest);
    std::fs::create_dir(&root).unwrap();
    let mut log = std::fs::File::create_new(root.join("progress.jsonl")).unwrap();
    let mut p = Project::default();
    p.tracks.insert("trk_test".into(), Default::default());
    let mut store = Store::create(&root.join("edits"), p).unwrap();
    let smoke = std::env::var_os("ALUJO_PHASE3_SMOKE").is_some();
    endurance_segment::<16>(
        &root,
        &mut store,
        &mut log,
        48000,
        if smoke { 4 } else { 3600 },
        if smoke { 2 } else { 15 },
    );
    endurance_segment::<1>(
        &root,
        &mut store,
        &mut log,
        48000,
        if smoke { 3 } else { 39600 },
        if smoke { 1 } else { 60 },
    );
    let hash = store.project.hash();
    drop(store);
    let check = Store::open(&root.join("edits"), true).unwrap();
    assert_eq!(check.project.hash(), hash);
    writeln!(
        log,
        "{}",
        serde_json::json!({"smoke":smoke,"revision":check.revision(),"final":true})
    )
    .unwrap();
    log.sync_all().unwrap();
}

#[test]
fn invalid_timing_metadata_cannot_overflow_placement() {
    let root = scratch();
    let mut files = disk::Takes::create(&root, "test", 48000, &[0]).unwrap();
    files.append(&[0.125]).unwrap();
    let a = Alignment {
        frame: 0,
        device: "output".into(),
        buffer: 128,
        shared_event_output: false,
        output_latency: i64::MAX,
        cycle: Some([0, 100]),
    };
    files.timing(128, u64::MAX, None, Some(&a), &[]).unwrap();
    files.finish(None).unwrap();
    let s = sessions::list(&root).pop().unwrap();
    assert!(s.alignment.is_none());
    assert_eq!(s.latency, 0);
    let mut pos = sessions::Placement {
        latency: i64::MAX,
        ..Default::default()
    };
    assert!(!pos.follow(&a, &Project::default().tempo_map().unwrap(), 48000, true));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn separate_callbacks_align_to_samples_and_loop_boundaries() {
    let map = Project::default().tempo_map().unwrap();
    let mut status = serde_json::json!({"playing":true,"rate":48000,"callback_anchor":[1_000_000_000,24007],
        "buffer":128,"device":"fixture","device_ms":4.,"queue_ms":40.});
    let a = Alignment::new(990_000_000, 48000, &status).unwrap();
    assert_eq!(a.frame, 23527);
    assert_eq!(a.output_latency, 192);
    let mut pos = sessions::Placement {
        latency: 327,
        ..Default::default()
    };
    assert!(pos.follow(&a, &map, 48000, false));
    assert_eq!(
        map.frame_at(alujo_time::Tick(pos.at)).0 + pos.offset - pos.latency,
        23200
    );
    assert!(Alignment::new(1, 48000, &status).is_none());
    assert!(Alignment::new(990_000_000, 44100, &status).is_none());
    status["loop"] = true.into();
    status["cycle"] = serde_json::json!([24000, 48000]);
    let a = Alignment::new(990_000_000, 48000, &status).unwrap();
    assert_eq!(a.frame, 47527);
    assert!(!pos.follow(&a, &map, 24799, true));
    assert!(pos.follow(&a, &map, 48000, true));
    assert_eq!((pos.preroll, pos.length, pos.loops), (800, 24000, true));
    assert_eq!(
        map.frame_at(alujo_time::Tick(pos.at)).0 + pos.offset - pos.latency,
        24000
    );
}
