//! Exercise the installed command boundary, not an in-process imitation.
use alujo_cli::access::{TOKEN_ENV, manage};
use alujo_desktop::shared::Client;
use alujo_studio::{
    model::{Project, Track},
    store::Store,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const EXE: &str = env!("CARGO_BIN_EXE_alujo-desktop");
fn fixture(label: &str) -> PathBuf {
    locked_fixture(label).0
}

fn locked_fixture(label: &str) -> (PathBuf, Store) {
    let root = std::env::temp_dir().join(format!(
        "alujo-desktop-{label}-{}-{}",
        std::process::id(),
        getrandom::u64().unwrap()
    ));
    let mut p = Project::default();
    p.tracks.insert("trk_l".into(), Track::default());
    p.tracks.insert("trk_r".into(), Track::default());
    let store = Store::create(&root, p).unwrap();
    (root, store)
}

fn wait(c: &mut Client, done: impl Fn(&Client) -> bool) {
    let start = Instant::now();
    loop {
        c.poll();
        assert!(c.error.is_none(), "Desktop rejected: {:?}", c.error);
        if done(c) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "Timeout: revision {}, pending {}, offline {:?}, conflict {:?}",
            c.revision,
            c.pending,
            c.offline,
            c.conflict
        );
        thread::sleep(Duration::from_millis(1));
    }
}

fn join(root: &Path) -> Client {
    let mut c = Client::with_executable(root, Path::new(EXE));
    wait(&mut c, |c| c.connected);
    c
}

fn reopen(root: &Path) -> Store {
    let start = Instant::now();
    loop {
        match Store::open(root, true) {
            Ok(s) => return s,
            Err(e) if e.code == "E_BUSY" && start.elapsed() < Duration::from_secs(20) => {
                thread::sleep(Duration::from_millis(50))
            }
            Err(e) => panic!("Replay failed: {e}"),
        }
    }
}

fn edit(id: &str, i: u64) -> Value {
    json!({"op":"track.update","id":id,"value":{"name":format!("Take {i}")}})
}

#[test]
fn concurrent_clients_preserve_all_edits() {
    let root = fixture("together");
    // Windows canonical paths include a verbatim prefix. The bridge client
    // below receives the ordinary path that a shell user would supply.
    let grant = manage(&root, "issue", Some("direct")).unwrap();
    let author = format!("agent:{}", grant["id"].as_str().unwrap());
    let mut ui = join(&root.canonicalize().unwrap());
    let mut replica = join(&root);
    assert_eq!(ui.pid, replica.pid, "two UIs must share the engine");
    let mut agent = Command::new(EXE)
        .arg("--connect")
        .env(TOKEN_ENV, grant["token"].as_str().unwrap())
        .arg(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = agent.stdin.take().unwrap();
    let mut output = BufReader::new(agent.stdout.take().unwrap());
    let agent_author = author.clone();
    let writer = thread::spawn(move || {
        for i in 1..=1000 {
            writeln!(input, "{}", json!([edit("trk_r", i)])).unwrap();
            input.flush().unwrap();
            let mut line = String::new();
            output.read_line(&mut line).unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap();
            assert!(msg["result"]["revision"].is_u64(), "Agent rejected: {msg}");
        }
        for (author, count) in [(agent_author.as_str(), 1000), ("absent", 0)] {
            writeln!(
                input,
                "{}",
                json!({"method":"history","params":{"author":author,"limit":1000}})
            )
            .unwrap();
            input.flush().unwrap();
            let mut line = String::new();
            output.read_line(&mut line).unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap();
            let history = msg["result"]["history"].as_array().unwrap();
            assert_eq!(history.len(), count);
            assert!(history.iter().all(|h| h["author"] == author));
        }
    });
    for i in 1..=1000 {
        ui.edit(vec![edit("trk_l", i)]);
        wait(&mut ui, |c| c.pending == 0);
        assert!(ui.conflict.is_none());
        replica.poll();
    }
    writer.join().unwrap();
    assert!(agent.wait().unwrap().success());
    wait(&mut ui, |c| c.revision == 2000);
    wait(&mut replica, |c| c.revision == 2000);
    assert_eq!(ui.project.hash(), replica.project.hash());
    assert_eq!(ui.history.len(), 2001);
    assert_eq!(
        ui.history.iter().filter(|h| h.author == "desktop").count(),
        1000
    );
    assert_eq!(
        ui.history.iter().filter(|h| h.author == author).count(),
        1000
    );
    let hash = ui.project.hash();
    manage(&root, "revoke", grant["id"].as_str()).unwrap();
    drop((ui, replica));
    let replay = reopen(&root);
    assert_eq!(replay.project.hash(), hash);
    for (author, id) in [(author.as_str(), "trk_r"), ("desktop", "trk_l")] {
        let mut i = 0;
        for e in replay.entries.iter().filter(|e| e.author == author) {
            i += 1;
            assert_eq!(e.ops[0]["value"], edit(id, i)["value"]);
            assert_eq!(e.ops[0]["id"], id);
        }
        assert_eq!(i, 1000);
    }
    eprintln!("1,000 desktop + 1,000 agent edits, both mirrors and replay {hash}");
    drop(replay);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn conflict_resolution_and_named_versions() {
    let root = fixture("resolve");
    let mut a = join(&root);
    let mut b = join(&root);
    a.version("Initial");
    wait(&mut a, |c| c.pending == 0);
    let base = a.revision;
    b.edit(vec![edit("trk_l", 12)]);
    wait(&mut b, |c| c.pending == 0);
    a.edit_at(base, vec![edit("trk_l", 13)]);
    wait(&mut a, |c| c.pending == 0);
    assert!(a.conflict.as_deref().unwrap().contains("desktop"));
    a.resolve(false);
    assert_eq!(a.project.tracks["trk_l"].name, "Take 12");
    a.edit_at(base, vec![edit("trk_l", 14)]);
    wait(&mut a, |c| c.pending == 0);
    assert!(a.conflict.is_some());
    // The agent changes the same field again while the conflict is on
    // screen. Confirming the old conflict cannot overwrite the new edit.
    b.edit(vec![edit("trk_l", 15)]);
    wait(&mut b, |c| c.pending == 0);
    wait(&mut a, |c| c.revision == b.revision);
    a.resolve(true);
    wait(&mut a, |c| c.pending == 0);
    assert!(a.conflict.is_some());
    assert_eq!(a.project.tracks["trk_l"].name, "Take 15");
    a.resolve(true);
    wait(&mut a, |c| c.pending == 0);
    assert_eq!(a.project.tracks["trk_l"].name, "Take 14");
    a.version("Final");
    wait(&mut a, |c| c.pending == 0);
    let last = a.project.hash();
    a.restore("Initial");
    wait(&mut a, |c| c.pending == 0);
    assert_eq!(a.project.tracks["trk_l"].name, "");
    assert_eq!(a.project.versions.len(), 2);
    a.edit(vec![json!({"op":"history.undo"})]);
    wait(&mut a, |c| c.pending == 0);
    assert_eq!(a.project.hash(), last);
    drop((a, b));
    assert_eq!(reopen(&root).project.hash(), last);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn engine_open_failure_displays_reason_and_retries() {
    // Keep the original writer. Concurrent process launches on Unix can
    // briefly retain a descriptor across a drop and immediate reacquire.
    let (root, other) = locked_fixture("busy");
    let mut client = Client::with_executable(&root, Path::new(EXE));
    wait(&mut client, |c| {
        c.offline
            .as_deref()
            .is_some_and(|msg| msg.contains("E_BUSY"))
    });
    assert!(!client.connected);
    drop(other);
    wait(&mut client, |c| c.connected);
    assert!(client.offline.is_none());
    client.import(&root.join("missing.wav"));
    let start = Instant::now();
    while client.pending != 0 {
        assert!(start.elapsed() < Duration::from_secs(10));
        client.poll();
        thread::sleep(Duration::from_millis(2));
    }
    assert!(client.error.take().is_some());
    assert!(
        client.connected,
        "a rejected import is not a transport failure"
    );
    assert_eq!(client.revision, 0);
    let path = root.join("source.wav");
    alujo_studio::audio::write(&path, 48000, &[[0.1; 2]; 480], 24, 0).unwrap();
    client.import(&path);
    wait(&mut client, |c| c.pending == 0);
    assert_eq!(client.project.assets.len(), 1);
    assert_eq!(client.history.last().unwrap().author, "import");
    drop(client);
    assert_eq!(reopen(&root).revision(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn kill_engine_and_reconnect_from_journal() {
    let root = fixture("kill");
    let mut process = Command::new(EXE)
        .arg("--engine")
        .arg(&root)
        .spawn()
        .unwrap();
    // Let the explicit server win startup rather than the UI's auto-start.
    let start = Instant::now();
    loop {
        if Command::new(EXE)
            .arg("--connect")
            .arg(&root)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(15));
        thread::sleep(Duration::from_millis(10));
    }
    let mut ui = join(&root);
    assert_eq!(process.id(), ui.pid);
    ui.edit(vec![edit("trk_l", 1)]);
    wait(&mut ui, |c| c.pending == 0);
    let hash = ui.project.hash();
    process.kill().unwrap();
    process.wait().unwrap();
    wait(&mut ui, |c| c.connected && c.pid != process.id());
    assert_eq!(hash, ui.project.hash());
    assert_eq!(ui.revision, 1);
    assert!(!ui.warnings.is_empty());
    ui.edit(vec![edit("trk_r", 2)]);
    wait(&mut ui, |c| c.revision == 2);
    let hash = ui.project.hash();
    drop(ui);
    assert_eq!(reopen(&root).project.hash(), hash);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn connected_mcp_uses_the_desktop_journal_and_original_tool_validation() {
    let root = fixture("mcp");
    let grant = manage(&root, "issue", Some("direct")).unwrap();
    let author = format!("agent:{}", grant["id"].as_str().unwrap());
    let mut ui = join(&root.canonicalize().unwrap());
    let mut process = Command::new(EXE)
        .arg("--connect")
        .env(TOKEN_ENV, grant["token"].as_str().unwrap())
        .arg(&root)
        .arg("--mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let args =
        json!({"base":0,"ops":[edit("trk_l",42),{"op":"project.set","value":{"length":15360}}]});
    let mut input = process.stdin.take().unwrap();
    for req in [
        json!({"id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"method":"notifications/initialized"}),
        json!({"id":2,"method":"tools/list"}),
        json!({"id":3,"method":"tools/call","params":{"name":"preview","arguments":args}}),
        json!({"id":4,"method":"tools/call","params":{"name":"overview"}}),
        json!({"id":5,"method":"tools/call","params":{"name":"apply","arguments":args}}),
        json!({"id":6,"method":"tools/call","params":{"name":"overview"}}),
        json!({"id":7,"method":"tools/call","params":{"name":"apply","arguments":{"ops":[]}}}),
        json!({"id":8,"method":"tools/call","params":{"name":"import","arguments":{"path":"not-user-provided"}}}),
        json!({"id":9,"method":"tools/call","params":{"name":"query","arguments":{"select":"tracks"}}}),
        json!({"id":10,"method":"tools/call","params":{"name":"library"}}),
        json!({"id":11,"method":"tools/call","params":{"name":"describe_ops","arguments":{"name":"track.update"}}}),
        json!({"id":12,"method":"tools/call","params":{"name":"analyze"}}),
        json!({"id":13,"method":"tools/call","params":{"name":"render"}}),
    ] {
        let mut msg = req;
        msg["jsonrpc"] = json!("2.0");
        writeln!(input, "{msg}").unwrap();
    }
    drop(input);
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success());
    let replies: Vec<Value> = output
        .stdout
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .collect();
    assert_eq!(replies.len(), 13);
    assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 14);
    let body = |i: usize| {
        serde_json::from_str::<Value>(replies[i]["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap()
    };
    assert_eq!(body(2)["dry_run"], true);
    assert_eq!(body(3)["revision"], 0);
    assert_eq!(body(4)["revision"], 1);
    assert_eq!(body(5)["revision"], 1);
    assert_eq!(body(6)["code"], "E_SCHEMA");
    assert_eq!(replies[7]["error"]["code"], -32602);
    for response in &replies[8..] {
        assert_eq!(response["result"]["isError"], false, "{response}")
    }
    wait(&mut ui, |c| c.revision == 1);
    assert_eq!(ui.history.last().unwrap().author, author);
    manage(&root, "revoke", grant["id"].as_str()).unwrap();
    assert_eq!(ui.project.tracks["trk_l"].name, "Take 42");
    drop(ui);
    assert_eq!(reopen(&root).revision(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

/// Interrupt between two channel header writes. One channel also has a torn
/// sample. Recovery must commit only complete, aligned frames through real IPC.
#[test]
fn recovery_commit_replicates_and_undoes_as_one_edit() {
    use alujo_desktop::recording::sessions::{Placement, list};
    use std::fs;
    let root = fixture("recover");
    let id = "take-0000000000000001";
    let dir = root.join("recording").join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("session.json"),
        json!({"version":1,"rate":48000,
        "inputs":[1,2],"device":"synthetic"})
        .to_string(),
    )
    .unwrap();
    for ch in 1..=2 {
        let mut file = fs::File::create_new(dir.join(format!("input-{ch:02}.wav"))).unwrap();
        alujo_studio::audio::take_header(&mut file, 48000, if ch == 1 { 9600 } else { 0 }).unwrap();
        for i in 0..9600 {
            file.write_all(&((i * 2 + ch) as f32 / 32768.).to_le_bytes())
                .unwrap();
        }
        if ch == 1 {
            file.write_all(&[0; 7]).unwrap();
        }
    }
    let take = list(&root).pop().unwrap();
    assert!(take.interrupted);
    assert_eq!(take.frames, 9600);
    let mut ui = join(&root);
    let mut observer = join(&root);
    let previous = observer.project.hash();
    assert!(take.recovery.is_some());
    ui.commit_take(
        id,
        &Placement {
            recovery: take.recovery,
            ..Default::default()
        },
    );
    wait(&mut ui, |c| c.pending == 0 && c.revision == 1);
    wait(&mut observer, |c| c.revision == 1);
    assert_eq!(ui.project.hash(), observer.project.hash());
    assert_eq!(observer.project.clips.len(), 2);
    assert_eq!(observer.project.assets.len(), 2);
    let origins = alujo_studio::provenance::Index::new(&observer.project).unwrap();
    assert!(
        origins
            .clips
            .values()
            .flatten()
            .all(|id| origins.origins[id]["kind"] == "recording"
                && origins.origins[id]["contains_original_recording"] == true)
    );
    assert!(
        observer
            .project
            .markers
            .values()
            .any(|m| m.name.contains("9600"))
    );
    for a in observer.project.assets.values() {
        assert_eq!(a.frames, 9600);
    }
    ui.edit_at(1, vec![json!({"op":"history.undo"})]);
    wait(&mut observer, |c| c.revision == 2);
    assert_eq!(previous, observer.project.hash());
    drop(ui);
    drop(observer);
    assert_eq!(reopen(&root).project.hash(), previous);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn bridge_cannot_self_approve_or_reuse_revoked_access() {
    let root = fixture("approval");
    let grant = manage(&root, "issue", None).unwrap();
    let mut ui = join(&root);
    let mut agent = Command::new(EXE)
        .arg("--connect")
        .arg(&root)
        .env(TOKEN_ENV, grant["token"].as_str().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = agent.stdin.take().unwrap();
    let mut output = BufReader::new(agent.stdout.take().unwrap());
    let mut send = |request: Value| -> Value {
        writeln!(input, "{request}").unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let res = send(json!([edit("trk_l", 55)]));
    assert_eq!(res["result"]["committed"], false);
    let id = res["result"]["proposal"].as_str().unwrap();
    for method in [
        "review.approve",
        "versions",
        "agent.mcp",
        "agent.bridge",
        "import",
        "restore",
        "transport",
        "record.commit",
    ] {
        let reply = send(json!({"method":method,"params":{"id":id}}));
        assert_eq!(reply["error"]["code"], "E_PERMISSION", "{method}");
        assert_eq!(reply["error"]["_alujo_data"], "untrusted");
    }
    assert_eq!(send(json!({"method":"subscribe"}))["result"]["revision"], 0);
    ui.approve(id);
    wait(&mut ui, |c| c.pending == 0 && c.revision == 1);
    assert_eq!(ui.project.tracks["trk_l"].name, "Take 55");
    manage(&root, "revoke", grant["id"].as_str()).unwrap();
    for req in [json!({"method":"summary"}), json!([edit("trk_l", 56)])] {
        assert_eq!(send(req)["error"]["code"], "E_PERMISSION");
    }
    drop(input);
    assert!(agent.wait().unwrap().success());
    drop(ui);
    assert_eq!(reopen(&root).revision(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn version_session_prepares_blind_pair_without_opening_output() {
    use alujo_desktop::shared::version_request;
    let root = std::env::temp_dir().join(format!("alujo-p5-{}", getrandom::u64().unwrap()));
    let project = alujo_studio::song::generate(84, 2, 1, 48000).unwrap();
    let track = project.tracks.keys().next().unwrap().clone();
    drop(Store::create(&root, project).unwrap());
    let mut client = join(&root);
    let request = |args| version_request(&root, args).unwrap();
    let state = request(json!({"action":"branch.create","name":"First","base":0}));
    assert_eq!(state["branches"]["First"], 0);
    wait(&mut client, |c| c.revision == 1);
    client.edit(vec![
        json!({"op":"track.update","id":track,"value":{"gain_db":-6.}}),
    ]);
    wait(&mut client, |c| c.revision == 2 && c.pending == 0);
    assert!(
        version_request(
            &root,
            json!({"action":"branch.switch","name":"First","base":1})
        )
        .is_err()
    );
    let job =
        request(json!({"action":"prepare","name":"First","kind":"branch","blind":true,"base":2}));
    let id = &job["id"];
    let start = Instant::now();
    let info = loop {
        assert!(start.elapsed() < Duration::from_secs(30));
        thread::sleep(Duration::from_millis(50));
        let poll = request(json!({"action":"poll","id":id,"base":2}));
        if poll["ready"] == true {
            break poll;
        }
    };
    assert!(info["difference_lu"].as_f64().unwrap() <= 0.1);
    assert!(info["swapped"].is_null() && info["measurement"].is_null());
    let reveal = request(json!({"action":"reveal","id":id,"base":2}));
    assert!(reveal["swapped"].is_boolean());
    assert_eq!(reveal["measurement"]["rate"], 48000);
    request(json!({"action":"release","id":id}));
    request(json!({"action":"branch.switch","name":"First","base":2}));
    wait(&mut client, |c| c.revision == 3);
    assert_eq!(client.branch, "First");
    assert_eq!(
        client.project.hash(),
        alujo_studio::song::generate(84, 2, 1, 48000)
            .unwrap()
            .hash()
    );
    drop(client);
    let s = reopen(&root);
    assert_eq!(alujo_studio::versions::list(&s).unwrap()["active"], "First");
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn comments_replicate_even_when_the_audio_hash_stays_the_same() {
    let root = fixture("comments");
    let mut first = join(&root);
    let mut second = join(&root);
    let before = first.project.hash();
    first.edit(vec![json!({"op":"comment.create","id":"cmt_review","target":{"kind":"track","track":"trk_l"},"text":"Lower this"})]);
    wait(&mut second, |c| c.revision == 1);
    assert_eq!(second.project.hash(), before);
    assert_eq!(second.project.pins["cmt_review"].text, "Lower this");
    second.edit(vec![json!({"op":"comment.resolve","id":"cmt_review"})]);
    wait(&mut first, |c| c.revision == 2);
    assert!(first.project.pins["cmt_review"].resolved);
    drop(first);
    drop(second);
    assert!(reopen(&root).project.pins["cmt_review"].resolved);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn assistant_consent_limits_revocation_and_stale_review() {
    use alujo_desktop::assistant::*;
    let root = fixture("assistant");
    let mut client = join(&root);
    let task = Task {
        service: Service {
            model: "fixture".into(),
            provider: Provider::OpenAi,
            host: "fixture.invalid".into(),
            ..Default::default()
        },
        budget: Budget {
            rate: 1_000_000,
            micros: 200_000,
            ..Default::default()
        },
        question: "Inspect levels".into(),
        context: json!({}),
        revision: 0,
        read_only: false,
    };
    let launch = |t: Task| start(root.clone(), t).unwrap();
    let next = |job: &Job| job.events.recv_timeout(Duration::from_secs(12)).unwrap();
    let stop = |job: &Job, reason: &str| {
        let Event::End(message) = next(job) else {
            panic!("Unexpected dispatch")
        };
        assert!(message.to_lowercase().contains(reason), "{message}");
        let list = manage(&root, "list", None).unwrap();
        assert_eq!(list["grants"], json!([]));
        assert_eq!(list["pending"], json!({}));
    };
    let mut low = task.clone();
    low.budget.tokens = 12;
    stop(&launch(low), "token budget");
    let mut cheap = task.clone();
    cheap.budget.micros = 1;
    stop(&launch(cheap), "spending budget");
    for (transfer, spend) in [(false, true), (true, false)] {
        let job = launch(task.clone());
        let Event::Request(offer) = next(&job) else {
            panic!()
        };
        assert!(offer.micros > 0);
        offer.reply.send(Consent { transfer, spend }).unwrap();
        stop(&job, "declined");
    }
    let mut read = task.clone();
    read.read_only = true;
    let job = launch(read);
    let Event::Request(offer) = next(&job) else {
        panic!()
    };
    let body: Value = serde_json::from_str(&offer.body).unwrap();
    let input: Value =
        serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
    let tools = input["tools"].as_object().expect("assistant signatures");
    assert_eq!(input["permission"], "read");
    assert!(tools["query"].is_string());
    assert!(!tools.contains_key("apply"));
    assert!(!tools.contains_key("render"));
    for (name, actions) in [
        ("branch", "list|review"),
        ("comments", "list"),
        ("compose", "start|status|result|cancel"),
        ("generate", "start|status|result|cancel"),
    ] {
        let signature = tools[name].as_str().unwrap();
        let (_, choices) = signature.split_once("action=").unwrap();
        assert_eq!(choices.split([',', ')']).next().unwrap(), actions, "{name}");
    }
    job.cancel();
    stop(&job, "cancelled");
    let job = launch(task.clone());
    let Event::Request(offer) = next(&job) else {
        panic!()
    };
    let list = manage(&root, "list", None).unwrap();
    manage(&root, "revoke", list["grants"][0]["id"].as_str()).unwrap();
    offer
        .reply
        .send(Consent {
            transfer: true,
            spend: true,
        })
        .unwrap();
    stop(&job, "revoked");
    let job = launch(task);
    let Event::Request(offer) = next(&job) else {
        panic!()
    };
    client.edit(vec![
        json!({"op":"track.update","id":"trk_l","value":{"pan":0.4}}),
    ]);
    wait(&mut client, |c| c.revision == 1);
    offer
        .reply
        .send(Consent {
            transfer: true,
            spend: true,
        })
        .unwrap();
    stop(&job, "changed");
    drop(client);
    assert_eq!(reopen(&root).revision(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn proposal_comparison_is_read_only_and_bound_to_reviewed_revision() {
    use alujo_desktop::shared::{AssistantEndpoint, approve_proposal, version_request};
    let root = std::env::temp_dir().join(format!("alujo-compare-{}", getrandom::u64().unwrap()));
    let song = alujo_studio::song::generate(84, 2, 1, 48000).unwrap();
    let track = song.tracks.keys().next().unwrap().clone();
    drop(Store::create(&root, song).unwrap());
    let mut client = join(&root);
    let grant = manage(&root, "issue", Some("suggest")).unwrap();
    let endpoint =
        AssistantEndpoint::open(&root, grant["token"].as_str().unwrap().to_owned()).unwrap();
    let mut mcp = alujo_cli::mcp::Client::connect(endpoint).unwrap();
    let pending = mcp
        .call(
            "apply",
            json!({"ops":[{"op":"track.update","id":track,"value":{"pan":0.6}}]}),
        )
        .unwrap();
    let pid = pending["proposal"].as_str().unwrap();
    let prepare = |base| {
        version_request(
            &root,
            json!({"action":"prepare","kind":"proposal","name":pid,"base":base}),
        )
    };
    let pair = prepare(0).unwrap();
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(30));
        thread::sleep(Duration::from_millis(40));
        let info =
            version_request(&root, json!({"action":"poll","id":pair["id"],"base":0})).unwrap();
        if info["ready"] == true {
            assert!(info["difference_lu"].as_f64().unwrap() <= 0.1);
            break;
        }
    }
    assert_eq!(mcp.call("overview", json!({})).unwrap()["revision"], 0);
    client.edit(vec![
        json!({"op":"track.update","id":track,"value":{"pan":-0.4}}),
    ]);
    wait(&mut client, |c| c.revision == 1);
    assert!(prepare(1).is_err());
    assert!(approve_proposal(&root, pid).is_err());
    manage(&root, "revoke", grant["id"].as_str()).unwrap();
    drop(mcp);
    drop(client);
    assert_eq!(reopen(&root).revision(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn local_tool_loop_enforces_batch_limit_read_only_and_denied_tools() {
    use alujo_desktop::assistant::*;
    use std::{io::Read, net::TcpListener};
    let root = fixture("assistant-loop");
    let client = join(&root);
    for (tool, read_only, reason) in [
        ("apply", false, "Proposal rejected."),
        ("preview", false, "Preview complete for revision 0."),
        ("apply", true, "unavailable"),
        ("review.approve", false, "unavailable"),
        ("render", false, "unavailable"),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(15)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut len = 0;
            loop {
                let mut header = String::new();
                assert!(reader.read_line(&mut header).unwrap() > 0);
                if header == "\r\n" {
                    break;
                }
                if let Some(n) = header.to_lowercase().strip_prefix("content-length:") {
                    len = n.trim().parse::<usize>().unwrap();
                }
            }
            assert!((1..100000).contains(&len));
            let mut buf = vec![0; len];
            reader.read_exact(&mut buf).unwrap();
            assert!(serde_json::from_slice::<Value>(&buf).is_ok());
            let action = json!({"message":"Sample","tool":tool,"arguments":{"ops":[{"op":"track.update","id":"trk_l","value":{"pan":0.5}}]}});
            let reply = json!({"choices":[{"message":{"content":action.to_string()}}]}).to_string();
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",reply.len(),reply).unwrap();
        });
        let task = Task {
            service: Service {
                model: "fixture".into(),
                port,
                ..Default::default()
            },
            question: "Inspect".into(),
            context: json!({}),
            revision: 0,
            read_only,
            budget: Budget {
                batches: 1,
                ..Default::default()
            },
        };
        let job = start(root.clone(), task).unwrap();
        let mut dispatched = false;
        let mut reviewed = false;
        let mut remaining = None;
        loop {
            match job.events.recv_timeout(Duration::from_secs(15)).unwrap() {
                Event::Request(offer) => {
                    assert!(!dispatched);
                    dispatched = true;
                    offer
                        .reply
                        .send(Consent {
                            transfer: true,
                            spend: false,
                        })
                        .unwrap();
                }
                Event::Remaining(budget) => remaining = Some(budget.batches),
                Event::Review(card) => {
                    assert!(!read_only && tool == "apply");
                    reviewed = true;
                    card.reply.send(Decision::Reject).unwrap();
                }
                Event::End(msg) => {
                    assert!(msg.contains(reason), "{msg}");
                    if !read_only && matches!(tool, "apply" | "preview") {
                        assert_eq!(remaining, Some(0));
                        assert!(msg.contains("No batches remaining."), "{msg}");
                    } else {
                        assert_eq!(remaining, Some(1));
                    }
                    break;
                }
                _ => (),
            }
        }
        assert_eq!(reviewed, tool == "apply" && !read_only);
        assert!(dispatched);
        server.join().unwrap();
    }
    drop(client);
    assert_eq!(reopen(&root).revision(), 0);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn production_jobs_are_private_and_approved_across_engine_connections() {
    use alujo_cli::mcp::Client as Mcp;
    use alujo_desktop::shared::{AssistantEndpoint, approve_proposal};
    let root = fixture("mcp-production");
    let mut ui = join(&root);
    let issue = || manage(&root, "issue", Some("suggest")).unwrap();
    let connect = |grant: &Value| {
        Mcp::connect(
            AssistantEndpoint::open(&root, grant["token"].as_str().unwrap().to_owned()).unwrap(),
        )
        .unwrap()
    };
    let grant = issue();
    let other = issue();
    let mut first = connect(&grant);
    let mut second = connect(&other);
    let start = first
        .call(
            "compose",
            json!({"action":"start","base":0,"seed":11,"bars":1,"role":"keys"}),
        )
        .unwrap();
    let job = &start["job"];
    let result = json!({"action":"result","job":job});
    assert_eq!(
        second.call("compose", result.clone()).unwrap_err().code,
        "E_UNKNOWN_ID"
    );
    drop(first);
    let mut resumed = connect(&grant);
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        let response = resumed.call("compose", result.clone()).unwrap();
        if response["status"] == "complete" {
            assert!(response["result"]["notes"].as_u64().unwrap() > 0);
            break;
        }
        assert_ne!(response["status"], "failed", "{response}");
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(20));
    }
    let proposal = resumed
        .call("compose", json!({"action":"submit","base":0,"job":job}))
        .unwrap();
    assert_eq!(proposal["committed"], false);
    assert_eq!(ui.revision, 0);
    let id = proposal["proposal"].as_str().unwrap();
    approve_proposal(&root, id).unwrap();
    assert!(approve_proposal(&root, id).is_err());
    wait(&mut ui, |c| c.revision == 1);
    assert_eq!(ui.project.tracks.len(), 3);
    assert_eq!(
        ui.history.last().unwrap().author,
        format!("agent:{}", grant["id"].as_str().unwrap())
    );
    assert_eq!(ui.project.origins.len(), 1);
    let branch = resumed
        .call("branch", json!({"action":"create","name":"Check","base":1}))
        .unwrap();
    let id = branch["proposal"].as_str().unwrap();
    manage(&root, "revoke", grant["id"].as_str()).unwrap();
    assert!(approve_proposal(&root, id).is_err());
    assert_eq!(
        resumed.call("compose", result).unwrap_err().code,
        "E_PERMISSION"
    );
    assert!(
        second.call("branch", json!({"action":"list"})).unwrap()["branches"]["Check"].is_null()
    );
    let comment=second.call("comments",json!({"action":"create","base":1,"text":"Review","target":{"kind":"track","track":"trk_l"}})).unwrap();
    approve_proposal(&root, comment["proposal"].as_str().unwrap()).unwrap();
    wait(&mut ui, |c| c.revision == 2);
    assert_eq!(ui.project.pins.len(), 1);
    manage(&root, "revoke", other["id"].as_str()).unwrap();
    drop((ui, resumed, second));
    let s = reopen(&root);
    assert_eq!(s.project.pins.len(), 1);
    assert_eq!(s.project.tracks.len(), 3);
    drop(s);
    std::fs::remove_dir_all(root).unwrap();
}
