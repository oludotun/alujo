//! Native compressed audio at the import/export boundary. Render, replay
//! and verification consume the project's lossless PCM assets.
use super::{File, Result, Stereo, invalid, packed, scale, valid_rate};
use flacenc::{
    bitsink::ByteSink,
    component::{BitRepr, Stream},
    config::Encoder,
    encode_fixed_size_frame,
    error::Verify,
    source::{Context, Fill, FrameBuf},
};
use std::io::{BufWriter, Cursor, Seek, Write};
use symphonia::core::{
    codecs::audio::{
        AudioDecoderOptions,
        well_known::{CODEC_ID_FLAC, CODEC_ID_MP3, CODEC_ID_VORBIS},
    },
    common::Limit,
    formats::{TrackType, probe::Hint},
    io::MediaSourceStream,
    meta::MetadataOptions,
};

pub(super) fn decode(bytes: Vec<u8>, ext: &str, max_frames: usize) -> Result<(u32, Vec<Stereo>)> {
    let codec = match ext {
        "mp3" => CODEC_ID_MP3,
        "flac" => CODEC_ID_FLAC,
        "ogg" => CODEC_ID_VORBIS,
        _ => return Err(invalid("Unsupported compressed format")),
    };
    let source = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let metadata = MetadataOptions::default()
        .limit_tag_bytes(Limit::Maximum(65536))
        .limit_visual_bytes(Limit::Maximum(0));
    let mut stream = symphonia::default::get_probe()
        .probe(&hint, source, Default::default(), metadata)
        .map_err(invalid)?;
    let track = stream
        .default_track(TrackType::Audio)
        .ok_or_else(|| invalid("Missing audio stream"))?;
    let id = track.id;
    let declared = track.num_frames;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|c| c.audio())
        .ok_or_else(|| invalid("Missing audio parameters"))?;
    if params.codec != codec {
        return Err(invalid(
            "Expected MP3, native FLAC or Ogg/Vorbis matching the extension",
        ));
    }
    let rate = params
        .sample_rate
        .filter(|&r| valid_rate(r))
        .ok_or_else(|| invalid("Unsupported sample rate"))?;
    let channels = params
        .channels
        .as_ref()
        .map(|c| c.count())
        .filter(|&c| matches!(c, 1 | 2))
        .ok_or_else(|| invalid("Expected mono or stereo audio"))?;
    if declared.is_some_and(|n| n > max_frames as u64) {
        return Err(invalid("Decoded PCM exceeds the import limit"));
    }

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default().verify(true))
        .map_err(invalid)?;
    let mut pcm = Vec::new();
    let mut samples = Vec::<f32>::new();
    while let Some(packet) = stream.next_packet().map_err(invalid)? {
        while !stream.metadata().is_latest() {
            stream.metadata().pop();
        }
        if packet.track_id != id {
            continue;
        }
        let buffer = decoder.decode(&packet).map_err(invalid)?;
        if buffer.spec().rate() != rate || buffer.spec().channels().count() != channels {
            return Err(invalid("Audio format changed mid-stream"));
        }
        if buffer.frames() > max_frames - pcm.len() {
            return Err(invalid("Decoded PCM exceeds the import limit"));
        }
        // Vec's normal geometric growth can reserve past the import cap.
        if pcm.len() + buffer.frames() > pcm.capacity() {
            let target = (pcm.capacity() * 2)
                .max(pcm.len() + buffer.frames())
                .min(max_frames);
            pcm.try_reserve_exact(target - pcm.len()).map_err(invalid)?;
        }
        samples.resize(buffer.samples_interleaved(), 0.);
        buffer.copy_to_slice_interleaved(&mut samples);
        if samples.iter().any(|v| !v.is_finite()) {
            return Err(invalid("Non-finite sample"));
        }
        pcm.extend(
            samples
                .chunks_exact(channels)
                .map(|f| [f[0], f[channels - 1]]),
        );
    }
    if pcm.is_empty()
        || decoder.finalize().verify_ok == Some(false)
        || (codec == CODEC_ID_FLAC && declared.is_some_and(|n| n != pcm.len() as u64))
    {
        return Err(invalid("Empty, truncated or corrupt audio stream"));
    }
    Ok((rate, pcm))
}

#[cfg(test)]
#[test]
fn enforces_codec_and_frame_limit() {
    let bytes = include_bytes!("../fixtures/mono.mp3");
    assert!(decode(bytes.to_vec(), "flac", 10000).is_err());
    assert!(decode(bytes.to_vec(), "mp3", 1024).is_err());
    assert!(decode(bytes[..32].to_vec(), "mp3", 10000).is_err());
    assert!(
        decode(
            include_bytes!("../fixtures/stereo.ogg").to_vec(),
            "ogg",
            1024
        )
        .is_err()
    );
}

/// Write one frame at a time, then seek back to finalize STREAMINFO.
/// The same sample packer and absolute dither indices serve WAV and FLAC.
pub(super) fn flac(
    output: &File,
    rate: u32,
    pcm: &[Stereo],
    bits: u16,
    seed: u64,
    dither: bool,
) -> Result<()> {
    const BLOCK: usize = 4096;
    if pcm.is_empty() || pcm.len() as u64 >= (1u64 << 36) {
        return Err(invalid("Invalid FLAC sample count"));
    }
    let factor = scale(bits)?;
    let mut config = Encoder::default();
    config.block_size = BLOCK;
    // Fixed prediction keeps export fast and avoids floating LPC fitting.
    config.subframe_coding.use_lpc = false;
    let config = config.into_verified().map_err(|(_, e)| invalid(e))?;
    // flacenc 0.5.1 accepts STREAMINFO rates up to 96 kHz. For higher
    // rates request FLAC's "use STREAMINFO" frame code via a frequency
    // that has no frame-level representation. Check every frame for this
    // code and supply the actual 20-bit rate in STREAMINFO below.
    let inherited_rate = rate > 96_000;
    let frame_rate = if inherited_rate { 65_537 } else { rate };
    let mut header = Stream::new(frame_rate as usize, 2, bits as usize).map_err(invalid)?;
    let mut context = Context::new(bits as usize, 2);
    let mut block = FrameBuf::with_size(2, BLOCK).map_err(invalid)?;
    let mut samples = Vec::<i32>::with_capacity(2 * BLOCK);
    let mut sink = ByteSink::new();
    let mut writer = BufWriter::new(output);
    // Four magic bytes, four metadata header bytes and 34 bytes of STREAMINFO.
    writer.write_all(&[0; 42])?;
    for (index, chunk) in pcm.chunks(BLOCK).enumerate() {
        samples.clear();
        for (i, &frame) in chunk.iter().enumerate() {
            samples.extend(packed(frame, index * BLOCK + i, seed, factor, dither));
        }
        block.fill_interleaved(&samples).map_err(invalid)?;
        context.fill_interleaved(&samples).map_err(invalid)?;
        let frame = encode_fixed_size_frame(&config, &block, index, header.stream_info())
            .map_err(invalid)?;
        header.stream_info_mut().update_frame_info(&frame);
        sink.clear();
        frame.write(&mut sink).map_err(invalid)?;
        if inherited_rate && sink.as_slice().get(2).is_none_or(|x| x & 15 != 0) {
            return Err(invalid("Unexpected FLAC frame rate code"));
        }
        writer.write_all(sink.as_slice())?;
    }
    // A shorter final frame does not change a fixed-block stream's block size.
    header
        .stream_info_mut()
        .set_block_sizes(BLOCK, BLOCK)
        .map_err(invalid)?;
    header
        .stream_info_mut()
        .set_md5_digest(&context.md5_digest());
    sink.clear();
    header.write(&mut sink).map_err(invalid)?;
    if sink.as_slice().len() != 42 || header.stream_info().total_samples() != pcm.len() {
        return Err(invalid("Invalid FLAC stream header"));
    }
    let mut info = sink.as_slice().to_owned();
    if inherited_rate {
        // The rate starts ten bytes into STREAMINFO and shares the last
        // byte with channel count and sample precision.
        info[18..20].copy_from_slice(&((rate >> 4) as u16).to_be_bytes());
        info[20] = (rate as u8) << 4 | (info[20] & 0x0f);
    }
    writer.rewind()?;
    writer.write_all(&info)?;
    writer.flush()?;
    Ok(())
}
