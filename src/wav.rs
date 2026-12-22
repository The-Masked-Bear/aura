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

pub fn read_wav(path: &Path) -> Result<AudioBuffer, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| format!("failed to open WAV {}: {e}", path.display()))?
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed to read WAV {}: {e}", path.display()))?;
    parse_wav(&bytes)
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
    let mut bits_per_sample = 0u16;
    let mut format_tag = 0u16;
    let mut valid_bits = 0u16;
    let mut subformat = [0u8; 16];
    let mut rf64_data_size: Option<u64> = None;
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
            rf64_data_size.unwrap_or((bytes.len() - pos) as u64)
        } else {
            raw_size
        };
        let end = pos
            .checked_add(chunk_size as usize)
            .ok_or("WAV chunk size overflow")?;
        if end > bytes.len() {
            return Err(format!("truncated WAV chunk {:?}", std::str::from_utf8(id)));
        }
        let chunk = &bytes[pos..end];

        match id {
            b"ds64" => {
                if chunk.len() >= 16 {
                    let mut b = [0u8; 8];
                    b.copy_from_slice(&chunk[8..16]);
                    rf64_data_size = Some(u64::from_le_bytes(b));
                }
            }
            b"fmt " => {
                if chunk.len() < 16 {
                    return Err("invalid fmt chunk".into());
                }
                format_tag = u16::from_le_bytes([chunk[0], chunk[1]]);
                channels = u16::from_le_bytes([chunk[2], chunk[3]]);
                sample_rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                bits_per_sample = u16::from_le_bytes([chunk[14], chunk[15]]);
                valid_bits = bits_per_sample;
                if format_tag == WAVE_FORMAT_EXTENSIBLE && chunk.len() >= 40 {
                    valid_bits = u16::from_le_bytes([chunk[18], chunk[19]]);
                    subformat.copy_from_slice(&chunk[24..40]);
                }
                fmt_found = true;
            }
            b"data" => {
                data_slice = Some(chunk);
            }
            _ => {}
        }

        // RIFF chunks are word-aligned (padded to even byte boundary).
        pos = end + (chunk_size as usize & 1);
    }

    if !fmt_found {
        return Err("WAV missing fmt chunk".into());
    }
    let data = data_slice.ok_or("WAV missing data chunk")?;
    if channels == 0 || sample_rate == 0 {
        return Err("WAV has zero channels or sample rate".into());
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
    let frame_bytes = ch_count * bps;
    if data.len() % frame_bytes != 0 {
        return Err("WAV data size is not a multiple of frame size".into());
    }
    let num_frames = data.len() / frame_bytes;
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

pub fn write_wav(path: &Path, buf: &AudioBuffer) -> Result<(), String> {
    let bytes = encode_wav(buf);
    let mut f =
        File::create(path).map_err(|e| format!("failed to create WAV {}: {e}", path.display()))?;
    f.write_all(&bytes)
        .map_err(|e| format!("failed to write WAV {}: {e}", path.display()))
}

pub fn encode_wav(buf: &AudioBuffer) -> Vec<u8> {
    let chs = buf.num_channels() as u16;
    let sr = buf.sample_rate;
    let bits = buf.format.bits_per_sample();
    let bps = buf.format.bytes_per_sample() as u16;
    let block_align = chs * bps;
    let byte_rate = sr * block_align as u32;
    let data = buf.to_canonical_le_bytes();

    // Use WAVE_FORMAT_EXTENSIBLE for >2 channels, Int24, or Float64 for broad compatibility.
    let use_ext = chs > 2 || bits == 24 || buf.format == SampleFormat::Float64;
    let fmt_len: u32 = if use_ext { 40 } else { 16 };
    let data_len = data.len() as u32;
    let riff_size = 4 + (8 + fmt_len) + (8 + data_len);

    let mut out = Vec::with_capacity((riff_size + 8) as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");

    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&fmt_len.to_le_bytes());
    let tag: u16 = if use_ext {
        WAVE_FORMAT_EXTENSIBLE
    } else if buf.format.is_float() {
        WAVE_FORMAT_IEEE_FLOAT
    } else {
        WAVE_FORMAT_PCM
    };
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&chs.to_le_bytes());
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());

    if use_ext {
        out.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        out.extend_from_slice(&bits.to_le_bytes()); // wValidBitsPerSample
        let mask: u32 = match buf.layout {
            ChannelLayout::Mono => 0x4,
            ChannelLayout::Stereo => 0x3,
            ChannelLayout::Surround51 => 0x3F,
            ChannelLayout::Atmos714 => 0x2D63F,
            _ => 0,
        };
        out.extend_from_slice(&mask.to_le_bytes());
        let sub = if buf.format.is_float() {
            KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        } else {
            KSDATAFORMAT_SUBTYPE_PCM
        };
        out.extend_from_slice(&sub);
    }

    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&data);
    if data.len() & 1 == 1 {
        out.push(0);
    }
    out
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
