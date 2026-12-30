//! Strict PCM readers. Decode compressed files only on explicit local import.
use super::{Error, Result, Stereo, valid_rate};
use alujo_dsp::{
    math::wide::{clamp, floor},
    random::philox,
};
use std::{
    fs::File,
    io::{BufWriter, Read, Write},
    path::Path,
    process::{Command, Stdio},
};

const LIMIT: u64 = 512 * 1024 * 1024;

fn invalid(text: impl ToString) -> Error {
    Error::new("E_SCHEMA", "audio", text)
}
fn ext(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn le(data: &[u8]) -> u32 {
    u32::from_le_bytes(data[..4].try_into().unwrap())
}
fn be(data: &[u8]) -> u32 {
    u32::from_be_bytes(data[..4].try_into().unwrap())
}
fn u16le(data: &[u8]) -> u16 {
    u16::from_le_bytes(data[..2].try_into().unwrap())
}
fn u16be(data: &[u8]) -> u16 {
    u16::from_be_bytes(data[..2].try_into().unwrap())
}

fn samples(data: &[u8], channels: u16, bits: u16, float: bool, big: bool) -> Result<Vec<Stereo>> {
    if !matches!(channels, 1 | 2)
        || !(if float {
            matches!(bits, 32 | 64)
        } else {
            matches!(bits, 8 | 16 | 24 | 32)
        })
    {
        return Err(invalid(
            "Expected mono or stereo 8/16/24/32-bit PCM or float32/64",
        ));
    }
    let bytes = bits as usize / 8;
    let stride = channels as usize * bytes;
    if !data.len().is_multiple_of(stride) || data.len() / stride > LIMIT as usize / 8 {
        return Err(invalid("Incomplete or oversized PCM"));
    }
    let decode = |src: &[u8]| -> f32 {
        if float {
            return if bits == 32 {
                f32::from_bits(le(src))
            } else {
                f64::from_le_bytes(src[..8].try_into().unwrap()) as f32
            };
        }
        if bits == 8 && !big {
            return (src[0] as f32 - 128.) / 128.;
        }
        let mut packed = [0u8; 4];
        if big {
            packed[..bytes].copy_from_slice(&src[..bytes]);
            i32::from_be_bytes(packed) as f32 / 2147483648.
        } else {
            packed[4 - bytes..].copy_from_slice(&src[..bytes]);
            i32::from_le_bytes(packed) as f32 / 2147483648.
        }
    };
    data.chunks_exact(stride)
        .map(|frame| {
            let l = decode(frame);
            let r = if channels == 1 {
                l
            } else {
                decode(&frame[bytes..])
            };
            if !l.is_finite() || !r.is_finite() {
                return Err(invalid("Non-finite sample"));
            }
            Ok([l, r])
        })
        .collect()
}

/// Fuzz only in-memory decoders. This path cannot spawn an external codec.
pub fn exercise_loaders(bytes: &[u8]) {
    let _ = decode_wav(bytes);
    let _ = aiff(bytes);
}

pub fn decode_wav(bytes: &[u8]) -> Result<(u32, Vec<Stereo>)> {
    wav(bytes, false)
}

fn wav(bytes: &[u8], streaming: bool) -> Result<(u32, Vec<Stereo>)> {
    if bytes.len() < 12 || &bytes[8..12] != b"WAVE" || !matches!(&bytes[..4], b"RIFF" | b"RF64") {
        return Err(invalid("Expected RIFF or RF64 WAVE"));
    }
    let rf64 = &bytes[..4] == b"RF64";
    let size = le(&bytes[4..]) as usize;
    if !streaming && !rf64 && !(4..=bytes.len() - 8).contains(&size) {
        return Err(invalid("Truncated RIFF"));
    }
    let mut chunks = if streaming || rf64 {
        &bytes[12..]
    } else {
        &bytes[12..size + 8]
    };
    let (mut fmt, mut payload, mut data_size) = (None, None, None);
    while !chunks.is_empty() {
        if chunks.len() < 8 {
            return Err(invalid("Short WAV chunk header"));
        }
        let name = &chunks[..4];
        let mut n = le(&chunks[4..]) as usize;
        chunks = &chunks[8..];
        if name == b"data" && n == u32::MAX as usize {
            n = if streaming {
                chunks.len()
            } else {
                data_size.ok_or_else(|| invalid("Missing ds64"))?
            };
        }
        let body = chunks
            .get(..n)
            .ok_or_else(|| invalid("Truncated WAV chunk"))?;
        match name {
            b"ds64" if rf64 && n >= 28 => {
                let wide = u64::from_le_bytes(body[8..16].try_into().unwrap());
                data_size =
                    Some(usize::try_from(wide).map_err(|_| invalid("RF64 data too large"))?);
            }
            b"fmt " if fmt.is_none() && n >= 16 => fmt = Some(body),
            b"data" if payload.is_none() => payload = Some(body),
            b"fmt " | b"data" => return Err(invalid("Invalid or duplicate WAV chunk")),
            _ => {}
        }
        chunks = chunks.get(n + n % 2..).unwrap_or_default();
    }
    let fmt = fmt.ok_or_else(|| invalid("Missing WAV format"))?;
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
    if !matches!(code, 1 | 3)
        || !valid_rate(rate)
        || u16le(&fmt[12..]) as u32 != channels as u32 * bits as u32 / 8
    {
        return Err(invalid(
            "Unsupported WAV encoding, sample rate or block alignment",
        ));
    }
    Ok((
        rate,
        samples(
            payload.ok_or_else(|| invalid("Missing WAV data"))?,
            channels,
            bits,
            code == 3,
            false,
        )?,
    ))
}

fn aiff(bytes: &[u8]) -> Result<(u32, Vec<Stereo>)> {
    if bytes.len() < 12 || &bytes[..4] != b"FORM" || &bytes[8..12] != b"AIFF" {
        return Err(invalid("Expected uncompressed AIFF"));
    }
    let mut chunks = bytes
        .get(12..8 + be(&bytes[4..]) as usize)
        .ok_or_else(|| invalid("Truncated AIFF"))?;
    let (mut fmt, mut payload) = (None, None);
    while !chunks.is_empty() {
        if chunks.len() < 8 {
            return Err(invalid("Short AIFF chunk header"));
        }
        let n = be(&chunks[4..]) as usize;
        let body = chunks
            .get(8..8 + n)
            .ok_or_else(|| invalid("Truncated AIFF chunk"))?;
        match &chunks[..4] {
            b"COMM" if n >= 18 => fmt = Some(body),
            b"SSND" if n >= 8 => payload = body.get(8 + be(body) as usize..),
            _ => {}
        }
        chunks = chunks.get(8 + n + n % 2..).unwrap_or_default();
    }
    let fmt = fmt.ok_or_else(|| invalid("Missing AIFF COMM"))?;
    let exp = u16be(&fmt[8..]);
    let mantissa = u64::from_be_bytes(fmt[10..18].try_into().unwrap());
    if !(16383..=16401).contains(&exp) {
        return Err(invalid("Bad AIFF rate"));
    }
    let rate = (mantissa >> (16446 - exp)) as u32;
    if !valid_rate(rate) {
        return Err(invalid("Unsupported AIFF sample rate"));
    }
    let decoded = samples(
        payload.ok_or_else(|| invalid("Missing AIFF SSND"))?,
        u16be(fmt),
        u16be(&fmt[6..]),
        false,
        true,
    )?;
    if decoded.len() != be(&fmt[2..]) as usize {
        return Err(invalid("AIFF sample count mismatch"));
    }
    Ok((rate, decoded))
}

fn ffmpeg() -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-xerror",
        "-protocol_whitelist",
        "pipe",
    ])
    .stderr(Stdio::null());
    cmd
}

pub fn read(path: &Path) -> Result<(u32, Vec<Stereo>)> {
    let file =
        File::open(path).map_err(|e| Error::new("E_ASSET_MISSING", &path.to_string_lossy(), e))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(invalid("Expected local audio file ≤512 MiB"));
    }
    let format = ext(path);
    let mut bytes = Vec::new();
    match format.as_str() {
        "wav" | "wave" | "rf64" | "aif" | "aiff" => {
            file.take(LIMIT + 1).read_to_end(&mut bytes)?;
            if format.starts_with("aif") {
                aiff(&bytes)
            } else {
                decode_wav(&bytes)
            }
        }
        "mp3" | "ogg" | "flac" => {
            let mut child = ffmpeg()
                .args([
                    "-f",
                    &format,
                    "-i",
                    "pipe:0",
                    "-map",
                    "0:a:0",
                    "-vn",
                    "-c:a",
                    "pcm_f32le",
                    "-f",
                    "wav",
                    "pipe:1",
                ])
                .stdin(file)
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| Error::new("E_IO", "ffmpeg", e))?;
            let read = child
                .stdout
                .take()
                .unwrap()
                .take(LIMIT + 1)
                .read_to_end(&mut bytes);
            let status = child.wait()?;
            if read? as u64 > LIMIT || !status.success() {
                return Err(invalid("FFmpeg decode failed or PCM exceeded 512 MiB"));
            }
            wav(&bytes, true)
        }
        _ => Err(invalid("Expected WAV, RF64, AIFF, FLAC, MP3 or Ogg")),
    }
}

fn scale(bits: u16) -> Result<f64> {
    match bits {
        16 => Ok(32768.),
        24 => Ok(8388608.),
        32 => Ok(1.),
        _ => Err(invalid("Use 16, 24 or 32 bits")),
    }
}

fn dither_needed(pcm: &[Stereo], bits: u16) -> Result<bool> {
    let factor = scale(bits)?;
    let mut dither = false;
    for &x in pcm.iter().flatten() {
        if !x.is_finite() {
            return Err(invalid("Cannot export non-finite samples"));
        }
        if bits != 32 && x as f64 * factor != (x as f64 * factor) as i32 as f64 {
            dither = true;
        }
    }
    Ok(dither)
}

fn packed(frame: Stereo, i: usize, seed: u64, factor: f64, dither: bool) -> [i32; 2] {
    let draw = if dither {
        philox(seed as u32, (seed >> 32) as u32, i as u64, 0)
    } else {
        [0; 4]
    };
    std::array::from_fn(|c| {
        let noise = (draw[2 * c] as f64 - draw[2 * c + 1] as f64) / 4294967296.;
        clamp(
            floor(frame[c] as f64 * factor + noise + 0.5),
            -factor,
            factor - 1.,
        ) as i32
    })
}

/// PCM as decoded from a lossless export. Inputs already exactly on the
/// target grid require no word-length reduction and are not dithered again.
pub fn quantize(pcm: &[Stereo], bits: u16, seed: u64) -> Result<Vec<Stereo>> {
    let dither = dither_needed(pcm, bits)?;
    if bits == 32 {
        return Ok(pcm.to_owned());
    }
    let factor = scale(bits)?;
    Ok(pcm
        .iter()
        .enumerate()
        .map(|(i, &f)| packed(f, i, seed, factor, dither).map(|x| (x as f64 / factor) as f32))
        .collect())
}

fn body(
    mut out: impl Write,
    pcm: &[Stereo],
    bits: u16,
    seed: u64,
    big: bool,
    dither: bool,
) -> Result<()> {
    let factor = scale(bits)?;
    let width = bits as usize / 8;
    for (i, &frame) in pcm.iter().enumerate() {
        if bits == 32 {
            for x in frame {
                out.write_all(&x.to_le_bytes())?;
            }
        } else {
            for x in packed(frame, i, seed, factor, dither) {
                if big {
                    out.write_all(&x.to_be_bytes()[4 - width..])?;
                } else {
                    out.write_all(&x.to_le_bytes()[..width])?;
                }
            }
        }
    }
    out.flush()?;
    Ok(())
}

fn wav_header(out: &mut impl Write, rate: u32, frames: u64, bits: u16, wide: bool) -> Result<()> {
    let stride = bits / 4;
    let bytes = frames * stride as u64;
    if wide {
        out.write_all(b"RF64\xff\xff\xff\xffWAVEds64")?;
        out.write_all(&28u32.to_le_bytes())?;
        for v in [bytes + 72, bytes, frames] {
            out.write_all(&v.to_le_bytes())?;
        }
        out.write_all(&0u32.to_le_bytes())?;
    } else {
        out.write_all(b"RIFF")?;
        out.write_all(&((bytes + 36) as u32).to_le_bytes())?;
        out.write_all(b"WAVE")?;
    }
    out.write_all(b"fmt \x10\x00\x00\x00")?;
    out.write_all(&if bits == 32 { 3u16 } else { 1u16 }.to_le_bytes())?;
    out.write_all(&2u16.to_le_bytes())?;
    out.write_all(&rate.to_le_bytes())?;
    out.write_all(&(rate * stride as u32).to_le_bytes())?;
    out.write_all(&stride.to_le_bytes())?;
    out.write_all(&bits.to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&if wide { u32::MAX } else { bytes as u32 }.to_le_bytes())?;
    Ok(())
}

fn aiff_header(out: &mut impl Write, rate: u32, frames: usize, bits: u16) -> Result<()> {
    let bytes = (frames * (bits as usize / 4)) as u32;
    out.write_all(b"FORM")?;
    out.write_all(&(bytes + 46).to_be_bytes())?;
    out.write_all(b"AIFFCOMM\x00\x00\x00\x12\x00\x02")?;
    out.write_all(&(frames as u32).to_be_bytes())?;
    out.write_all(&bits.to_be_bytes())?;
    let exp = rate.ilog2();
    out.write_all(&(16383 + exp as u16).to_be_bytes())?;
    out.write_all(&((rate as u64) << (63 - exp)).to_be_bytes())?;
    out.write_all(b"SSND")?;
    out.write_all(&(bytes + 8).to_be_bytes())?;
    out.write_all(&0u64.to_be_bytes())?;
    Ok(())
}

pub fn write(path: &Path, rate: u32, pcm: &[Stereo], bits: u16, seed: u64) -> Result<()> {
    if !valid_rate(rate) {
        return Err(invalid("Unsupported sample rate"));
    }
    let format = ext(path);
    let dither = dither_needed(pcm, bits)?;
    if path.is_symlink() {
        return Err(Error::new(
            "E_PERMISSION",
            "output",
            "Refusing a symbolic link",
        ));
    }
    // Never truncate a successful export while validating its replacement
    // or waiting for the encoder. Stage a complete sibling for atomic rename.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if path.file_name().is_none() {
        return Err(invalid("Expected output filename"));
    }
    let temp = path.with_file_name(format!(".alujo-audio-{}-{serial}.tmp", std::process::id()));
    let output = File::create_new(&temp)?;
    let result = (|| {
        encode(&output, &format, rate, pcm, bits, seed, dither)?;
        output.sync_all()?;
        drop(output);
        std::fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn encode(
    output: &File,
    format: &str,
    rate: u32,
    pcm: &[Stereo],
    bits: u16,
    seed: u64,
    dither: bool,
) -> Result<()> {
    if bits == 32 && !matches!(format, "wav" | "wave" | "rf64") {
        return Err(invalid("Float32 requires WAV or RF64"));
    }
    let bytes = pcm.len() as u64 * (bits / 4) as u64;
    if format == "flac" {
        let raw = if bits == 16 { "s16le" } else { "s24le" };
        let mut child = ffmpeg()
            .args([
                "-f",
                raw,
                "-ar",
                &rate.to_string(),
                "-ac",
                "2",
                "-i",
                "pipe:0",
                "-c:a",
                "flac",
                "-f",
                "flac",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(output.try_clone()?)
            .spawn()
            .map_err(|e| Error::new("E_IO", "ffmpeg", e))?;
        let written = body(
            BufWriter::new(child.stdin.take().unwrap()),
            pcm,
            bits,
            seed,
            false,
            dither,
        );
        if !child.wait()?.success() {
            return Err(invalid("FLAC encoding failed"));
        }
        return written;
    }
    let big = match format {
        "wav" | "wave" | "rf64" => false,
        "aif" | "aiff" if bytes + 46 <= u32::MAX as u64 => true,
        _ => return Err(invalid("Use WAV, RF64, AIFF (under 4 GiB) or FLAC")),
    };
    let mut out = BufWriter::new(output);
    if big {
        aiff_header(&mut out, rate, pcm.len(), bits)?;
    } else {
        wav_header(
            &mut out,
            rate,
            pcm.len() as u64,
            bits,
            format == "rf64" || bytes + 36 > u32::MAX as u64,
        )?;
    }
    body(out, pcm, bits, seed, big, dither)
}
