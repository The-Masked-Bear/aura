//! Zero-dependency C-ABI static library backing the macOS 15+ `MediaExtension` Format Reader.

use aura::container::decode_aura;
use aura::format::{AudioBuffer, SampleFormat};
use aura::spatial::{render_document, RenderOptions, RenderTarget};
use aura::wav::parse_wav;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::slice;

const MAX_INPUT_BYTES: usize = 512 * 1024 * 1024;
const MAX_PCM_OUT_BYTES: usize = 1024 * 1024 * 1024;

pub struct AuraHandle {
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
    is_float: u32,
    total_frames: u64,
    interleaved: Vec<u8>,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AuraCInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub is_float: u32,
    pub total_frames: u64,
    pub duration_sec: f64,
}

unsafe fn write_err(err_buf: *mut u8, err_cap: usize, msg: &str) {
    if err_buf.is_null() || err_cap == 0 {
        return;
    }
    let mut n = msg.len().min(err_cap - 1);
    while n > 0 && !msg.is_char_boundary(n) {
        n -= 1;
    }
    ptr::copy_nonoverlapping(msg.as_bytes().as_ptr(), err_buf, n);
    *err_buf.add(n) = 0;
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

fn pack_buffer(buf: &AudioBuffer) -> Result<AuraHandle, String> {
    let ch = buf.num_channels();
    if ch == 0 || ch > 16 {
        return Err(format!("unsupported channel count: {ch}"));
    }
    let frames = buf.num_frames();
    let (bits, is_float) = match buf.format {
        SampleFormat::Int16 => (16u16, 0u32),
        SampleFormat::Int24 => (24u16, 0u32),
        SampleFormat::Int32 => (32u16, 0u32),
        SampleFormat::Float32 => (32u16, 1u32),
        SampleFormat::Float64 => (32u16, 1u32),
    };
    let bps = (bits / 8) as usize;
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
                SampleFormat::Float32 => out.extend_from_slice(&(s as u32).to_le_bytes()),
                SampleFormat::Float64 => {
                    let f = f64::from_bits(s as u64) as f32;
                    out.extend_from_slice(&f.to_le_bytes());
                }
            }
        }
    }
    Ok(AuraHandle {
        sample_rate: buf.sample_rate,
        channels: ch as u16,
        bits_per_sample: bits,
        is_float,
        total_frames: frames as u64,
        interleaved: out,
    })
}

fn decode_any(bytes: &[u8]) -> Result<AuraHandle, String> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err("input exceeds 512 MiB limit".into());
    }
    if bytes.len() >= 8 && &bytes[0..8] == b"AURA\x00\x01\x00\x00" {
        if has_dsd1_chunk(bytes) {
            return Err("DSD1 1-bit audio is not supported by libaura_c; use `aura info` or `aura dsd-decode`".into());
        }
        let (doc, _) = decode_aura(bytes)?;
        let buf = if doc.objects.is_empty() && doc.tracks_audio.len() == 1 {
            doc.tracks_audio
                .values()
                .next()
                .cloned()
                .ok_or("missing track 0")?
        } else {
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
        return pack_buffer(&buf);
    }
    if bytes.len() >= 12
        && (&bytes[0..4] == b"RIFF" || &bytes[0..4] == b"RF64")
        && &bytes[8..12] == b"WAVE"
    {
        return pack_buffer(&parse_wav(bytes)?);
    }
    Err("not a valid .aura or WAV/RF64 audio buffer".into())
}

/// # Safety
/// `data` must point to `len` readable bytes; `err_buf` if non-null must hold `err_cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_c_open(
    data: *const u8,
    len: usize,
    err_buf: *mut u8,
    err_cap: usize,
) -> *mut AuraHandle {
    if data.is_null() || len == 0 {
        write_err(err_buf, err_cap, "empty input buffer");
        return ptr::null_mut();
    }
    if len > MAX_INPUT_BYTES {
        write_err(err_buf, err_cap, "input exceeds 512 MiB limit");
        return ptr::null_mut();
    }
    let res = catch_unwind(AssertUnwindSafe(|| {
        let bytes = slice::from_raw_parts(data, len);
        decode_any(bytes)
    }));
    match res {
        Ok(Ok(h)) => Box::into_raw(Box::new(h)),
        Ok(Err(e)) => {
            write_err(err_buf, err_cap, &e);
            ptr::null_mut()
        }
        Err(_) => {
            write_err(err_buf, err_cap, "internal panic while decoding input");
            ptr::null_mut()
        }
    }
}

/// # Safety
/// `handle` and `out_info` must be valid pointers or null.
#[no_mangle]
pub unsafe extern "C" fn aura_c_info(handle: *const AuraHandle, out_info: *mut AuraCInfo) -> i32 {
    if handle.is_null() || out_info.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let h = &*handle;
        let dur = if h.sample_rate > 0 {
            h.total_frames as f64 / h.sample_rate as f64
        } else {
            0.0
        };
        *out_info = AuraCInfo {
            sample_rate: h.sample_rate,
            channels: h.channels,
            bits_per_sample: h.bits_per_sample,
            is_float: h.is_float,
            total_frames: h.total_frames,
            duration_sec: dur,
        };
        0
    }))
    .unwrap_or(-1)
}

/// # Safety
/// `out_buf` must be writable for `out_buf_bytes` bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_c_read_pcm(
    handle: *const AuraHandle,
    start_frame: u64,
    max_frames: u64,
    out_buf: *mut u8,
    out_buf_bytes: usize,
) -> i64 {
    if handle.is_null() || out_buf.is_null() {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let h = &*handle;
        if start_frame >= h.total_frames || max_frames == 0 {
            return 0;
        }
        let fb = (h.channels as usize).saturating_mul((h.bits_per_sample / 8) as usize);
        if fb == 0 || out_buf_bytes < fb {
            return -1;
        }
        let cap_frames = (out_buf_bytes / fb) as u64;
        let take = (h.total_frames - start_frame)
            .min(max_frames)
            .min(cap_frames);
        let Some(byte_off) = usize::try_from(start_frame)
            .ok()
            .and_then(|s| s.checked_mul(fb))
        else {
            return -1;
        };
        let Some(byte_len) = usize::try_from(take).ok().and_then(|t| t.checked_mul(fb)) else {
            return -1;
        };
        let Some(end) = byte_off.checked_add(byte_len) else {
            return -1;
        };
        if end > h.interleaved.len() {
            return -1;
        }
        ptr::copy_nonoverlapping(h.interleaved.as_ptr().add(byte_off), out_buf, byte_len);
        take as i64
    }))
    .unwrap_or(-1)
}

/// # Safety
/// `handle` must come from `aura_c_open` and be freed at most once.
#[no_mangle]
pub unsafe extern "C" fn aura_c_close(handle: *mut AuraHandle) {
    if !handle.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            drop(Box::from_raw(handle));
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura::codec::CompressionLevel;
    use aura::container::{encode_aura, AuraDocument};
    use aura::format::ChannelLayout;

    #[test]
    fn c_abi_roundtrip_pcm_16() {
        let frames = 1024usize;
        let l: Vec<i64> = (0..frames).map(|i| ((i * 37) % 1000) as i64).collect();
        let r: Vec<i64> = (0..frames).map(|i| -(((i * 19) % 1000) as i64)).collect();
        let buf = AudioBuffer::new(
            48_000,
            SampleFormat::Int16,
            ChannelLayout::Stereo,
            vec![l, r],
        );
        let mut doc = AuraDocument::from_single_buffer(buf, 512);
        let bytes = encode_aura(&mut doc, CompressionLevel::Default).unwrap();

        let mut err = [0u8; 256];
        unsafe {
            let h = aura_c_open(bytes.as_ptr(), bytes.len(), err.as_mut_ptr(), err.len());
            assert!(!h.is_null());
            let mut info = AuraCInfo::default();
            assert_eq!(aura_c_info(h, &mut info), 0);
            assert_eq!(info.sample_rate, 48_000);
            assert_eq!(info.channels, 2);
            assert_eq!(info.total_frames, frames as u64);
            let mut out = vec![0u8; 256 * 4];
            let got = aura_c_read_pcm(h, 0, 256, out.as_mut_ptr(), out.len());
            assert_eq!(got, 256);
            assert_eq!(i16::from_le_bytes([out[4], out[5]]), 37);
            assert_eq!(i16::from_le_bytes([out[6], out[7]]), -19);
            aura_c_close(h);
        }
    }
}
