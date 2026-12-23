//! Zero-dependency WebAssembly (`wasm32-unknown-unknown`) decoder & verifier bindings.
//!
//! Exports clean C-ABI functions so browsers can drag and drop real `.aura` files,
//! verify every frame's `BLAKE3-128` + master `BLAKE3-256` hash, self-heal damaged files
//! with `FPAR` Reed-Solomon parity, and decode/render real lossless audio directly in JS.

use crate::blake3;
use crate::container::{decode_aura, repair_aura_bytes};
use crate::format::SampleFormat;
use crate::spatial::{render_document, RenderOptions, RenderTarget};
use std::cell::RefCell;
use std::collections::HashMap;
use std::slice;

thread_local! {
    static LAST_ERR: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn set_err(msg: impl Into<String>) {
    let s: String = msg.into();
    LAST_ERR.with(|e| {
        *e.borrow_mut() = s.into_bytes();
    });
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn pack_vec(v: Vec<u8>) -> u64 {
    let mut b = v.into_boxed_slice();
    let len = b.len() as u64;
    let ptr = b.as_mut_ptr() as u64;
    std::mem::forget(b);
    (ptr << 32) | len
}

/// Allocate `len` bytes in linear WASM memory for JS to copy `.aura` input bytes into.
#[no_mangle]
pub extern "C" fn aura_alloc(len: usize) -> *mut u8 {
    let mut buf = vec![0u8; len.max(1)].into_boxed_slice();
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr
}

/// Free memory previously allocated by `aura_alloc` or returned from `aura_*` exports.
///
/// # Safety
/// `ptr` and `len` must match an allocation from this module.
#[no_mangle]
pub unsafe extern "C" fn aura_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() && len > 0 {
        let s = slice::from_raw_parts_mut(ptr, len);
        drop(Box::from_raw(s));
    }
}

/// Return packed `(ptr << 32) | len` pointing to the last UTF-8 error message.
#[no_mangle]
pub extern "C" fn aura_last_error() -> u64 {
    LAST_ERR.with(|e| pack_vec(e.borrow().clone()))
}

/// Verify and inspect an `.aura` file buffer inside WASM. Returns packed UTF-8 JSON `(ptr<<32)|len`, or `0` on error.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_inspect_json(ptr: *const u8, len: usize) -> u64 {
    let input = slice::from_raw_parts(ptr, len);
    let (doc, idx) = match decode_aura(input) {
        Ok(res) => res,
        Err(e) => {
            set_err(e);
            return 0;
        }
    };
    let h = &idx.header;
    let dur = if h.sample_rate > 0 {
        h.total_frames as f64 / h.sample_rate as f64
    } else {
        0.0
    };
    let raw_total: u64 = doc
        .tracks_audio
        .values()
        .map(|b| b.raw_pcm_bytes_len())
        .sum();
    let mut json = String::with_capacity(4096);
    json.push('{');
    json.push_str(&format!(
        "\"version\":\"{}.{}\",",
        h.version_major, h.version_minor
    ));
    json.push_str(&format!("\"sampleRate\":{},", h.sample_rate));
    json.push_str(&format!("\"format\":\"{}\",", json_escape(h.format.name())));
    json.push_str(&format!(
        "\"layout\":\"{}\",",
        json_escape(h.bed_layout.name())
    ));
    json.push_str(&format!("\"totalFrames\":{},", h.total_frames));
    json.push_str(&format!("\"duration\":{dur:.4},"));
    json.push_str(&format!("\"blockSize\":{},", h.block_size));
    json.push_str(&format!("\"fileSize\":{},", idx.file_size));
    json.push_str(&format!("\"rawPcmBytes\":{},", raw_total));
    json.push_str(&format!("\"chunks\":{},", idx.chunk_count));
    json.push_str(&format!("\"frames\":{},", idx.seek_table.len()));
    json.push_str(&format!("\"fecStripes\":{},", idx.fec_stripes));
    json.push_str(&format!("\"verified\":{},", idx.file_digest_valid));
    json.push_str(&format!(
        "\"blake3\":\"{}\",",
        blake3::to_hex(&h.master_blake3)
    ));
    json.push_str(&format!(
        "\"title\":\"{}\",",
        json_escape(idx.metadata.get("title").unwrap_or("Untitled AURA"))
    ));
    json.push_str(&format!(
        "\"artist\":\"{}\",",
        json_escape(idx.metadata.get("artist").unwrap_or("Unknown"))
    ));

    // Tracks
    json.push_str("\"tracks\":[");
    for (i, t) in h.tracks.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"id\":{},\"label\":\"{}\",\"channels\":{},\"format\":\"{}\"}}",
            t.track_id,
            json_escape(&t.label),
            t.channels,
            json_escape(t.format.name())
        ));
    }
    json.push_str("],");

    // Objects
    json.push_str("\"objects\":[");
    for (i, o) in idx.objects.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"id\":{},\"name\":\"{}\",\"az\":{:.1},\"el\":{:.1},\"dist\":{:.2}}}",
            o.id,
            json_escape(&o.name),
            o.default_azimuth_deg,
            o.default_elevation_deg,
            o.default_distance_m
        ));
    }
    json.push_str("],");

    // Chapters
    json.push_str("\"chapters\":[");
    for (i, c) in idx.chapters.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        let t = c.start_frame as f64 / h.sample_rate.max(1) as f64;
        json.push_str(&format!(
            "{{\"t\":{t:.3},\"title\":\"{}\"}}",
            json_escape(&c.title)
        ));
    }
    json.push_str("],");

    // Lyrics
    json.push_str("\"lyrics\":[");
    for (i, l) in idx.lyrics.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        let t0 = l.start_frame as f64 / h.sample_rate.max(1) as f64;
        let t1 = l.end_frame as f64 / h.sample_rate.max(1) as f64;
        json.push_str(&format!(
            "{{\"start\":{t0:.3},\"end\":{t1:.3},\"text\":\"{}\"}}",
            json_escape(&l.text)
        ));
    }
    json.push_str("],");

    // Peaks (normalized [-1..1] pairs)
    json.push_str("\"peaks\":[");
    if let Some(ref p) = idx.peaks {
        for (i, &(mn, mx)) in p.bins.iter().enumerate() {
            if i > 0 {
                json.push(',');
            }
            json.push_str(&format!(
                "[{:.3},{:.3}]",
                mn as f32 / 32767.0,
                mx as f32 / 32767.0
            ));
        }
    }
    json.push_str("]}");
    pack_vec(json.into_bytes())
}

/// Decode, verify, and render an `.aura` file to interleaved stereo `f32` PCM (`[L0, R0, L1, R1, ...]`).
/// `drc_code`: `0` = reference, `1` = cinema, `2` = night.
/// `use_fft_hrtf`: `0` = fast analytical ITD/ILD, `1` = overlap-add FFT pinna HRIR convolution.
/// Returns packed byte buffer `(ptr << 32) | byte_len` prefixed with `[u32 sample_rate, u32 frames]`.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_decode_binaural_f32(
    ptr: *const u8,
    len: usize,
    drc_code: u32,
    use_fft_hrtf: u32,
) -> u64 {
    let input = slice::from_raw_parts(ptr, len);
    let (doc, _) = match decode_aura(input) {
        Ok(res) => res,
        Err(e) => {
            set_err(e);
            return 0;
        }
    };
    let profile = match drc_code {
        1 => "cinema",
        2 => "night",
        _ => "reference",
    };
    let opts = RenderOptions {
        target: RenderTarget::Binaural,
        output_format: SampleFormat::Float32,
        stem_gains: HashMap::new(),
        solo_stems: Vec::new(),
        profile_name: profile.into(),
        normalize_peak_db: Some(-1.0),
        use_fft_hrtf: use_fft_hrtf != 0,
        hrtf_bank: None,
        listener_yaw_deg: 0.0,
        listener_pitch_deg: 0.0,
        listener_roll_deg: 0.0,
    };
    let rendered = match render_document(&doc, &opts) {
        Ok(b) => b,
        Err(e) => {
            set_err(e);
            return 0;
        }
    };
    let frames = rendered.num_frames();
    let mut out = Vec::with_capacity(8 + frames * 8);
    out.extend_from_slice(&rendered.sample_rate.to_le_bytes());
    out.extend_from_slice(&(frames as u32).to_le_bytes());
    for i in 0..frames {
        let l = rendered.sample_as_f64(0, i) as f32;
        let r = rendered.sample_as_f64(1, i) as f32;
        out.extend_from_slice(&l.to_le_bytes());
        out.extend_from_slice(&r.to_le_bytes());
    }
    pack_vec(out)
}

/// Self-heal a corrupted `.aura` buffer using its `FPAR` Reed-Solomon parity chunks.
/// Returns packed repaired `.aura` bytes `(ptr << 32) | len`, or `0` on unrecoverable error.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_repair(ptr: *const u8, len: usize) -> u64 {
    let input = slice::from_raw_parts(ptr, len);
    match repair_aura_bytes(input) {
        Ok((repaired, _)) => pack_vec(repaired),
        Err(e) => {
            set_err(e);
            0
        }
    }
}
