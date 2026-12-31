use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn local_worker_needs_consent_and_reuses_committed_results() {
    let root = std::env::temp_dir().join(format!("alujo-cli-worker-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let run = |args: &[&str], expected: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_alujo"))
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(out.status.success(), expected, "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let models = run(&["models"], true);
    let model = &models["models"][0];
    assert_eq!(model["fixture"], true);
    assert_eq!(model["manifest"]["weights"], serde_json::json!([]));
    let check = |id: &str, ok| {
        run(
            &[
                "worker-check",
                root.to_str().unwrap(),
                "--accept-licence",
                id,
                "--seed",
                "42",
            ],
            ok,
        )
    };
    assert_eq!(check("wrong", false)["code"], "E_LICENCE");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    let id = model["id"].as_str().unwrap();
    let first = check(id, true);
    let second = check(id, true);
    assert_eq!(first["result"]["reused"], false);
    assert_eq!(second["result"]["reused"], true);
    assert_eq!(first["result"]["output"], second["result"]["output"]);
    assert_eq!(first["key"], second["key"]);
    let hash = first["result"]["output"].as_str().unwrap();
    assert_eq!(fs::read(root.join("objects").join(hash)).unwrap().len(), 8);
    fs::remove_dir_all(root).unwrap();
}
