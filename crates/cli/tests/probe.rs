use std::process::Command;

#[test]
fn probe_matches_golden_hashes() {
    let output = Command::new(env!("CARGO_BIN_EXE_alujo"))
        .arg("probe")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        include_str!("../../../tests/golden/phase0/probe.txt")
            .lines()
            .collect::<Vec<_>>()
    );
}

#[test]
fn unknown_command_fails() {
    let output = Command::new(env!("CARGO_BIN_EXE_alujo"))
        .arg("unknown")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}
