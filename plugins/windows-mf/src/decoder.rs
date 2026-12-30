//! Pure-Rust `.aura` (and renamed WAV/RF64 fallback) decoder backing the Windows Media Foundation source.

use aura::container::decode_aura;
use aura::format::{AudioBuffer, SampleFormat};
use aura::spatial::{render_document, RenderOptions, RenderTarget};
use aura::wav::parse_wav;
use std::collections::HashMap;

pub const MAX_INPUT_BYTES: usize = 512 * 1024 * 1024;
pub const MAX_PCM_OUT_BYTES: usize = 1024 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct DecodedStream {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub is_float: bool,
    pub total_frames: u64,
    /// Interleaved little-endian PCM or IEEE float sample bytes ready for Media Foundation `IMFSample`.
    pub interleaved_bytes: Vec<u8>,
}

impl DecodedStream {
    pub fn block_align(&self) -> u16 {
        self.channels * (self.bits_per_sample / 8)
    }

    pub fn avg_bytes_per_sec(&self) -> u32 {
        self.sample_rate.saturating_mul(self.block_align() as u32)
    }

    /// Duration in Windows Media Foundation 100-nanosecond ticks (`MFTIME`).
    pub fn duration_hns(&self) -> i64 {
        if self.sample_rate == 0 {
            return 0;
        }
        let ticks = (self.total_frames as u128 * 10_000_000u128) / self.sample_rate as u128;
        ticks.min(i64::MAX as u128) as i64
    }

    pub fn frame_bytes(&self) -> usize {
        self.block_align() as usize
    }
}

fn has_dsd1_chunk(bytes: &[u8]) -> bool {
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let Ok(len_bytes) = bytes[pos + 4..pos + 12].try_into() else {
            break;
        };
        let len_u64 = u64::from_le_bytes(len_bytes);
        if id == b"DSD1" {
            return true;
        }
        let Ok(len) = usize::try_from(len_u64) else {
            break;
        };
        match pos.checked_add(12).and_then(|p| p.checked_add(len)) {
            Some(next) if next <= bytes.len() => pos = next,
            _ => break,
        }
    }
    false
}

pub fn decode_bytes_for_mf(bytes: &[u8]) -> Result<DecodedStream, String> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err("input exceeds 512 MiB limit".into());
    }
    if bytes.len() >= 8 && &bytes[0..8] == b"AURA\x00\x01\x00\x00" {
        if has_dsd1_chunk(bytes) {
            return Err("DSD1 1-bit audio is not supported by aura_mf.dll; use `aura info` or `aura dsd-decode`".into());
        }
        let (doc, _idx) = decode_aura(bytes)?;
        let buf = if doc.objects.is_empty() && doc.tracks_audio.len() == 1 {
            doc.tracks_audio
                .values()
                .next()
                .cloned()
                .ok_or("missing track 0")?
        } else {
            // Render multi-object spatial scenes into stereo Float32 binaural output.
            let opts = RenderOptions {
                target: RenderTarget::Binaural,
                output_format: SampleFormat::Float32,
                stem_gains: HashMap::new(),
                solo_stems: Vec::new(),
                profile_name: "reference".into(),
                normalize_peak_db: Some(-1.0),
                use_fft_hrtf: true,
                hrtf_bank: None,
                listener_yaw_deg: 0.0,
                listener_pitch_deg: 0.0,
                listener_roll_deg: 0.0,
            };
            render_document(&doc, &opts)?
        };
        return pack_audio_buffer(&buf);
    }

    // Seamless fallback if a user renamed a WAV/RF64 file to `.aura`.
    if bytes.len() >= 12
        && (&bytes[0..4] == b"RIFF" || &bytes[0..4] == b"RF64")
        && &bytes[8..12] == b"WAVE"
    {
        let buf = parse_wav(bytes)?;
        return pack_audio_buffer(&buf);
    }

    Err("not a valid .aura or WAV/RF64 audio stream".into())
}

fn pack_audio_buffer(buf: &AudioBuffer) -> Result<DecodedStream, String> {
    if buf.sample_rate == 0 {
        return Err("invalid zero sample rate".into());
    }
    let ch = buf.num_channels();
    if ch == 0 || ch > 16 {
        return Err(format!("unsupported channel count {ch} for Media Foundation"));
    }
    let frames = buf.num_frames();
    let (bits_per_sample, is_float) = match buf.format {
        SampleFormat::Int16 => (16u16, false),
        SampleFormat::Int24 => (24u16, false),
        SampleFormat::Int32 => (32u16, false),
        SampleFormat::Float32 => (32u16, true),
        // Most Windows audio renderers expect <= 32-bit IEEE float; widen/cast down cleanly here.
        SampleFormat::Float64 => (32u16, true),
    };
    let bps = (bits_per_sample / 8) as usize;
    let total_bytes = frames
        .checked_mul(ch)
        .and_then(|v| v.checked_mul(bps))
        .ok_or_else(|| "decoded PCM buffer size overflows usize".to_string())?;
    if total_bytes > MAX_PCM_OUT_BYTES {
        return Err("decoded PCM exceeds 1 GiB limit".into());
    }
    let mut out = Vec::with_capacity(total_bytes);
    for i in 0..frames {
        for c in 0..ch {
            let s = buf.channels[c][i];
            match buf.format {
                SampleFormat::Int16 => out.extend_from_slice(&(s as i16).to_le_bytes()),
                SampleFormat::Int24 => {
                    let b = (s as i32).to_le_bytes();
                    out.extend_from_slice(&b[0..3]);
                }
                SampleFormat::Int32 => out.extend_from_slice(&(s as i32).to_le_bytes()),
                SampleFormat::Float32 => {
                    let bits = s as u32;
                    out.extend_from_slice(&bits.to_le_bytes());
                }
                SampleFormat::Float64 => {
                    let f = f64::from_bits(s as u64) as f32;
                    out.extend_from_slice(&f.to_le_bytes());
                }
            }
        }
    }
    Ok(DecodedStream {
        sample_rate: buf.sample_rate,
        channels: ch as u16,
        bits_per_sample,
        is_float,
        total_frames: frames as u64,
        interleaved_bytes: out,
    })
}
