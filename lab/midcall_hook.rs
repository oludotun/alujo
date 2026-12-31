/// Appended only to disposable test plugins. This branch cannot return
/// to the processor. Bound an orphan's lifetime if its controller dies.
fn alujo_midcall() -> ! {
    let dir = std::env::temp_dir().join(format!("alujo-midcall-{}", std::process::id()));
    if std::fs::File::create_new(dir.join("entered")).is_err() {
        std::process::exit(87);
    }
    std::thread::sleep(std::time::Duration::from_secs(15));
    std::process::exit(88);
}
