//! Only the writer thread touches the filesystem during recording.
use alujo_studio::{audio::take_header, store::atomic};
use serde_json::json;
use std::{
    fs::{self, File},
    io::{self, BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

// Hash successful buffered PCM writes only. Header patches bypass this writer.
struct Channel {
    file: File,
    hash: blake3::Hasher,
}
impl Write for Channel {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = self.file.write(bytes)?;
        self.hash.update(&bytes[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Manifest {
    pub frames: u64,
    pub session_blake3: String,
    // Decode entries independently so a damaged input cannot disable its siblings.
    pub pcm_blake3: Vec<serde_json::Value>,
    pub timing_blake3: Option<String>,
    pub error: Option<String>,
}

pub(super) struct Takes {
    dir: PathBuf,
    _lock: File,
    files: Vec<BufWriter<Channel>>,
    session_hash: String,
    timing_hash: Option<String>,
    rate: u32,
    frames: u64,
}

pub(super) fn seconds_left(bytes: u64, rate: u32, count: usize) -> u64 {
    bytes / (u64::from(rate) * count as u64 * 4)
}

impl Takes {
    pub(super) fn create(root: &Path, name: &str, rate: u32, armed: &[usize]) -> io::Result<Self> {
        let parent = root.join("recording");
        if parent.is_symlink() {
            return Err(io::Error::other("Recording folder must be local"));
        }
        fs::create_dir_all(&parent)?;
        if seconds_left(fs2::available_space(&parent)?, rate, armed.len()) < 120 {
            return Err(io::Error::other("Less than two minutes of recording space"));
        }
        let id = getrandom::u64().map_err(|e| io::Error::other(e.to_string()))?;
        let dir = parent.join(format!("take-{id:016x}"));
        fs::create_dir(&dir)?;
        let lock = File::create_new(dir.join("writer.lock"))?;
        lock.try_lock().map_err(io::Error::other)?;
        let inputs: Vec<_> = armed.iter().map(|i| i + 1).collect();
        let session = json!({"version":2,"rate":rate,"device":name,"inputs":inputs,
            "start_frame":0,"latency_frames":null,"clock":"standalone"});
        let mut info = File::create_new(dir.join("session.json"))?;
        let bytes = serde_json::to_vec_pretty(&session)?;
        info.write_all(&bytes)?;
        info.sync_all()?;
        let mut files = Vec::new();
        for ch in inputs {
            let mut file = File::create_new(dir.join(format!("input-{ch:02}.wav")))?;
            take_header(&mut file, rate, 0).map_err(io::Error::other)?;
            file.sync_data()?;
            files.push(BufWriter::with_capacity(
                65536,
                Channel {
                    file,
                    hash: blake3::Hasher::new(),
                },
            ));
        }
        Ok(Self {
            dir,
            _lock: lock,
            files,
            rate,
            frames: 0,
            session_hash: blake3::hash(&bytes).to_string(),
            timing_hash: None,
        })
    }

    pub(super) fn append(&mut self, frame: &[f32]) -> io::Result<()> {
        debug_assert_eq!(self.files.len(), frame.len());
        for (file, sample) in self.files.iter_mut().zip(frame) {
            file.write_all(&sample.to_le_bytes())?;
        }
        self.frames += 1;
        Ok(())
    }

    pub(super) fn checkpoint(&mut self) -> io::Result<u64> {
        self.publish("checkpoint.json", None)?;
        Ok(seconds_left(
            fs2::available_space(&self.dir)?,
            self.rate,
            self.files.len(),
        ))
    }

    fn publish(&mut self, name: &str, issue: Option<&str>) -> io::Result<()> {
        for f in &mut self.files {
            f.flush()?;
        }
        let bytes = self.frames * 4;
        let mut sizes = [0; 24];
        for (dest, n) in sizes
            .chunks_exact_mut(8)
            .zip([bytes + 72, bytes, self.frames])
        {
            dest.copy_from_slice(&n.to_le_bytes());
        }
        for f in &mut self.files {
            let file = &mut f.get_mut().file;
            file.seek(SeekFrom::Start(20))?;
            file.write_all(&sizes)?;
            file.seek(SeekFrom::Start(80 + bytes))?;
            file.sync_data()?;
        }
        // Publish a common boundary only after every input has reached disk.
        let manifest = Manifest {
            frames: self.frames,
            session_blake3: self.session_hash.clone(),
            pcm_blake3: self
                .files
                .iter()
                .map(|f| json!(f.get_ref().hash.finalize().to_string()))
                .collect(),
            timing_blake3: self.timing_hash.clone(),
            error: issue.map(str::to_owned),
        };
        atomic(&self.dir.join(name), &serde_json::to_vec(&manifest)?).map_err(io::Error::other)
    }

    pub(super) fn timing(
        &mut self,
        period: u64,
        input_latency: u64,
        punch: Option<[u64; 3]>,
        alignment: Option<&super::Alignment>,
        routes: &[String],
    ) -> io::Result<()> {
        let mut f = File::create_new(self.dir.join("timing.json"))?;
        let bytes = serde_json::to_vec(
            &json!({"period":period,"input_latency":input_latency,"estimated":true,"alignment":alignment,"punch":punch,"routes":routes}),
        )?;
        f.write_all(&bytes)?;
        f.sync_data()?;
        self.timing_hash = Some(blake3::hash(&bytes).to_string());
        Ok(())
    }
    pub(super) fn finish(mut self, issue: Option<&str>) -> io::Result<PathBuf> {
        self.publish("result.json", issue)?;
        Ok(self.dir)
    }
}
