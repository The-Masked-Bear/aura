//! Bit-exact WAV / WAVE_FORMAT_EXTENSIBLE / RF64 reader and writer.
//! Supports Int16, Int24, Int32, Float32, and Float64 without any lossy conversion.

use crate::format::{AudioBuffer, ChannelLayout, SampleFormat};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

const KSDATAFORMAT_SUBTYPE_PCM: [u8; 16] = [
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: [u8; 16] = [
    0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

const MAX_WAV_READ_BYTES: u64 = 1024 * 1024 * 1024;

pub fn read_wav(path: &Path) -> Result<AudioBuffer, String> {
    let f = File::open(path).map_err(|e| format!("failed to open WAV {}: {e}", path.display()))?;
    let meta_len = f.metadata().map_err(|e| e.to_string())?.len();
    if meta_len > MAX_WAV_READ_BYTES {
        return Err(
            "WAV file exceeds 1 GiB in-memory read limit; use streaming --stream encoder".into(),
        );
    }
    let mut bytes = Vec::with_capacity(meta_len as usize);
    f.take(MAX_WAV_READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed to read WAV {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_WAV_READ_BYTES {
        return Err("WAV file grew past 1 GiB in-memory read limit".into());
    }
    parse_wav(&bytes)
}

/// Validate and parse a standard RF64 `ds64` chunk payload (`riffSize`, `dataSize`, `sampleCount`).
pub(crate) fn parse_ds64_chunk(chunk: &[u8]) -> Result<(u64, u64, u64), String> {
    if chunk.len() < 28 {
        return Err("RF64 ds64 chunk too short (must be >= 28 bytes)".into());
    }
    let riff_size = u64::from_le_bytes(chunk[0..8].try_into().unwrap());
    let data_size = u64::from_le_bytes(chunk[8..16].try_into().unwrap());
    let sample_count = u64::from_le_bytes(chunk[16..24].try_into().unwrap());
    let table_len = u32::from_le_bytes(chunk[24..28].try_into().unwrap()) as u64;
    let expected_len = 28u64
        .checked_add(
            table_len
                .checked_mul(12)
                .ok_or("RF64 ds64 table length overflow")?,
        )
        .ok_or("RF64 ds64 size overflow")?;
    if chunk.len() as u64 != expected_len {
        return Err("RF64 ds64 chunk size does not match tableLength".into());
    }
    if riff_size < data_size {
        return Err("RF64 ds64 riffSize smaller than dataSize".into());
    }
    Ok((riff_size, data_size, sample_count))
}

pub fn parse_wav(bytes: &[u8]) -> Result<AudioBuffer, String> {
    if bytes.len() < 12 {
        return Err("WAV file too short".into());
    }
    let is_rf64 = &bytes[0..4] == b"RF64";
    if (&bytes[0..4] != b"RIFF" && !is_rf64) || &bytes[8..12] != b"WAVE" {
        return Err("not a valid RIFF/RF64 WAVE file".into());
    }

    let mut pos = 12usize;
    let mut fmt_found = false;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut block_align = 0u16;
    let mut bits_per_sample = 0u16;
    let mut format_tag = 0u16;
    let mut valid_bits = 0u16;
    let mut subformat = [0u8; 16];
    let mut rf64_ds64: Option<(u64, u64, u64)> = None;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let raw_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as u64;
        pos += 8;

        let chunk_size = if is_rf64 && id == b"data" && raw_size == 0xFFFF_FFFF {
            rf64_ds64
                .ok_or("RF64 data chunk missing required ds64 chunk")?
                .1
        } else {
            raw_size
        };
        let chunk_usize = usize::try_from(chunk_size).map_err(|_| "WAV chunk size overflow")?;
        let end = pos
            .checked_add(chunk_usize)
            .ok_or("WAV chunk size overflow")?;
        if end > bytes.len() {
            return Err(format!("truncated WAV chunk {:?}", std::str::from_utf8(id)));
        }
        let chunk = &bytes[pos..end];

        match id {
            b"ds64" => {
                if rf64_ds64.is_some() {
                    return Err("duplicate RF64 ds64 chunk".into());
                }
                rf64_ds64 = Some(parse_ds64_chunk(chunk)?);
            }
            b"fmt " => {
                if fmt_found {
                    return Err("duplicate WAV fmt chunk".into());
                }
                if chunk.len() < 16 {
                    return Err("invalid fmt chunk".into());
                }
                format_tag = u16::from_le_bytes([chunk[0], chunk[1]]);
                channels = u16::from_le_bytes([chunk[2], chunk[3]]);
                sample_rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                block_align = u16::from_le_bytes([chunk[12], chunk[13]]);
                bits_per_sample = u16::from_le_bytes([chunk[14], chunk[15]]);
                valid_bits = bits_per_sample;
                if format_tag == WAVE_FORMAT_EXTENSIBLE {
                    if chunk.len() < 40 {
                        return Err("truncated WAVE_FORMAT_EXTENSIBLE fmt chunk".into());
                    }
                    let cb_size = u16::from_le_bytes([chunk[16], chunk[17]]);
                    if cb_size < 22 {
                        return Err("WAVE_FORMAT_EXTENSIBLE cbSize must be >= 22".into());
                    }
                    valid_bits = u16::from_le_bytes([chunk[18], chunk[19]]);
                    subformat.copy_from_slice(&chunk[24..40]);
                }
                fmt_found = true;
            }
            b"data" => {
                if data_slice.is_some() {
                    return Err("duplicate WAV data chunk".into());
                }
                data_slice = Some(chunk);
            }
            _ => {}
        }

        // RIFF chunks are word-aligned (padded to even byte boundary).
        pos = end.saturating_add(chunk_usize & 1);
    }

    if !fmt_found {
        return Err("WAV missing fmt chunk".into());
    }
    let data = data_slice.ok_or("WAV missing data chunk")?;
    if channels == 0 || (channels as usize) > crate::container::MAX_CHANNELS || sample_rate == 0 {
        return Err("WAV channels (must be 1..=64) or sample rate invalid".into());
    }
    if is_rf64 {
        let (riff_size, ds64_data, _) = rf64_ds64.ok_or("RF64 file missing required ds64 chunk")?;
        if riff_size
            .checked_add(8)
            .map_or(true, |v| v > bytes.len() as u64)
        {
            return Err("RF64 declared riffSize exceeds actual file length".into());
        }
        if ds64_data != data.len() as u64 {
            return Err("RF64 ds64 dataSize does not match data chunk length".into());
        }
    }

    let is_float = if format_tag == WAVE_FORMAT_IEEE_FLOAT {
        true
    } else if format_tag == WAVE_FORMAT_PCM {
        false
    } else if format_tag == WAVE_FORMAT_EXTENSIBLE {
        if subformat == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
            true
        } else if subformat == KSDATAFORMAT_SUBTYPE_PCM {
            false
        } else {
            return Err("unsupported WAVE_FORMAT_EXTENSIBLE subformat".into());
        }
    } else {
        return Err(format!("unsupported WAV format tag: {format_tag}"));
    };

    if format_tag == WAVE_FORMAT_EXTENSIBLE && valid_bits != 0 && valid_bits != bits_per_sample {
        return Err(format!(
            "unsupported WAVE_FORMAT_EXTENSIBLE valid_bits ({valid_bits}) != container bits_per_sample ({bits_per_sample})"
        ));
    }

    let format = match (is_float, bits_per_sample) {
        (false, 16) => SampleFormat::Int16,
        (false, 24) => SampleFormat::Int24,
        (false, 32) => SampleFormat::Int32,
        (true, 32) => SampleFormat::Float32,
        (true, 64) => SampleFormat::Float64,
        _ => {
            return Err(format!(
                "unsupported WAV sample format (float={is_float}, bits={bits_per_sample}, valid={valid_bits})"
            ));
        }
    };

    let ch_count = channels as usize;
    let bps = format.bytes_per_sample();
    let frame_bytes = ch_count
        .checked_mul(bps)
        .ok_or("WAV frame_bytes overflow")?;
    if block_align as usize != frame_bytes {
        return Err(format!(
            "WAV block_align mismatch: expected {frame_bytes}, got {block_align}"
        ));
    }
    if data.len() % frame_bytes != 0 {
        return Err("WAV data size is not a multiple of frame size".into());
    }
    // Validate declared RIFF size does not claim bytes past EOF.
    let declared_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as u64;
    if !is_rf64 && declared_size.saturating_add(8) > bytes.len() as u64 {
        return Err("WAV RIFF size exceeds actual file length".into());
    }
    let num_frames = data.len() / frame_bytes;
    if let Some((_, _, sample_count)) = rf64_ds64 {
        if sample_count != 0 && sample_count != num_frames as u64 {
            return Err("RF64 ds64 sampleCount does not match data frame count".into());
        }
    }
    let mut planar = vec![Vec::with_capacity(num_frames); ch_count];

    let mut dpos = 0usize;
    for _ in 0..num_frames {
        for ch_vec in planar.iter_mut() {
            let val = match format {
                SampleFormat::Int16 => i16::from_le_bytes([data[dpos], data[dpos + 1]]) as i64,
                SampleFormat::Int24 => {
                    let b0 = data[dpos] as i32;
                    let b1 = (data[dpos + 1] as i32) << 8;
                    let b2 = (data[dpos + 2] as i32) << 16;
                    (((b0 | b1 | b2) << 8) >> 8) as i64
                }
                SampleFormat::Int32 => {
                    i32::from_le_bytes([data[dpos], data[dpos + 1], data[dpos + 2], data[dpos + 3]])
                        as i64
                }
                SampleFormat::Float32 => {
                    u32::from_le_bytes([data[dpos], data[dpos + 1], data[dpos + 2], data[dpos + 3]])
                        as u64 as i64
                }
                SampleFormat::Float64 => {
                    let mut b = [0u8; 8];
                    b.copy_from_slice(&data[dpos..dpos + 8]);
                    u64::from_le_bytes(b) as i64
                }
            };
            ch_vec.push(val);
            dpos += bps;
        }
    }

    let layout = ChannelLayout::infer(channels);
    Ok(AudioBuffer::new(sample_rate, format, layout, planar))
}

/// Encode a canonical WAV or RF64 header for `total_frames` samples (automatically switches to
/// valid 64-bit `RF64` + `ds64` when `data_len` or `riff_size` exceeds the 4 GiB RIFF ceiling).
pub fn encode_wav_header(
    sample_rate: u32,
    channels: u16,
    format: SampleFormat,
    layout: ChannelLayout,
    total_frames: u64,
) -> Result<Vec<u8>, String> {
    if channels == 0 || sample_rate == 0 {
        return Err("WAV header requires non-zero channels and sample rate".into());
    }
    let bits = format.bits_per_sample();
    let bps = format.bytes_per_sample() as u16;
    let block_align = channels
        .checked_mul(bps)
        .ok_or("WAV block_align overflow")?;
    let byte_rate = sample_rate
        .checked_mul(block_align as u32)
        .ok_or("WAV byte_rate overflow")?;
    let data_len = total_frames
        .checked_mul(block_align as u64)
        .ok_or("WAV data_len overflow")?;

    let use_ext = channels > 2 || bits == 24 || format == SampleFormat::Float64;
    let fmt_len: u32 = if use_ext { 40 } else { 16 };
    let classic_riff = 4u64
        .checked_add(8 + fmt_len as u64)
        .and_then(|v| v.checked_add(8))
        .and_then(|v| v.checked_add(data_len))
        .ok_or("WAV RIFF size overflow")?;
    let use_rf64 = data_len > u32::MAX as u64 || classic_riff > u32::MAX as u64;

    let mut out = Vec::with_capacity(128);
    if use_rf64 {
        let ds64_len: u32 = 28;
        let rf64_riff = 4u64
            .checked_add(8 + ds64_len as u64)
            .and_then(|v| v.checked_add(8 + fmt_len as u64))
            .and_then(|v| v.checked_add(8))
            .and_then(|v| v.checked_add(data_len))
            .ok_or("RF64 size overflow")?;
        out.extend_from_slice(b"RF64");
        out.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"ds64");
        out.extend_from_slice(&ds64_len.to_le_bytes());
        out.extend_from_slice(&rf64_riff.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&total_frames.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // tableLength
    } else {
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(classic_riff as u32).to_le_bytes());
        out.extend_from_slice(b"WAVE");
    }

    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&fmt_len.to_le_bytes());
    let tag: u16 = if use_ext {
        WAVE_FORMAT_EXTENSIBLE
    } else if format.is_float() {
        WAVE_FORMAT_IEEE_FLOAT
    } else {
        WAVE_FORMAT_PCM
    };
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());

    if use_ext {
        out.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        out.extend_from_slice(&bits.to_le_bytes()); // wValidBitsPerSample
        let mask: u32 = match layout {
            ChannelLayout::Mono => 0x4,
            ChannelLayout::Stereo => 0x3,
            ChannelLayout::Surround51 => 0x3F,
            ChannelLayout::Atmos714 => 0x2D63F,
            _ => 0,
        };
        out.extend_from_slice(&mask.to_le_bytes());
        let sub = if format.is_float() {
            KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        } else {
            KSDATAFORMAT_SUBTYPE_PCM
        };
        out.extend_from_slice(&sub);
    }

    out.extend_from_slice(b"data");
    let data_field = if use_rf64 {
        0xFFFF_FFFFu32
    } else {
        data_len as u32
    };
    out.extend_from_slice(&data_field.to_le_bytes());
    Ok(out)
}

/// Stream a buffer directly to a WAV/RF64 file without buffering a second full copy in RAM.
pub fn write_wav(path: &Path, buf: &AudioBuffer) -> Result<(), String> {
    let header = encode_wav_header(
        buf.sample_rate,
        buf.num_channels() as u16,
        buf.format,
        buf.layout,
        buf.num_frames() as u64,
    )?;
    let mut f =
        File::create(path).map_err(|e| format!("failed to create WAV {}: {e}", path.display()))?;
    f.write_all(&header)
        .map_err(|e| format!("failed to write WAV header {}: {e}", path.display()))?;
    let total = buf.num_frames();
    let mut written_bytes = 0u64;
    let mut pos = 0usize;
    while pos < total {
        let end = (pos + 8192).min(total);
        let chunk = buf.canonical_slice_bytes(pos, end);
        f.write_all(&chunk)
            .map_err(|e| format!("failed to write WAV data {}: {e}", path.display()))?;
        written_bytes += chunk.len() as u64;
        pos = end;
    }
    if written_bytes & 1 == 1 {
        f.write_all(&[0])
            .map_err(|e| format!("failed to pad WAV {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Encode an `AudioBuffer` into an in-memory WAV/RF64 byte vector (rejects overflow cleanly).
pub fn try_encode_wav(buf: &AudioBuffer) -> Result<Vec<u8>, String> {
    let header = encode_wav_header(
        buf.sample_rate,
        buf.num_channels() as u16,
        buf.format,
        buf.layout,
        buf.num_frames() as u64,
    )?;
    let data = buf.to_canonical_le_bytes();
    let total_len = header
        .len()
        .checked_add(data.len())
        .and_then(|v| v.checked_add(data.len() & 1))
        .ok_or("WAV buffer size overflow")?;
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&header);
    out.extend_from_slice(&data);
    if data.len() & 1 == 1 {
        out.push(0);
    }
    Ok(out)
}

pub fn encode_wav(buf: &AudioBuffer) -> Vec<u8> {
    try_encode_wav(buf).expect("WAV size exceeds platform limits; use write_wav for streaming")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_roundtrip_all_formats() {
        for fmt in [
            SampleFormat::Int16,
            SampleFormat::Int24,
            SampleFormat::Int32,
            SampleFormat::Float32,
            SampleFormat::Float64,
        ] {
            let ch0 = match fmt {
                SampleFormat::Int16 => vec![0, 1234, -32768, 32767],
                SampleFormat::Int24 => vec![0, 8_388_607, -8_388_608, -12345],
                SampleFormat::Int32 => vec![0, i32::MAX as i64, i32::MIN as i64, 42],
                SampleFormat::Float32 => vec![
                    0.0f32.to_bits() as u64 as i64,
                    (-0.0f32).to_bits() as u64 as i64,
                    1.5f32.to_bits() as u64 as i64,
                    (-0.25f32).to_bits() as u64 as i64,
                ],
                SampleFormat::Float64 => vec![
                    0.0f64.to_bits() as i64,
                    (-0.0f64).to_bits() as i64,
                    3.25f64.to_bits() as i64,
                    (-0.125f64).to_bits() as i64,
                ],
            };
            let ch1 = ch0.clone();
            let buf = AudioBuffer::new(96_000, fmt, ChannelLayout::Stereo, vec![ch0, ch1]);
            let bytes = encode_wav(&buf);
            let dec = parse_wav(&bytes).unwrap();
            assert_eq!(dec, buf);
        }
    }
}
