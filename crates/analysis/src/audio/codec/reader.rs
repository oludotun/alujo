//! WAV and RF64 share one bounded header parser for imports and range reads.
use super::{File, Path, Read, Result, Stereo, invalid, le, samples, u16le, valid_rate};
use std::io::{Cursor, Seek, SeekFrom};

struct Layout {
    offset: u64,
    frames: u64,
    rate: u32,
    stride: u64,
    channels: u16,
    bits: u16,
    float: bool,
}

impl Layout {
    fn parse(src: &mut (impl Read + Seek), len: u64) -> Result<Self> {
        let mut head = [0; 12];
        if len < 12 {
            return Err(invalid("Short WAV header"));
        }
        src.read_exact(&mut head)?;
        if &head[8..] != b"WAVE" || !matches!(&head[..4], b"RIFF" | b"RF64") {
            return Err(invalid("Expected RIFF or RF64 WAVE"));
        }
        let wide = &head[..4] == b"RF64";
        let mut end = if wide {
            len
        } else {
            u64::from(le(&head[4..])) + 8
        };
        if !(12..=len).contains(&end) {
            return Err(invalid("Truncated RIFF"));
        }
        let mut pos = 12;
        let (mut format, mut data, mut wide_data) = (None, None, None);
        let mut buf = [0; 40];
        while pos < end {
            if end - pos < 8 {
                return Err(invalid("Short WAV chunk header"));
            }
            src.seek(SeekFrom::Start(pos))?;
            let mut chunk = [0; 8];
            src.read_exact(&mut chunk)?;
            pos += 8;
            let name = &chunk[..4];
            let mut n = u64::from(le(&chunk[4..]));
            if name == b"data" && n == u32::MAX as u64 {
                n = wide_data.ok_or_else(|| invalid("Missing ds64"))?;
            }
            if n > end - pos {
                return Err(invalid("Truncated WAV chunk"));
            }
            match name {
                b"ds64" if wide && n >= 28 => {
                    let mut lengths = [0; 16];
                    src.read_exact(&mut lengths)?;
                    // A recording may contain uncommitted PCM after the last
                    // flushed RF64 extent. Never parse that tail as chunks.
                    let riff = u64::from_le_bytes(lengths[..8].try_into().unwrap());
                    if riff != 0 {
                        end = riff
                            .checked_add(8)
                            .filter(|&size| (pos + n..=end).contains(&size))
                            .ok_or_else(|| invalid("Invalid RF64 extent"))?;
                    }
                    wide_data = Some(u64::from_le_bytes(lengths[8..].try_into().unwrap()));
                }
                b"fmt " if format.is_none() && n >= 16 => {
                    let size = n.min(40) as usize;
                    src.read_exact(&mut buf[..size])?;
                    format = Some(size);
                }
                b"data" if data.is_none() => data = Some((pos, n)),
                b"fmt " | b"data" => return Err(invalid("Invalid or duplicate WAV chunk")),
                _ => {}
            }
            pos = (pos + n).saturating_add(n % 2);
        }
        let fmt = &buf[..format.ok_or_else(|| invalid("Missing WAV format"))?];
        let code = match u16le(fmt) {
            0xfffe
                if fmt.len() >= 40
                    && u16le(&fmt[16..]) >= 22
                    && fmt[26..40] == [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] =>
            {
                u16le(&fmt[24..])
            }
            n => n,
        };
        let channels = u16le(&fmt[2..]);
        let rate = le(&fmt[4..]);
        let bits = u16le(&fmt[14..]);
        let stride = u64::from(u16le(&fmt[12..]));
        let float = code == 3;
        samples(&[], channels, bits, float, false)?;
        let (offset, bytes) = data.ok_or_else(|| invalid("Missing WAV data"))?;
        if !matches!(code, 1 | 3)
            || !valid_rate(rate)
            || stride != u64::from(channels) * u64::from(bits) / 8
            || bytes % stride != 0
        {
            return Err(invalid("Invalid WAV encoding, rate or block alignment"));
        }
        Ok(Self {
            offset,
            frames: bytes / stride,
            rate,
            stride,
            channels,
            bits,
            float,
        })
    }

    fn decode(&self, bytes: &[u8]) -> Result<Vec<Stereo>> {
        samples(bytes, self.channels, self.bits, self.float, false)
    }
}

pub fn decode_wav(bytes: &[u8]) -> Result<(u32, Vec<Stereo>)> {
    let fmt = Layout::parse(&mut Cursor::new(bytes), bytes.len() as u64)?;
    let end = fmt.offset + fmt.frames * fmt.stride;
    Ok((
        fmt.rate,
        fmt.decode(&bytes[fmt.offset as usize..end as usize])?,
    ))
}

/// Blocking source-frame reader for worker threads. Never call from a device callback.
/// The first 200 ms stay resident across seeks. Other reads fill a 500 ms window.
pub struct ClipReader {
    file: File,
    fmt: Layout,
    first: Vec<Stereo>,
    start: u64,
    window: Vec<Stereo>,
}

impl ClipReader {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(invalid("Expected local audio file"));
        }
        let fmt = Layout::parse(&mut file, meta.len())?;
        let mut reader = Self {
            file,
            fmt,
            first: vec![],
            start: 0,
            window: vec![],
        };
        reader.first = reader.fetch(0, reader.rate() / 5)?;
        Ok(reader)
    }
    pub fn rate(&self) -> u32 {
        self.fmt.rate
    }
    pub fn frames(&self) -> u64 {
        self.fmt.frames
    }

    fn fetch(&mut self, start: u64, count: u32) -> Result<Vec<Stereo>> {
        let n = (self.frames() - start).min(u64::from(count));
        self.file
            .seek(SeekFrom::Start(self.fmt.offset + start * self.fmt.stride))?;
        let mut raw = vec![0; (n * self.fmt.stride) as usize];
        self.file.read_exact(&mut raw)?;
        self.fmt.decode(&raw)
    }

    /// Returns the number of source frames copied. The remainder is silence.
    pub fn read(&mut self, mut start: u64, out: &mut [Stereo]) -> Result<usize> {
        let mut done = 0;
        while done < out.len() && start < self.frames() {
            let src = if start < self.first.len() as u64 {
                &self.first[start as usize..]
            } else {
                if start < self.start || start - self.start >= self.window.len() as u64 {
                    self.window = self.fetch(start, self.rate() / 2)?;
                    self.start = start;
                }
                &self.window[(start - self.start) as usize..]
            };
            let n = src.len().min(out.len() - done);
            out[done..done + n].copy_from_slice(&src[..n]);
            done += n;
            start += n as u64;
        }
        out[done..].fill([0.; 2]);
        Ok(done)
    }
}
