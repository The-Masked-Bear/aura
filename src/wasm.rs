//! Zero-dependency WebAssembly (`wasm32-unknown-unknown`) codec, verifier, converter & spatial engine.
//!
//! Exports clean C-ABI functions so browsers and extensions can:
//! - Sniff magic bytes to tell genuine `.aura` files apart from renamed FLAC/WAV/MP3/etc. files.
//! - Convert lossless formats (`WAV`/`RF64`, `FLAC`, `AIFF`/`AIFC`, `AU`, `DSF`, `DFF`) bit-exactly
//!   with zero resampling, or wrap Web-Audio-decoded `f32` PCM (`MP3`, `M4A`/`AAC`, `OGG`/`Opus`,
//!   `WebM`) into genuine `.aura` containers tagged honestly with source provenance.
//! - Attach and inspect `ASIG` cryptographic authenticity signature chunks right before `END!`,
//!   preserving `SEEK` offsets and recomputing the whole-file `BLAKE3-256` footer digest.
//! - Verify every frame's `BLAKE3-128`, master `BLAKE3-256`, and self-heal damaged files via `FPAR`
//!   Cauchy Reed-Solomon parity.
//! - Decode full-quality direct audio or render 3D spatial binaural FFT-HRIR audio with live head
//!   tracking (`yaw`, `pitch`, `roll`).

use crate::blake3;
use crate::codec::CompressionLevel;
use crate::container::{
    decode_aura, decode_dsd_aura_full, encode_aura_with_options, encode_dsd_aura_full,
    repair_aura_bytes, AuraDocument, DsdExtras, EncodeOptions, Metadata, RawMetaBlock, MAGIC,
};
use crate::format::{AudioBuffer, ChannelLayout, SampleFormat};
use crate::metadata::{extract_metadata_with_sr, MetadataBundle};
use crate::spatial::{render_document, RenderOptions, RenderTarget};
use crate::wasm_import::{import_lossless_bytes, sniff_format, ImportedAudio};
use std::cell::RefCell;
use std::collections::HashMap;
use std::slice;

const MAX_ASIG_BYTES: usize = 64 * 1024;
const MAX_WASM_CH_BYTES: usize = 256 * 1024 * 1024;
const WASM_ENCODER_TAG: &str = concat!("AURA WASM v", env!("CARGO_PKG_VERSION"));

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

fn append_tags_json(json: &mut String, meta: &Metadata) {
    json.push_str("\"tags\":{");
    for (i, (k, v)) in meta.tags.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push('"');
        json.push_str(&json_escape(k));
        json.push_str("\":\"");
        json.push_str(&json_escape(v));
        json.push('"');
    }
    json.push_str("},");
}

fn append_raw_meta_json(json: &mut String, blocks: &[RawMetaBlock]) {
    let total: usize = blocks.iter().map(|b| b.bytes.len()).sum();
    json.push_str(&format!("\"rawMetadataBytes\":{total},\"rawMetadata\":["));
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"kind\":\"{}\",\"size\":{}}}",
            json_escape(&b.kind),
            b.bytes.len()
        ));
    }
    json.push_str("],");
}

fn append_provenance_json(json: &mut String, prov: &Metadata) {
    json.push_str("\"provenance\":{");
    for (i, (k, v)) in prov.tags.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push('"');
        json.push_str(&json_escape(k));
        json.push_str("\":\"");
        json.push_str(&json_escape(v));
        json.push('"');
    }
    json.push_str("},");
}

fn prov_or_meta<'a>(prov: &'a Metadata, meta: &'a Metadata, key: &str) -> Option<&'a str> {
    prov.get(key).or_else(|| meta.get(key))
}

fn pack_vec(v: Vec<u8>) -> u64 {
    let mut b = v.into_boxed_slice();
    let len = b.len() as u64;
    let ptr = b.as_mut_ptr() as u64;
    std::mem::forget(b);
    (ptr << 32) | len
}

unsafe fn read_utf8_arg(ptr: *const u8, len: usize) -> String {
    if ptr.is_null() || len == 0 {
        return String::new();
    }
    String::from_utf8_lossy(slice::from_raw_parts(ptr, len)).into_owned()
}

fn write_chunk(out: &mut Vec<u8>, fourcc: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(fourcc);
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(payload);
}

fn level_from_code(code: u32) -> CompressionLevel {
    match code {
        0 => CompressionLevel::Fast,
        2 => CompressionLevel::Max,
        _ => CompressionLevel::Default,
    }
}

/// Strict depth-limited RFC 8259 validator ensuring `s` is exactly one JSON object `{...}`
/// with zero trailing tokens (prevents JSON key-injection into `aura_inspect_json`).
fn is_valid_json_object(s: &str) -> bool {
    struct P<'a> {
        b: &'a [u8],
        i: usize,
    }
    impl<'a> P<'a> {
        fn ws(&mut self) {
            while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\r' | b'\n') {
                self.i += 1;
            }
        }
        fn parse_str(&mut self) -> bool {
            if self.b.get(self.i) != Some(&b'"') {
                return false;
            }
            self.i += 1;
            while self.i < self.b.len() {
                let c = self.b[self.i];
                self.i += 1;
                if c == b'"' {
                    return true;
                }
                if c < 0x20 {
                    return false;
                }
                if c == b'\\' {
                    let Some(&esc) = self.b.get(self.i) else {
                        return false;
                    };
                    self.i += 1;
                    if matches!(esc, b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') {
                        continue;
                    }
                    if esc == b'u' {
                        if self.i + 4 > self.b.len()
                            || !self.b[self.i..self.i + 4]
                                .iter()
                                .all(|h| h.is_ascii_hexdigit())
                        {
                            return false;
                        }
                        self.i += 4;
                    } else {
                        return false;
                    }
                }
            }
            false
        }
        fn parse_num(&mut self) -> bool {
            if self.b.get(self.i) == Some(&b'-') {
                self.i += 1;
            }
            match self.b.get(self.i) {
                Some(b'0') => self.i += 1,
                Some(b'1'..=b'9') => {
                    while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                        self.i += 1;
                    }
                }
                _ => return false,
            }
            if self.b.get(self.i) == Some(&b'.') {
                self.i += 1;
                let start = self.i;
                while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                    self.i += 1;
                }
                if self.i == start {
                    return false;
                }
            }
            if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
                self.i += 1;
                if matches!(self.b.get(self.i), Some(b'+' | b'-')) {
                    self.i += 1;
                }
                let start = self.i;
                while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                    self.i += 1;
                }
                if self.i == start {
                    return false;
                }
            }
            true
        }
        fn parse_val(&mut self, depth: u8) -> bool {
            if depth > 32 {
                return false;
            }
            self.ws();
            match self.b.get(self.i) {
                Some(b'{') => self.parse_obj(depth + 1),
                Some(b'[') => {
                    self.i += 1;
                    self.ws();
                    if self.b.get(self.i) == Some(&b']') {
                        self.i += 1;
                        return true;
                    }
                    loop {
                        if !self.parse_val(depth + 1) {
                            return false;
                        }
                        self.ws();
                        match self.b.get(self.i) {
                            Some(b',') => self.i += 1,
                            Some(b']') => {
                                self.i += 1;
                                return true;
                            }
                            _ => return false,
                        }
                    }
                }
                Some(b'"') => self.parse_str(),
                Some(b't') if self.b[self.i..].starts_with(b"true") => {
                    self.i += 4;
                    true
                }
                Some(b'f') if self.b[self.i..].starts_with(b"false") => {
                    self.i += 5;
                    true
                }
                Some(b'n') if self.b[self.i..].starts_with(b"null") => {
                    self.i += 4;
                    true
                }
                Some(b'-' | b'0'..=b'9') => self.parse_num(),
                _ => false,
            }
        }
        fn parse_obj(&mut self, depth: u8) -> bool {
            if depth > 32 || self.b.get(self.i) != Some(&b'{') {
                return false;
            }
            self.i += 1;
            self.ws();
            if self.b.get(self.i) == Some(&b'}') {
                self.i += 1;
                return true;
            }
            loop {
                self.ws();
                if !self.parse_str() {
                    return false;
                }
                self.ws();
                if self.b.get(self.i) != Some(&b':') {
                    return false;
                }
                self.i += 1;
                if !self.parse_val(depth) {
                    return false;
                }
                self.ws();
                match self.b.get(self.i) {
                    Some(b',') => self.i += 1,
                    Some(b'}') => {
                        self.i += 1;
                        return true;
                    }
                    _ => return false,
                }
            }
        }
    }
    let mut p = P {
        b: s.as_bytes(),
        i: 0,
    };
    p.ws();
    if !p.parse_obj(0) {
        return false;
    }
    p.ws();
    p.i == p.b.len()
}

/// Scan a validated `.aura` container for the trailing `ASIG` chunk (must immediately precede `END!`)
/// and compute the canonical `payload_blake3` digest (covering everything prior to `ASIG` or `END!`).
/// Returns `(sig_json, payload_blake3, asig_malformed)`.
fn scan_asig_and_payload_hash(bytes: &[u8]) -> (Option<String>, [u8; 32], bool) {
    if bytes.len() < 8 || &bytes[0..8] != MAGIC {
        return (None, [0u8; 32], false);
    }
    let mut pos = 8usize;
    let mut sig_json: Option<String> = None;
    let mut sig_start: Option<usize> = None;
    let mut end_start: Option<usize> = None;
    let mut asig_malformed = false;

    while pos + 12 <= bytes.len() {
        let chunk_start = pos;
        let fourcc = &bytes[pos..pos + 4];
        let payload_len = u64::from_le_bytes(bytes[pos + 4..pos + 12].try_into().unwrap());
        let Ok(plen) = usize::try_from(payload_len) else {
            break;
        };
        let Some(pstart) = pos.checked_add(12) else {
            break;
        };
        let Some(pend) = pstart.checked_add(plen) else {
            break;
        };
        if pend > bytes.len() {
            break;
        }
        if sig_start.is_some() && fourcc != b"END!" {
            // Post-ASIG chunk injection is invalid; treat signature as malformed.
            return (None, [0u8; 32], true);
        }
        if fourcc == b"ASIG" {
            if sig_start.is_some() || plen > MAX_ASIG_BYTES {
                return (None, [0u8; 32], true);
            }
            match std::str::from_utf8(&bytes[pstart..pend]) {
                Ok(s) if is_valid_json_object(s) => {
                    sig_json = Some(s.trim().to_string());
                }
                _ => {
                    asig_malformed = true;
                }
            }
            sig_start = Some(chunk_start);
        } else if fourcc == b"END!" {
            end_start = Some(chunk_start);
            break;
        }
        pos = pend;
    }

    let cut = sig_start.or(end_start).unwrap_or(bytes.len());
    (sig_json, blake3::hash(&bytes[..cut]), asig_malformed)
}

/// Allocate `len` bytes in linear WASM memory for JS to copy input bytes into.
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

/// Return packed UTF-8 hex `BLAKE3-256` digest of an arbitrary buffer.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_blake3_hex(ptr: *const u8, len: usize) -> u64 {
    let input = if ptr.is_null() || len == 0 {
        &[]
    } else {
        slice::from_raw_parts(ptr, len)
    };
    let hex = blake3::to_hex(&blake3::hash(input));
    pack_vec(hex.into_bytes())
}

/// Detect the real container format by magic bytes (never trusting file extensions).
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_sniff_json(ptr: *const u8, len: usize) -> u64 {
    let input = if ptr.is_null() || len == 0 {
        &[]
    } else {
        slice::from_raw_parts(ptr, len)
    };
    let fmt = sniff_format(input);
    let is_aura = fmt == crate::wasm_import::SniffedFormat::Aura;
    let is_native = fmt.is_native_lossless();
    let needs_web_audio = !is_aura && !is_native;
    let json = format!(
        "{{\"format\":\"{}\",\"isAura\":{is_aura},\"isNativeLossless\":{is_native},\"needsWebAudio\":{needs_web_audio}}}",
        json_escape(fmt.label())
    );
    pack_vec(json.into_bytes())
}

/// Extract a serialized `MetadataBundle` from any original audio file (`MP3`, `M4A`, `OGG`,
/// `WebM`, `WMA`, `FLAC`, `WAV`, `AIFF`, `AU`, `DSF`, `DFF`) before freeing the original buffer
/// and decoding PCM via Web Audio.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_extract_metadata_bundle(
    ptr: *const u8,
    len: usize,
    sample_rate_hint: u32,
) -> u64 {
    if ptr.is_null() || len == 0 {
        return pack_vec(MetadataBundle::default().encode());
    }
    let input = slice::from_raw_parts(ptr, len);
    let bundle = extract_metadata_with_sr(input, sample_rate_hint);
    pack_vec(bundle.encode())
}

/// Verify and inspect an `.aura` file buffer (PCM/spatial OR `DSD1`).
/// Returns packed UTF-8 JSON `(ptr<<32)|len`, or `0` on error.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_inspect_json(ptr: *const u8, len: usize) -> u64 {
    let input = slice::from_raw_parts(ptr, len);
    let (sig_json, payload_blake3, asig_malformed) = scan_asig_and_payload_hash(input);
    let sig_field = sig_json.as_deref().unwrap_or("null");

    // Check DSD1 container if standard PCM decode fails
    let (doc, idx) = match decode_aura(input) {
        Ok(res) => res,
        Err(pcm_err) => {
            if let Ok((dsd, extras)) = decode_dsd_aura_full(input) {
                let meta = &extras.metadata;
                let prov = &extras.provenance;
                let dur = if dsd.sample_rate > 0 {
                    dsd.total_bits as f64 / dsd.sample_rate as f64
                } else {
                    0.0
                };
                let master_hex = blake3::to_hex(&blake3::hash(&dsd.to_canonical_bytes()));
                let src_fmt = prov_or_meta(prov, meta, "aura_source_format").unwrap_or("DSD");
                let src_lossless =
                    prov_or_meta(prov, meta, "aura_source_lossless").map_or(true, |v| v == "true");
                let origin = prov_or_meta(prov, meta, "aura_origin").unwrap_or("direct-encode");
                let note = prov_or_meta(prov, meta, "aura_conversion_note").unwrap_or("");
                let raw_trunc = prov
                    .get("aura_raw_meta_truncated")
                    .map_or(false, |v| v == "true");
                let has_art = extras.artwork.is_some();
                let art_mime = extras
                    .artwork
                    .as_ref()
                    .map(|a| a.mime.as_str())
                    .unwrap_or("");
                let art_bytes = extras.artwork.as_ref().map(|a| a.bytes.len()).unwrap_or(0);
                let mut json = String::with_capacity(2048);
                json.push_str(&format!(
                    "{{\"isDsd\":true,\"version\":\"1.1\",\"sampleRate\":{},\"format\":\"{}\",\"layout\":\"{} ch DSD\",\"totalFrames\":{},\"duration\":{dur:.4},\"blockSize\":0,\"fileSize\":{},\"rawPcmBytes\":{},\"chunks\":0,\"frames\":0,\"fecStripes\":0,\"verified\":true,\"blake3\":\"{master_hex}\",\"payloadBlake3\":\"{}\",\"title\":\"{}\",\"artist\":\"{}\",\"sourceFormat\":\"{}\",\"sourceLossless\":{src_lossless},\"origin\":\"{}\",\"conversionNote\":\"{}\",\"rawMetadataTruncated\":{raw_trunc},\"hasArtwork\":{has_art},\"artworkMime\":\"{}\",\"artworkBytes\":{art_bytes},\"hasSpatial\":false,\"tracks\":[],\"objects\":[],",
                    dsd.sample_rate,
                    json_escape(dsd.name()),
                    dsd.num_channels(),
                    dsd.total_bits,
                    input.len(),
                    dsd.raw_bytes_len(),
                    blake3::to_hex(&payload_blake3),
                    json_escape(meta.get("title").unwrap_or("")),
                    json_escape(meta.get("artist").unwrap_or("")),
                    json_escape(src_fmt),
                    json_escape(origin),
                    json_escape(note),
                    json_escape(art_mime),
                ));
                append_tags_json(&mut json, meta);
                append_provenance_json(&mut json, prov);
                append_raw_meta_json(&mut json, &extras.raw_metadata);
                json.push_str("\"chapters\":[");
                for (i, c) in extras.chapters.iter().enumerate() {
                    if i > 0 {
                        json.push(',');
                    }
                    let t = c.start_frame as f64 / dsd.sample_rate.max(1) as f64;
                    json.push_str(&format!(
                        "{{\"t\":{t:.3},\"title\":\"{}\"}}",
                        json_escape(&c.title)
                    ));
                }
                json.push_str("],\"lyrics\":[");
                for (i, l) in extras.lyrics.iter().enumerate() {
                    if i > 0 {
                        json.push(',');
                    }
                    let t0 = l.start_frame as f64 / dsd.sample_rate.max(1) as f64;
                    let t1 = l.end_frame as f64 / dsd.sample_rate.max(1) as f64;
                    json.push_str(&format!(
                        "{{\"start\":{t0:.3},\"end\":{t1:.3},\"text\":\"{}\"}}",
                        json_escape(&l.text)
                    ));
                }
                json.push_str(&format!(
                    "],\"peaks\":[],\"asigMalformed\":{asig_malformed},\"signature\":{sig_field}}}"
                ));
                return pack_vec(json.into_bytes());
            }
            set_err(pcm_err);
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
    let prov = &idx.provenance;
    let src_fmt = prov_or_meta(prov, &idx.metadata, "aura_source_format").unwrap_or("AURA");
    let src_lossless =
        prov_or_meta(prov, &idx.metadata, "aura_source_lossless").map_or(true, |v| v == "true");
    let origin = prov_or_meta(prov, &idx.metadata, "aura_origin").unwrap_or("direct-encode");
    let note = prov_or_meta(prov, &idx.metadata, "aura_conversion_note").unwrap_or("");
    let raw_trunc = prov
        .get("aura_raw_meta_truncated")
        .map_or(false, |v| v == "true");
    let has_artwork = idx.artwork.is_some();
    let art_mime = idx.artwork.as_ref().map(|a| a.mime.as_str()).unwrap_or("");
    let art_bytes = idx.artwork.as_ref().map(|a| a.bytes.len()).unwrap_or(0);
    let has_spatial = !idx.objects.is_empty() || h.bed_channels > 2;

    let mut json = String::with_capacity(4096);
    json.push('{');
    json.push_str("\"isDsd\":false,");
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
    json.push_str(&format!("\"rawPcmBytes\":{raw_total},"));
    json.push_str(&format!("\"chunks\":{},", idx.chunk_count));
    json.push_str(&format!("\"frames\":{},", idx.seek_table.len()));
    json.push_str(&format!("\"fecStripes\":{},", idx.fec_stripes));
    json.push_str(&format!("\"verified\":{},", idx.file_digest_valid));
    json.push_str(&format!(
        "\"blake3\":\"{}\",",
        blake3::to_hex(&h.master_blake3)
    ));
    json.push_str(&format!(
        "\"payloadBlake3\":\"{}\",",
        blake3::to_hex(&payload_blake3)
    ));
    json.push_str(&format!(
        "\"title\":\"{}\",",
        json_escape(idx.metadata.get("title").unwrap_or(""))
    ));
    json.push_str(&format!(
        "\"artist\":\"{}\",",
        json_escape(idx.metadata.get("artist").unwrap_or(""))
    ));
    json.push_str(&format!("\"sourceFormat\":\"{}\",", json_escape(src_fmt)));
    json.push_str(&format!("\"sourceLossless\":{src_lossless},"));
    json.push_str(&format!("\"origin\":\"{}\",", json_escape(origin)));
    json.push_str(&format!("\"conversionNote\":\"{}\",", json_escape(note)));
    json.push_str(&format!("\"rawMetadataTruncated\":{raw_trunc},"));
    json.push_str(&format!("\"hasArtwork\":{has_artwork},"));
    json.push_str(&format!("\"artworkMime\":\"{}\",", json_escape(art_mime)));
    json.push_str(&format!("\"artworkBytes\":{art_bytes},"));
    json.push_str(&format!("\"hasSpatial\":{has_spatial},"));
    append_tags_json(&mut json, &idx.metadata);
    append_provenance_json(&mut json, prov);
    append_raw_meta_json(&mut json, &idx.raw_metadata);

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
    json.push_str("],");
    json.push_str(&format!(
        "\"asigMalformed\":{asig_malformed},\"signature\":{sig_field}}}"
    ));
    pack_vec(json.into_bytes())
}

/// Extract embedded `ARTW` cover art from a PCM or DSD1 `.aura` file as `[u32 mime_len, mime..., bytes...]`.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_extract_artwork(ptr: *const u8, len: usize) -> u64 {
    let input = slice::from_raw_parts(ptr, len);
    let art = if let Ok((_, idx)) = decode_aura(input) {
        idx.artwork
    } else if let Ok((_, extras)) = decode_dsd_aura_full(input) {
        extras.artwork
    } else {
        None
    };
    let Some(art) = art else {
        return 0;
    };
    let mb = art.mime.as_bytes();
    let mut out = Vec::with_capacity(4 + mb.len() + art.bytes.len());
    out.extend_from_slice(&(mb.len() as u32).to_le_bytes());
    out.extend_from_slice(mb);
    out.extend_from_slice(&art.bytes);
    pack_vec(out)
}

/// Extract a verbatim preserved raw metadata block (`XMET`) by index as `[u32 kind_len, kind..., bytes...]`.
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn aura_extract_raw_meta_block(
    ptr: *const u8,
    len: usize,
    index: u32,
) -> u64 {
    let input = slice::from_raw_parts(ptr, len);
    let blocks = if let Ok((_, idx)) = decode_aura(input) {
        idx.raw_metadata
    } else if let Ok((_, extras)) = decode_dsd_aura_full(input) {
        extras.raw_metadata
    } else {
        return 0;
    };
    let Some(blk) = blocks.get(index as usize) else {
        return 0;
    };
    let kb = blk.kind.as_bytes();
    let mut out = Vec::with_capacity(4 + kb.len() + blk.bytes.len());
    out.extend_from_slice(&(kb.len() as u32).to_le_bytes());
    out.extend_from_slice(kb);
    out.extend_from_slice(&blk.bytes);
    pack_vec(out)
}

/// Convert any supported lossless/uncompressed audio file (`WAV`/`RF64`, `FLAC`, `AIFF`/`AIFC`,
/// `AU`, `DSF`, `DFF`) strictly bit-for-bit into a genuine `.aura` container.
///
/// # Safety
/// Pointer arguments must point to valid readable byte slices of the given lengths.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn aura_convert_lossless(
    ptr: *const u8,
    len: usize,
    title_ptr: *const u8,
    title_len: usize,
    artist_ptr: *const u8,
    artist_len: usize,
    level_code: u32,
    with_fec: u32,
    origin_ptr: *const u8,
    origin_len: usize,
) -> u64 {
    let input = slice::from_raw_parts(ptr, len);
    let title = read_utf8_arg(title_ptr, title_len);
    let artist = read_utf8_arg(artist_ptr, artist_len);
    let origin = read_utf8_arg(origin_ptr, origin_len);
    let origin_tag = if origin.is_empty() {
        "direct-encode"
    } else {
        origin.as_str()
    };

    let imported = match import_lossless_bytes(input) {
        Ok(i) => i,
        Err(e) => {
            set_err(e);
            return 0;
        }
    };

    match imported {
        ImportedAudio::Pcm {
            buffer,
            mut metadata,
            chapters,
            lyrics,
            artwork,
            raw_metadata,
            raw_truncated,
            source_format,
            source_label,
        } => {
            if !title.is_empty() {
                metadata.set("title", &title);
            }
            if !artist.is_empty() {
                metadata.set("artist", &artist);
            }
            let mut provenance = Metadata::default();
            provenance.set("aura_source_format", source_format);
            provenance.set("aura_source_lossless", "true");
            provenance.set("aura_source_detail", &source_label);
            provenance.set("aura_origin", origin_tag);
            provenance.set("aura_encoder", WASM_ENCODER_TAG);
            if raw_truncated {
                provenance.set("aura_raw_meta_truncated", "true");
            }

            let mut doc = AuraDocument::from_single_buffer(buffer, 4096);
            doc.metadata = metadata;
            doc.chapters = chapters;
            doc.lyrics = lyrics;
            doc.artwork = artwork;
            doc.raw_metadata = raw_metadata;
            doc.provenance = provenance;
            let opts = EncodeOptions {
                level: level_from_code(level_code),
                parity: if with_fec != 0 { Some((8, 2)) } else { None },
                threads: 1,
            };
            match encode_aura_with_options(&mut doc, &opts) {
                Ok(bytes) => pack_vec(bytes),
                Err(e) => {
                    set_err(e);
                    0
                }
            }
        }
        ImportedAudio::Dsd {
            buffer,
            mut metadata,
            chapters,
            lyrics,
            artwork,
            raw_metadata,
            raw_truncated,
            source_format,
            source_label,
        } => {
            if !title.is_empty() {
                metadata.set("title", &title);
            }
            if !artist.is_empty() {
                metadata.set("artist", &artist);
            }
            let mut provenance = Metadata::default();
            provenance.set("aura_source_format", source_format);
            provenance.set("aura_source_lossless", "true");
            provenance.set("aura_source_detail", &source_label);
            provenance.set("aura_origin", origin_tag);
            provenance.set("aura_encoder", WASM_ENCODER_TAG);
            if raw_truncated {
                provenance.set("aura_raw_meta_truncated", "true");
            }
            let extras = DsdExtras {
                metadata,
                chapters,
                lyrics,
                artwork,
                raw_metadata,
                provenance,
            };
            pack_vec(encode_dsd_aura_full(&buffer, &extras))
        }
    }
}

/// Encode interleaved little-endian `f32` PCM samples together with an optional serialized
/// `MetadataBundle` into a genuine `.aura` `Float32` container.
///
/// # Safety
/// Pointer arguments must point to valid readable byte slices of the given lengths.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn aura_encode_pcm_f32_with_meta(
    pcm_ptr: *const u8,
    pcm_len: usize,
    sample_rate: u32,
    channels: u32,
    title_ptr: *const u8,
    title_len: usize,
    artist_ptr: *const u8,
    artist_len: usize,
    src_fmt_ptr: *const u8,
    src_fmt_len: usize,
    src_lossless: u32,
    level_code: u32,
    with_fec: u32,
    origin_ptr: *const u8,
    origin_len: usize,
    meta_bundle_ptr: *const u8,
    meta_bundle_len: usize,
) -> u64 {
    let ch = channels as usize;
    if sample_rate == 0 || !(1..=16).contains(&ch) {
        set_err("invalid sample rate or channel count");
        return 0;
    }
    let frame_bytes = match ch.checked_mul(4) {
        Some(v) => v,
        None => {
            set_err("frame size overflow");
            return 0;
        }
    };
    if pcm_len == 0 || pcm_len % frame_bytes != 0 || pcm_len > MAX_WASM_CH_BYTES {
        set_err("invalid f32 PCM byte length");
        return 0;
    }
    let raw = slice::from_raw_parts(pcm_ptr, pcm_len);
    let frames = pcm_len / frame_bytes;
    let mut planar = vec![Vec::<i64>::with_capacity(frames); ch];
    let mut p = 0usize;
    for _ in 0..frames {
        for dst in &mut planar {
            let bits = u32::from_le_bytes([raw[p], raw[p + 1], raw[p + 2], raw[p + 3]]);
            dst.push(bits as u64 as i64);
            p += 4;
        }
    }

    let bundle = if !meta_bundle_ptr.is_null() && meta_bundle_len > 0 {
        let mb_bytes = slice::from_raw_parts(meta_bundle_ptr, meta_bundle_len);
        match MetadataBundle::decode(mb_bytes) {
            Ok(b) => b,
            Err(e) => {
                set_err(format!("invalid MetadataBundle: {e}"));
                return 0;
            }
        }
    } else {
        MetadataBundle::default()
    };

    let title = read_utf8_arg(title_ptr, title_len);
    let artist = read_utf8_arg(artist_ptr, artist_len);
    let src_fmt = read_utf8_arg(src_fmt_ptr, src_fmt_len);
    let origin = read_utf8_arg(origin_ptr, origin_len);

    let mut meta = bundle.metadata;
    if !title.is_empty() {
        meta.set("title", &title);
    }
    if !artist.is_empty() {
        meta.set("artist", &artist);
    }

    let mut provenance = Metadata::default();
    provenance.set(
        "aura_source_format",
        if src_fmt.is_empty() {
            "PCM"
        } else {
            src_fmt.as_str()
        },
    );
    provenance.set(
        "aura_source_lossless",
        if src_lossless != 0 { "true" } else { "false" },
    );
    provenance.set(
        "aura_origin",
        if origin.is_empty() {
            "direct-encode"
        } else {
            origin.as_str()
        },
    );
    if src_lossless == 0 {
        provenance.set(
            "aura_conversion_note",
            "Decoded from lossy source via Web Audio; wrapped losslessly in Float32 AURA container with all original metadata preserved untouched.",
        );
    }
    provenance.set("aura_encoder", WASM_ENCODER_TAG);
    if bundle.raw_truncated {
        provenance.set("aura_raw_meta_truncated", "true");
    }

    let buf = AudioBuffer::new(
        sample_rate,
        SampleFormat::Float32,
        ChannelLayout::infer(ch as u16),
        planar,
    );
    let mut doc = AuraDocument::from_single_buffer(buf, 4096);
    doc.metadata = meta;
    doc.chapters = bundle.chapters;
    doc.lyrics = bundle.lyrics;
    doc.artwork = bundle.artwork;
    doc.raw_metadata = bundle.raw_metadata;
    doc.provenance = provenance;
    let opts = EncodeOptions {
        level: level_from_code(level_code),
        parity: if with_fec != 0 { Some((8, 2)) } else { None },
        threads: 1,
    };
    match encode_aura_with_options(&mut doc, &opts) {
        Ok(bytes) => pack_vec(bytes),
        Err(e) => {
            set_err(e);
            0
        }
    }
}

/// Encode interleaved little-endian `f32` PCM samples into a genuine `.aura` `Float32` container.
/// Backwards-compatible wrapper around [`aura_encode_pcm_f32_with_meta`].
///
/// # Safety
/// Pointer arguments must point to valid readable byte slices of the given lengths.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn aura_encode_pcm_f32(
    pcm_ptr: *const u8,
    pcm_len: usize,
    sample_rate: u32,
    channels: u32,
    title_ptr: *const u8,
    title_len: usize,
    artist_ptr: *const u8,
    artist_len: usize,
    src_fmt_ptr: *const u8,
    src_fmt_len: usize,
    src_lossless: u32,
    level_code: u32,
    with_fec: u32,
    origin_ptr: *const u8,
    origin_len: usize,
) -> u64 {
    aura_encode_pcm_f32_with_meta(
        pcm_ptr,
        pcm_len,
        sample_rate,
        channels,
        title_ptr,
        title_len,
        artist_ptr,
        artist_len,
        src_fmt_ptr,
        src_fmt_len,
        src_lossless,
        level_code,
        with_fec,
        origin_ptr,
        origin_len,
        std::ptr::null(),
        0,
    )
}

/// Insert or replace the `ASIG` authenticity signature chunk immediately before `END!`,
/// preserving `SEEK` byte offsets and recomputing the whole-file `BLAKE3-256` footer digest.
///
/// # Safety
/// Pointer arguments must point to valid readable byte slices of the given lengths.
#[no_mangle]
pub unsafe extern "C" fn aura_attach_signature(
    aura_ptr: *const u8,
    aura_len: usize,
    sig_ptr: *const u8,
    sig_len: usize,
) -> u64 {
    let bytes = slice::from_raw_parts(aura_ptr, aura_len);
    let sig_bytes = slice::from_raw_parts(sig_ptr, sig_len);
    if sig_bytes.is_empty() || sig_bytes.len() > MAX_ASIG_BYTES {
        set_err("invalid ASIG signature payload length");
        return 0;
    }
    if bytes.len() < 8 + 60 || &bytes[0..8] != MAGIC {
        set_err("not a valid AURA file");
        return 0;
    }

    let mut pos = 8usize;
    let mut seek_offset = 0u64;
    let mut end_chunk_start = None;
    let mut chunk_count = 0u64;
    let mut asig_ranges: Vec<(usize, usize)> = Vec::new();

    while pos + 12 <= bytes.len() {
        let start = pos;
        let fourcc = &bytes[pos..pos + 4];
        let payload_len = u64::from_le_bytes(bytes[pos + 4..pos + 12].try_into().unwrap());
        let Ok(plen) = usize::try_from(payload_len) else {
            set_err("chunk length overflow");
            return 0;
        };
        let Some(pstart) = pos.checked_add(12) else {
            set_err("chunk header overflow");
            return 0;
        };
        let Some(pend) = pstart.checked_add(plen) else {
            set_err("chunk payload overflow");
            return 0;
        };
        if pend > bytes.len() {
            set_err("truncated chunk");
            return 0;
        }
        if fourcc == b"END!" {
            if plen != 48 || pend != bytes.len() {
                set_err("invalid END! footer");
                return 0;
            }
            let stored_digest = &bytes[pstart + 16..pstart + 48];
            if blake3::hash(&bytes[..start]) != stored_digest {
                set_err("cannot sign corrupted AURA container (END! BLAKE3 mismatch)");
                return 0;
            }
            seek_offset = u64::from_le_bytes(bytes[pstart + 8..pstart + 16].try_into().unwrap());
            end_chunk_start = Some(start);
            break;
        } else if fourcc == b"SEEK" {
            if !asig_ranges.is_empty() {
                set_err("existing ASIG precedes SEEK table; refusing unsafe rewrite");
                return 0;
            }
            chunk_count += 1;
        } else if fourcc == b"ASIG" {
            asig_ranges.push((start, pend));
        } else {
            chunk_count += 1;
        }
        pos = pend;
    }

    let Some(end_start) = end_chunk_start else {
        set_err("missing END! footer");
        return 0;
    };

    let mut out = Vec::with_capacity(bytes.len() + 12 + sig_bytes.len());
    out.extend_from_slice(&bytes[..8]);
    let mut cursor = 8usize;
    for (rs, re) in asig_ranges {
        out.extend_from_slice(&bytes[cursor..rs]);
        cursor = re;
    }
    out.extend_from_slice(&bytes[cursor..end_start]);
    write_chunk(&mut out, b"ASIG", sig_bytes);
    chunk_count += 1;

    let file_digest = blake3::hash(&out);
    let mut end_payload = Vec::with_capacity(48);
    end_payload.extend_from_slice(&chunk_count.to_le_bytes());
    end_payload.extend_from_slice(&seek_offset.to_le_bytes());
    end_payload.extend_from_slice(&file_digest);
    write_chunk(&mut out, b"END!", &end_payload);

    pack_vec(out)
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
    aura_decode_spatial_f32(ptr, len, drc_code, use_fft_hrtf, 0.0, 0.0, 0.0, 1, 1)
}

/// Decode, verify, and render an `.aura` file with full-quality direct stereo (`target_mode = 0`)
/// or 3D binaural spatial HRTF + head tracking (`target_mode = 1`).
///
/// # Safety
/// `ptr` must point to `len` readable bytes.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn aura_decode_spatial_f32(
    ptr: *const u8,
    len: usize,
    drc_code: u32,
    use_fft_hrtf: u32,
    yaw_deg: f32,
    pitch_deg: f32,
    roll_deg: f32,
    target_mode: u32,
    normalize_peak: u32,
) -> u64 {
    let input = slice::from_raw_parts(ptr, len);
    let (doc, _) = match decode_aura(input) {
        Ok(res) => res,
        Err(e) => {
            set_err(e);
            return 0;
        }
    };

    // Fast, strictly untouched native-sample path for stereo/mono direct playback with reference DRC.
    if target_mode == 0
        && drc_code == 0
        && normalize_peak == 0
        && doc.objects.is_empty()
        && doc.tracks_audio.len() == 1
    {
        if let Some(buf) = doc.tracks_audio.values().next() {
            if buf.num_channels() == 1 || buf.num_channels() == 2 {
                let frames = buf.num_frames();
                let Ok(frames_u32) = u32::try_from(frames) else {
                    set_err("decoded frame count exceeds u32");
                    return 0;
                };
                let mut out = Vec::with_capacity(8 + frames * 8);
                out.extend_from_slice(&buf.sample_rate.to_le_bytes());
                out.extend_from_slice(&frames_u32.to_le_bytes());
                let ch1 = if buf.num_channels() == 2 { 1 } else { 0 };
                for i in 0..frames {
                    let l = buf.sample_as_f64(0, i) as f32;
                    let r = buf.sample_as_f64(ch1, i) as f32;
                    out.extend_from_slice(&l.to_le_bytes());
                    out.extend_from_slice(&r.to_le_bytes());
                }
                return pack_vec(out);
            }
        }
    }

    let profile = match drc_code {
        1 => "cinema",
        2 => "night",
        _ => "reference",
    };
    let target = if target_mode == 0 {
        RenderTarget::Stereo
    } else {
        RenderTarget::Binaural
    };
    let opts = RenderOptions {
        target,
        output_format: SampleFormat::Float32,
        stem_gains: HashMap::new(),
        solo_stems: Vec::new(),
        profile_name: profile.into(),
        normalize_peak_db: if normalize_peak != 0 {
            Some(-1.0)
        } else {
            None
        },
        use_fft_hrtf: target_mode != 0 && use_fft_hrtf != 0,
        hrtf_bank: None,
        listener_yaw_deg: yaw_deg as f64,
        listener_pitch_deg: pitch_deg as f64,
        listener_roll_deg: roll_deg as f64,
    };
    let rendered = match render_document(&doc, &opts) {
        Ok(b) => b,
        Err(e) => {
            set_err(e);
            return 0;
        }
    };
    let frames = rendered.num_frames();
    let Ok(frames_u32) = u32::try_from(frames) else {
        set_err("rendered frame count exceeds u32");
        return 0;
    };
    let mut out = Vec::with_capacity(8 + frames * 8);
    out.extend_from_slice(&rendered.sample_rate.to_le_bytes());
    out.extend_from_slice(&frames_u32.to_le_bytes());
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
