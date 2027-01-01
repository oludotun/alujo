"""Give a disposable copy of the pinned VST3 example a nonempty component state."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def build(variant="stable"):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--offline", "--format-version", "1",
         "--manifest-path", "plugins/Cargo.toml", "--filter-platform", "x86_64-pc-windows-msvc"],
        cwd=ROOT))
    source = next(Path(p["manifest_path"]).parent for p in metadata["packages"]
                  if p["name"] == "vst3" and p["version"] == "0.3.0")
    work = Path(tempfile.mkdtemp(prefix="vst-state-", dir=ROOT / "target"))
    project = work / "example"
    shutil.copytree(source, project, ignore=shutil.ignore_patterns(".git", "target"))
    with (project / "Cargo.toml").open("a", encoding="utf-8") as f:
        f.write("\n[workspace]\n")
    path = project / "examples/gain.rs"
    code = path.read_text(encoding="utf-8")
    a = code.index("    unsafe fn setState(")
    b = code.index("\n}", a)
    code = code[:a] + """
    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        let mut bits = [0u8; 8];
        let mut n = 0;
        let r = ComRef::from_raw(state).unwrap().read(bits.as_mut_ptr().cast(), 8, &mut n);
        if r != kResultOk || n != 8 { return kResultFalse; }
        self.gain.store(u64::from_le_bytes(bits), Ordering::Relaxed);
        kResultOk
    }
    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        let mut bits = self.gain.load(Ordering::Relaxed).to_le_bytes();
        let stream = ComRef::from_raw(state).unwrap();
        let mut n = 0;
        if stream.write(bits.as_mut_ptr().cast(), 8, &mut n) != kResultOk || n != 8 {
            return kResultFalse;
        }
        let mut end = 0;
        if stream.tell(&mut end) != kResultOk || end != 8 { return kResultFalse; }
        stream.seek(0, 0, ptr::null_mut())
    }""" + code[b:]
    if variant == "varies":
        code = code.replace("let gain = f64::from_bits(self.gain.load(Ordering::Relaxed)) as f32;",
                            "let gain = f64::from_bits(self.gain.load(Ordering::Relaxed)) as f32"
                            " + (std::process::id() as f32 / 1000000.0);")
    if variant == "drift":
        # Accept the checkpoint but deliberately restore the wrong gain.
        code = code.replace("self.gain.store(u64::from_le_bytes(bits), Ordering::Relaxed);",
                            "self.gain.store(0.75_f64.to_bits(), Ordering::Relaxed);")
    if variant == "fails":
        code = code.replace("self.gain.store(u64::from_le_bytes(bits), Ordering::Relaxed);",
                            "if n == 8 { return kResultFalse; }")
    if variant == "latency":
        a = code.index("    unsafe fn getLatencySamples(")
        b = code.index("\n    }", a)
        code = (code[:a] + "    unsafe fn getLatencySamples(&self) -> u32 {\n"
                "        if self.gain.load(Ordering::Relaxed) == 1.0f64.to_bits() { 0 } else { 37 }"
                + code[b:])
    if variant == "crash":
        code = code.replace("fn GetPluginFactory() -> *mut IPluginFactory {",
                            "fn GetPluginFactory() -> *mut IPluginFactory { std::process::exit(7);")
    if variant == "timeout":
        code = code.replace("fn GetPluginFactory() -> *mut IPluginFactory {",
                            "fn GetPluginFactory() -> *mut IPluginFactory {"
                            " std::thread::sleep(std::time::Duration::from_secs(60));")
    if variant == "editor":
        # Require a counted short read of the eight-byte component state.
        code = code.replace("let mut bits = [0u8; 8];", "let mut bits = [0u8; 16];")
        code = code.replace("read(bits.as_mut_ptr().cast(), 8,", "read(bits.as_mut_ptr().cast(), 16,")
        code = code.replace("u64::from_le_bytes(bits)", "u64::from_le_bytes(bits[..8].try_into().unwrap())")
        for module in ("window", "vst"):
            shutil.copyfile(ROOT / f"plugins/editor_fixture/{module}.rs",
                            path.parent / f"{module}.rs")
        code = code.replace("struct GainController {", """mod window;
mod vst;
struct GainController {
    handler: std::cell::RefCell<Option<vst3::ComPtr<IComponentHandler>>>,""")
        code = code.replace("gain: Cell<f64>,", "gain: std::rc::Rc<Cell<f64>>,")
        code = code.replace("gain: Cell::new(1.0),", "gain: Cell::new(1.0).into(), handler: Default::default(),")
        a = code.index("    unsafe fn setComponentHandler(")
        b = code.index("\n}", a)
        code = code[:a] + """
    unsafe fn setComponentHandler(&self, p: *mut IComponentHandler) -> tresult {
        self.handler.replace(ComRef::from_raw(p).map(|h| h.to_com_ptr()));
        kResultOk
    }
    unsafe fn createView(&self, _: *const c_char) -> *mut IPlugView {
        let handler = self.handler.borrow().clone().unwrap();
        ComWrapper::new(vst::View { handler, gain: self.gain.clone(), fail: self.gain.get() == 0.5 })
            .to_com_ptr::<IPlugView>().unwrap().into_raw()
    }""" + code[b:]
    path.write_text(code, encoding="utf-8")
    subprocess.run(["cargo", "build", "--release", "--example", "gain", "--offline",
                    "-j", "1", "--target-dir", work / "build"], cwd=project, check=True)
    return shutil.copyfile(work / "build/release/examples/gain.dll", work / "gain.vst3")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--variant", choices=("stable", "varies", "fails", "drift", "crash",
                                              "latency", "editor", "timeout"), default="stable")
    print(build(parser.parse_args().variant))
