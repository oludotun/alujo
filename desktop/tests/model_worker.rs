//! Enter the desktop worker before any window, project or device initialization.
use alujo_ai::{Request, WORKER_FLAG, manifest};
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

fn exchange(calls: &[(&str, Value)], success: bool) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_alujo-desktop"))
        .arg(WORKER_FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    for (index, (method, params)) in calls.iter().enumerate() {
        let request = serde_json::to_vec(&json!({
            "jsonrpc":"2.0", "id":index+1, "method":method, "params":params
        }))
        .unwrap();
        pipe.write_all(&(request.len() as u32).to_le_bytes())
            .unwrap();
        pipe.write_all(&request).unwrap();
    }
    drop(pipe);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.success(), success);
    let mut stream = output.stdout.as_slice();
    let mut replies = vec![];
    while !stream.is_empty() {
        let n = u32::from_le_bytes(stream[..4].try_into().unwrap()) as usize;
        let reply: Value = serde_json::from_slice(&stream[4..4 + n]).unwrap();
        assert_eq!(reply["jsonrpc"], "2.0");
        assert_eq!(reply["id"], replies.len() + 1);
        replies.push(reply["result"].clone());
        stream = &stream[4 + n..];
    }
    replies
}

#[test]
fn desktop_worker_protocol() {
    let job = Request::example(42);
    let hello = ("initialize", json!({"version":1}));
    let submit = ("submit", json!({"model":manifest().id(), "job":job}));
    let mut steps = vec![hello.clone(), submit.clone()];
    steps.extend((0..20).map(|_| ("progress", json!({}))));
    steps.push(("result", json!({})));
    let replies = exchange(&steps, true);
    assert_eq!(replies.len(), 23);
    assert_eq!(replies[0]["manifest"], json!(manifest()));
    assert_eq!(replies[1]["key"], job.key());
    assert_eq!(replies[21]["percent"], 100);
    let data: Vec<u8> = serde_json::from_value(replies[22]["data"].clone()).unwrap();
    assert_eq!(data.len(), 8);
    assert_eq!(replies[22]["output"], blake3::hash(&data).to_string());

    let cancelled = exchange(&[hello.clone(), submit, ("cancel", json!({}))], true);
    assert_eq!(cancelled[2], json!({"cancelled":true}));
    let bad = ("submit", json!({"model":"stale", "job":job}));
    assert_eq!(exchange(&[hello, bad], false).len(), 1);
}
