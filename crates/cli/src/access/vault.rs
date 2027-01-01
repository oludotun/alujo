//! Grants are local to the OS account and canonical project location. Neither
//! the journal nor an agent-supplied request can define an identity or level.
use super::*;
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{BufRead, BufReader},
};

#[derive(Serialize, Deserialize)]
struct Grant {
    level: Level,
    verifier: String,
    genesis: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Registry {
    grants: BTreeMap<String, Grant>,
    pending: BTreeMap<String, Proposal>,
}

pub(super) struct Vault {
    _lock: File,
    path: PathBuf,
    records: Registry,
}

fn random() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| denied("OS randomness unavailable"))?;
    Ok(blake3::Hash::from_bytes(bytes).to_string())
}

fn directory(root: &Path) -> Result<PathBuf> {
    let env = |k| {
        std::env::var_os(k)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let base = env("ALUJO_HOME")
        .or_else(|| {
            if cfg!(windows) {
                env("LOCALAPPDATA").map(|dir| dir.join("Alujo"))
            } else if cfg!(target_os = "macos") {
                env("HOME").map(|dir| dir.join("Library/Application Support/Alujo"))
            } else {
                env("XDG_CONFIG_HOME")
                    .or_else(|| env("HOME").map(|dir| dir.join(".config")))
                    .map(|dir| dir.join("Alujo"))
            }
        })
        .filter(|d| d.is_absolute())
        .ok_or_else(|| denied("No private settings directory"))?;
    let dir = base.join("agent-access");
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir)?;
    if dir.is_symlink() || dir.canonicalize()?.starts_with(root) {
        return Err(denied("Keep agent settings outside the project"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if dir.metadata()?.permissions().mode() & 0o077 != 0 {
            return Err(denied("Agent settings must be private to this user"));
        }
    }
    Ok(dir)
}

impl Vault {
    pub fn open(root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        let dir = directory(&root)?;
        let key = blake3::hash(root.as_os_str().as_encoded_bytes()).to_string();
        let path = dir.join(key).with_extension("json");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))?;
        lock.lock()?;
        let records = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Registry::default(),
            Err(e) => return Err(e.into()),
        };
        Ok(Self {
            _lock: lock,
            path,
            records,
        })
    }

    fn save(&self) -> Result<()> {
        atomic(&self.path, &serde_json::to_vec(&self.records)?)
    }

    pub fn authenticate(&self, token: &str, genesis: &str) -> Result<(String, Level)> {
        let fail = || denied("Missing, invalid or revoked project token");
        let hash = blake3::hash(token.as_bytes());
        let id = hash.to_string()[..24].to_owned();
        let grant = self.records.grants.get(&id).ok_or_else(fail)?;
        if grant.genesis != genesis || blake3::Hash::from_hex(&grant.verifier).ok() != Some(hash) {
            return Err(fail());
        }
        Ok((id, grant.level))
    }

    pub fn propose(&mut self, proposal: Proposal) -> Result<String> {
        if self.records.pending.len() >= 32 || serde_json::to_vec(&proposal)?.len() > 524288 {
            return Err(Error::new(
                "E_BUSY",
                "approval",
                "Review pending proposals or submit a smaller edit",
            ));
        }
        let id = random()?[..24].to_owned();
        self.records.pending.insert(id.clone(), proposal);
        self.save()?;
        Ok(id)
    }

    pub fn pending(&self, id: &str, genesis: &str) -> Result<&Proposal> {
        let p = self
            .records
            .pending
            .get(id)
            .ok_or_else(|| denied("Unknown or resolved proposal"))?;
        if !self
            .records
            .grants
            .get(&p.grant)
            .is_some_and(|g| g.genesis == genesis && g.level == p.level)
        {
            return Err(denied("The grant is no longer valid"));
        }
        Ok(p)
    }

    pub fn consume(&mut self, id: &str, genesis: &str) -> Result<Proposal> {
        self.pending(id, genesis)?;
        let p = self.records.pending.remove(id).unwrap();
        // An interrupted approval can be proposed again, never replayed blindly.
        self.save()?;
        Ok(p)
    }

    fn issue(&mut self, level: Level, genesis: String) -> Result<Value> {
        let token = random()?;
        let verifier = blake3::hash(token.as_bytes()).to_string();
        let id = verifier[..24].to_owned();
        self.records.grants.insert(
            id.clone(),
            Grant {
                level,
                verifier,
                genesis,
            },
        );
        self.save()?;
        Ok(json!({"id":id,"level":level,"token":token}))
    }
}

fn genesis(root: &Path) -> Result<String> {
    check_project(root)?;
    let mut line = String::new();
    BufReader::new(File::open(root.join("ops.jsonl"))?).read_line(&mut line)?;
    let first: Value = serde_json::from_str(&line)?;
    first["checksum"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| denied("Invalid project"))
}

pub fn preflight(root: &Path, token: &str) -> Result<()> {
    Vault::open(root)?.authenticate(token, &genesis(root)?)?;
    Ok(())
}

/// Local owner actions only. No agent or MCP method dispatches here.
pub fn manage(root: &Path, action: &str, value: Option<&str>) -> Result<Value> {
    let mut vault = Vault::open(root)?;
    let records = &mut vault.records;
    match (action, value) {
        ("issue", arg) => vault.issue(Level::parse(arg.unwrap_or("suggest"))?, genesis(root)?),
        ("list", None) => {
            let grants: Vec<_> = records
                .grants
                .iter()
                .map(|(id, g)| json!({"id":id,"level":g.level}))
                .collect();
            Ok(json!({"grants":grants,"pending":records.pending}))
        }
        ("revoke", Some(id)) => {
            records
                .grants
                .remove(id)
                .ok_or_else(|| denied("Unknown grant"))?;
            records.pending.retain(|_, p| p.grant != id);
            vault.save()?;
            Ok(json!({"revoked":id}))
        }
        ("reject", Some(id)) => {
            records
                .pending
                .remove(id)
                .ok_or_else(|| denied("Unknown or resolved proposal"))?;
            vault.save()?;
            Ok(json!({"rejected":id}))
        }
        _ => Err(Error::new(
            "E_SCHEMA",
            "access",
            "Expected issue [read|suggest|branch|direct], list, revoke ID or reject ID",
        )),
    }
}
