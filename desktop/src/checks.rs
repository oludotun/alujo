//! End-to-end keyboard, pointer, workspace and accessibility-tree checks.
//! Use a fresh directory. All commands go through the real engine child.
use super::*;
fn frame(
    app: &mut App,
    ctx: &Context,
    events: Vec<Event>,
) -> Vec<(accesskit::NodeId, accesskit::Node)> {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440., 900.))),
        events,
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| {
        app.shortcuts(ctx);
        app.shell(ui);
        app.dialogs(ctx);
    });
    output
        .platform_output
        .accesskit_update
        .expect("AccessKit tree")
        .nodes
}
fn key(app: &mut App, ctx: &Context, key: Key, m: Modifiers) {
    let event = |pressed| Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: m,
    };
    frame(app, ctx, vec![event(true)]);
    frame(app, ctx, vec![event(false)]);
}
fn wait(app: &mut App) {
    let start = Instant::now();
    loop {
        app.client.poll();
        assert!(app.client.error.is_none(), "{:?}", app.client.error);
        assert!(app.client.conflict.is_none());
        if app.client.connected && app.client.pending == 0 {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "{:?}",
            app.client.offline
        );
        std::thread::sleep(Duration::from_millis(4))
    }
}
pub fn run(dir: &Path) {
    assert!(!dir.exists(), "Use a fresh test folder.");
    let root = dir.join("song");
    drop(Store::create(&root, blank()).unwrap());
    let ctx = Context::default();
    style(&ctx);
    ctx.enable_accesskit();
    let mut app = App::new(root.clone(), Prefs::default());
    wait(&mut app);
    app.client.command(json!({"op":"volume","value":0.}));
    app.pick_track(&tracks(&app.client.project)[0]);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    key(&mut app, &ctx, Key::I, Modifiers::ALT);
    assert!(app.prefs.layout.inspector);
    let drag = |app: &mut App, x: f32, button: Option<bool>| {
        let pos = pos2(x, 350.);
        let mut events = vec![Event::PointerMoved(pos)];
        if let Some(pressed) = button {
            events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            })
        }
        frame(app, &ctx, events);
    };
    drag(&mut app, 1184., None);
    drag(&mut app, 1184., Some(true));
    drag(&mut app, 1112., None);
    drag(&mut app, 1112., Some(false));
    let width = app.prefs.layout.width;
    assert!((width - 328.).abs() < 4., "Expected width 328, got {width}");
    for visible in [true, false, true] {
        if app.prefs.layout.inspector != visible {
            key(&mut app, &ctx, Key::I, Modifiers::ALT)
        }
        app.prefs.save(dir).unwrap();
        let restored = Prefs::load(dir);
        assert_eq!(restored.layout.inspector, visible);
        assert_eq!(restored.layout.width, width);
        app.prefs = restored;
    }
    let before = app.client.project.clips.len();
    key(&mut app, &ctx, Key::Insert, Modifiers::NONE);
    wait(&mut app);
    assert_eq!(app.client.project.clips.len(), before + 1);
    let clip = app.clip.clone();
    for _ in 0..8 {
        key(&mut app, &ctx, Key::N, Modifiers::NONE);
        wait(&mut app);
    }
    let content = app.client.project.clips[&clip].content.clone();
    assert_eq!(app.client.project.contents[&content].notes.len(), 8);
    key(&mut app, &ctx, Key::F5, Modifiers::NONE);
    assert_eq!(app.prefs.layout.editor, Editor::Hidden);
    key(
        &mut app,
        &ctx,
        Key::D,
        Modifiers::COMMAND | Modifiers::SHIFT,
    );
    wait(&mut app);
    assert_eq!(app.client.project.clips[&app.clip].content, content);
    key(&mut app, &ctx, Key::U, Modifiers::COMMAND);
    wait(&mut app);
    assert_ne!(app.client.project.clips[&app.clip].content, content);
    println!(
        "Inspector drag and persistence, keyboard creation of a clip and eight notes, linking and unlinking passed"
    );
    let mut empty = 0;
    let mut seen = 0;
    let mut outputs = vec![];
    for tab in [
        Editor::Hidden,
        Editor::Rack,
        Editor::Piano,
        Editor::Devices,
        Editor::Mix,
        Editor::History,
        Editor::Structure,
        Editor::Automation,
        Editor::Diagnostics,
    ] {
        app.prefs.layout.editor = tab;
        app.prefs.layout.dock = if tab == Editor::Rack {
            Dock::Float
        } else {
            Dock::Full
        };
        for _ in 0..2 {
            frame(&mut app, &ctx, vec![]);
        }
        let nodes = frame(&mut app, &ctx, vec![]);
        let mut unnamed = 0;
        let mut controls = 0;
        for (_, node) in &nodes {
            if matches!(
                node.role(),
                Role::Button
                    | Role::TextInput
                    | Role::CheckBox
                    | Role::Slider
                    | Role::SpinButton
                    | Role::ComboBox
                    | Role::RadioButton
                    | Role::Switch
                    | Role::MenuItem
            ) {
                controls += 1;
                if node.label().unwrap_or_default().trim().is_empty()
                    && node.labelled_by().is_empty()
                    && node.children().iter().all(|id| {
                        !nodes.iter().any(|(k, n)| {
                            id == k && n.value().is_some_and(|s| !s.trim().is_empty())
                        })
                    })
                {
                    if unnamed < 8 {
                        println!(
                            "Missing {tab:?} {:?} {:?} {:?}",
                            node.role(),
                            node.bounds(),
                            node.value()
                        );
                    }
                    unnamed += 1
                }
            }
        }
        println!("{tab:?}   {controls} controls, {unnamed} unnamed");
        seen += controls;
        empty += unnamed;
        outputs.push(json!({"editor":format!("{tab:?}"),"controls":controls,"unnamed":unnamed}));
    }
    std::fs::write(
        dir.join("ui-audit.json"),
        serde_json::to_vec_pretty(&outputs).unwrap(),
    )
    .unwrap();
    assert!(seen > 100);
    assert_eq!(empty, 0);
}
