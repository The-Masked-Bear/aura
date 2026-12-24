//! Zero-dependency C-ABI native engine for AURA Android (`libaura_jni.so`).
//! Called via the thin `jni_bridge.c` shim compiled with NDK `<jni.h>`.

pub mod import;
pub mod player;
pub mod stream_import;

use aura::blake3;
use aura::codec::CompressionLevel;
use aura::container::{
    decode_aura, decode_dsd_aura, encode_dsd_aura, repair_aura_bytes, verify_aura_stream,
    EncodeOptions,
};
use import::{import_audio_bytes, ImportedAudio};
use player::{build_pcm_json, json_escape, PlayerSession};
use std::ffi::{CStr, CString};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::os::raw::c_char;
use std::path::Path;
use std::sync::Mutex;
use stream_import::{stream_convert_flac_file, stream_convert_wav_file, stream_write_buffer};

static ACTIVE_PLAYER: Mutex<Option<PlayerSession>> = Mutex::new(None);

fn to_c_str(s: String) -> *mut c_char {
    CString::new(s.replace('\0', ""))
        .unwrap_or_else(|_| CString::new(r#"{"ok":false,"error":"NUL string"}"#).unwrap())
        .into_raw()
}

fn err_json(msg: &str) -> String {
    format!(r#"{{"ok":false,"error":"{}"}}"#, json_escape(msg))
}

unsafe fn from_c_str<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        return "";
    }
    CStr::from_ptr(p).to_str().unwrap_or("")
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_free_str(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = CString::from_raw(ptr);
    }
}

fn format_stream_stats(input_size: u64, st: &stream_import::StreamConvertStats) -> String {
    let ratio = if st.raw_bytes > 0 {
        (st.output_bytes as f64 / st.raw_bytes as f64) * 100.0
    } else {
        100.0
    };
    format!(
        r#"{{"ok":true,"isDsd":false,"sourceFormat":"{}","sampleRate":{},"bitsPerSample":{},"channels":{},"duration":{:.3},"inputBytes":{},"outputBytes":{},"rawBytes":{},"ratioPct":{:.2},"fecStripes":{},"verified":true,"title":"{}","artist":"{}","blake3":"{}"}}"#,
        json_escape(&st.source_label),
        st.sample_rate,
        st.bits_per_sample,
        st.channels,
        st.duration,
        input_size,
        st.output_bytes,
        st.raw_bytes,
        ratio,
        st.fec_stripes,
        json_escape(&st.title),
        json_escape(&st.artist),
        blake3::to_hex(&st.master_hash)
    )
}

/// Convert any supported lossless/uncompressed audio file to `.aura` and verify it bit-exact.
/// Uses bounded-RAM (< 4 MiB) streaming for ALL WAV/RF64 and FLAC files.
#[no_mangle]
pub unsafe extern "C" fn aura_jni_convert_file(
    in_path: *const c_char,
    out_path: *const c_char,
    level_code: i32,
    parity_k: i32,
    parity_p: i32,
    title: *const c_char,
    artist: *const c_char,
) -> *mut c_char {
    let inp = Path::new(from_c_str(in_path));
    let outp = Path::new(from_c_str(out_path));
    let title_s = from_c_str(title).trim();
    let artist_s = from_c_str(artist).trim();

    let level = match level_code {
        0 => CompressionLevel::Fast,
        2 => CompressionLevel::Max,
        _ => CompressionLevel::Default,
    };
    let parity = if parity_k > 0 && parity_p > 0 {
        Some((parity_k as usize, parity_p as usize))
    } else {
        None
    };
    let opts = EncodeOptions {
        level,
        parity,
        threads: 1,
    };

    let res = (|| -> Result<String, String> {
        let in_meta = fs::metadata(inp).map_err(|e| format!("Cannot stat input file: {e}"))?;
        let input_size = in_meta.len();

        // Stream-peek header (including skipping optional ID3v2 headers before fLaC!)
        let (is_wav, is_flac) = {
            let mut f = fs::File::open(inp).map_err(|e| format!("Cannot open input: {e}"))?;
            let mut head = [0u8; 64];
            let n = f.read(&mut head).map_err(|e| format!("Cannot read input: {e}"))?;
            let wav = n >= 12
                && (&head[0..4] == b"RIFF" || &head[0..4] == b"RF64")
                && &head[8..12] == b"WAVE";
            let mut flac = n >= 4 && &head[0..4] == b"fLaC";
            if !flac && n >= 10 && &head[0..3] == b"ID3" {
                let mut off = 0u64;
                let mut cur = [0u8; 10];
                cur.copy_from_slice(&head[0..10]);
                for _ in 0..8 {
                    if &cur[0..3] != b"ID3" {
                        break;
                    }
                    let step = stream_import::skip_id3v2_offset(&cur) as u64;
                    if step == 0 {
                        break;
                    }
                    off = off.saturating_add(step);
                    if f.seek(SeekFrom::Start(off)).is_err() {
                        break;
                    }
                    let mut m4 = [0u8; 4];
                    if f.read_exact(&mut m4).is_ok() && &m4 == b"fLaC" {
                        flac = true;
                        break;
                    }
                    if f.seek(SeekFrom::Start(off)).is_err() || f.read_exact(&mut cur).is_err() {
                        break;
                    }
                }
            }
            (wav, flac)
        };

        // 1. Bounded-RAM streaming for ALL WAV / RF64 files (any size, 8/16/24/32/f32/f64)
        if is_wav {
            let st = stream_convert_wav_file(inp, outp, &opts, title_s, artist_s)?;
            return Ok(format_stream_stats(input_size, &st));
        }

        // 2. Bounded-RAM streaming for ALL FLAC files (any size, 8..32-bit, ID3v2-safe)
        if is_flac {
            let st = stream_convert_flac_file(inp, outp, &opts, title_s, artist_s)?;
            return Ok(format_stream_stats(input_size, &st));
        }

        // 3. AIFF/AIFC, AU/SND, DSF, DSDIFF (.dff), and strict lossy rejection
        let in_bytes = fs::read(inp).map_err(|e| format!("Failed reading input file: {e}"))?;
        let imported = import_audio_bytes(&in_bytes)?;
        match imported {
            ImportedAudio::Pcm {
                buffer,
                mut metadata,
                artwork,
                source_label,
            } => {
                if !title_s.is_empty() {
                    metadata.set("title", title_s);
                }
                if !artist_s.is_empty() {
                    metadata.set("artist", artist_s);
                }
                let st = stream_write_buffer(
                    &buffer,
                    outp,
                    &opts,
                    &metadata,
                    artwork.as_ref(),
                    source_label,
                )?;
                Ok(format_stream_stats(input_size, &st))
            }
            ImportedAudio::Dsd {
                buffer,
                mut metadata,
                source_label,
            } => {
                if !title_s.is_empty() {
                    metadata.set("title", title_s);
                }
                if !artist_s.is_empty() {
                    metadata.set("artist", artist_s);
                }
                let raw_bytes = buffer.total_bits.div_ceil(8) * buffer.channels.len() as u64;
                let sr = buffer.sample_rate;
                let ch = buffer.channels.len();
                let dur = if sr > 0 {
                    buffer.total_bits as f64 / sr as f64
                } else {
                    0.0
                };
                let aura_bytes = encode_dsd_aura(&buffer, &metadata);
                let _ = decode_dsd_aura(&aura_bytes)?;
                fs::write(outp, &aura_bytes)
                    .map_err(|e| format!("Failed writing DSD .aura: {e}"))?;
                let out_size = aura_bytes.len() as u64;
                let ratio = if raw_bytes > 0 {
                    (out_size as f64 / raw_bytes as f64) * 100.0
                } else {
                    100.0
                };
                let hash = blake3::to_hex(&blake3::hash(&aura_bytes));
                Ok(format!(
                    r#"{{"ok":true,"isDsd":true,"sourceFormat":"{}","sampleRate":{},"bitsPerSample":1,"channels":{},"duration":{:.3},"inputBytes":{},"outputBytes":{},"rawBytes":{},"ratioPct":{:.2},"fecStripes":0,"verified":true,"title":"{}","artist":"{}","blake3":"{}"}}"#,
                    json_escape(&source_label),
                    sr,
                    ch,
                    dur,
                    input_size,
                    out_size,
                    raw_bytes,
                    ratio,
                    json_escape(metadata.get("title").unwrap_or("")),
                    json_escape(metadata.get("artist").unwrap_or("")),
                    hash
                ))
            }
        }
    })();

    to_c_str(res.unwrap_or_else(|e| err_json(&e)))
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_verify_file(path: *const c_char) -> *mut c_char {
    let p = Path::new(from_c_str(path));
    let res = (|| -> Result<String, String> {
        let bytes = fs::read(p).map_err(|e| format!("Cannot read file: {e}"))?;
        if bytes.len() < 8 || &bytes[0..8] != aura::container::MAGIC {
            return Err("Not a valid .aura file.".into());
        }
        if player::has_chunk(&bytes, b"DSD1") {
            let (dsd, _) = decode_dsd_aura(&bytes)?;
            let h = blake3::to_hex(&blake3::hash(&bytes));
            return Ok(format!(
                r#"{{"ok":true,"isDsd":true,"chunks":3,"frames":{},"fecStripes":0,"blake3":"{}"}}"#,
                dsd.total_bits, h
            ));
        }
        let (chunks, frames, fec, hash) = verify_aura_stream(p)?;
        Ok(format!(
            r#"{{"ok":true,"isDsd":false,"chunks":{},"frames":{},"fecStripes":{},"blake3":"{}"}}"#,
            chunks,
            frames,
            fec,
            blake3::to_hex(&hash)
        ))
    })();
    to_c_str(res.unwrap_or_else(|e| err_json(&e)))
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_repair_file(
    in_path: *const c_char,
    out_path: *const c_char,
) -> *mut c_char {
    let inp = Path::new(from_c_str(in_path));
    let outp = Path::new(from_c_str(out_path));
    let res = (|| -> Result<String, String> {
        let bytes = fs::read(inp).map_err(|e| format!("Cannot read file: {e}"))?;
        let (healed, report) = repair_aura_bytes(&bytes)?;
        fs::write(outp, &healed).map_err(|e| format!("Cannot write healed file: {e}"))?;
        let (_chunks, _frames, fec, hash) = verify_aura_stream(outp)?;
        Ok(format!(
            r#"{{"ok":true,"repairedFrames":{},"stripesChecked":{},"footerReSigned":{},"verified":{},"fecStripes":{},"outputBytes":{},"blake3":"{}"}}"#,
            report.frames_repaired,
            report.stripes_checked,
            report.footer_re_signed,
            report.master_blake3_valid,
            fec,
            healed.len(),
            blake3::to_hex(&hash)
        ))
    })();
    to_c_str(res.unwrap_or_else(|e| err_json(&e)))
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_inspect_file(path: *const c_char) -> *mut c_char {
    let p = Path::new(from_c_str(path));
    let res = (|| -> Result<String, String> {
        let bytes = fs::read(p).map_err(|e| format!("Cannot read file: {e}"))?;
        if bytes.len() < 8 || &bytes[0..8] != aura::container::MAGIC {
            return Err("Not a valid .aura file.".into());
        }
        if player::has_chunk(&bytes, b"DSD1") {
            let (dsd, meta) = decode_dsd_aura(&bytes)?;
            let rate_mult = (dsd.sample_rate / 44_100).max(1) as usize;
            let decim = rate_mult.next_power_of_two().max(64);
            let out_sr = (dsd.sample_rate / decim as u32).max(44_100);
            let ch_len = dsd.channels.first().map_or(0, Vec::len);
            let total_bits = dsd.total_bits.min((ch_len as u64) * 8);
            let total_out_frames = total_bits / decim as u64;
            let file_hash = blake3::to_hex(&blake3::hash(&bytes));
            return Ok(player::build_dsd_json(
                &dsd,
                &meta,
                bytes.len() as u64,
                out_sr,
                total_out_frames,
                &file_hash,
            ));
        }
        let (doc, idx) = decode_aura(&bytes)?;
        Ok(build_pcm_json(&doc, &idx))
    })();
    to_c_str(res.unwrap_or_else(|e| err_json(&e)))
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_player_open(path: *const c_char) -> *mut c_char {
    let p = Path::new(from_c_str(path));
    match PlayerSession::open(p) {
        Ok(sess) => {
            let json = sess.info_json.clone();
            if let Ok(mut g) = ACTIVE_PLAYER.lock() {
                *g = Some(sess);
            }
            to_c_str(json)
        }
        Err(e) => to_c_str(err_json(&e)),
    }
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_player_read(out_ptr: *mut f32, max_frames: i32) -> i32 {
    if out_ptr.is_null() || max_frames <= 0 {
        return -1;
    }
    let slice = std::slice::from_raw_parts_mut(out_ptr, (max_frames as usize) * 2);
    if let Ok(mut g) = ACTIVE_PLAYER.lock() {
        if let Some(ref mut sess) = *g {
            return sess.read_frames(slice, max_frames as usize) as i32;
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_player_seek(frame: i64) {
    if let Ok(mut g) = ACTIVE_PLAYER.lock() {
        if let Some(ref mut sess) = *g {
            sess.seek(frame.max(0) as u64);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_player_position() -> i64 {
    if let Ok(g) = ACTIVE_PLAYER.lock() {
        if let Some(ref sess) = *g {
            return sess.position() as i64;
        }
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_player_set_head(yaw: f32, pitch: f32, roll: f32) {
    if let Ok(g) = ACTIVE_PLAYER.lock() {
        if let Some(ref sess) = *g {
            sess.set_head(yaw, pitch, roll);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_player_set_options(
    binaural: i32,
    profile: *const c_char,
    gain: f32,
) {
    let prof = from_c_str(profile);
    if let Ok(mut g) = ACTIVE_PLAYER.lock() {
        if let Some(ref mut sess) = *g {
            sess.set_options(binaural != 0, prof, gain);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn aura_jni_player_close() {
    if let Ok(mut g) = ACTIVE_PLAYER.lock() {
        *g = None;
    }
}
