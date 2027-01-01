//! Shared immutable PCM objects. Project paths always remain ordinary files.
//! Neither playback nor replay knows about the per-user cache.
use super::*;

pub(super) fn location() -> Option<PathBuf> {
    // Tests inject scratch paths. Never resolve or mutate a developer's cache.
    if cfg!(test) {
        return None;
    }
    let env_path = |key| std::env::var_os(key).map(PathBuf::from);
    let base = if let Some(dir) = env_path("ALUJO_CACHE_DIR") {
        dir
    } else {
        #[cfg(windows)]
        let user = env_path("LOCALAPPDATA")?;
        #[cfg(target_os = "macos")]
        let user = env_path("HOME")?.join("Library/Caches");
        #[cfg(not(any(windows, target_os = "macos")))]
        let user = env_path("XDG_CACHE_HOME")
            .filter(|p| p.is_absolute())
            .or_else(|| env_path("HOME").map(|p| p.join(".cache")))?;
        user.join("alujo")
    };
    base.is_absolute().then(|| base.join("pcm-v1"))
}

use super::media::verified;

// Hard links never overwrite existing entries. If the volume or permissions
// prevent linking, retain the independent WAV and keep the import successful.
pub(super) fn store(
    root: &Path,
    cache: Option<&Path>,
    hash: &str,
    rate: u32,
    pcm: &[Stereo],
) -> Result<()> {
    let name = format!("{hash}.wav");
    let path = directory(root, "assets")?.join(&name);
    if path.is_symlink() || path.try_exists()? {
        return verified(&path, hash, rate, pcm.len());
    }
    let shared = cache
        .filter(|dir| !dir.is_symlink())
        .map(|dir| dir.join(&name));
    if let Some(src) = &shared
        && src.is_file()
        && verified(src, hash, rate, pcm.len()).is_ok()
        && fs::hard_link(src, &path).is_ok()
    {
        return Ok(());
    }
    // The codec flushes a complete sibling and renames it atomically. Publish
    // only after this succeeds, never by linking the user's source file.
    audio::write(&path, rate, pcm, 32, 0)?;
    if let Some(dest) = shared
        && let Some(dir) = dest.parent()
        && !dest.exists()
    {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        if builder.create(dir).is_ok() && !dir.is_symlink() {
            let _ = fs::hard_link(&path, dest);
        }
    }
    Ok(())
}

/// Materialize independent WAV files for the current project without changing
/// revision, PCM identity or any files outside the project. Hold its writer lock.
pub fn collect(root: &Path, project: &Project) -> Result<Value> {
    collect_with_cache(root, project, location().as_deref())
}

pub(super) fn collect_with_cache(
    root: &Path,
    project: &Project,
    cache: Option<&Path>,
) -> Result<Value> {
    project.validate()?;
    let mut media = media::Inventory::default();
    media.include_current(project)?;
    materialize(root, &media, cache)
}

pub(super) fn materialize(
    root: &Path,
    media: &media::Inventory,
    cache: Option<&Path>,
) -> Result<Value> {
    // Check all non-cacheable dependencies before replacing any WAV.
    media.check_support(root)?;
    let originals = media.originals.len();
    let dir = directory(root, "assets")?;
    let mut restored = 0;
    let mut bytes = 0;
    for (hash, &(rate, frames)) in &media.wavs {
        let name = format!("{hash}.wav");
        let dest = dir.join(&name);
        let src = if dest.is_symlink() || dest.try_exists()? {
            dest.clone()
        } else {
            restored += 1;
            cache
                .filter(|dir| !dir.is_symlink())
                .map(|dir| dir.join(&name))
                .filter(|p| p.is_file())
                .ok_or_else(|| Error::new("E_ASSET_MISSING", "assets", hash))?
        };
        if src.is_symlink() || !src.is_file() || src.metadata()?.len() > 512 * 1024 * 1024 {
            return Err(Error::new(
                "E_PERMISSION",
                "assets",
                "Expected a regular local WAV up to 512 MiB",
            ));
        }
        let temp = dir.join(format!(".collect-{hash}-{}.wav", std::process::id()));
        let mut copy = fs::File::create_new(&temp)?;
        let result: Result<()> = (|| {
            bytes += std::io::copy(&mut fs::File::open(src)?, &mut copy)?;
            copy.sync_all()?;
            drop(copy);
            verified(&temp, hash, rate, frames)?;
            fs::rename(&temp, &dest)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result?;
    }
    Ok(json!({"assets":media.wavs.len(),"originals":originals,"restored":restored,"bytes":bytes}))
}
