//! A disposable peer with fault cases that are never present in the application.
use alujo_ai::{Queue, Request, State, Ticket, WORKER_FLAG, manifest};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    thread,
    time::Duration,
};

fn send(frame: Value) {
    let bytes = serde_json::to_vec(&frame).unwrap();
    let mut out = std::io::stdout().lock();
    out.write_all(&(bytes.len() as u32).to_le_bytes()).unwrap();
    out.write_all(&bytes).unwrap();
    out.flush().unwrap();
}

fn peer() {
    let mut input = std::io::stdin().lock();
    let mut job = Request::example(0);
    let mut percent = 0;
    loop {
        let mut len = [0; 4];
        if input.read_exact(&mut len).is_err() {
            return;
        }
        let mut bytes = vec![0; u32::from_le_bytes(len) as usize];
        input.read_exact(&mut bytes).unwrap();
        let msg: Value = serde_json::from_slice(&bytes).unwrap();
        let id = &msg["id"];
        let method = msg["method"].as_str().unwrap();
        let result = match method {
            "initialize" => json!({"version":1,"manifest":manifest()}),
            "submit" => {
                assert_eq!(msg["params"]["model"], manifest().id());
                job = serde_json::from_value(msg["params"]["job"].clone()).unwrap();
                match job.seed {
                    81 => std::process::exit(81),
                    82 => {
                        send(
                            json!({"jsonrpc":"2.0","id":id,"error":{"code":-32001,"message":"out of memory"}}),
                        );
                        return;
                    }
                    85 => {
                        std::io::stdout()
                            .write_all(&u32::MAX.to_le_bytes())
                            .unwrap();
                        return;
                    }
                    88 => {
                        send(json!({"jsonrpc":"2.0","id":9999,"result":{"key":job.key()}}));
                        return;
                    }
                    _ => (),
                }
                json!({"key":job.key()})
            }
            "progress" => {
                if job.seed == 83 && percent > 0 {
                    thread::sleep(Duration::from_secs(30));
                }
                if job.seed != 86 {
                    percent += 25;
                }
                thread::sleep(Duration::from_millis(25));
                json!({"percent":percent})
            }
            "result" => {
                let mut bytes = blake3::hash(job.key().as_bytes()).as_bytes()
                    [..usize::from(job.dimensions)]
                    .to_vec();
                if job.seed == 84 {
                    bytes[0] ^= 1;
                }
                json!({"output":blake3::hash(&bytes).to_string(),"data":bytes})
            }
            "cancel" => json!({"cancelled":true}),
            _ => panic!("bad method"),
        };
        send(json!({"jsonrpc":"2.0","id":id,"result":result}));
        if method == "result" && job.seed == 87 {
            std::process::exit(87);
        }
        if matches!(method, "result" | "cancel") {
            return;
        }
    }
}

// The wall clock only bounds the test of a potentially stalled process.
#[allow(clippy::disallowed_methods, clippy::disallowed_types)]
fn wait(ticket: &Ticket, ready: impl Fn(&State) -> bool) -> State {
    let start = std::time::Instant::now();
    loop {
        let state = ticket.state();
        if ready(&state) {
            return state;
        }
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "unexpected state {state:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}
fn complete(ticket: &Ticket, cached: bool) -> String {
    let state = wait(ticket, State::finished);
    let State::Complete { output, reused } = state else {
        panic!("{state:?}")
    };
    assert_eq!(reused, cached);
    assert!(!ticket.cancel());
    output
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some(WORKER_FLAG) {
        return peer();
    }
    let root = std::env::temp_dir().join(format!("alujo-queue-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let q = Queue::new(root.clone()).unwrap();
    let id = manifest().id();
    let submit = |seed| q.submit(Request::example(seed), &id).unwrap();
    let mut other = manifest();
    other.weights_licence.push('!');
    assert_eq!(
        q.submit(Request::example(1), &other.id())
            .err()
            .unwrap()
            .code,
        "E_LICENCE"
    );
    let mut req = Request::example(1);
    let key = req.key();
    req.dimensions = 9;
    assert_ne!(req.key(), key);
    req.input = "../outside".into();
    assert!(q.submit(req, &id).is_err());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

    q.pause(true);
    let a = submit(1);
    wait(&a, |s| matches!(s, State::Paused { .. }));
    let b = submit(2);
    assert_eq!(b.state(), State::Queued);
    assert!(b.cancel());
    q.pause(false);
    wait(&a, |s| matches!(s, State::Running { percent: 25..=75 }));
    q.pause(true);
    let paused = wait(&a, |s| matches!(s, State::Paused { .. }));
    thread::sleep(Duration::from_millis(120));
    assert_eq!(a.state(), paused);
    assert!(a.cancel());
    q.pause(false);
    let hung = submit(83);
    wait(&hung, |s| matches!(s, State::Running { percent: 25 }));
    assert!(hung.cancel());
    for seed in [81, 82, 84, 85, 86, 87, 88, 83] {
        let t = submit(seed);
        let state = wait(&t, State::finished);
        let State::Failed { code, .. } = state else {
            panic!("case {seed}: {state:?}")
        };
        assert_eq!(code, if seed == 82 { "E_MEMORY" } else { "E_WORKER" });
    }
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    let first = submit(3);
    let duplicate = submit(3);
    let output = complete(&first, false);
    assert_eq!(complete(&duplicate, true), output);
    assert_ne!(complete(&submit(4), false), output);
    let path = root.join("objects").join(&output);
    let reference = fs::read(&path).unwrap();
    fs::write(&path, b"broken").unwrap();
    assert_eq!(complete(&submit(3), false), output);
    assert_eq!(fs::read(&path).unwrap(), reference);
    fs::write(root.join("jobs").join(first.key()), b"wrong key").unwrap();
    assert_eq!(complete(&submit(3), false), output);
    q.pause(true);
    let last = submit(6);
    wait(&last, |s| matches!(s, State::Paused { .. }));
    let queued = submit(7);
    let rest: Vec<_> = (0..15).map(|_| submit(8)).collect();
    assert_eq!(
        q.submit(Request::example(9), &id).err().unwrap().code,
        "E_BUSY"
    );
    drop(q);
    assert!(rest.iter().all(|t| t.state() == State::Cancelled));
    assert_eq!(last.state(), State::Cancelled);
    assert_eq!(queued.state(), State::Cancelled);
    let again = Queue::new(root.clone()).unwrap();
    assert_eq!(
        complete(&again.submit(Request::example(3), &id).unwrap(), true),
        output
    );
    drop(again);
    fs::remove_dir_all(root).unwrap();
    println!(
        "Passed licence, queue, cancellation, pause, crash, OOM, protocol errors, timeout, cache repair and reopen"
    );
}
