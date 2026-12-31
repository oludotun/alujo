//! Drive the Devices panel while its real background scanner is working.
//! Run the desktop test executable beside the packaged host in a private folder.
use super::*;
use std::fs;

fn frame(
    panel: &mut Panel,
    ctx: &Context,
    events: Vec<Event>,
) -> Vec<(accesskit::NodeId, accesskit::Node)> {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
        events,
        ..Default::default()
    };
    ctx.run_ui(input, |ui| {
        panel.browse(ui);
    })
    .platform_output
    .accesskit_update
    .unwrap()
    .nodes
}

#[test]
#[ignore = "requires private settings, packaged host beside test exe and pinned gain/crash fixtures"]
fn scan_while_filtering() {
    let dir = PathBuf::from(std::env::var_os("ALUJO_HOME").unwrap());
    let trusted = PathBuf::from(std::env::var_os("ALUJO_FIXTURES").unwrap());
    assert!(!dir.exists());
    let inputs = dir.join("inputs");
    fs::create_dir_all(&inputs).unwrap();
    for i in 0..500 {
        let fixture = if i % 20 == 0 {
            "crash.vst3"
        } else {
            "gain.vst3"
        };
        fs::hard_link(trusted.join(fixture), inputs.join(format!("test-{i}.vst3"))).unwrap();
    }
    let ctx = Context::default();
    ctx.enable_accesskit();
    style(&ctx);
    let mut p = Panel::load();
    assert!(p.db.is_empty());
    for header in [true, false] {
        for _ in 0..4 {
            frame(&mut p, &ctx, vec![]);
        }
        let pos = frame(&mut p, &ctx, vec![])
            .iter()
            .find_map(|(_, n)| {
                let target = if header {
                    n.label() == Some("Plug-ins  ·  CLAP / VST3")
                } else {
                    n.role() == accesskit::Role::TextInput
                };
                let b = n.bounds()?;
                target.then(|| pos2(((b.x0 + b.x1) / 2.) as f32, ((b.y0 + b.y1) / 2.) as f32))
            })
            .expect("browser heading or text field");
        for state in [None, Some(true), Some(false)] {
            let mut events = vec![Event::PointerMoved(pos)];
            if let Some(pressed) = state {
                events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            frame(&mut p, &ctx, events);
        }
    }
    let start = Instant::now();
    p.scan(vec![inputs], false);
    let mut typed = 0;
    let mut timings = vec![];
    let mut updates = 0;
    while let Some(rx) = p.rx.as_ref() {
        assert!(start.elapsed() < Duration::from_secs(180));
        let t = Instant::now();
        assert!(!p.busy());
        match rx.try_recv() {
            Ok(Update::Entry(e)) => p.install(e, true),
            Ok(Update::Message(s)) => p.message = s,
            Err(mpsc::TryRecvError::Empty) => (),
            Err(mpsc::TryRecvError::Disconnected) => break,
            _ => panic!("unexpected edit"),
        }
        let mut events = vec![];
        if typed < 4 && p.db.len() >= 50 + typed * 125 {
            events.push(Event::Text("gain"[typed..typed + 1].to_string()));
            typed += 1;
        }
        let nodes = frame(&mut p, &ctx, events);
        assert_eq!(p.filter, &"gain"[..typed]);
        if nodes
            .iter()
            .any(|(_, n)| n.label().is_some_and(|s| s.starts_with("+ Gain")))
        {
            updates += 1;
        }
        timings.push(t.elapsed().as_micros());
        thread::sleep(Duration::from_millis(32));
    }
    assert_eq!(p.message, "500 files · 25 blocked · 0 unreadable");
    assert_eq!(p.db.len(), 500);
    assert_eq!(p.db.values().filter(|e| e.blocked.is_some()).count(), 25);
    assert!(updates >= 400 && typed == 4);
    let reload = Panel::load();
    assert_eq!(reload.db.len(), 500);
    assert_eq!(
        reload.db.values().filter(|e| e.blocked.is_some()).count(),
        25
    );
    timings.sort_unstable();
    println!(
        "{} frames, {updates} with gain controls, p99 {} us, max {} us, elapsed {:.2} s",
        timings.len(),
        timings[timings.len() * 99 / 100],
        timings.last().unwrap(),
        start.elapsed().as_secs_f64()
    );
}
