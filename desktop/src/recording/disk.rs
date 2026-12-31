//! Only the writer thread touches the filesystem during recording.
use alujo_studio::audio::take_header;
use serde_json::json;
use std::{
    fs::{self, File},
    io::{self, BufWriter, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub(super) struct Takes {
    dir: PathBuf,
    _lock: File,
    files: Vec<BufWriter<File>>,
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
        let session = json!({"version":1,"rate":rate,"device":name,"inputs":inputs,
            "start_frame":0,"latency_frames":null,"clock":"standalone"});
        let mut info = File::create_new(dir.join("session.json"))?;
        info.write_all(&serde_json::to_vec_pretty(&session)?)?;
        info.sync_all()?;
        let mut files = Vec::new();
        for ch in inputs {
            let mut file = File::create_new(dir.join(format!("input-{ch:02}.wav")))?;
            take_header(&mut file, rate, 0).map_err(io::Error::other)?;
            file.sync_data()?;
            files.push(BufWriter::with_capacity(65536, file));
        }
        Ok(Self {
            dir,
            _lock: lock,
            files,
            rate,
            frames: 0,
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
            let file = f.get_mut();
            file.seek(SeekFrom::Start(20))?;
            file.write_all(&sizes)?;
            file.seek(SeekFrom::Start(80 + bytes))?;
            file.sync_data()?;
        }
        Ok(seconds_left(
            fs2::available_space(&self.dir)?,
            self.rate,
            self.files.len(),
        ))
    }

    pub(super) fn timing(
        &self,
        period: u64,
        input_latency: u64,
        punch: Option<[u64; 3]>,
        alignment: Option<&super::Alignment>,
        routes: &[String],
    ) -> io::Result<()> {
        let mut f = File::create_new(self.dir.join("timing.json"))?;
        f.write_all(&serde_json::to_vec(
            &json!({"period":period,"input_latency":input_latency,"estimated":true,"alignment":alignment,"punch":punch,"routes":routes}),
        )?)?;
        f.sync_data()
    }
    pub(super) fn finish(mut self, issue: Option<&str>) -> io::Result<PathBuf> {
        self.checkpoint()?;
        let report = json!({"frames":self.frames,"error":issue});
        let mut file = File::create_new(self.dir.join("result.json"))?;
        file.write_all(&serde_json::to_vec_pretty(&report)?)?;
        file.sync_all()?;
        Ok(self.dir)
    }
}
