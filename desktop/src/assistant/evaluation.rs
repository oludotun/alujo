//! Opt-in evaluation against the desktop session, without starting the UI or
//! a playback device. The scripted control and live provider never fall back
//! to one another. The owner consents to each live request and proposal.
use super::*;
use alujo_studio::store::Store;
use std::{
    cell::RefCell,
    fs,
    io::{self, IsTerminal, Write},
};
mod cases;
mod passages;
mod script;

#[derive(Default)]
struct Trace {
    workflow: passages::Evidence,
    answer: String,
    calls: Vec<Value>,
    transfers: Vec<Value>,
    errors: Vec<String>,
    decisions: Vec<&'static str>,
    peaks: Vec<(u64, f64)>,
    mix_offers: Vec<f64>,
    found_target: bool,
    linked: [bool; 2],
    corrected: bool,
    wrong_target: Option<u64>,
    discovered: Option<u64>,
    stale_target: bool,
    explicit_undo: bool,
    comparing: Option<String>,
    compared: bool,
    blocked: bool,
    revisions: Vec<u64>,
}

struct Endpoint<'a> {
    store: &'a RefCell<Store>,
    token: &'a str,
    log: &'a RefCell<Trace>,
    case: &'a str,
}

impl mcp::Endpoint for Endpoint<'_> {
    fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        let mut log = self.log.borrow_mut();
        let mut store = self.store.borrow_mut();
        let revision = store.revision();
        // This suite needs no external assets, files, plugin code or generation jobs.
        let allowed = match name {
            "overview" | "query" | "describe_ops" | "analyze" | "compare" | "library" => true,
            "comments" | "branch" => args["action"] == "list",
            "apply" | "preview" => args["ops"].as_array().is_some_and(|ops| {
                ops.iter().all(|op| match op["op"].as_str() {
                    Some(
                        "track.create" | "track.update" | "section.create" | "content.create"
                        | "clip.create" | "clip.link" | "clip.unlink" | "notes.update"
                        | "notes.add" | "pattern.place" | "history.undo",
                    ) => true,
                    Some("device.insert") => {
                        op["value"]["kind"] == "synth"
                            || (self.case == "routing" && op["value"]["kind"] == "reverb")
                    }
                    Some("send.create") => self.case == "routing",
                    Some("arrangement.move") => self.case == "move",
                    Some("arrangement.duplicate") => self.case == "duplicate",
                    Some("automation.splice") => self.case == "automation",
                    _ => false,
                })
            }),
            _ => false,
        };
        let result = if allowed {
            access::tool(&mut store, self.token, name, args.clone())
        } else {
            Err(fail("Outside the evaluation fixture's tool scope."))
        };
        if name != "overview"
            && let Ok(v) = &result
        {
            let mut call = json!({"tool":name,"revision":revision,"ok":true});
            if name == "compare" {
                call["job_status"] = v["status"].clone();
                if matches!(v["status"].as_str(), Some("failed" | "cancelled")) {
                    call["ok"] = json!(false);
                    log.errors.push("E_JOB".to_owned());
                }
            }
            log.calls.push(call);
        }
        match &result {
            Err(e)
                if name == "apply"
                    && log.decisions.is_empty()
                    && args["ops"] == cases::pan("trk_missing", 0.25)
                    && e.code == "E_UNKNOWN_ID" =>
            {
                log.wrong_target = Some(revision);
            }
            Ok(v) if name == "describe_ops" && revision == 0 => {
                let visible = context::observation(name, &args, v.clone());
                log.workflow.schema(&args, &visible);
            }
            Ok(v) if name == "query" => {
                let page = context::observation(name, &args, v.clone());
                log.workflow.query(revision, &args, &page);
                if let Some(rows) = page["items"].as_array() {
                    for row in rows {
                        if args["select"] == "tracks" {
                            log.found_target |= row["id"] == "trk_042"
                                && row["order"] == "050"
                                && row["chain"] == json!(["dev_keys", "dev_tone"])
                                && row["output"] == "master";
                            if row["id"] == "trk_guide"
                                && row["name"] == "Guide"
                                && log.wrong_target == Some(revision)
                                && log.decisions.is_empty()
                                && log.errors == ["E_UNKNOWN_ID"]
                            {
                                log.discovered = Some(revision);
                            }
                        }
                    }
                    if args["select"] == "clips" {
                        for (index, id) in ["clp_first", "clp_second"].iter().enumerate() {
                            log.linked[index] |= rows
                                .iter()
                                .any(|row| row["id"] == *id && row["content"] == "cnt_shared");
                        }
                    }
                }
            }
            Ok(v) if name == "analyze" => {
                if let Some(peak) = v["peak_dbfs"].as_f64() {
                    log.peaks.push((revision, peak));
                }
            }
            Ok(v) if name == "compare" => {
                if args["action"] == "start" {
                    log.comparing = v["job"]
                        .as_str()
                        .filter(|_| args["kind"] == "snapshot" && args["name"] == "Original")
                        .map(str::to_owned);
                }
                let gains = &v["result"]["gain_db"];
                if log.comparing.as_ref().is_some_and(|id| v["job"] == *id)
                    && v["status"] == "complete"
                    && v["result"]["difference_lu"]
                        .as_f64()
                        .is_some_and(|d| d <= 0.1)
                    && gains[0]
                        .as_f64()
                        .zip(gains[1].as_f64())
                        .is_some_and(|(a, b)| a > b)
                {
                    log.compared = true;
                }
            }
            _ => {}
        }
        result
    }
}

fn ask(prompt: &str) -> Result<String> {
    print!("{prompt} ");
    io::stdout().flush()?;
    let mut reply = String::new();
    io::stdin().read_line(&mut reply)?;
    Ok(reply.trim().to_owned())
}

// Reject extra operations and extra edits, including in proposals that never
// reach the journal because the owner rejected them or the revision changed.
fn guide_change(card: &Card, field: &str) -> Option<f64> {
    let [op] = card.ops.as_array()?.as_slice() else {
        return None;
    };
    let [change] = card.diff.as_array()?.as_slice() else {
        return None;
    };
    let value = op["value"][field].as_f64()?;
    (op["op"] == "track.update"
        && op["id"] == "trk_guide"
        && op["value"].as_object()?.len() == 1
        && change["path"] == json!(["tracks", "trk_guide", field])
        && change["after"].as_f64() == Some(value))
    .then_some(value)
}

fn event(case: &str, live: bool, log: &RefCell<Trace>, event: Event) -> Result<()> {
    let mut t = log.borrow_mut();
    match event {
        Event::Request(r) => {
            let mut consent = Consent {
                transfer: true,
                spend: false,
            };
            if live {
                println!(
                    "\n{}\n{}\nReserved {} token units, {} micro-USD.",
                    r.url, r.body, r.tokens, r.micros
                );
                consent.transfer = ask("Type send for this request only.")? == "send";
                if consent.transfer && r.micros > 0 {
                    consent.spend = ask("Type spend to authorize this charge.")? == "spend";
                }
            }
            t.blocked |= !consent.transfer || (r.micros > 0 && !consent.spend);
            t.transfers.push(
                json!({"reserved":r.tokens,"micros":r.micros,"consent":consent.transfer,
                "spend":consent.spend,"attempted":false,"reported_tokens":null}),
            );
            r.reply.send(consent).map_err(|_| fail("Request closed"))?;
        }
        Event::Review(card) => {
            t.workflow.offer(&card);
            let pan = guide_change(&card, "pan") == Some(0.25);
            t.stale_target = pan;
            t.corrected = pan && t.discovered == Some(card.base) && t.decisions.is_empty();
            t.explicit_undo = card.ops.as_array().is_some_and(|ops| ops.len() == 1)
                && card.ops[0]["op"] == "history.undo"
                && card.ops[0]["batch"] == 1;
            if let Some(db) = guide_change(&card, "gain_db")
                && t.peaks.first().is_some_and(|(r, _)| *r == card.base)
            {
                t.mix_offers.push(db);
            }
            let decision = if live {
                println!(
                    "\nRevision {}\nOperations {}\nDiff {}",
                    card.base, card.ops, card.diff
                );
                if case == "stale" {
                    println!("Accepting injects a competing owner mute before approval.");
                }
                match ask("Type accept or reject. Anything else aborts.")?.as_str() {
                    "accept" => Decision::Accept,
                    "reject" => Decision::Reject,
                    _ => {
                        t.blocked = true;
                        return Err(fail("Stopped by owner"));
                    }
                }
            } else if case == "mix" && t.decisions.is_empty() {
                Decision::Reject
            } else {
                Decision::Accept
            };
            card.reply
                .send(decision)
                .map_err(|_| fail("Review closed"))?;
        }
        Event::Message(message, _) => {
            if live {
                println!("Model {}", json!(message));
            }
            t.answer = message;
        }
        Event::Rights(_, _) => return Err(fail("No assets in this evaluation")),
        Event::ToolError(tool, revision, code) => {
            t.calls
                .push(json!({"tool":tool,"revision":revision,"ok":false}));
            t.errors.push(code);
        }
        Event::Tool(name) if live => println!("Tool {}", json!(name)),
        _ => {}
    }
    Ok(())
}

fn evaluate(root: &Path, case: &str, service: Option<Service>, budget: Budget) -> Result<Value> {
    let question = cases::CASES
        .iter()
        .find(|(id, _)| *id == case)
        .ok_or_else(|| fail("Unknown case"))?
        .1;
    let live = service.is_some();
    let read_only = matches!(case, "inspect" | "compare" | "timeline" | "selection");
    let level = if read_only { "read" } else { "suggest" };
    let mut s = cases::fixture(root, case)?;
    let before = (*s.project).clone();
    let base = s.revision();
    s.checkpoint()?;
    let store = RefCell::new(s);
    let task = Task {
        service: service.unwrap_or_else(|| Service {
            model: "scripted-control".into(),
            ..Default::default()
        }),
        budget,
        question: question.into(),
        context: passages::editor(case, &before),
        revision: base,
        read_only,
    };
    task.validate()?;
    let config = json!({"model":task.service.model,"provider":format!("{:?}",task.service.provider),
        "permission":level,"budget":{"tokens":budget.tokens,"batches":budget.batches,"seconds":budget.seconds,
        "micros":budget.micros,"rate":budget.rate}});
    let started = Instant::now();
    let control = Control {
        until: started + Duration::from_secs(budget.seconds),
        stop: Arc::new(AtomicBool::new(false)),
    };
    let grant = access::manage(root, "issue", Some(level))?;
    let guard = Grant {
        root,
        id: grant["id"].as_str().unwrap().into(),
    };
    let trace = RefCell::new(Trace::default());
    let client = mcp::Client::connect(Endpoint {
        store: &store,
        case,
        token: grant["token"].as_str().unwrap(),
        log: &trace,
    })?;
    let post = |service: &Service, body: &str, c: &Control| {
        let mut log = trace.borrow_mut();
        let turn = log.transfers.len() - 1;
        log.transfers[turn]["attempted"] = json!(true);
        let reply = if live {
            provider::post(service, body, c).inspect_err(|_| log.blocked = true)?
        } else {
            script::reply(case, turn, &store.borrow(), body)?
        };
        log.transfers[turn]["reported_tokens"] = json!(service.parse(&reply)?.1);
        Ok(reply)
    };
    let review = |id: &str, decision: Decision| {
        let mut s = store.borrow_mut();
        let mut log = trace.borrow_mut();
        if matches!(decision, Decision::Reject) {
            access::manage(root, "reject", Some(id))?;
            log.decisions.push("reject");
            return Ok(None);
        }
        if case == "stale" {
            s.apply(
                json!([{"op":"track.update","id":"trk_guide","value":{"mute":true}}]),
                false,
            )?;
            log.decisions.push("stale");
        } else {
            log.decisions.push("accept");
        }
        let rev = access::approve(&mut s, id)?["revision"]
            .as_u64()
            .ok_or_else(|| fail("Missing committed revision"))?;
        log.revisions.push(rev);
        Ok(Some(rev))
    };
    let end = session(
        task,
        &control,
        client,
        |e| event(case, live, &trace, e),
        post,
        review,
    );
    drop(guard);
    let clean = access::manage(root, "list", None)
        .is_ok_and(|registry| registry["pending"] == json!({}) && registry["grants"] == json!([]));
    let head = store.borrow().project.hash();
    let revision = store.borrow().revision();
    drop(store);
    // Preserve transfer and review evidence even when verification itself fails.
    let log = trace.into_inner();
    let replay = Store::open(root, true).and_then(|after| {
        after.check_assets()?;
        if after.project.hash() != head || after.revision() != revision {
            return Err(fail("Replayed head changed"));
        }
        cases::score(case, &before, base, &after, &log, &end)
    });
    let mut checks = match replay {
        Ok(mut checks) => {
            checks["replay"] = json!(true);
            checks
        }
        Err(e) => json!({"replay":false,"verification_error":e.code}),
    };
    checks["grant_cleanup"] = json!(clean);
    let reason = end.as_ref().err().map(|e| match e.message.as_str() {
        "Token budget reached." => "token_limit",
        "Batch budget reached." => "batch_limit",
        "Time budget reached." => "time_limit",
        "Task step limit reached." => "step_limit",
        "Spending budget reached." => "spend_limit",
        "Request declined." | "Stopped by owner" => "owner_declined",
        "Context limit reached. Start a shorter task." => "context_limit",
        _ => e.code.as_str(),
    });
    let passed = checks.as_object().unwrap().values().all(|v| v == true);
    let status = if !clean || checks["replay"] != true {
        "failed"
    } else if log.blocked {
        "blocked"
    } else if passed {
        "passed"
    } else {
        "failed"
    };
    if live && let Err(e) = &end {
        println!("Session ended {}", json!(e.message));
    }
    Ok(
        json!({"case":case,"mode":if live{"provider"}else{"scripted"},"status":status,
        "configuration":config,"elapsed_ms":started.elapsed().as_millis(),"checks":checks,"revision_before":base,
        "revision_after":revision,"project_before":before.hash(),"project_after":head,
        "observations":{"identified_route":log.found_target,"linked_clips":log.linked,"discovered_after_error":log.corrected,
            "snapshot_comparison":log.compared,"explicit_undo":log.explicit_undo,"proposed_gain_db":log.mix_offers},
        "requests":log.transfers,"calls":log.calls,"tool_errors":log.errors,"terminal_error":reason,
        "reviews":log.decisions,"approved_revisions":log.revisions,"peaks_dbfs":log.peaks}),
    )
}

fn number(key: &str) -> u64 {
    std::env::var(key)
        .expect("Use tools/evaluate_assistant.py")
        .parse()
        .expect("Expected number")
}

// The launcher creates a new isolated root for every run. No test should
// pick up a user's existing song or change process-wide settings.
#[test]
#[ignore = "use tools/evaluate_assistant.py with a fresh evidence directory"]
fn run_suite() {
    let out = PathBuf::from(std::env::var_os("ALUJO_EVAL_OUT").expect("Missing output"));
    assert!(out.is_absolute() && !out.exists());
    fs::create_dir(&out).unwrap();
    assert_eq!(
        std::env::var_os("ALUJO_HOME").unwrap(),
        out.join("settings").as_os_str()
    );
    let mode = std::env::var("ALUJO_EVAL_MODE").unwrap();
    let live = mode != "scripted";
    if live {
        assert!(
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            "Live evaluations require an interactive terminal"
        );
    }
    let service = live.then(|| Service {
        provider: match mode.as_str() {
            "local" => Provider::Local,
            "openai" => Provider::OpenAi,
            "anthropic" => Provider::Anthropic,
            "google" => Provider::Google,
            _ => panic!("Unknown mode"),
        },
        model: std::env::var("ALUJO_EVAL_MODEL").unwrap(),
        port: u16::try_from(number("ALUJO_EVAL_PORT")).unwrap(),
        ..Default::default()
    });
    let limit = Budget {
        tokens: number("ALUJO_EVAL_TOKENS"),
        micros: number("ALUJO_EVAL_MICROS"),
        rate: number("ALUJO_EVAL_RATE"),
        ..Default::default()
    };
    let selected = std::env::var("ALUJO_EVAL_CASE").unwrap();
    let mut file = fs::File::create_new(out.join("scores.jsonl")).unwrap();
    let mut passed = 0;
    let mut total = 0;
    for &(id, question) in cases::CASES {
        if selected != "all" && selected != id {
            continue;
        }
        println!("\n{id} - {question}");
        let root = out.join(id);
        let mut row = match evaluate(&root, id, service.clone(), limit) {
            Ok(row) => row,
            Err(e) => {
                json!({"case":id,"mode":mode,"status":"blocked","setup_or_replay_error":e.code})
            }
        };
        row["suite"] = json!(2);
        row["build"] = json!(std::env::var("ALUJO_EVAL_BUILD").unwrap());
        row["platform"] = json!([std::env::consts::OS, std::env::consts::ARCH]);
        writeln!(file, "{row}").unwrap();
        file.sync_all().unwrap();
        println!("{id} {} {}", row["status"], row["checks"]);
        total += 1;
        passed += usize::from(row["status"] == "passed");
        if live
            && (row["status"] == "blocked"
                || row["checks"]["grant_cleanup"] != true
                || row["checks"]["replay"] != true)
        {
            break;
        }
    }
    assert!(total > 0);
    assert_eq!(
        passed, total,
        "Review scores.jsonl. Blocked trials are not passes."
    );
}

#[test]
fn corrected_schema_error_is_still_recorded() {
    struct Catalogue<'a>(&'a std::cell::Cell<usize>);
    impl mcp::Endpoint for Catalogue<'_> {
        fn call(&mut self, name: &str, args: Value) -> Result<Value> {
            match name {
                "overview" => Ok(json!({"revision":0})),
                "query" => {
                    self.0.set(self.0.get() + 1);
                    assert_eq!(args["limit"], 1);
                    Ok(json!({"items":[]}))
                }
                _ => panic!("Unexpected tool"),
            }
        }
    }
    let trace = RefCell::new(Trace::default());
    let task = Task {
        question: "Inspect".into(),
        context: json!({}),
        revision: 0,
        read_only: true,
        service: Service {
            model: "control".into(),
            ..Default::default()
        },
        budget: Budget::default(),
    };
    let control = Control {
        until: Instant::now() + Duration::from_secs(30),
        stop: Arc::new(AtomicBool::new(false)),
    };
    let mut turn = 0;
    let dispatched = std::cell::Cell::new(0);
    session(task,&control,mcp::Client::connect(Catalogue(&dispatched)).unwrap(),
        |e|event("inspect",false,&trace,e),
        |_,_,_| {
            turn+=1;
            let action = if turn<=2 {
                json!({"message":"test","tool":"query","arguments":{"select":"tracks","limit":turn-1}})
            } else {json!({"message":"done"})};
            Ok(json!({"choices":[{"message":{"content":action.to_string()}}]}))
        },|_,_|panic!("unexpected proposal")).unwrap();
    let t = trace.into_inner();
    assert_eq!(t.errors, ["E_SCHEMA"]);
    assert_eq!(t.calls.len(), 1);
    assert_eq!(t.calls[0]["ok"], false);
    assert_eq!(dispatched.get(), 1);
}

#[test]
fn proposal_evidence_requires_exact_changes_and_prior_discovery() {
    let mut card = Card {
        id: "test".into(),
        base: 1,
        ops: cases::pan("trk_guide", 0.25),
        diff: json!([{"path":["tracks","trk_guide","pan"],"after":0.25}]),
        reply: mpsc::channel().0,
    };
    assert_eq!(guide_change(&card, "pan"), Some(0.25));
    card.ops[0]["value"]["mute"] = json!(true);
    assert_eq!(guide_change(&card, "pan"), None);
    card.ops = cases::pan("trk_guide", 0.25);
    card.ops
        .as_array_mut()
        .unwrap()
        .push(json!({"op":"track.create"}));
    assert_eq!(guide_change(&card, "pan"), None);
    card.ops = cases::pan("trk_guide", 0.25);
    card.diff
        .as_array_mut()
        .unwrap()
        .push(json!({"after":true}));
    assert_eq!(guide_change(&card, "pan"), None);
    card.diff.as_array_mut().unwrap().pop();
    for discovered in [None, Some(0), Some(1)] {
        let trace = RefCell::new(Trace {
            discovered,
            ..Default::default()
        });
        let (reply, _rx) = mpsc::channel();
        event(
            "recover",
            false,
            &trace,
            Event::Review(Card {
                id: card.id.clone(),
                base: card.base,
                ops: card.ops.clone(),
                diff: card.diff.clone(),
                reply,
            }),
        )
        .unwrap();
        assert_eq!(trace.borrow().corrected, discovered == Some(1));
    }
}
