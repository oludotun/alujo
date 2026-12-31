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
};
mod compressed;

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

/// Fuzz only in-memory decoders.
pub fn exercise_loaders(bytes: &[u8]) {
    let _ = decode_wav(bytes);
    let _ = aiff(bytes);
    if let Some(ext) = match bytes {
        [b'f', b'L', b'a', b'C', ..] => Some("flac"),
        [b'O', b'g', b'g', b'S', ..] => Some("ogg"),
        [b'I', b'D', b'3', ..] | [0xff, 0xe0..=0xff, ..] => Some("mp3"),
        _ => None,
    } {
        let _ = compressed::decode(bytes.to_vec(), ext, 65536);
    }
}

mod reader;
pub use reader::{ClipReader, decode_wav};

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

pub fn read(path: &Path) -> Result<(u32, Vec<Stereo>)> {
    let file =
        File::open(path).map_err(|e| Error::new("E_ASSET_MISSING", &path.to_string_lossy(), e))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(invalid("Expected local audio file ≤512 MiB"));
    }
    let format = ext(path);
    if !matches!(
        format.as_str(),
        "wav" | "wave" | "rf64" | "aif" | "aiff" | "flac" | "mp3" | "ogg"
    ) {
        return Err(invalid("Expected WAV, RF64, AIFF, FLAC, MP3 or Ogg/Vorbis"));
    }
    // Snapshot once to bound reads even if a source file grows during import.
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != meta.len() {
        return Err(invalid("Audio size changed during import"));
    }
    match format.as_str() {
        "wav" | "wave" | "rf64" => decode_wav(&bytes),
        "aif" | "aiff" => aiff(&bytes),
        _ => compressed::decode(bytes, &format, LIMIT as usize / size_of::<Stereo>()),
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

/// Start a mono float take. Update the three ds64 lengths at byte 20 after a flush.
pub fn take_header(out: &mut impl Write, rate: u32, frames: u64) -> Result<()> {
    if !valid_rate(rate) || frames > (u64::MAX - 72) / 4 {
        return Err(invalid("Invalid recording rate or length"));
    }
    wav_header(out, rate, frames, 32, true, 1)
}

fn wav_header(
    out: &mut impl Write,
    rate: u32,
    frames: u64,
    bits: u16,
    wide: bool,
    channels: u16,
) -> Result<()> {
    let stride = channels * (bits / 8);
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
    out.write_all(&channels.to_le_bytes())?;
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
        return compressed::flac(output, rate, pcm, bits, seed, dither);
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
            2,
        )?;
    }
    body(out, pcm, bits, seed, big, dither)
}
