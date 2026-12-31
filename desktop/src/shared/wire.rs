//! Per-user local transport. The project never selects the endpoint.
//! On Windows publish a fresh pipe name only once it is bound. On Unix keep
//! sockets in a verified private directory even where mode bits are ignored.
use super::*;
use interprocess::local_socket::{Listener, ListenerOptions, Stream, prelude::*};
use std::io::{Read, Write};

const MAX: usize = 128 * 1024 * 1024;
const PROTOCOL: u64 = 2;

pub(super) fn endpoint(root: &Path) -> Result<PathBuf> {
    let path = root.canonicalize()?;
    let id = blake3::hash(path.as_os_str().as_encoded_bytes()).to_hex();
    #[cfg(windows)]
    {
        let app =
            std::env::var_os("LOCALAPPDATA").ok_or_else(|| error("No local app data folder"))?;
        let dir = PathBuf::from(app).join("Alujo").join("sessions");
        std::fs::create_dir_all(&dir)?;
        Ok(dir.join(&id[..32]))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let uid = rustix::process::geteuid().as_raw();
        let dir = if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty()) {
            let runtime = PathBuf::from(dir);
            let meta = runtime.symlink_metadata()?;
            if !runtime.is_absolute()
                || !meta.is_dir()
                || meta.uid() != uid
                || meta.mode() & 0o077 != 0
            {
                return Err(error("Expected a private XDG runtime directory"));
            }
            runtime.join("alujo")
        } else {
            PathBuf::from(format!("/tmp/alujo-{uid}"))
        };
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return Err(error("Expected a private socket directory"));
        }
        Ok(dir.join(&id[..32]))
    }
}

#[cfg(windows)]
fn pipe(id: &str) -> Result<interprocess::local_socket::Name<'static>> {
    use interprocess::local_socket::GenericNamespaced;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(error("Invalid pipe identifier"));
    }
    Ok(format!("alujo-{id}").to_ns_name::<GenericNamespaced>()?)
}

pub(super) fn listen(root: &Path) -> Result<Listener> {
    let path = endpoint(root)?;
    #[cfg(windows)]
    {
        use interprocess::os::windows::{
            local_socket::ListenerOptionsExt, security_descriptor::SecurityDescriptor,
        };
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|e| error(&e.to_string()))?;
        let id = format!("{:032x}", u128::from_le_bytes(nonce));
        let acl = SecurityDescriptor::deserialize(widestring::u16cstr!("D:P(A;;GA;;;OW)"))?;
        let listener = ListenerOptions::new()
            .name(pipe(&id)?)
            .security_descriptor(acl)
            .create_sync()?;
        alujo_studio::store::atomic(&path, format!("{} {id}", std::process::id()).as_bytes())?;
        Ok(listener)
    }
    #[cfg(unix)]
    {
        use interprocess::local_socket::GenericFilePath;
        // Called only after Store has locked the project. Reclaim a dead server.
        Ok(ListenerOptions::new()
            .name(path.to_fs_name::<GenericFilePath>()?)
            .try_overwrite(true)
            .create_sync()?)
    }
}

fn connect(root: &Path) -> Result<Stream> {
    let path = endpoint(root)?;
    #[cfg(windows)]
    {
        let record = std::fs::read_to_string(path)?;
        let (pid, id) = record
            .split_once(' ')
            .ok_or_else(|| error("Invalid endpoint"))?;
        let stream = Stream::connect(pipe(id)?)?;
        if stream
            .peer_creds()?
            .pid()
            .is_none_or(|p| Some(p) != pid.parse().ok())
        {
            return Err(error("Engine changed during connection"));
        }
        Ok(stream)
    }
    #[cfg(unix)]
    {
        use interprocess::local_socket::GenericFilePath;
        Ok(Stream::connect(path.to_fs_name::<GenericFilePath>()?)?)
    }
}

fn read(input: &mut impl Read) -> Result<Value> {
    let mut header = [0; 4];
    input.read_exact(&mut header)?;
    let n = u32::from_le_bytes(header) as usize;
    if n > MAX {
        return Err(error("Frame too large"));
    }
    let mut buf = Vec::with_capacity(n.min(16384));
    input.take(n as u64).read_to_end(&mut buf)?;
    if buf.len() != n {
        return Err(error("Truncated RPC payload"));
    }
    Ok(serde_json::from_slice(&buf)?)
}

fn write(output: &mut impl Write, msg: &Value) -> Result<()> {
    let buf = serde_json::to_vec(msg)?;
    if buf.len() > MAX {
        return Err(error("Frame too large"));
    }
    output.write_all(&(buf.len() as u32).to_le_bytes())?;
    output.write_all(&buf)?;
    Ok(())
}

pub(super) struct Session {
    stream: Stream,
    id: u64,
}
impl Session {
    pub fn open(root: &Path) -> Result<Self> {
        let mut session = Self {
            stream: connect(root)?,
            id: 0,
        };
        let hello = session.call("hello", json!({"version":PROTOCOL}))?;
        if hello["version"] != PROTOCOL {
            return Err(error("Protocol mismatch"));
        }
        Ok(session)
    }
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        write(
            &mut self.stream,
            &json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}),
        )
        .map_err(|e| error(&e.to_string()))?;
        let mut msg = read(&mut self.stream).map_err(|e| error(&e.to_string()))?;
        if msg["id"] != self.id || msg["jsonrpc"] != "2.0" {
            return Err(error("Unexpected RPC response"));
        }
        if msg.get("error").is_some() {
            return Err(serde_json::from_value(msg["error"]["data"].take())?);
        }
        msg.get_mut("result")
            .map(Value::take)
            .ok_or_else(|| error("Missing result"))
    }
}
pub(super) struct Request {
    pub received: Instant,
    pub method: String,
    pub params: Value,
    pub reply: mpsc::Sender<Result<Value>>,
}
fn handle(mut stream: Stream, tx: mpsc::SyncSender<Request>) -> Result<()> {
    let mut ready = false;
    loop {
        let mut msg = read(&mut stream)?;
        if msg["jsonrpc"] != "2.0" || !msg["id"].is_u64() {
            return Err(error("Invalid JSON-RPC header"));
        }
        let id = msg["id"].take();
        let method = msg["method"].as_str().unwrap_or("").to_owned();
        let params = msg["params"].take();
        let result = if !ready {
            if method == "hello" && params["version"] == PROTOCOL {
                ready = true;
                Ok(json!({"version":PROTOCOL}))
            } else {
                Err(error("Send a compatible version handshake first"))
            }
        } else {
            let (reply, rx) = mpsc::channel();
            tx.send(Request {
                received: Instant::now(),
                method,
                params,
                reply,
            })
            .map_err(|_| error("Engine stopped"))?;
            rx.recv().map_err(|_| error("Engine stopped"))?
        };
        let answer = match result {
            Ok(v) => json!({"jsonrpc":"2.0","id":id,"result":v}),
            Err(e) => {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":e.message,"data":e}})
            }
        };
        write(&mut stream, &answer)?;
        if !ready {
            return Ok(());
        }
    }
}

// Only connection threads block on client I/O. A slow reader must not hold
// up the journal, another client or the real-time callback.
pub(super) fn accept(listener: Listener, tx: mpsc::SyncSender<Request>, peers: Arc<()>) {
    for stream in listener.incoming().flatten() {
        let tx = tx.clone();
        let peer = peers.clone();
        thread::spawn(move || {
            let _ = handle(stream, tx);
            drop(peer)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_rpc_frames() {
        let mut buf = vec![];
        let msg = json!({"id":42,"jsonrpc":"2.0","method":"hello","params":{"version":1}});
        write(&mut buf, &msg).unwrap();
        assert_eq!(read(&mut buf.as_slice()).unwrap(), msg);
        assert!(read(&mut &buf[..buf.len() - 1]).is_err());
        assert!(read(&mut (MAX as u32).to_le_bytes().as_slice()).is_err());
        assert!(read(&mut u32::MAX.to_le_bytes().as_slice()).is_err());
    }
}
