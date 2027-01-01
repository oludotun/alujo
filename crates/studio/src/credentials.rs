//! Per-output disclosures. Signed exports run the bundled fixed SDK script in
//! isolated Python mode and validate the detached credential before publishing.
use crate::{Error, Result, audio};
use alujo_kernel::Stereo;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

fn bad(message: &str) -> Error {
    Error::new("E_VERIFY", "provenance", message)
}
fn sibling(audio: &Path, suffix: &str) -> PathBuf {
    let mut name = audio.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
fn configured(name: &str) -> Result<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
        .ok_or_else(|| {
            Error::new(
                "E_CREDENTIAL",
                name,
                "Set an absolute path in the owner environment",
            )
        })
}
pub fn signer_ready() -> bool {
    ["ALUJO_C2PA_PYTHON", "ALUJO_C2PA_CERT", "ALUJO_C2PA_KEY"]
        .iter()
        .all(|key| configured(key).is_ok())
}

fn sdk(audio: &Path, record: &Value, sign: bool) -> Result<Value> {
    let ext = audio
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "wav" | "flac" | "aif" | "aiff" | "rf64") {
        return Err(bad("Expected WAV, RF64, AIFF or FLAC audio"));
    }
    let mut cmd = Command::new(configured("ALUJO_C2PA_PYTHON")?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    if sign {
        configured("ALUJO_C2PA_CERT")?;
        configured("ALUJO_C2PA_KEY")?;
    } else {
        cmd.env_remove("ALUJO_C2PA_KEY")
            .env_remove("ALUJO_C2PA_CERT");
    }
    let manifest = sibling(audio, ".c2pa");
    if manifest.is_symlink()
        || (!sign && (!manifest.is_file() || manifest.metadata()?.len() > 64 * 1024 * 1024))
    {
        return Err(bad("Missing or invalid C2PA sidecar"));
    }
    let mut child = cmd
        .args([
            "-I",
            "-B",
            "-c",
            include_str!("credential.py"),
            if sign { "sign" } else { "verify" },
        ])
        .arg(audio)
        .arg(&manifest)
        .env_remove("ALUJO_AGENT_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let write = child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(record)?);
    let result = child.wait_with_output()?;
    if write.is_err() || !result.status.success() {
        return Err(bad(if sign {
            "C2PA signing failed. Check the SDK, certificate chain and ES256 key."
        } else {
            "C2PA signature, audio or provenance mismatch"
        }));
    }
    let mut status: Value = serde_json::from_slice(&result.stdout)?;
    if status["signature_valid"] != true {
        return Err(bad("Invalid C2PA response"));
    }
    status["manifest_hash"] = json!(blake3::hash(&fs::read(manifest)?).to_string());
    Ok(status)
}

pub fn verify(audio: &Path) -> Result<Value> {
    let path = sibling(audio, ".provenance.json");
    if path.is_symlink()
        || audio.is_symlink()
        || !path.is_file()
        || path.metadata()?.len() > 64 * 1024 * 1024
    {
        return Err(bad("Missing or invalid disclosure"));
    }
    let record: Value = serde_json::from_slice(&fs::read(path)?)?;
    sdk(audio, &record, false)
}

pub fn check(audio: &Path, record: &Value, signed: bool) -> Result<Value> {
    let path = sibling(audio, ".provenance.json");
    if path.is_symlink()
        || !path.is_file()
        || path.metadata()?.len() > 64 * 1024 * 1024
        || fs::read(path)? != serde_json::to_vec_pretty(record)?
    {
        return Err(bad("Output disclosure differs from project history"));
    }
    if signed {
        sdk(audio, record, false)
    } else {
        Ok(Value::Null)
    }
}

pub fn publish(
    path: &Path,
    rate: u32,
    pcm: &[Stereo],
    bits: u16,
    seed: u64,
    record: &Value,
    signed: bool,
) -> Result<Value> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().unwrap_or(Path::new("."));
    let manifest = sibling(path, ".c2pa");
    if !signed && manifest.try_exists()? {
        return Err(bad(
            "An existing signed export requires a new filename or signed replacement",
        ));
    }
    let mut targets = vec![path.to_owned(), sibling(path, ".provenance.json")];
    if signed {
        targets.push(manifest);
    }
    for target in &targets {
        if target.is_symlink() || (target.try_exists()? && !target.is_file()) {
            return Err(bad("Expected regular local output files"));
        }
    }
    let stage = loop {
        let tmp = dir.join(format!(
            ".alujo-export-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&tmp) {
            Ok(()) => break tmp,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let mut backups = Vec::new();
    let mut installed = Vec::new();
    let result = (|| -> Result<Value> {
        let file = stage.join(path.file_name().ok_or_else(|| bad("Expected filename"))?);
        audio::write(&file, rate, pcm, bits, seed)?;
        let bytes = serde_json::to_vec_pretty(record)?;
        if bytes.len() > 64 * 1024 * 1024 {
            return Err(bad("Disclosure too large"));
        }
        fs::write(sibling(&file, ".provenance.json"), bytes)?;
        let status = if signed {
            sdk(&file, record, true)?
        } else {
            Value::Null
        };
        // Keep previous files until encoding and credential verification both succeed.
        for (i, target) in targets.iter().enumerate() {
            if target.try_exists()? {
                let backup = stage.join(format!("previous-{i}"));
                fs::rename(target, &backup)?;
                backups.push((backup, target));
            }
        }
        for target in &targets {
            fs::rename(stage.join(target.file_name().unwrap()), target)?;
            installed.push(target);
        }
        Ok(status)
    })();
    if result.is_err() {
        for target in installed {
            let _ = fs::remove_file(target);
        }
        for (backup, target) in backups {
            fs::rename(backup, target)?;
        }
    }
    let _ = fs::remove_dir_all(&stage);
    result
}
