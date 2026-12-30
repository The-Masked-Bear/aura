//! AURA (.aura) chunked lossless container format.
//!
//! Includes:
//! - `AHDR`: Master stream header + BLAKE3-256 integrity hash
//! - `META`: Structured metadata key-value tags
//! - `STEM`: Multi-stem groups (vocals, drums, bass, dialogue, ambience, ...)
//! - `OBJD`: Discrete lossless 3D audio object definitions
//! - `OBJM`: Sample-accurate 3D object trajectory keyframes (Step / Linear / Cubic)
//! - `DRCP`: Non-destructive loudness & DRC listening profiles (Reference / Cinema / Night / Custom)
//! - `CHAP`: Sample-accurate chapters / sections
//! - `LYRC`: Sample-accurate synced lyrics
//! - `PEAK`: Precomputed multi-resolution waveform peaks (instant scrubber rendering!)
//! - `ARTW`: Embedded cover artwork
//! - `XMET`: Verbatim original container metadata blocks (zero-loss preservation)
//! - `PROV`: Container/conversion provenance kept strictly separate from original `META`
//! - `AFRM`: Lossless compressed audio frames with per-frame BLAKE3-128 bit-rot hash
//! - `SEEK`: Random-access seek table for O(log N) sample-accurate seeking
//! - `END!`: Footer with chunk count, seek offset, and whole-file BLAKE3-256 hash

use crate::bits::{
    read_bytes, read_f32_le, read_i16_le, read_string, read_u16_le, read_u32_le, read_u64_le,
    read_varint, write_string, write_varint,
};
use crate::blake3;
use crate::codec::{decode_block, encode_block, CompressionLevel};
use crate::dsd::{decode_dsd_chunk, encode_dsd_chunk, DsdBuffer};
use crate::fec::{validate_parity_params, FecStripe, MAX_STRIPE_BYTES};
use crate::format::{AudioBuffer, ChannelLayout, SampleFormat};
use crate::wav::parse_ds64_chunk;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAGIC: &[u8; 8] = b"AURA\x00\x01\x00\x00";
pub const VERSION_MAJOR: u16 = 1;
pub const VERSION_MINOR: u16 = 1;

/// Defensible codec/container safety bounds against malformed or adversarial inputs.
pub const MIN_BLOCK_SIZE: usize = 16;
pub const MAX_BLOCK_SIZE: usize = 65_536;

static SPOOL_SEQ: AtomicU64 = AtomicU64::new(0);

/// Validate encoder block size against supported codec bounds (`16..=65536`).
pub fn validate_block_size(block_size: usize) -> Result<(), String> {
    if !(MIN_BLOCK_SIZE..=MAX_BLOCK_SIZE).contains(&block_size) {
        return Err(format!(
            "block_size must be in [{MIN_BLOCK_SIZE}, {MAX_BLOCK_SIZE}], got {block_size}"
        ));
    }
    Ok(())
}

fn check_master_track_agreement(hdr: &StreamHeader) -> Result<(), String> {
    if (hdr.flags & 1) == 0 && hdr.tracks.is_empty() {
        return Err("PCM AHDR must declare at least one audio track".into());
    }
    if let Some(t0) = hdr.tracks.first() {
        if t0.sample_rate != hdr.sample_rate
            || t0.format != hdr.format
            || t0.layout != hdr.bed_layout
            || t0.channels != hdr.bed_channels
            || t0.total_frames != hdr.total_frames
        {
            return Err("AHDR master fields disagree with track 0 descriptor".into());
        }
    }
    Ok(())
}

fn validate_stem_def(s: &StemDef) -> Result<(), &'static str> {
    if !s.default_gain.is_finite() || !(0.0..=16.0).contains(&s.default_gain) {
        return Err("STEM default_gain must be finite and in 0.0..=16.0");
    }
    Ok(())
}

fn validate_spatial_object(o: &SpatialObject) -> Result<(), &'static str> {
    if !o.default_azimuth_deg.is_finite() {
        return Err("OBJD default_azimuth_deg must be finite");
    }
    if !o.default_elevation_deg.is_finite() || !(-90.0..=90.0).contains(&o.default_elevation_deg) {
        return Err("OBJD default_elevation_deg must be finite and in -90.0..=90.0");
    }
    if !o.default_distance_m.is_finite() || !(0.01..=1000.0).contains(&o.default_distance_m) {
        return Err("OBJD default_distance_m must be finite and in 0.01..=1000.0");
    }
    if !o.default_spread.is_finite() || !(0.0..=1.0).contains(&o.default_spread) {
        return Err("OBJD default_spread must be finite and in 0.0..=1.0");
    }
    if !o.default_gain.is_finite() || !(0.0..=16.0).contains(&o.default_gain) {
        return Err("OBJD default_gain must be finite and in 0.0..=16.0");
    }
    if !o.default_room_send.is_finite() || !(0.0..=1.0).contains(&o.default_room_send) {
        return Err("OBJD default_room_send must be finite and in 0.0..=1.0");
    }
    Ok(())
}

fn validate_keyframe(k: &ObjectKeyframe) -> Result<(), &'static str> {
    if !k.azimuth_deg.is_finite() {
        return Err("OBJM azimuth_deg must be finite");
    }
    if !k.elevation_deg.is_finite() || !(-90.0..=90.0).contains(&k.elevation_deg) {
        return Err("OBJM elevation_deg must be finite and in -90.0..=90.0");
    }
    if !k.distance_m.is_finite() || !(0.01..=1000.0).contains(&k.distance_m) {
        return Err("OBJM distance_m must be finite and in 0.01..=1000.0");
    }
    if !k.spread.is_finite() || !(0.0..=1.0).contains(&k.spread) {
        return Err("OBJM spread must be finite and in 0.0..=1.0");
    }
    if !k.gain.is_finite() || !(0.0..=16.0).contains(&k.gain) {
        return Err("OBJM gain must be finite and in 0.0..=16.0");
    }
    if !k.room_send.is_finite() || !(0.0..=1.0).contains(&k.room_send) {
        return Err("OBJM room_send must be finite and in 0.0..=1.0");
    }
    Ok(())
}

fn validate_drc_profile(p: &DrcProfile) -> Result<(), &'static str> {
    if !p.threshold_db.is_finite() || !(-120.0..=24.0).contains(&p.threshold_db) {
        return Err("DRCP threshold_db must be finite and in -120.0..=24.0");
    }
    if !p.ratio.is_finite() || !(1.0..=100.0).contains(&p.ratio) {
        return Err("DRCP ratio must be finite and in 1.0..=100.0");
    }
    if !p.knee_db.is_finite() || !(0.0..=48.0).contains(&p.knee_db) {
        return Err("DRCP knee_db must be finite and in 0.0..=48.0");
    }
    if !p.attack_ms.is_finite() || !(0.01..=10_000.0).contains(&p.attack_ms) {
        return Err("DRCP attack_ms must be finite and in 0.01..=10000.0");
    }
    if !p.release_ms.is_finite() || !(0.01..=20_000.0).contains(&p.release_ms) {
        return Err("DRCP release_ms must be finite and in 0.01..=20000.0");
    }
    if !p.makeup_db.is_finite() || !(-48.0..=48.0).contains(&p.makeup_db) {
        return Err("DRCP makeup_db must be finite and in -48.0..=48.0");
    }
    if !p.target_lufs.is_finite() || !(-70.0..=0.0).contains(&p.target_lufs) {
        return Err("DRCP target_lufs must be finite and in -70.0..=0.0");
    }
    Ok(())
}
pub const MAX_CHANNELS: usize = 64;
pub const MAX_TRACKS: usize = 256;
pub const MAX_ITEMS: usize = 1_000_000;
pub const MAX_PEAKS: usize = 2_000_000;
pub const MAX_ARTWORK_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_CHUNK_BYTES: usize = if cfg!(target_arch = "wasm32") {
    64 * 1024 * 1024
} else {
    256 * 1024 * 1024
};
pub const MAX_DECODE_PCM_BYTES: u64 = if cfg!(target_arch = "wasm32") {
    128 * 1024 * 1024
} else {
    1024 * 1024 * 1024
};

fn checked_chunk_len(raw: u64) -> Result<usize, &'static str> {
    let len = usize::try_from(raw).map_err(|_| "chunk length overflows usize")?;
    if len > MAX_CHUNK_BYTES {
        return Err("chunk length exceeds resource limit");
    }
    Ok(len)
}

fn checked_count(
    raw: u64,
    remaining: usize,
    min_item_bytes: usize,
    max_items: usize,
) -> Result<usize, &'static str> {
    let count = usize::try_from(raw).map_err(|_| "item count overflows usize")?;
    if count > max_items {
        return Err("item count exceeds resource limit");
    }
    if min_item_bytes > 0 && count > remaining / min_item_bytes {
        return Err("declared item count exceeds remaining chunk bytes");
    }
    Ok(count)
}

/// Options controlling multi-threaded encoding and self-healing `FPAR` parity.
#[derive(Debug, Clone)]
pub struct EncodeOptions {
    pub level: CompressionLevel,
    /// Optional Reed-Solomon FEC stripe `(data_frames_K, parity_frames_P)`.
    pub parity: Option<(usize, usize)>,
    /// Number of worker threads (`0` = auto-detect logical CPU cores).
    pub threads: usize,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            level: CompressionLevel::Default,
            parity: None,
            threads: 0,
        }
    }
}

/// Summary returned by `repair_aura_bytes` after self-healing with `FPAR` parity chunks.
#[derive(Debug, Clone)]
pub struct RepairReport {
    pub stripes_checked: usize,
    pub frames_repaired: usize,
    pub footer_re_signed: bool,
    pub master_blake3_valid: bool,
}

/// Metadata key-value store.
#[derive(Debug, Clone, Default)]
pub struct Metadata {
    pub tags: BTreeMap<String, String>,
}

impl Metadata {
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.tags.insert(key.into(), value.into());
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.tags.get(key).map(String::as_str)
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_varint(&mut out, self.tags.len() as u64);
        for (k, v) in &self.tags {
            write_string(&mut out, k);
            write_string(&mut out, v);
        }
        out
    }

    pub(crate) fn decode(data: &[u8]) -> Result<Self, &'static str> {
        let mut pos = 0;
        let raw_count = read_varint(data, &mut pos)?;
        let count = checked_count(raw_count, data.len() - pos, 2, MAX_ITEMS)?;
        let mut tags = BTreeMap::new();
        for _ in 0..count {
            let k = read_string(data, &mut pos)?;
            let v = read_string(data, &mut pos)?;
            tags.insert(k, v);
        }
        Ok(Self { tags })
    }
}

/// Interactive stem role classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StemRole {
    Bed = 0,
    Vocals = 1,
    Drums = 2,
    Bass = 3,
    Instruments = 4,
    Dialogue = 5,
    Sfx = 6,
    Ambience = 7,
    Custom = 255,
}

impl StemRole {
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Bed,
            1 => Self::Vocals,
            2 => Self::Drums,
            3 => Self::Bass,
            4 => Self::Instruments,
            5 => Self::Dialogue,
            6 => Self::Sfx,
            7 => Self::Ambience,
            _ => Self::Custom,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Bed => "Bed",
            Self::Vocals => "Vocals",
            Self::Drums => "Drums",
            Self::Bass => "Bass",
            Self::Instruments => "Instruments",
            Self::Dialogue => "Dialogue",
            Self::Sfx => "SFX",
            Self::Ambience => "Ambience",
            Self::Custom => "Custom",
        }
    }
}

/// Definition of a lossless audio stem linked to a discrete track ID.
#[derive(Debug, Clone)]
pub struct StemDef {
    pub id: u32,
    pub track_id: u32,
    pub name: String,
    pub role: StemRole,
    pub default_gain: f32,
    pub muted_by_default: bool,
}

/// Definition of a lossless 3D spatial audio object (Atmos-rivaling discrete audio + coordinates).
#[derive(Debug, Clone)]
pub struct SpatialObject {
    pub id: u32,
    pub track_id: u32,
    pub name: String,
    pub category: String,
    /// Default azimuth in degrees (0 = front, +90 = right, -90 = left, ±180 = rear).
    pub default_azimuth_deg: f32,
    /// Default elevation in degrees (0 = ear level, +90 = overhead, -90 = below).
    pub default_elevation_deg: f32,
    /// Default normalized distance in meters (0.5 .. 20.0).
    pub default_distance_m: f32,
    /// Spatial spread (0.0 = pinpoint point source, 1.0 = diffuse envelope).
    pub default_spread: f32,
    pub default_gain: f32,
    /// Early-reflection room send amount (0.0 .. 1.0).
    pub default_room_send: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum InterpMode {
    Step = 0,
    Linear = 1,
    Cubic = 2,
}

impl InterpMode {
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Step,
            1 => Self::Linear,
            _ => Self::Cubic,
        }
    }
}

/// Sample-accurate 3D object trajectory keyframe.
#[derive(Debug, Clone, Copy)]
pub struct ObjectKeyframe {
    pub object_id: u32,
    pub frame: u64,
    pub azimuth_deg: f32,
    pub elevation_deg: f32,
    pub distance_m: f32,
    pub spread: f32,
    pub gain: f32,
    pub room_send: f32,
    pub interp: InterpMode,
}

/// Non-destructive dynamic range / loudness listening profile.
/// Stored purely as metadata — NEVER alters the master lossless PCM!
#[derive(Debug, Clone)]
pub struct DrcProfile {
    pub name: String,
    pub description: String,
    pub threshold_db: f32,
    pub ratio: f32,
    pub knee_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
    pub target_lufs: f32,
}

impl DrcProfile {
    /// Built-in zero-processing audiophile master profile.
    pub fn reference() -> Self {
        Self {
            name: "reference".into(),
            description: "Bit-exact studio master — zero dynamic range processing".into(),
            threshold_db: 0.0,
            ratio: 1.0,
            knee_db: 0.0,
            attack_ms: 1.0,
            release_ms: 100.0,
            makeup_db: 0.0,
            target_lufs: -14.0,
        }
    }

    pub fn cinema() -> Self {
        Self {
            name: "cinema".into(),
            description: "Gentle theatrical glue & dialog punch with wide headroom".into(),
            threshold_db: -18.0,
            ratio: 2.0,
            knee_db: 6.0,
            attack_ms: 12.0,
            release_ms: 180.0,
            makeup_db: 2.0,
            target_lufs: -16.0,
        }
    }

    pub fn night() -> Self {
        Self {
            name: "night".into(),
            description: "Late-night whisper mode — lifts quiet detail, tames loud peaks".into(),
            threshold_db: -28.0,
            ratio: 4.5,
            knee_db: 8.0,
            attack_ms: 5.0,
            release_ms: 220.0,
            makeup_db: 8.5,
            target_lufs: -12.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Chapter {
    pub start_frame: u64,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct LyricLine {
    pub start_frame: u64,
    pub end_frame: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artwork {
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// Verbatim raw metadata container block preserved inside an `XMET` chunk
/// (e.g. `ID3v2`, `ID3v1`, `APEv2`, `FLAC:VORBIS_COMMENT`, `FLAC:PICTURE`, `FLAC:CUESHEET`,
/// `WAV:bext`, `WAV:iXML`, `WAV:LIST`, `AIFF:COMT`, `MP4:meta`, `OGG:OpusTags`, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawMetaBlock {
    pub kind: String,
    pub bytes: Vec<u8>,
}

pub const MAX_RAW_META_BLOCKS: usize = 1024;
pub const MAX_RAW_META_TOTAL_BYTES: usize = if cfg!(target_arch = "wasm32") {
    64 * 1024 * 1024
} else {
    128 * 1024 * 1024
};

pub(crate) fn encode_raw_metadata(blocks: &[RawMetaBlock]) -> Vec<u8> {
    let total: usize = blocks
        .iter()
        .map(|b| b.kind.len() + b.bytes.len() + 10)
        .sum();
    let mut out = Vec::with_capacity(6 + total);
    out.push(1); // XMET schema version 1
    write_varint(&mut out, blocks.len() as u64);
    for b in blocks {
        write_string(&mut out, &b.kind);
        write_varint(&mut out, b.bytes.len() as u64);
        out.extend_from_slice(&b.bytes);
    }
    out
}

pub(crate) fn decode_raw_metadata(data: &[u8]) -> Result<Vec<RawMetaBlock>, &'static str> {
    if data.is_empty() {
        return Err("empty XMET chunk");
    }
    let mut pos = 0usize;
    let ver = read_bytes(data, &mut pos, 1)?[0];
    if ver != 1 {
        return Err("unsupported XMET schema version");
    }
    let count = checked_count(
        read_varint(data, &mut pos)?,
        data.len() - pos,
        2,
        MAX_RAW_META_BLOCKS,
    )?;
    let mut out = Vec::with_capacity(count);
    let mut total_bytes = 0usize;
    for _ in 0..count {
        let kind = read_string(data, &mut pos)?;
        let len_u64 = read_varint(data, &mut pos)?;
        let len = usize::try_from(len_u64).map_err(|_| "XMET block length overflow")?;
        total_bytes = total_bytes
            .checked_add(len)
            .ok_or("XMET total byte length overflow")?;
        if total_bytes > MAX_RAW_META_TOTAL_BYTES {
            return Err("XMET total metadata exceeds resource limit");
        }
        let payload = read_bytes(data, &mut pos, len).map_err(|_| "XMET truncated block bytes")?;
        out.push(RawMetaBlock {
            kind,
            bytes: payload.to_vec(),
        });
    }
    if pos != data.len() {
        return Err("trailing bytes in XMET chunk");
    }
    Ok(out)
}

pub(crate) fn encode_artwork(art: &Artwork) -> Vec<u8> {
    let mut ap = Vec::with_capacity(art.mime.len() + art.bytes.len() + 8);
    write_string(&mut ap, &art.mime);
    write_varint(&mut ap, art.bytes.len() as u64);
    ap.extend_from_slice(&art.bytes);
    ap
}

pub(crate) fn decode_artwork(payload: &[u8]) -> Result<Artwork, &'static str> {
    let mut ap = 0usize;
    let mime = read_string(payload, &mut ap)?;
    let blen_u64 = read_varint(payload, &mut ap)?;
    let blen = usize::try_from(blen_u64).map_err(|_| "ARTW image length overflow")?;
    if blen > MAX_ARTWORK_BYTES {
        return Err("ARTW image exceeds resource limit");
    }
    let img = read_bytes(payload, &mut ap, blen).map_err(|_| "ARTW truncated image bytes")?;
    if ap != payload.len() {
        return Err("trailing bytes in ARTW payload");
    }
    Ok(Artwork {
        mime,
        bytes: img.to_vec(),
    })
}

/// Precomputed min/max waveform peaks (i16 normalized [-32767..32767]).
#[derive(Debug, Clone)]
pub struct WaveformPeaks {
    pub samples_per_bin: u32,
    pub bins: Vec<(i16, i16)>,
}

impl WaveformPeaks {
    pub fn compute(buf: &AudioBuffer, target_bins: usize) -> Self {
        let frames = buf.num_frames();
        if frames == 0 || target_bins == 0 {
            return Self {
                samples_per_bin: 1,
                bins: Vec::new(),
            };
        }
        let spb = frames.div_ceil(target_bins).max(1);
        let mut bins = Vec::with_capacity(frames.div_ceil(spb));
        let chs = buf.num_channels();
        let mut f = 0usize;
        while f < frames {
            let end = (f + spb).min(frames);
            let mut mn = 1.0f64;
            let mut mx = -1.0f64;
            for i in f..end {
                let mut sum = 0.0f64;
                for c in 0..chs {
                    let s = buf.sample_as_f64(c, i);
                    sum += if s.is_finite() { s } else { 0.0 };
                }
                let raw_avg = sum / chs as f64;
                let avg = if raw_avg.is_finite() {
                    raw_avg.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                if avg < mn {
                    mn = avg;
                }
                if avg > mx {
                    mx = avg;
                }
            }
            bins.push(((mn * 32767.0) as i16, (mx * 32767.0) as i16));
            f = end;
        }
        Self {
            samples_per_bin: spb as u32,
            bins,
        }
    }
}

/// Audio track descriptor inside the container (`track_id = 0` is primary bed).
#[derive(Debug, Clone)]
pub struct TrackDesc {
    pub track_id: u32,
    pub label: String,
    pub layout: ChannelLayout,
    pub channels: u16,
    pub format: SampleFormat,
    pub sample_rate: u32,
    pub total_frames: u64,
    pub master_blake3: [u8; 32],
}

/// Stream header (`AHDR`).
#[derive(Debug, Clone)]
pub struct StreamHeader {
    pub version_major: u16,
    pub version_minor: u16,
    pub flags: u32,
    pub sample_rate: u32,
    pub format: SampleFormat,
    pub total_frames: u64,
    pub block_size: u32,
    pub bed_layout: ChannelLayout,
    pub bed_channels: u16,
    pub track_count: u16,
    pub master_blake3: [u8; 32],
    pub tracks: Vec<TrackDesc>,
}

/// Random-access seek table entry (`SEEK`).
#[derive(Debug, Clone, Copy)]
pub struct SeekEntry {
    pub track_id: u32,
    pub sample_offset: u64,
    pub frame_count: u32,
    pub byte_offset: u64,
    pub chunk_total_len: u64,
}

/// Complete high-level `.aura` document for encoding rich single- or multi-track files.
#[derive(Debug, Clone)]
pub struct AuraDocument {
    pub header: StreamHeader,
    pub metadata: Metadata,
    pub stems: Vec<StemDef>,
    pub objects: Vec<SpatialObject>,
    pub keyframes: Vec<ObjectKeyframe>,
    pub drc_profiles: Vec<DrcProfile>,
    pub chapters: Vec<Chapter>,
    pub lyrics: Vec<LyricLine>,
    pub peaks: Option<WaveformPeaks>,
    pub artwork: Option<Artwork>,
    /// Verbatim raw metadata container blocks (`XMET` chunk) for zero-loss preservation.
    pub raw_metadata: Vec<RawMetaBlock>,
    /// Encoder / conversion provenance (`PROV` chunk), kept strictly separate from `metadata` (`META`).
    pub provenance: Metadata,
    /// All audio tracks keyed by `track_id` (`0` = primary bed/master).
    pub tracks_audio: BTreeMap<u32, AudioBuffer>,
}

impl AuraDocument {
    /// Wrap a single stereo/mono/surround `AudioBuffer` as a minimal zero-compromise `.aura` document.
    pub fn from_single_buffer(buf: AudioBuffer, block_size: usize) -> Self {
        let canonical = buf.to_canonical_le_bytes();
        let master_hash = blake3::hash(&canonical);
        let peaks = WaveformPeaks::compute(&buf, 256);
        let track0 = TrackDesc {
            track_id: 0,
            label: "Master Bed".into(),
            layout: buf.layout,
            channels: buf.num_channels() as u16,
            format: buf.format,
            sample_rate: buf.sample_rate,
            total_frames: buf.num_frames() as u64,
            master_blake3: master_hash,
        };
        let header = StreamHeader {
            version_major: VERSION_MAJOR,
            version_minor: VERSION_MINOR,
            flags: 0,
            sample_rate: buf.sample_rate,
            format: buf.format,
            total_frames: buf.num_frames() as u64,
            block_size: block_size as u32,
            bed_layout: buf.layout,
            bed_channels: buf.num_channels() as u16,
            track_count: 1,
            master_blake3: master_hash,
            tracks: vec![track0],
        };
        let mut tracks_audio = BTreeMap::new();
        tracks_audio.insert(0, buf);
        Self {
            header,
            metadata: Metadata::default(),
            stems: Vec::new(),
            objects: Vec::new(),
            keyframes: Vec::new(),
            drc_profiles: vec![
                DrcProfile::reference(),
                DrcProfile::cinema(),
                DrcProfile::night(),
            ],
            chapters: Vec::new(),
            lyrics: Vec::new(),
            peaks: Some(peaks),
            artwork: None,
            raw_metadata: Vec::new(),
            provenance: Metadata::default(),
            tracks_audio,
        }
    }

    /// Recompute track hashes and header totals before encoding.
    pub fn refresh_integrity_hashes(&mut self) {
        let mut tracks = Vec::with_capacity(self.tracks_audio.len());
        let mut master_hasher = blake3::Hasher::new();
        for (&tid, buf) in &self.tracks_audio {
            let raw = buf.to_canonical_le_bytes();
            let thash = blake3::hash(&raw);
            master_hasher.update(&tid.to_le_bytes());
            master_hasher.update(&thash);
            let label = self
                .stems
                .iter()
                .find(|s| s.track_id == tid)
                .map(|s| s.name.clone())
                .or_else(|| {
                    self.objects
                        .iter()
                        .find(|o| o.track_id == tid)
                        .map(|o| o.name.clone())
                })
                .unwrap_or_else(|| {
                    if tid == 0 {
                        "Master Bed".into()
                    } else {
                        format!("Track {tid}")
                    }
                });
            tracks.push(TrackDesc {
                track_id: tid,
                label,
                layout: buf.layout,
                channels: buf.num_channels() as u16,
                format: buf.format,
                sample_rate: buf.sample_rate,
                total_frames: buf.num_frames() as u64,
                master_blake3: thash,
            });
        }
        // Single-track files hash canonical PCM directly for simple external verification.
        self.header.master_blake3 = if tracks.len() == 1 {
            tracks[0].master_blake3
        } else {
            master_hasher.finalize()
        };
        self.header.track_count = tracks.len() as u16;
        self.header.tracks = tracks;
    }
}

/// Decoded container metadata & seek table (without loading full audio yet).
#[derive(Debug, Clone)]
pub struct AuraIndex {
    pub header: StreamHeader,
    pub metadata: Metadata,
    pub stems: Vec<StemDef>,
    pub objects: Vec<SpatialObject>,
    pub keyframes: Vec<ObjectKeyframe>,
    pub drc_profiles: Vec<DrcProfile>,
    pub chapters: Vec<Chapter>,
    pub lyrics: Vec<LyricLine>,
    pub peaks: Option<WaveformPeaks>,
    pub artwork: Option<Artwork>,
    pub raw_metadata: Vec<RawMetaBlock>,
    /// Encoder / conversion provenance (`PROV` chunk), kept strictly separate from `metadata` (`META`).
    pub provenance: Metadata,
    pub seek_table: Vec<SeekEntry>,
    pub file_size: u64,
    pub chunk_count: u64,
    pub fec_stripes: usize,
    pub file_digest_valid: bool,
}

fn write_chunk(out: &mut Vec<u8>, fourcc: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(fourcc);
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(payload);
}

fn encode_header(h: &StreamHeader) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&h.version_major.to_le_bytes());
    out.extend_from_slice(&h.version_minor.to_le_bytes());
    out.extend_from_slice(&h.flags.to_le_bytes());
    out.extend_from_slice(&h.sample_rate.to_le_bytes());
    out.push(h.format as u8);
    out.extend_from_slice(&h.total_frames.to_le_bytes());
    out.extend_from_slice(&h.block_size.to_le_bytes());
    out.push(h.bed_layout as u8);
    out.extend_from_slice(&h.bed_channels.to_le_bytes());
    out.extend_from_slice(&h.track_count.to_le_bytes());
    out.extend_from_slice(&h.master_blake3);
    for t in &h.tracks {
        out.extend_from_slice(&t.track_id.to_le_bytes());
        write_string(&mut out, &t.label);
        out.push(t.layout as u8);
        out.extend_from_slice(&t.channels.to_le_bytes());
        out.push(t.format as u8);
        out.extend_from_slice(&t.sample_rate.to_le_bytes());
        out.extend_from_slice(&t.total_frames.to_le_bytes());
        out.extend_from_slice(&t.master_blake3);
    }
    out
}

fn decode_header(data: &[u8]) -> Result<StreamHeader, &'static str> {
    decode_header_inner(data, true)
}

fn decode_header_inner(data: &[u8], check_pcm_cap: bool) -> Result<StreamHeader, &'static str> {
    let mut pos = 0;
    let version_major = read_u16_le(data, &mut pos)?;
    let version_minor = read_u16_le(data, &mut pos)?;
    let flags = read_u32_le(data, &mut pos)?;
    let sample_rate = read_u32_le(data, &mut pos)?;
    if sample_rate == 0 {
        return Err("header sample rate must be non-zero");
    }
    let format = SampleFormat::from_u8(read_bytes(data, &mut pos, 1)?[0])?;
    let total_frames = read_u64_le(data, &mut pos)?;
    let block_size = read_u32_le(data, &mut pos)?;
    let block_usize = usize::try_from(block_size).map_err(|_| "block_size overflow")?;
    if !(MIN_BLOCK_SIZE..=MAX_BLOCK_SIZE).contains(&block_usize) {
        return Err("header block_size out of allowed range");
    }
    let bed_layout = ChannelLayout::from_u8(read_bytes(data, &mut pos, 1)?[0]);
    let bed_channels = read_u16_le(data, &mut pos)?;
    if (bed_channels as usize) > MAX_CHANNELS {
        return Err("header bed_channels exceeds resource limit");
    }
    let track_count = read_u16_le(data, &mut pos)?;
    let mut master_blake3 = [0u8; 32];
    master_blake3.copy_from_slice(read_bytes(data, &mut pos, 32)?);

    // Minimum TrackDesc with empty label: 4 + 1 + 1 + 2 + 1 + 4 + 8 + 32 = 53 bytes.
    let tc = checked_count(track_count as u64, data.len() - pos, 53, MAX_TRACKS)?;
    let mut tracks = Vec::with_capacity(tc);
    let mut agg_pcm_bytes = 0u64;
    for _ in 0..tc {
        let track_id = read_u32_le(data, &mut pos)?;
        if tracks.iter().any(|t: &TrackDesc| t.track_id == track_id) {
            return Err("duplicate track_id in AHDR");
        }
        let label = read_string(data, &mut pos)?;
        let layout = ChannelLayout::from_u8(read_bytes(data, &mut pos, 1)?[0]);
        let channels = read_u16_le(data, &mut pos)?;
        if channels == 0 || (channels as usize) > MAX_CHANNELS {
            return Err("track channel count out of allowed range");
        }
        let t_fmt = SampleFormat::from_u8(read_bytes(data, &mut pos, 1)?[0])?;
        let t_sr = read_u32_le(data, &mut pos)?;
        if t_sr == 0 {
            return Err("track sample rate must be non-zero");
        }
        let t_frames = read_u64_le(data, &mut pos)?;
        let track_mem = t_frames
            .checked_mul(channels as u64)
            .and_then(|s| s.checked_mul(8))
            .ok_or("track PCM allocation size overflow")?;
        agg_pcm_bytes = agg_pcm_bytes
            .checked_add(track_mem)
            .ok_or("aggregate PCM size overflow")?;
        if check_pcm_cap && agg_pcm_bytes > MAX_DECODE_PCM_BYTES {
            return Err("declared aggregate PCM size exceeds resource limit");
        }
        let mut t_hash = [0u8; 32];
        t_hash.copy_from_slice(read_bytes(data, &mut pos, 32)?);
        tracks.push(TrackDesc {
            track_id,
            label,
            layout,
            channels,
            format: t_fmt,
            sample_rate: t_sr,
            total_frames: t_frames,
            master_blake3: t_hash,
        });
    }

    Ok(StreamHeader {
        version_major,
        version_minor,
        flags,
        sample_rate,
        format,
        total_frames,
        block_size,
        bed_layout,
        bed_channels,
        track_count,
        master_blake3,
        tracks,
    })
}

fn encode_stems(stems: &[StemDef]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, stems.len() as u64);
    for s in stems {
        out.extend_from_slice(&s.id.to_le_bytes());
        out.extend_from_slice(&s.track_id.to_le_bytes());
        write_string(&mut out, &s.name);
        out.push(s.role as u8);
        out.extend_from_slice(&s.default_gain.to_le_bytes());
        out.push(u8::from(s.muted_by_default));
    }
    out
}

fn decode_stems(data: &[u8]) -> Result<Vec<StemDef>, &'static str> {
    let mut pos = 0;
    let count = checked_count(
        read_varint(data, &mut pos)?,
        data.len() - pos,
        15,
        MAX_ITEMS,
    )?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let id = read_u32_le(data, &mut pos)?;
        let track_id = read_u32_le(data, &mut pos)?;
        let name = read_string(data, &mut pos)?;
        let role = StemRole::from_u8(read_bytes(data, &mut pos, 1)?[0]);
        let default_gain = read_f32_le(data, &mut pos)?;
        let muted_by_default = read_bytes(data, &mut pos, 1)?[0] != 0;
        let s = StemDef {
            id,
            track_id,
            name,
            role,
            default_gain,
            muted_by_default,
        };
        validate_stem_def(&s)?;
        out.push(s);
    }
    Ok(out)
}

fn encode_objects(objects: &[SpatialObject]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, objects.len() as u64);
    for o in objects {
        out.extend_from_slice(&o.id.to_le_bytes());
        out.extend_from_slice(&o.track_id.to_le_bytes());
        write_string(&mut out, &o.name);
        write_string(&mut out, &o.category);
        out.extend_from_slice(&o.default_azimuth_deg.to_le_bytes());
        out.extend_from_slice(&o.default_elevation_deg.to_le_bytes());
        out.extend_from_slice(&o.default_distance_m.to_le_bytes());
        out.extend_from_slice(&o.default_spread.to_le_bytes());
        out.extend_from_slice(&o.default_gain.to_le_bytes());
        out.extend_from_slice(&o.default_room_send.to_le_bytes());
    }
    out
}

fn decode_objects(data: &[u8]) -> Result<Vec<SpatialObject>, &'static str> {
    let mut pos = 0;
    let count = checked_count(
        read_varint(data, &mut pos)?,
        data.len() - pos,
        34,
        MAX_ITEMS,
    )?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let id = read_u32_le(data, &mut pos)?;
        let track_id = read_u32_le(data, &mut pos)?;
        let name = read_string(data, &mut pos)?;
        let category = read_string(data, &mut pos)?;
        let default_azimuth_deg = read_f32_le(data, &mut pos)?;
        let default_elevation_deg = read_f32_le(data, &mut pos)?;
        let default_distance_m = read_f32_le(data, &mut pos)?;
        let default_spread = read_f32_le(data, &mut pos)?;
        let default_gain = read_f32_le(data, &mut pos)?;
        let default_room_send = read_f32_le(data, &mut pos)?;
        let o = SpatialObject {
            id,
            track_id,
            name,
            category,
            default_azimuth_deg,
            default_elevation_deg,
            default_distance_m,
            default_spread,
            default_gain,
            default_room_send,
        };
        validate_spatial_object(&o)?;
        out.push(o);
    }
    Ok(out)
}

fn encode_keyframes(kfs: &[ObjectKeyframe]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, kfs.len() as u64);
    for k in kfs {
        out.extend_from_slice(&k.object_id.to_le_bytes());
        out.extend_from_slice(&k.frame.to_le_bytes());
        out.extend_from_slice(&k.azimuth_deg.to_le_bytes());
        out.extend_from_slice(&k.elevation_deg.to_le_bytes());
        out.extend_from_slice(&k.distance_m.to_le_bytes());
        out.extend_from_slice(&k.spread.to_le_bytes());
        out.extend_from_slice(&k.gain.to_le_bytes());
        out.extend_from_slice(&k.room_send.to_le_bytes());
        out.push(k.interp as u8);
    }
    out
}

fn decode_keyframes(data: &[u8]) -> Result<Vec<ObjectKeyframe>, &'static str> {
    let mut pos = 0;
    let count = checked_count(
        read_varint(data, &mut pos)?,
        data.len() - pos,
        37,
        MAX_ITEMS,
    )?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let object_id = read_u32_le(data, &mut pos)?;
        let frame = read_u64_le(data, &mut pos)?;
        let azimuth_deg = read_f32_le(data, &mut pos)?;
        let elevation_deg = read_f32_le(data, &mut pos)?;
        let distance_m = read_f32_le(data, &mut pos)?;
        let spread = read_f32_le(data, &mut pos)?;
        let gain = read_f32_le(data, &mut pos)?;
        let room_send = read_f32_le(data, &mut pos)?;
        let interp = InterpMode::from_u8(read_bytes(data, &mut pos, 1)?[0]);
        let k = ObjectKeyframe {
            object_id,
            frame,
            azimuth_deg,
            elevation_deg,
            distance_m,
            spread,
            gain,
            room_send,
            interp,
        };
        validate_keyframe(&k)?;
        out.push(k);
    }
    Ok(out)
}

fn encode_drc(profiles: &[DrcProfile]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, profiles.len() as u64);
    for p in profiles {
        write_string(&mut out, &p.name);
        write_string(&mut out, &p.description);
        out.extend_from_slice(&p.threshold_db.to_le_bytes());
        out.extend_from_slice(&p.ratio.to_le_bytes());
        out.extend_from_slice(&p.knee_db.to_le_bytes());
        out.extend_from_slice(&p.attack_ms.to_le_bytes());
        out.extend_from_slice(&p.release_ms.to_le_bytes());
        out.extend_from_slice(&p.makeup_db.to_le_bytes());
        out.extend_from_slice(&p.target_lufs.to_le_bytes());
    }
    out
}

fn decode_drc(data: &[u8]) -> Result<Vec<DrcProfile>, &'static str> {
    let mut pos = 0;
    let count = checked_count(
        read_varint(data, &mut pos)?,
        data.len() - pos,
        30,
        MAX_ITEMS,
    )?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let p = DrcProfile {
            name: read_string(data, &mut pos)?,
            description: read_string(data, &mut pos)?,
            threshold_db: read_f32_le(data, &mut pos)?,
            ratio: read_f32_le(data, &mut pos)?,
            knee_db: read_f32_le(data, &mut pos)?,
            attack_ms: read_f32_le(data, &mut pos)?,
            release_ms: read_f32_le(data, &mut pos)?,
            makeup_db: read_f32_le(data, &mut pos)?,
            target_lufs: read_f32_le(data, &mut pos)?,
        };
        validate_drc_profile(&p)?;
        out.push(p);
    }
    Ok(out)
}

pub(crate) fn encode_chapters(ch: &[Chapter]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, ch.len() as u64);
    for c in ch {
        out.extend_from_slice(&c.start_frame.to_le_bytes());
        write_string(&mut out, &c.title);
    }
    out
}

pub(crate) fn decode_chapters(data: &[u8]) -> Result<Vec<Chapter>, &'static str> {
    let mut pos = 0;
    let count = checked_count(read_varint(data, &mut pos)?, data.len() - pos, 9, MAX_ITEMS)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(Chapter {
            start_frame: read_u64_le(data, &mut pos)?,
            title: read_string(data, &mut pos)?,
        });
    }
    Ok(out)
}

pub(crate) fn encode_lyrics(ly: &[LyricLine]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, ly.len() as u64);
    for l in ly {
        out.extend_from_slice(&l.start_frame.to_le_bytes());
        out.extend_from_slice(&l.end_frame.to_le_bytes());
        write_string(&mut out, &l.text);
    }
    out
}

pub(crate) fn decode_lyrics(data: &[u8]) -> Result<Vec<LyricLine>, &'static str> {
    let mut pos = 0;
    let count = checked_count(
        read_varint(data, &mut pos)?,
        data.len() - pos,
        17,
        MAX_ITEMS,
    )?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(LyricLine {
            start_frame: read_u64_le(data, &mut pos)?,
            end_frame: read_u64_le(data, &mut pos)?,
            text: read_string(data, &mut pos)?,
        });
    }
    Ok(out)
}

fn encode_peaks(p: &WaveformPeaks) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&p.samples_per_bin.to_le_bytes());
    write_varint(&mut out, p.bins.len() as u64);
    for &(mn, mx) in &p.bins {
        out.extend_from_slice(&mn.to_le_bytes());
        out.extend_from_slice(&mx.to_le_bytes());
    }
    out
}

fn decode_peaks(data: &[u8]) -> Result<WaveformPeaks, &'static str> {
    let mut pos = 0;
    let samples_per_bin = read_u32_le(data, &mut pos)?;
    let count = checked_count(read_varint(data, &mut pos)?, data.len() - pos, 4, MAX_PEAKS)?;
    let mut bins = Vec::with_capacity(count);
    for _ in 0..count {
        let mn = read_i16_le(data, &mut pos)?;
        let mx = read_i16_le(data, &mut pos)?;
        bins.push((mn, mx));
    }
    Ok(WaveformPeaks {
        samples_per_bin,
        bins,
    })
}

fn encode_seek(entries: &[SeekEntry]) -> Vec<u8> {
    let mut out = Vec::with_capacity(entries.len() * 32);
    write_varint(&mut out, entries.len() as u64);
    for e in entries {
        out.extend_from_slice(&e.track_id.to_le_bytes());
        out.extend_from_slice(&e.sample_offset.to_le_bytes());
        out.extend_from_slice(&e.frame_count.to_le_bytes());
        out.extend_from_slice(&e.byte_offset.to_le_bytes());
        out.extend_from_slice(&e.chunk_total_len.to_le_bytes());
    }
    out
}

fn decode_seek(data: &[u8]) -> Result<Vec<SeekEntry>, &'static str> {
    let mut pos = 0;
    let count = checked_count(
        read_varint(data, &mut pos)?,
        data.len() - pos,
        32,
        MAX_ITEMS,
    )?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(SeekEntry {
            track_id: read_u32_le(data, &mut pos)?,
            sample_offset: read_u64_le(data, &mut pos)?,
            frame_count: read_u32_le(data, &mut pos)?,
            byte_offset: read_u64_le(data, &mut pos)?,
            chunk_total_len: read_u64_le(data, &mut pos)?,
        });
    }
    if pos != data.len() {
        return Err("trailing bytes in SEEK payload");
    }
    Ok(out)
}

/// Encode an `AuraDocument` into `.aura` bytes with multi-threading and optional `FPAR` FEC parity.
pub fn encode_aura_with_options(
    doc: &mut AuraDocument,
    opts: &EncodeOptions,
) -> Result<Vec<u8>, String> {
    let block_size = doc.header.block_size as usize;
    validate_block_size(block_size)?;
    if let Some((k, p)) = opts.parity {
        validate_parity_params(k, p)?;
    }
    doc.refresh_integrity_hashes();
    let mut out = Vec::new();
    let mut chunk_count = 0u64;

    out.extend_from_slice(MAGIC);

    // AHDR
    write_chunk(&mut out, b"AHDR", &encode_header(&doc.header));
    chunk_count += 1;

    if !doc.metadata.tags.is_empty() {
        write_chunk(&mut out, b"META", &doc.metadata.encode());
        chunk_count += 1;
    }
    if !doc.stems.is_empty() {
        write_chunk(&mut out, b"STEM", &encode_stems(&doc.stems));
        chunk_count += 1;
    }
    if !doc.objects.is_empty() {
        write_chunk(&mut out, b"OBJD", &encode_objects(&doc.objects));
        chunk_count += 1;
    }
    if !doc.keyframes.is_empty() {
        write_chunk(&mut out, b"OBJM", &encode_keyframes(&doc.keyframes));
        chunk_count += 1;
    }
    if !doc.drc_profiles.is_empty() {
        write_chunk(&mut out, b"DRCP", &encode_drc(&doc.drc_profiles));
        chunk_count += 1;
    }
    if !doc.chapters.is_empty() {
        write_chunk(&mut out, b"CHAP", &encode_chapters(&doc.chapters));
        chunk_count += 1;
    }
    if !doc.lyrics.is_empty() {
        write_chunk(&mut out, b"LYRC", &encode_lyrics(&doc.lyrics));
        chunk_count += 1;
    }
    if let Some(ref peaks) = doc.peaks {
        write_chunk(&mut out, b"PEAK", &encode_peaks(peaks));
        chunk_count += 1;
    }
    if let Some(ref art) = doc.artwork {
        write_chunk(&mut out, b"ARTW", &encode_artwork(art));
        chunk_count += 1;
    }
    if !doc.raw_metadata.is_empty() {
        write_chunk(&mut out, b"XMET", &encode_raw_metadata(&doc.raw_metadata));
        chunk_count += 1;
    }
    if !doc.provenance.tags.is_empty() {
        write_chunk(&mut out, b"PROV", &doc.provenance.encode());
        chunk_count += 1;
    }

    // Build flat frame job list so std::thread::scope encodes frames in parallel across cores!
    struct FrameJob<'a> {
        tid: u32,
        offset: usize,
        end: usize,
        buf: &'a AudioBuffer,
        pairs: Vec<(usize, usize)>,
    }
    let mut jobs = Vec::new();
    for (&tid, buf) in &doc.tracks_audio {
        let frames = buf.num_frames();
        let chs = buf.num_channels();
        let pairs = buf.layout.stereo_pairs(chs);
        let mut offset = 0usize;
        while offset < frames {
            let end = (offset + block_size).min(frames);
            jobs.push(FrameJob {
                tid,
                offset,
                end,
                buf,
                pairs: pairs.clone(),
            });
            offset = end;
        }
    }

    let encode_job = |job: &FrameJob<'_>| -> Vec<u8> {
        let fcount = job.end - job.offset;
        let slices: Vec<&[i64]> = job
            .buf
            .channels
            .iter()
            .map(|c| &c[job.offset..job.end])
            .collect();
        let codec_payload = encode_block(job.buf.format, &slices, &job.pairs, opts.level);
        let canonical = job.buf.canonical_slice_bytes(job.offset, job.end);
        let frame_hash = blake3::hash_128(&canonical);
        let mut fpayload = Vec::with_capacity(32 + codec_payload.len());
        fpayload.extend_from_slice(&job.tid.to_le_bytes());
        fpayload.extend_from_slice(&(job.offset as u64).to_le_bytes());
        fpayload.extend_from_slice(&(fcount as u32).to_le_bytes());
        fpayload.extend_from_slice(&frame_hash);
        fpayload.extend_from_slice(&codec_payload);
        fpayload
    };

    #[cfg(not(target_arch = "wasm32"))]
    let encoded_payloads: Vec<Vec<u8>> = {
        let n_threads = if opts.threads == 0 {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
        } else {
            opts.threads
        }
        .clamp(1, jobs.len().max(1));

        if n_threads <= 1 || jobs.len() <= 2 {
            jobs.iter().map(encode_job).collect()
        } else {
            let chunk_len = jobs.len().div_ceil(n_threads);
            let mut results: Vec<Vec<Vec<u8>>> = Vec::with_capacity(n_threads);
            std::thread::scope(|scope| {
                let mut handles = Vec::new();
                for slice in jobs.chunks(chunk_len) {
                    handles.push(scope.spawn(move || slice.iter().map(encode_job).collect()));
                }
                for h in handles {
                    results.push(h.join().expect("AURA worker thread panicked"));
                }
            });
            results.into_iter().flatten().collect()
        }
    };

    #[cfg(target_arch = "wasm32")]
    let encoded_payloads: Vec<Vec<u8>> = jobs.iter().map(encode_job).collect();

    // Emit AFRM chunks + optional systematic Cauchy Reed-Solomon FPAR parity stripes!
    let mut seek_table = Vec::with_capacity(jobs.len());
    let mut stripe_buf: Vec<Vec<u8>> = Vec::new();
    let mut stripe_first_idx = 0u64;
    let mut stripe_id = 0u32;

    for (idx, (job, fpayload)) in jobs.iter().zip(encoded_payloads).enumerate() {
        let fcount = job.end - job.offset;
        let byte_offset = out.len() as u64;
        write_chunk(&mut out, b"AFRM", &fpayload);
        let chunk_total_len = out.len() as u64 - byte_offset;
        seek_table.push(SeekEntry {
            track_id: job.tid,
            sample_offset: job.offset as u64,
            frame_count: fcount as u32,
            byte_offset,
            chunk_total_len,
        });
        chunk_count += 1;

        if let Some((k, p)) = opts.parity {
            if stripe_buf.is_empty() {
                stripe_first_idx = idx as u64;
            }
            stripe_buf.push(fpayload);
            if stripe_buf.len() == k {
                let stripe = FecStripe::build(stripe_id, stripe_first_idx, &stripe_buf, p)?;
                write_chunk(&mut out, b"FPAR", &stripe.encode());
                chunk_count += 1;
                stripe_id += 1;
                stripe_buf.clear();
            }
        }
    }

    if let Some((_, p)) = opts.parity {
        if !stripe_buf.is_empty() {
            let stripe = FecStripe::build(stripe_id, stripe_first_idx, &stripe_buf, p)?;
            write_chunk(&mut out, b"FPAR", &stripe.encode());
            chunk_count += 1;
        }
    }

    // SEEK
    let seek_offset = out.len() as u64;
    write_chunk(&mut out, b"SEEK", &encode_seek(&seek_table));
    chunk_count += 1;

    // END! (digest hashes everything prior to the END! chunk)
    let file_digest = blake3::hash(&out);
    let mut end_payload = Vec::with_capacity(48);
    end_payload.extend_from_slice(&chunk_count.to_le_bytes());
    end_payload.extend_from_slice(&seek_offset.to_le_bytes());
    end_payload.extend_from_slice(&file_digest);
    write_chunk(&mut out, b"END!", &end_payload);

    Ok(out)
}

/// Encode an `AuraDocument` using default multi-threading and no parity overhead.
pub fn encode_aura(doc: &mut AuraDocument, level: CompressionLevel) -> Result<Vec<u8>, String> {
    encode_aura_with_options(
        doc,
        &EncodeOptions {
            level,
            parity: None,
            threads: 0,
        },
    )
}

pub fn write_aura_file_opts(
    path: &Path,
    doc: &mut AuraDocument,
    opts: &EncodeOptions,
) -> Result<usize, String> {
    let bytes = encode_aura_with_options(doc, opts)?;
    let mut f =
        File::create(path).map_err(|e| format!("failed to create {}: {e}", path.display()))?;
    f.write_all(&bytes)
        .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    Ok(bytes.len())
}

pub fn write_aura_file(
    path: &Path,
    doc: &mut AuraDocument,
    level: CompressionLevel,
) -> Result<usize, String> {
    write_aura_file_opts(
        path,
        doc,
        &EncodeOptions {
            level,
            parity: None,
            threads: 0,
        },
    )
}

/// Read and decode an entire `.aura` file, verifying EVERY frame BLAKE3-128,
/// every track BLAKE3-256, master BLAKE3-256, and container END! BLAKE3-256 digest!
pub fn decode_aura(bytes: &[u8]) -> Result<(AuraDocument, AuraIndex), String> {
    if bytes.len() < 8 || &bytes[0..8] != MAGIC {
        return Err("not a valid AURA v1.0 file (bad magic signature)".into());
    }

    let mut pos = 8usize;
    let mut header: Option<StreamHeader> = None;
    let mut metadata = Metadata::default();
    let mut stems = Vec::new();
    let mut objects = Vec::new();
    let mut keyframes = Vec::new();
    let mut drc_profiles = Vec::new();
    let mut chapters = Vec::new();
    let mut lyrics = Vec::new();
    let mut peaks = None;
    let mut artwork = None;
    let mut raw_metadata = Vec::new();
    let mut provenance = Metadata::default();
    let mut seek_table = Vec::new();
    let mut tracks_audio: BTreeMap<u32, Vec<Vec<i64>>> = BTreeMap::new();
    let mut chunk_count = 0u64;
    let mut fec_stripes = 0usize;
    let mut file_digest_valid = false;
    let mut end_seen = false;
    let mut asig_seen = false;
    let mut meta_seen = false;
    let mut stem_seen = false;
    let mut objd_seen = false;
    let mut objm_seen = false;
    let mut drcp_seen = false;
    let mut chap_seen = false;
    let mut lyrc_seen = false;
    let mut peak_seen = false;
    let mut artw_seen = false;
    let mut prov_seen = false;
    let mut seek_offset_seen: Option<u64> = None;

    while pos + 12 <= bytes.len() {
        let chunk_start = pos;
        let fourcc = &bytes[pos..pos + 4];
        let mut len_b = [0u8; 8];
        len_b.copy_from_slice(&bytes[pos + 4..pos + 12]);
        let payload_len =
            checked_chunk_len(u64::from_le_bytes(len_b)).map_err(|e| format!("chunk: {e}"))?;
        pos = pos.checked_add(12).ok_or("chunk header offset overflow")?;
        let end = pos
            .checked_add(payload_len)
            .ok_or("chunk payload offset overflow")?;
        if end > bytes.len() {
            return Err(format!("truncated chunk {:?}", std::str::from_utf8(fourcc)));
        }
        let payload = &bytes[pos..end];
        pos = end;

        if asig_seen && fourcc != b"END!" {
            return Err("unexpected chunk after ASIG signature chunk".into());
        }
        if fourcc != b"AHDR" && header.is_none() {
            return Err("chunk encountered before AHDR header".into());
        }

        match fourcc {
            b"AHDR" => {
                if header.is_some() {
                    return Err("duplicate AHDR chunk".into());
                }
                let h = decode_header(payload).map_err(|e| format!("AHDR: {e}"))?;
                for t in &h.tracks {
                    let pre = usize::try_from(t.total_frames).unwrap_or(0).min(65_536);
                    tracks_audio.insert(
                        t.track_id,
                        vec![Vec::with_capacity(pre); t.channels as usize],
                    );
                }
                header = Some(h);
                chunk_count += 1;
            }
            b"META" => {
                if meta_seen {
                    return Err("duplicate META chunk".into());
                }
                meta_seen = true;
                metadata = Metadata::decode(payload).map_err(|e| format!("META: {e}"))?;
                chunk_count += 1;
            }
            b"STEM" => {
                if stem_seen {
                    return Err("duplicate STEM chunk".into());
                }
                stem_seen = true;
                stems = decode_stems(payload).map_err(|e| format!("STEM: {e}"))?;
                chunk_count += 1;
            }
            b"OBJD" => {
                if objd_seen {
                    return Err("duplicate OBJD chunk".into());
                }
                objd_seen = true;
                objects = decode_objects(payload).map_err(|e| format!("OBJD: {e}"))?;
                chunk_count += 1;
            }
            b"OBJM" => {
                if objm_seen {
                    return Err("duplicate OBJM chunk".into());
                }
                objm_seen = true;
                keyframes = decode_keyframes(payload).map_err(|e| format!("OBJM: {e}"))?;
                chunk_count += 1;
            }
            b"DRCP" => {
                if drcp_seen {
                    return Err("duplicate DRCP chunk".into());
                }
                drcp_seen = true;
                drc_profiles = decode_drc(payload).map_err(|e| format!("DRCP: {e}"))?;
                chunk_count += 1;
            }
            b"CHAP" => {
                if chap_seen {
                    return Err("duplicate CHAP chunk".into());
                }
                chap_seen = true;
                chapters = decode_chapters(payload).map_err(|e| format!("CHAP: {e}"))?;
                chunk_count += 1;
            }
            b"LYRC" => {
                if lyrc_seen {
                    return Err("duplicate LYRC chunk".into());
                }
                lyrc_seen = true;
                lyrics = decode_lyrics(payload).map_err(|e| format!("LYRC: {e}"))?;
                chunk_count += 1;
            }
            b"PEAK" => {
                if peak_seen {
                    return Err("duplicate PEAK chunk".into());
                }
                peak_seen = true;
                peaks = Some(decode_peaks(payload).map_err(|e| format!("PEAK: {e}"))?);
                chunk_count += 1;
            }
            b"ARTW" => {
                if artw_seen {
                    return Err("duplicate ARTW chunk".into());
                }
                artw_seen = true;
                artwork = Some(decode_artwork(payload).map_err(|e| format!("ARTW: {e}"))?);
                chunk_count += 1;
            }
            b"XMET" => {
                let mut blocks = decode_raw_metadata(payload).map_err(|e| format!("XMET: {e}"))?;
                if raw_metadata.len().saturating_add(blocks.len()) > MAX_RAW_META_BLOCKS {
                    return Err("XMET: too many raw metadata blocks".into());
                }
                let cur_bytes: usize = raw_metadata
                    .iter()
                    .map(|b: &RawMetaBlock| b.bytes.len())
                    .sum();
                let new_bytes: usize = blocks.iter().map(|b: &RawMetaBlock| b.bytes.len()).sum();
                if cur_bytes
                    .checked_add(new_bytes)
                    .map_or(true, |t| t > MAX_RAW_META_TOTAL_BYTES)
                {
                    return Err("XMET: total raw metadata exceeds resource limit".into());
                }
                raw_metadata.append(&mut blocks);
                chunk_count += 1;
            }
            b"PROV" => {
                if prov_seen {
                    return Err("duplicate PROV chunk".into());
                }
                prov_seen = true;
                provenance = Metadata::decode(payload).map_err(|e| format!("PROV: {e}"))?;
                chunk_count += 1;
            }
            b"AFRM" => {
                let hdr = header.as_ref().ok_or("AFRM encountered before AHDR")?;
                let mut fp = 0;
                let tid = read_u32_le(payload, &mut fp).map_err(|e| format!("AFRM: {e}"))?;
                let sample_offset =
                    read_u64_le(payload, &mut fp).map_err(|e| format!("AFRM: {e}"))?;
                let fcount_u32 = read_u32_le(payload, &mut fp).map_err(|e| format!("AFRM: {e}"))?;
                let fcount =
                    usize::try_from(fcount_u32).map_err(|_| "AFRM frame_count overflow")?;
                if fcount == 0 || fcount > MAX_BLOCK_SIZE {
                    return Err("AFRM frame_count out of allowed range".into());
                }
                let hash_slice =
                    read_bytes(payload, &mut fp, 16).map_err(|_| "AFRM truncated frame hash")?;
                let mut expected_hash = [0u8; 16];
                expected_hash.copy_from_slice(hash_slice);

                let tdesc = hdr
                    .tracks
                    .iter()
                    .find(|t| t.track_id == tid)
                    .ok_or("AFRM references unknown track ID")?;

                let dst = tracks_audio.get_mut(&tid).ok_or("missing track buffer")?;
                let cur_off = dst.first().map_or(0, Vec::len) as u64;
                if sample_offset != cur_off {
                    return Err(format!(
                        "AFRM out-of-order frame in track {tid}: expected offset {cur_off}, got {sample_offset}"
                    ));
                }
                let next_off = cur_off
                    .checked_add(fcount as u64)
                    .ok_or("AFRM sample offset overflow")?;
                if next_off > tdesc.total_frames {
                    return Err(format!(
                        "AFRM exceeds declared track {tid} total_frames ({next_off} > {})",
                        tdesc.total_frames
                    ));
                }

                let decoded = decode_block(
                    tdesc.format,
                    tdesc.channels as usize,
                    fcount,
                    &payload[fp..],
                )
                .map_err(|e| {
                    format!("AFRM decode error at track {tid} offset {sample_offset}: {e}")
                })?;

                let temp_buf =
                    AudioBuffer::new(tdesc.sample_rate, tdesc.format, tdesc.layout, decoded);
                let got_hash = blake3::hash_128(&temp_buf.to_canonical_le_bytes());
                if got_hash != expected_hash {
                    return Err(format!(
                        "BIT-ROT DETECTED: BLAKE3-128 mismatch in track {tid} at sample {sample_offset} (expected {}, got {})",
                        blake3::to_hex(&expected_hash),
                        blake3::to_hex(&got_hash)
                    ));
                }

                for (c, ch_vec) in temp_buf.channels.into_iter().enumerate() {
                    dst[c].extend_from_slice(&ch_vec);
                }
                chunk_count += 1;
            }
            b"SEEK" => {
                if seek_offset_seen.is_some() {
                    return Err("duplicate SEEK chunk".into());
                }
                seek_offset_seen = Some(chunk_start as u64);
                seek_table = decode_seek(payload).map_err(|e| format!("SEEK: {e}"))?;
                chunk_count += 1;
            }
            b"FPAR" => {
                let _ = FecStripe::decode(payload).map_err(|e| format!("FPAR: {e}"))?;
                fec_stripes += 1;
                chunk_count += 1;
            }
            b"ASIG" => {
                asig_seen = true;
                chunk_count += 1;
            }
            b"END!" => {
                if payload.len() != 48 {
                    return Err("invalid END! chunk length (expected 48 bytes)".into());
                }
                if pos != bytes.len() {
                    return Err("trailing bytes after END! footer".into());
                }
                let end_chunk_count = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                let end_seek_offset = u64::from_le_bytes(payload[8..16].try_into().unwrap());
                if end_chunk_count != chunk_count {
                    return Err(format!(
                        "END! chunk_count mismatch (expected {end_chunk_count}, got {chunk_count})"
                    ));
                }
                let expected_seek = seek_offset_seen.unwrap_or(0);
                if end_seek_offset != expected_seek {
                    return Err(format!(
                        "END! seek_offset mismatch (expected {expected_seek}, got {end_seek_offset})"
                    ));
                }
                let mut stored_digest = [0u8; 32];
                stored_digest.copy_from_slice(&payload[16..48]);
                let computed = blake3::hash(&bytes[..chunk_start]);
                if computed != stored_digest {
                    return Err(format!(
                        "CONTAINER INTEGRITY ERROR: file BLAKE3-256 mismatch (expected {}, got {})",
                        blake3::to_hex(&stored_digest),
                        blake3::to_hex(&computed)
                    ));
                }
                file_digest_valid = true;
                end_seen = true;
                break;
            }
            _ => {
                // Forward-compatible: unknown optional chunk types are safely skipped!
                chunk_count += 1;
            }
        }
    }

    let hdr = header.ok_or("missing AHDR header chunk")?;
    if !end_seen {
        return Err("missing END! footer chunk (file truncated or corrupted)".into());
    }
    check_master_track_agreement(&hdr)?;
    for k in &keyframes {
        let max_frames = objects
            .iter()
            .find(|o| o.id == k.object_id)
            .and_then(|o| hdr.tracks.iter().find(|t| t.track_id == o.track_id))
            .map(|t| t.total_frames)
            .unwrap_or(hdr.total_frames);
        if k.frame > max_frames {
            return Err(format!(
                "OBJM keyframe frame {} exceeds track timeline ({max_frames})",
                k.frame
            ));
        }
    }

    // Reconstruct AudioBuffers & verify exact track coverage + per-track and master BLAKE3-256 hashes!
    let mut final_tracks = BTreeMap::new();
    let mut master_hasher = blake3::Hasher::new();
    for t in &hdr.tracks {
        let planar = tracks_audio
            .remove(&t.track_id)
            .ok_or("missing track audio data")?;
        if planar.len() != t.channels as usize {
            return Err(format!(
                "channel count mismatch on track {}: got {}, expected {}",
                t.track_id,
                planar.len(),
                t.channels
            ));
        }
        let covered = planar.first().map_or(0, Vec::len) as u64;
        if covered != t.total_frames {
            return Err(format!(
                "incomplete AFRM coverage on track {}: covered {covered} of {} frames",
                t.track_id, t.total_frames
            ));
        }
        let buf = AudioBuffer::new(t.sample_rate, t.format, t.layout, planar);
        let got = blake3::hash(&buf.to_canonical_le_bytes());
        if got != t.master_blake3 {
            return Err(format!(
                "MASTER HASH MISMATCH on track {} ('{}'): expected {}, got {}",
                t.track_id,
                t.label,
                blake3::to_hex(&t.master_blake3),
                blake3::to_hex(&got)
            ));
        }
        master_hasher.update(&t.track_id.to_le_bytes());
        master_hasher.update(&got);
        final_tracks.insert(t.track_id, buf);
    }

    let expected_master = if hdr.tracks.len() == 1 {
        hdr.tracks[0].master_blake3
    } else {
        master_hasher.finalize()
    };
    if expected_master != hdr.master_blake3 {
        return Err("whole-file master BLAKE3-256 hash mismatch".into());
    }

    let index = AuraIndex {
        header: hdr.clone(),
        metadata: metadata.clone(),
        stems: stems.clone(),
        objects: objects.clone(),
        keyframes: keyframes.clone(),
        drc_profiles: drc_profiles.clone(),
        chapters: chapters.clone(),
        lyrics: lyrics.clone(),
        peaks: peaks.clone(),
        artwork: artwork.clone(),
        raw_metadata: raw_metadata.clone(),
        provenance: provenance.clone(),
        seek_table,
        file_size: bytes.len() as u64,
        chunk_count,
        fec_stripes,
        file_digest_valid,
    };

    let doc = AuraDocument {
        header: hdr,
        metadata,
        stems,
        objects,
        keyframes,
        drc_profiles,
        chapters,
        lyrics,
        peaks,
        artwork,
        raw_metadata,
        provenance,
        tracks_audio: final_tracks,
    };

    Ok((doc, index))
}

const MAX_AURA_FILE_READ_BYTES: u64 = 1024 * 1024 * 1024;

pub fn read_aura_file(path: &Path) -> Result<(AuraDocument, AuraIndex), String> {
    let f = File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let meta_len = f.metadata().map_err(|e| e.to_string())?.len();
    if meta_len > MAX_AURA_FILE_READ_BYTES {
        return Err(
            "AURA file exceeds 1 GiB in-memory read limit; use verify --stream or seek-test".into(),
        );
    }
    let mut bytes = Vec::with_capacity(meta_len as usize);
    f.take(MAX_AURA_FILE_READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_AURA_FILE_READ_BYTES {
        return Err("AURA file grew past 1 GiB in-memory read limit".into());
    }
    decode_aura(&bytes)
}

/// Fast `O(log N)` sample-accurate random-access slice decoder using the `SEEK` index on disk.
///
/// Validates footer/header/seek chunk bounds, caps every allocation, checks `AFRM` FourCC and
/// header identity (`track_id`, `sample_offset`, `frame_count`), and verifies per-frame
/// `BLAKE3-128`. Note: for performance this does **not** re-hash the entire container file; run
/// [`verify_aura_stream`] or [`decode_aura`] first to authenticate untrusted files end-to-end.
pub fn read_seek_slice(
    path: &Path,
    track_id: u32,
    start_frame: u64,
    num_frames: u64,
) -> Result<AudioBuffer, String> {
    let mut f = File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let file_len = f.metadata().map_err(|e| e.to_string())?.len();
    if file_len < 68 {
        return Err("file too short".into());
    }

    let mut magic = [0u8; 8];
    f.read_exact(&mut magic).map_err(|e| e.to_string())?;
    if &magic != MAGIC {
        return Err("bad AURA magic signature".into());
    }

    // Read END! footer (last 60 bytes: 4 FourCC + 8 len + 48 payload)
    f.seek(SeekFrom::End(-60)).map_err(|e| e.to_string())?;
    let mut footer = [0u8; 60];
    f.read_exact(&mut footer).map_err(|e| e.to_string())?;
    if &footer[0..4] != b"END!" {
        return Err("missing END! footer".into());
    }
    let end_payload_len = u64::from_le_bytes(footer[4..12].try_into().unwrap());
    if end_payload_len != 48 {
        return Err("unexpected END! payload length".into());
    }
    let seek_offset = u64::from_le_bytes(footer[20..28].try_into().unwrap());
    let data_end = file_len.saturating_sub(60);
    if seek_offset < 8 || seek_offset.checked_add(12).map_or(true, |v| v > data_end) {
        return Err("SEEK offset out of file bounds".into());
    }

    // Read AHDR right after MAGIC
    f.seek(SeekFrom::Start(8)).map_err(|e| e.to_string())?;
    let mut chdr = [0u8; 12];
    f.read_exact(&mut chdr).map_err(|e| e.to_string())?;
    if &chdr[0..4] != b"AHDR" {
        return Err("expected AHDR at offset 8".into());
    }
    let ahdr_len_u64 = u64::from_le_bytes(chdr[4..12].try_into().unwrap());
    let ahdr_len = checked_chunk_len(ahdr_len_u64).map_err(|e| format!("AHDR: {e}"))?;
    if 20u64
        .checked_add(ahdr_len_u64)
        .map_or(true, |v| v > data_end)
    {
        return Err("AHDR chunk extends past file end".into());
    }
    let mut ahdr_buf = vec![0u8; ahdr_len];
    f.read_exact(&mut ahdr_buf).map_err(|e| e.to_string())?;
    let hdr = decode_header_inner(&ahdr_buf, false).map_err(|e| e.to_string())?;
    check_master_track_agreement(&hdr)?;
    let tdesc = hdr
        .tracks
        .iter()
        .find(|t| t.track_id == track_id)
        .ok_or("track_id not found")?;

    // Read SEEK table
    f.seek(SeekFrom::Start(seek_offset))
        .map_err(|e| e.to_string())?;
    f.read_exact(&mut chdr).map_err(|e| e.to_string())?;
    if &chdr[0..4] != b"SEEK" {
        return Err("SEEK chunk not found at footer offset".into());
    }
    let seek_len_u64 = u64::from_le_bytes(chdr[4..12].try_into().unwrap());
    let seek_len = checked_chunk_len(seek_len_u64).map_err(|e| format!("SEEK: {e}"))?;
    if seek_offset
        .checked_add(12)
        .and_then(|v| v.checked_add(seek_len_u64))
        .map_or(true, |v| v > data_end)
    {
        return Err("SEEK chunk extends past file end".into());
    }
    let mut seek_buf = vec![0u8; seek_len];
    f.read_exact(&mut seek_buf).map_err(|e| e.to_string())?;
    let seek_table = decode_seek(&seek_buf).map_err(|e| e.to_string())?;

    let end_frame = start_frame
        .saturating_add(num_frames)
        .min(tdesc.total_frames);
    let out_frames = end_frame.saturating_sub(start_frame);
    let req_bytes = out_frames
        .checked_mul(tdesc.channels as u64)
        .and_then(|v| v.checked_mul(8))
        .ok_or("seek output size overflow")?;
    if req_bytes > MAX_DECODE_PCM_BYTES {
        return Err("seek slice exceeds resource limit".into());
    }
    let mut out_channels =
        vec![
            Vec::with_capacity(usize::try_from(out_frames).map_err(|_| "slice overflow")?);
            tdesc.channels as usize
        ];

    let mut cur_frame = start_frame;
    for entry in seek_table.iter().filter(|e| e.track_id == track_id) {
        let e_start = entry.sample_offset;
        let e_end = e_start
            .checked_add(entry.frame_count as u64)
            .ok_or("SEEK entry frame range overflow")?;
        if e_end <= start_frame || e_start >= end_frame {
            continue;
        }
        let expected_start = cur_frame;
        if e_start > expected_start {
            return Err(format!(
                "SEEK table gap detected (expected frame {expected_start}, got {e_start})"
            ));
        }
        if e_start < start_frame && cur_frame != start_frame {
            return Err("SEEK table overlapping frames detected".into());
        }
        if e_start >= start_frame && e_start != cur_frame {
            return Err("SEEK table non-contiguous frames detected".into());
        }
        if entry.chunk_total_len < 44 {
            return Err("SEEK entry chunk_total_len too small for AFRM".into());
        }
        let chunk_len =
            checked_chunk_len(entry.chunk_total_len).map_err(|e| format!("SEEK AFRM: {e}"))?;
        if entry.byte_offset < 8
            || entry
                .byte_offset
                .checked_add(entry.chunk_total_len)
                .map_or(true, |v| v > data_end)
        {
            return Err("SEEK entry byte range out of file bounds".into());
        }
        f.seek(SeekFrom::Start(entry.byte_offset))
            .map_err(|e| e.to_string())?;
        let mut frame_chunk = vec![0u8; chunk_len];
        f.read_exact(&mut frame_chunk).map_err(|e| e.to_string())?;
        if &frame_chunk[0..4] != b"AFRM" {
            return Err("SEEK entry does not point to an AFRM chunk".into());
        }
        let declared_payload_len = u64::from_le_bytes(frame_chunk[4..12].try_into().unwrap());
        if declared_payload_len.checked_add(12) != Some(entry.chunk_total_len) {
            return Err("SEEK entry chunk_total_len disagrees with AFRM header".into());
        }
        let payload = &frame_chunk[12..];
        let mut fp = 0;
        let tid = read_u32_le(payload, &mut fp).map_err(|e| e.to_string())?;
        let off = read_u64_le(payload, &mut fp).map_err(|e| e.to_string())?;
        let fcount_u32 = read_u32_le(payload, &mut fp).map_err(|e| e.to_string())?;
        if tid != entry.track_id || off != entry.sample_offset || fcount_u32 != entry.frame_count {
            return Err("SEEK entry disagrees with AFRM frame metadata".into());
        }
        let fcount = usize::try_from(fcount_u32).map_err(|_| "AFRM frame_count overflow")?;
        if fcount == 0 || fcount > MAX_BLOCK_SIZE {
            return Err("AFRM frame_count out of allowed range".into());
        }
        let hash_bytes =
            read_bytes(payload, &mut fp, 16).map_err(|_| "AFRM truncated frame hash")?;
        let mut expected_hash = [0u8; 16];
        expected_hash.copy_from_slice(hash_bytes);

        let decoded = decode_block(
            tdesc.format,
            tdesc.channels as usize,
            fcount,
            &payload[fp..],
        )
        .map_err(|e| e.to_string())?;
        let tmp = AudioBuffer::new(tdesc.sample_rate, tdesc.format, tdesc.layout, decoded);
        if blake3::hash_128(&tmp.to_canonical_le_bytes()) != expected_hash {
            return Err("seek frame BLAKE3-128 verification failed".into());
        }

        let slice_lo = start_frame.saturating_sub(e_start) as usize;
        let slice_hi = (end_frame.min(e_end) - e_start) as usize;
        if slice_lo > slice_hi || slice_hi > tmp.num_frames() {
            return Err("SEEK slice bounds exceed decoded frame".into());
        }
        for c in 0..tdesc.channels as usize {
            out_channels[c].extend_from_slice(&tmp.channels[c][slice_lo..slice_hi]);
        }
        cur_frame = cur_frame
            .checked_add((slice_hi - slice_lo) as u64)
            .ok_or("SEEK frame counter overflow")?;
    }

    if cur_frame != end_frame {
        return Err(format!(
            "SEEK table incomplete coverage for track {track_id}: reached frame {cur_frame} of {end_frame}"
        ));
    }

    Ok(AudioBuffer::new(
        tdesc.sample_rate,
        tdesc.format,
        tdesc.layout,
        out_channels,
    ))
}

/// Self-heal a corrupted `.aura` file in memory using its `FPAR` Reed-Solomon parity chunks.
/// Reconstructs damaged `AFRM` payloads, re-signs `END!`, and verifies `BLAKE3-256` end to end.
pub fn repair_aura_bytes(bytes: &[u8]) -> Result<(Vec<u8>, RepairReport), String> {
    if bytes.len() < 8 || &bytes[0..8] != MAGIC {
        return Err("not a valid AURA file (bad magic)".into());
    }
    let mut chunks: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    let mut pos = 8usize;
    let mut afrm_positions: Vec<usize> = Vec::new();
    let mut fpar_positions: Vec<(usize, FecStripe)> = Vec::new();
    let mut orig_end_payload: Option<[u8; 48]> = None;

    while pos + 12 <= bytes.len() {
        let mut fourcc = [0u8; 4];
        fourcc.copy_from_slice(&bytes[pos..pos + 4]);
        let len_u64 = u64::from_le_bytes(bytes[pos + 4..pos + 12].try_into().unwrap());
        let len = checked_chunk_len(len_u64).map_err(|e| format!("repair chunk: {e}"))?;
        pos = pos.checked_add(12).ok_or("repair offset overflow")?;
        let end = pos.checked_add(len).ok_or("repair chunk offset overflow")?;
        if end > bytes.len() {
            return Err("truncated chunk encountered during repair (unrecoverable)".into());
        }
        let payload = bytes[pos..end].to_vec();
        pos = end;
        let ci = chunks.len();
        if &fourcc == b"AFRM" {
            afrm_positions.push(ci);
        } else if &fourcc == b"FPAR" {
            let stripe = FecStripe::decode(&payload)
                .map_err(|e| format!("corrupt FPAR chunk prevents safe repair: {e}"))?;
            fpar_positions.push((ci, stripe));
        }
        if &fourcc == b"END!" {
            if payload.len() != 48 {
                return Err("invalid END! chunk length (expected 48 bytes)".into());
            }
            if pos != bytes.len() {
                return Err("trailing bytes after END! footer".into());
            }
            let mut ep = [0u8; 48];
            ep.copy_from_slice(&payload);
            orig_end_payload = Some(ep);
            chunks.push((fourcc, payload));
            break;
        }
        chunks.push((fourcc, payload));
    }

    let orig_end = orig_end_payload
        .ok_or("missing END! footer chunk (file truncated; refusing unsafe re-sign)")?;
    if fpar_positions.is_empty() {
        return Err("no valid FPAR Reed-Solomon parity chunks found in file".into());
    }

    // Reject duplicate/overlapping or out-of-range FPAR stripe coverage before repairing.
    let mut covered = vec![false; afrm_positions.len()];
    for (_, stripe) in &fpar_positions {
        let first =
            usize::try_from(stripe.first_frame_idx).map_err(|_| "FPAR first_frame_idx overflow")?;
        let k = stripe.data_shards as usize;
        let end_idx = first.checked_add(k).ok_or("FPAR stripe range overflow")?;
        if end_idx > afrm_positions.len() {
            return Err("FPAR stripe references missing AFRM frame beyond EOF".into());
        }
        for slot in &mut covered[first..end_idx] {
            if *slot {
                return Err("duplicate or overlapping FPAR stripe range".into());
            }
            *slot = true;
        }
    }

    let mut total_repaired = 0usize;
    for (_, stripe) in &fpar_positions {
        let first = stripe.first_frame_idx as usize;
        let k = stripe.data_shards as usize;
        let mut shards: Vec<Option<Vec<u8>>> = (0..k)
            .map(|i| Some(chunks[afrm_positions[first + i]].1.clone()))
            .collect();
        let repaired = stripe.repair(&mut shards)?;
        total_repaired += repaired;
        for (i, slot) in shards.into_iter().enumerate() {
            if let Some(data) = slot {
                chunks[afrm_positions[first + i]].1 = data;
            }
        }
    }

    // Rebuild container bytes preserving exact chunk framing and verify against original END! digest
    // so non-AFRM corruption or ASIG invalidation can never be silently laundered.
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(MAGIC);
    let mut seek_offset = 0u64;
    let mut chunk_count = 0u64;
    let mut seek_entries = Vec::new();
    let has_asig = chunks.iter().any(|(f, _)| f == b"ASIG");

    for (fourcc, payload) in &chunks {
        if fourcc == b"END!" {
            break;
        }
        if fourcc == b"SEEK" {
            seek_offset = out.len() as u64;
            let rebuilt_seek = encode_seek(&seek_entries);
            if has_asig && rebuilt_seek != *payload {
                return Err(
                    "SEEK layout changed on signed container; refusing to invalidate ASIG".into(),
                );
            }
            write_chunk(&mut out, b"SEEK", &rebuilt_seek);
            chunk_count += 1;
            continue;
        }
        let off = out.len() as u64;
        write_chunk(&mut out, fourcc, payload);
        if fourcc == b"AFRM" && payload.len() >= 16 {
            let tid = u32::from_le_bytes(payload[0..4].try_into().unwrap());
            let soff = u64::from_le_bytes(payload[4..12].try_into().unwrap());
            let fc = u32::from_le_bytes(payload[12..16].try_into().unwrap());
            seek_entries.push(SeekEntry {
                track_id: tid,
                sample_offset: soff,
                frame_count: fc,
                byte_offset: off,
                chunk_total_len: out.len() as u64 - off,
            });
        }
        chunk_count += 1;
    }

    let file_digest = blake3::hash(&out);
    if file_digest != orig_end[16..48] {
        return Err(
            "non-AFRM container bytes (header, metadata, SEEK, FPAR, or ASIG) are damaged beyond AFRM parity recovery; refusing to re-sign END!"
                .into(),
        );
    }
    let mut end_payload = Vec::with_capacity(48);
    end_payload.extend_from_slice(&chunk_count.to_le_bytes());
    end_payload.extend_from_slice(&seek_offset.to_le_bytes());
    end_payload.extend_from_slice(&file_digest);
    write_chunk(&mut out, b"END!", &end_payload);

    // Full end-to-end cryptographic verification of the healed file!
    let (_, idx) = decode_aura(&out)?;
    Ok((
        out,
        RepairReport {
            stripes_checked: fpar_positions.len(),
            frames_repaired: total_repaired,
            footer_re_signed: true,
            master_blake3_valid: idx.file_digest_valid,
        },
    ))
}

/// Full metadata bundle preserved alongside a lossless `DSD1` 1-bit stream.
#[derive(Debug, Clone, Default)]
pub struct DsdExtras {
    pub metadata: Metadata,
    pub chapters: Vec<Chapter>,
    pub lyrics: Vec<LyricLine>,
    pub artwork: Option<Artwork>,
    pub raw_metadata: Vec<RawMetaBlock>,
    /// Encoder / conversion provenance (`PROV` chunk), kept strictly separate from `metadata` (`META`).
    pub provenance: Metadata,
}

/// Package a lossless 1-bit DSD64–DSD512 stream with full metadata, artwork, chapters, lyrics,
/// verbatim raw metadata blocks (`XMET`), and separate provenance (`PROV`).
pub fn encode_dsd_aura_full(dsd: &DsdBuffer, extras: &DsdExtras) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk_count = 0u64;
    out.extend_from_slice(MAGIC);

    let payload = encode_dsd_chunk(dsd);
    let dsd_hash = blake3::hash(&dsd.to_canonical_bytes());

    let hdr = StreamHeader {
        version_major: VERSION_MAJOR,
        version_minor: VERSION_MINOR,
        flags: 1, // bit 0 indicates DSD1 payload
        sample_rate: dsd.sample_rate,
        format: SampleFormat::Int16,
        total_frames: dsd.total_bits,
        block_size: 4096,
        bed_layout: ChannelLayout::infer(dsd.num_channels() as u16),
        bed_channels: dsd.num_channels() as u16,
        track_count: 0,
        master_blake3: dsd_hash,
        tracks: Vec::new(),
    };
    write_chunk(&mut out, b"AHDR", &encode_header(&hdr));
    chunk_count += 1;
    if !extras.metadata.tags.is_empty() {
        write_chunk(&mut out, b"META", &extras.metadata.encode());
        chunk_count += 1;
    }
    if !extras.chapters.is_empty() {
        write_chunk(&mut out, b"CHAP", &encode_chapters(&extras.chapters));
        chunk_count += 1;
    }
    if !extras.lyrics.is_empty() {
        write_chunk(&mut out, b"LYRC", &encode_lyrics(&extras.lyrics));
        chunk_count += 1;
    }
    if let Some(ref art) = extras.artwork {
        write_chunk(&mut out, b"ARTW", &encode_artwork(art));
        chunk_count += 1;
    }
    if !extras.raw_metadata.is_empty() {
        write_chunk(
            &mut out,
            b"XMET",
            &encode_raw_metadata(&extras.raw_metadata),
        );
        chunk_count += 1;
    }
    if !extras.provenance.tags.is_empty() {
        write_chunk(&mut out, b"PROV", &extras.provenance.encode());
        chunk_count += 1;
    }
    write_chunk(&mut out, b"DSD1", &payload);
    chunk_count += 1;

    let seek_offset = out.len() as u64;
    write_chunk(&mut out, b"SEEK", &encode_seek(&[]));
    chunk_count += 1;

    let file_digest = blake3::hash(&out);
    let mut end_payload = Vec::with_capacity(48);
    end_payload.extend_from_slice(&chunk_count.to_le_bytes());
    end_payload.extend_from_slice(&seek_offset.to_le_bytes());
    end_payload.extend_from_slice(&file_digest);
    write_chunk(&mut out, b"END!", &end_payload);
    out
}

/// Package a lossless 1-bit DSD64–DSD512 stream into a self-verifying `.aura` container (`DSD1` chunk).
pub fn encode_dsd_aura(dsd: &DsdBuffer, metadata: &Metadata) -> Vec<u8> {
    encode_dsd_aura_full(
        dsd,
        &DsdExtras {
            metadata: metadata.clone(),
            ..DsdExtras::default()
        },
    )
}

/// Extract and BLAKE3-verify a `DSD1` 1-bit stream together with all metadata, artwork, chapters,
/// lyrics, and verbatim `XMET` raw metadata blocks.
pub fn decode_dsd_aura_full(bytes: &[u8]) -> Result<(DsdBuffer, DsdExtras), String> {
    if bytes.len() < 8 || &bytes[0..8] != MAGIC {
        return Err("bad AURA magic".into());
    }
    let mut pos = 8usize;
    let mut hdr: Option<StreamHeader> = None;
    let mut extras = DsdExtras::default();
    let mut dsd_out = None;
    let mut end_seen = false;
    let mut end_valid = false;
    let mut asig_seen = false;
    let mut meta_seen = false;
    let mut chap_seen = false;
    let mut lyrc_seen = false;
    let mut artw_seen = false;
    let mut prov_seen = false;
    let mut seek_offset_seen: Option<u64> = None;
    let mut chunk_count = 0u64;

    while pos + 12 <= bytes.len() {
        let start = pos;
        let fourcc = &bytes[pos..pos + 4];
        let len_u64 = u64::from_le_bytes(bytes[pos + 4..pos + 12].try_into().unwrap());
        let len = checked_chunk_len(len_u64).map_err(|e| format!("DSD chunk: {e}"))?;
        pos = pos.checked_add(12).ok_or("DSD offset overflow")?;
        let end = pos.checked_add(len).ok_or("DSD chunk offset overflow")?;
        if end > bytes.len() {
            return Err("truncated chunk".into());
        }
        let payload = &bytes[pos..end];
        pos = end;

        if asig_seen && fourcc != b"END!" {
            return Err("unexpected chunk after ASIG signature in DSD AURA".into());
        }
        if fourcc != b"AHDR" && hdr.is_none() {
            return Err("chunk encountered before AHDR in DSD AURA".into());
        }

        match fourcc {
            b"AHDR" => {
                if hdr.is_some() {
                    return Err("duplicate AHDR in DSD AURA".into());
                }
                hdr = Some(decode_header(payload).map_err(|e| format!("AHDR: {e}"))?);
                chunk_count += 1;
            }
            b"META" => {
                if meta_seen {
                    return Err("duplicate META in DSD AURA".into());
                }
                meta_seen = true;
                extras.metadata = Metadata::decode(payload).map_err(|e| e.to_string())?;
                chunk_count += 1;
            }
            b"CHAP" => {
                if chap_seen {
                    return Err("duplicate CHAP in DSD AURA".into());
                }
                chap_seen = true;
                extras.chapters = decode_chapters(payload).map_err(|e| e.to_string())?;
                chunk_count += 1;
            }
            b"LYRC" => {
                if lyrc_seen {
                    return Err("duplicate LYRC in DSD AURA".into());
                }
                lyrc_seen = true;
                extras.lyrics = decode_lyrics(payload).map_err(|e| e.to_string())?;
                chunk_count += 1;
            }
            b"ARTW" => {
                if artw_seen {
                    return Err("duplicate ARTW in DSD AURA".into());
                }
                artw_seen = true;
                extras.artwork = Some(decode_artwork(payload).map_err(|e| e.to_string())?);
                chunk_count += 1;
            }
            b"XMET" => {
                let mut blocks = decode_raw_metadata(payload).map_err(|e| e.to_string())?;
                if extras.raw_metadata.len().saturating_add(blocks.len()) > MAX_RAW_META_BLOCKS {
                    return Err("XMET: too many raw metadata blocks".into());
                }
                let cur_bytes: usize = extras.raw_metadata.iter().map(|b| b.bytes.len()).sum();
                let new_bytes: usize = blocks.iter().map(|b| b.bytes.len()).sum();
                if cur_bytes
                    .checked_add(new_bytes)
                    .map_or(true, |t| t > MAX_RAW_META_TOTAL_BYTES)
                {
                    return Err("XMET: total raw metadata exceeds resource limit".into());
                }
                extras.raw_metadata.append(&mut blocks);
                chunk_count += 1;
            }
            b"PROV" => {
                if prov_seen {
                    return Err("duplicate PROV in DSD AURA".into());
                }
                prov_seen = true;
                extras.provenance = Metadata::decode(payload).map_err(|e| e.to_string())?;
                chunk_count += 1;
            }
            b"DSD1" => {
                if dsd_out.is_some() {
                    return Err("duplicate DSD1 chunk in DSD AURA".into());
                }
                dsd_out = Some(decode_dsd_chunk(payload).map_err(|e| e.to_string())?);
                chunk_count += 1;
            }
            b"SEEK" => {
                if seek_offset_seen.is_some() {
                    return Err("duplicate SEEK chunk in DSD AURA".into());
                }
                seek_offset_seen = Some(start as u64);
                let _ = decode_seek(payload).map_err(|e| format!("SEEK: {e}"))?;
                chunk_count += 1;
            }
            b"ASIG" => {
                asig_seen = true;
                chunk_count += 1;
            }
            b"END!" => {
                if payload.len() != 48 {
                    return Err("invalid DSD AURA END! chunk length".into());
                }
                if pos != bytes.len() {
                    return Err("trailing bytes after DSD AURA END! footer".into());
                }
                let end_chunk_count = u64::from_le_bytes(payload[0..8].try_into().unwrap());
                let end_seek_offset = u64::from_le_bytes(payload[8..16].try_into().unwrap());
                if end_chunk_count != chunk_count {
                    return Err(format!(
                        "DSD AURA END! chunk_count mismatch (expected {end_chunk_count}, got {chunk_count})"
                    ));
                }
                let expected_seek = seek_offset_seen.unwrap_or(0);
                if end_seek_offset != expected_seek {
                    return Err(format!(
                        "DSD AURA END! seek_offset mismatch (expected {expected_seek}, got {end_seek_offset})"
                    ));
                }
                end_seen = true;
                if blake3::hash(&bytes[..start]) == payload[16..48] {
                    end_valid = true;
                }
                break;
            }
            _ => {
                chunk_count += 1;
            }
        }
    }
    if !end_seen {
        return Err("missing END! footer in DSD AURA".into());
    }
    if !end_valid {
        return Err("DSD AURA footer digest invalid".into());
    }
    let h = hdr.ok_or("missing AHDR in DSD AURA")?;
    let dsd = dsd_out.ok_or("no DSD1 chunk found")?;
    let dsd_hash = blake3::hash(&dsd.to_canonical_bytes());
    if (h.flags & 1) == 0
        || h.sample_rate != dsd.sample_rate
        || h.bed_channels as usize != dsd.num_channels()
        || h.total_frames != dsd.total_bits
        || h.track_count != 0
        || !h.tracks.is_empty()
        || h.master_blake3 != dsd_hash
    {
        return Err("DSD AURA AHDR disagrees with DSD1 stream header or hash".into());
    }
    Ok((dsd, extras))
}

/// Extract and BLAKE3-verify a `DSD1` 1-bit stream from an `.aura` container.
pub fn decode_dsd_aura(bytes: &[u8]) -> Result<(DsdBuffer, Metadata), String> {
    let (dsd, extras) = decode_dsd_aura_full(bytes)?;
    Ok((dsd, extras.metadata))
}

/// Bounded-memory streaming verifier for multi-GB `.aura` archives.
///
/// Streams chunk headers, validates every `AFRM` frame's `BLAKE3-128` digest and sequential sample
/// coverage, validates `DSD1` streams, validates `FPAR` parity framing, recomputes **every track's**
/// `BLAKE3-256` and the canonical aggregate master `BLAKE3-256` hash, and checks the `END!`
/// `chunk_count`, `seek_offset`, and whole-file digest.
///
/// Memory is bounded by `O(max_single_verified_chunk)` (specifically `AHDR`/`AFRM`/`FPAR`/`DSD1`,
/// capped by [`MAX_CHUNK_BYTES`]); metadata/unknown/SEEK chunks are stream-hashed in a fixed 64 KB buffer.
pub fn verify_aura_stream(path: &Path) -> Result<(u64, u64, usize, [u8; 32]), String> {
    let f = File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let mut r = BufReader::with_capacity(64 * 1024, f);
    let mut magic = [0u8; 8];
    r.read_exact(&mut magic)
        .map_err(|_| "file too short for AURA magic".to_string())?;
    if &magic != MAGIC {
        return Err("bad AURA magic signature".into());
    }

    let mut file_hasher = blake3::Hasher::new();
    file_hasher.update(&magic);
    let mut offset = 8u64;
    let mut hdr: Option<StreamHeader> = None;
    let mut track_state: BTreeMap<u32, (u64, blake3::Hasher)> = BTreeMap::new();
    let mut dsd_verified: Option<(u32, usize, u64, [u8; 32])> = None;
    let mut seek_offset_seen: Option<u64> = None;
    let mut asig_seen = false;
    let mut chunk_count = 0u64;
    let mut afrm_count = 0u64;
    let mut fpar_count = 0usize;
    let mut end_seen = false;
    let mut scratch = vec![0u8; 64 * 1024];

    loop {
        let mut chdr = [0u8; 12];
        if r.read_exact(&mut chdr).is_err() {
            break;
        }
        let chunk_start = offset;
        let fourcc: [u8; 4] = chdr[0..4].try_into().unwrap();
        let len_u64 = u64::from_le_bytes(chdr[4..12].try_into().unwrap());

        if asig_seen && &fourcc != b"END!" {
            return Err("unexpected chunk after ASIG signature".into());
        }
        if &fourcc != b"AHDR" && &fourcc != b"END!" && hdr.is_none() {
            return Err("chunk encountered before AHDR".into());
        }

        if &fourcc == b"END!" {
            if len_u64 != 48 {
                return Err("invalid END! chunk length (expected 48 bytes)".into());
            }
            let mut payload = [0u8; 48];
            r.read_exact(&mut payload)
                .map_err(|_| "truncated END! chunk".to_string())?;
            let mut trailing = [0u8; 1];
            if r.read(&mut trailing).map_err(|e| e.to_string())? != 0 {
                return Err("trailing bytes after END! footer".into());
            }
            let end_chunk_count = u64::from_le_bytes(payload[0..8].try_into().unwrap());
            let end_seek_offset = u64::from_le_bytes(payload[8..16].try_into().unwrap());
            if end_chunk_count != chunk_count {
                return Err(format!(
                    "streaming END! chunk_count mismatch (expected {end_chunk_count}, got {chunk_count})"
                ));
            }
            let expected_seek = seek_offset_seen.unwrap_or(0);
            if end_seek_offset != expected_seek {
                return Err(format!(
                    "streaming END! seek_offset mismatch (expected {expected_seek}, got {end_seek_offset})"
                ));
            }
            let expected_file = &payload[16..48];
            let got_file = file_hasher.finalize();
            if got_file.as_slice() != expected_file {
                return Err("CONTAINER INTEGRITY ERROR: streaming END! BLAKE3-256 mismatch".into());
            }
            end_seen = true;
            break;
        }

        file_hasher.update(&chdr);
        offset = offset
            .checked_add(12)
            .and_then(|v| v.checked_add(len_u64))
            .ok_or("stream offset overflow")?;
        chunk_count += 1;

        match &fourcc {
            b"AHDR" | b"AFRM" | b"FPAR" | b"DSD1" => {
                let len = checked_chunk_len(len_u64).map_err(|e| format!("stream chunk: {e}"))?;
                let mut payload = vec![0u8; len];
                r.read_exact(&mut payload)
                    .map_err(|_| "truncated chunk payload".to_string())?;
                file_hasher.update(&payload);

                if &fourcc == b"AHDR" {
                    if hdr.is_some() {
                        return Err("duplicate AHDR chunk".into());
                    }
                    let parsed = decode_header_inner(&payload, false).map_err(|e| e.to_string())?;
                    for t in &parsed.tracks {
                        track_state.insert(t.track_id, (0u64, blake3::Hasher::new()));
                    }
                    hdr = Some(parsed);
                } else if &fourcc == b"AFRM" {
                    let h = hdr.as_ref().ok_or("AFRM before AHDR")?;
                    let mut fp = 0;
                    let tid = read_u32_le(&payload, &mut fp).map_err(|e| e.to_string())?;
                    let soff = read_u64_le(&payload, &mut fp).map_err(|e| e.to_string())?;
                    let fc_u32 = read_u32_le(&payload, &mut fp).map_err(|e| e.to_string())?;
                    let fc = usize::try_from(fc_u32).map_err(|_| "AFRM frame_count overflow")?;
                    if fc == 0 || fc > MAX_BLOCK_SIZE {
                        return Err("AFRM frame_count out of allowed range".into());
                    }
                    let hash_slice =
                        read_bytes(&payload, &mut fp, 16).map_err(|_| "AFRM truncated hash")?;
                    let mut exp_hash = [0u8; 16];
                    exp_hash.copy_from_slice(hash_slice);
                    let td = h
                        .tracks
                        .iter()
                        .find(|t| t.track_id == tid)
                        .ok_or("unknown track")?;

                    let (next_off, thasher) = track_state
                        .get_mut(&tid)
                        .ok_or("missing track hash state")?;
                    if soff != *next_off {
                        return Err(format!(
                            "AFRM out-of-order frame in track {tid}: expected offset {next_off}, got {soff}"
                        ));
                    }
                    let new_off = next_off
                        .checked_add(fc as u64)
                        .ok_or("AFRM offset overflow")?;
                    if new_off > td.total_frames {
                        return Err(format!(
                            "AFRM exceeds track {tid} total_frames ({new_off} > {})",
                            td.total_frames
                        ));
                    }

                    let dec = decode_block(td.format, td.channels as usize, fc, &payload[fp..])
                        .map_err(|e| e.to_string())?;
                    let tmp = AudioBuffer::new(td.sample_rate, td.format, td.layout, dec);
                    let canon = tmp.to_canonical_le_bytes();
                    if blake3::hash_128(&canon) != exp_hash {
                        return Err(format!("BIT-ROT DETECTED in track {tid} at sample {soff}"));
                    }
                    thasher.update(&canon);
                    *next_off = new_off;
                    afrm_count += 1;
                } else if &fourcc == b"DSD1" {
                    if dsd_verified.is_some() {
                        return Err("duplicate DSD1 chunk".into());
                    }
                    let dsd = decode_dsd_chunk(&payload).map_err(|e| e.to_string())?;
                    let dhash = blake3::hash(&dsd.to_canonical_bytes());
                    dsd_verified =
                        Some((dsd.sample_rate, dsd.num_channels(), dsd.total_bits, dhash));
                } else {
                    let _ = FecStripe::decode(&payload).map_err(|e| e.to_string())?;
                    fpar_count += 1;
                }
            }
            _ => {
                if &fourcc == b"SEEK" {
                    if seek_offset_seen.is_some() {
                        return Err("duplicate SEEK chunk".into());
                    }
                    seek_offset_seen = Some(chunk_start);
                } else if &fourcc == b"ASIG" {
                    asig_seen = true;
                }
                // Stream-hash metadata/SEEK/ASIG/unknown chunks with fixed 64 KB buffer (no whole-chunk alloc).
                let mut rem = len_u64;
                while rem > 0 {
                    let take = rem.min(scratch.len() as u64) as usize;
                    r.read_exact(&mut scratch[..take])
                        .map_err(|_| "truncated chunk payload".to_string())?;
                    file_hasher.update(&scratch[..take]);
                    rem -= take as u64;
                }
            }
        }
    }

    if !end_seen {
        return Err("missing END! footer".into());
    }
    let h = hdr.ok_or("missing AHDR")?;
    check_master_track_agreement(&h)?;

    if (h.flags & 1) != 0 {
        let (dsr, dch, dbits, dhash) =
            dsd_verified.ok_or("DSD AHDR declared without DSD1 chunk")?;
        if h.sample_rate != dsr
            || h.bed_channels as usize != dch
            || h.total_frames != dbits
            || h.track_count != 0
            || !h.tracks.is_empty()
            || h.master_blake3 != dhash
        {
            return Err("streaming DSD AURA AHDR disagrees with DSD1 stream or hash".into());
        }
        return Ok((chunk_count, 0, fpar_count, h.master_blake3));
    }

    // Verify per-track coverage + per-track BLAKE3-256 + canonical aggregate master BLAKE3-256!
    let mut master_hasher = blake3::Hasher::new();
    for t in &h.tracks {
        let (covered, thasher) = track_state
            .remove(&t.track_id)
            .ok_or("missing track hash state")?;
        if covered != t.total_frames {
            return Err(format!(
                "incomplete AFRM coverage on track {}: covered {covered} of {} frames",
                t.track_id, t.total_frames
            ));
        }
        let got_track = thasher.finalize();
        if got_track != t.master_blake3 {
            return Err(format!(
                "streaming MASTER HASH MISMATCH on track {} ('{}')",
                t.track_id, t.label
            ));
        }
        master_hasher.update(&t.track_id.to_le_bytes());
        master_hasher.update(&got_track);
    }

    let expected_master = if h.tracks.len() == 1 {
        h.tracks[0].master_blake3
    } else {
        master_hasher.finalize()
    };
    if expected_master != h.master_blake3 {
        return Err("streaming whole-file master BLAKE3-256 mismatch".into());
    }
    Ok((chunk_count, afrm_count, fpar_count, h.master_blake3))
}

const STREAM_GUID_PCM: [u8; 16] = [
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];
const STREAM_GUID_IEEE_FLOAT: [u8; 16] = [
    0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

struct SpoolGuard(std::path::PathBuf);
impl Drop for SpoolGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Bounded-memory streaming WAV -> AURA encoder.
///
/// Spools `SEEK` index entries to a temporary file alongside `aura_path` so RAM stays bounded by
/// `O(k * block_size)` (or `O(block_size)` without `FPAR` parity) regardless of master duration.
pub fn encode_wav_to_aura_stream(
    wav_path: &Path,
    aura_path: &Path,
    opts: &EncodeOptions,
    block_size: usize,
) -> Result<(u64, u64, [u8; 32]), String> {
    encode_wav_to_aura_stream_with_meta(wav_path, aura_path, opts, block_size, None)
}

/// Same as [`encode_wav_to_aura_stream`], additionally writing optional `META` tags.
pub fn encode_wav_to_aura_stream_with_meta(
    wav_path: &Path,
    aura_path: &Path,
    opts: &EncodeOptions,
    block_size: usize,
    metadata: Option<&Metadata>,
) -> Result<(u64, u64, [u8; 32]), String> {
    validate_block_size(block_size)?;
    if let Some((k, p)) = opts.parity {
        validate_parity_params(k, p)?;
    }

    if let (Ok(in_can), Ok(out_can)) = (wav_path.canonicalize(), aura_path.canonicalize()) {
        if in_can == out_can {
            return Err("refusing to stream-encode WAV onto itself (input == output)".into());
        }
    }
    let wf = File::open(wav_path).map_err(|e| format!("open WAV: {e}"))?;
    let wav_file_len = wf.metadata().map_err(|e| e.to_string())?.len();
    let mut wr = BufReader::with_capacity(64 * 1024, wf);

    let mut riff = [0u8; 12];
    wr.read_exact(&mut riff).map_err(|_| "WAV too short")?;
    let is_rf64 = &riff[0..4] == b"RF64";
    if (&riff[0..4] != b"RIFF" && !is_rf64) || &riff[8..12] != b"WAVE" {
        return Err("not a valid RIFF/RF64 WAV file".into());
    }
    let declared_riff = u32::from_le_bytes(riff[4..8].try_into().unwrap()) as u64;
    if !is_rf64 && declared_riff.saturating_add(8) > wav_file_len {
        return Err("WAV RIFF size exceeds actual file length (truncated file)".into());
    }

    let mut sr = 0u32;
    let mut chs = 0u16;
    let mut block_align = 0u16;
    let mut bps_bits = 0u16;
    let mut fmt_tag = 0u16;
    let mut valid_bits = 0u16;
    let mut subfmt = [0u8; 16];
    let mut rf64_ds64: Option<(u64, u64, u64)> = None;
    let data_len: u64;
    let mut found_fmt = false;
    let mut cur_wav_pos = 12u64;

    loop {
        let mut ch = [0u8; 8];
        if wr.read_exact(&mut ch).is_err() {
            return Err("WAV missing data chunk".into());
        }
        cur_wav_pos = cur_wav_pos.checked_add(8).ok_or("WAV offset overflow")?;
        let id = &ch[0..4];
        let sz = u32::from_le_bytes(ch[4..8].try_into().unwrap()) as u64;
        if id == b"data" {
            let dsz = if is_rf64 && sz == 0xFFFF_FFFF {
                rf64_ds64
                    .ok_or("RF64 data chunk missing required ds64 chunk")?
                    .1
            } else {
                sz
            };
            if cur_wav_pos
                .checked_add(dsz)
                .map_or(true, |v| v > wav_file_len)
            {
                return Err("WAV data chunk truncated before declared length".into());
            }
            if is_rf64 {
                let (rr, ds, _) = rf64_ds64.ok_or("RF64 file missing required ds64 chunk")?;
                if rr.checked_add(8).map_or(true, |v| v > wav_file_len) {
                    return Err("RF64 declared riffSize exceeds actual file length".into());
                }
                if ds != dsz {
                    return Err("RF64 ds64 dataSize does not match data chunk length".into());
                }
            }
            data_len = dsz;
            break;
        }
        if sz > 64 * 1024 * 1024 {
            return Err("WAV non-data chunk exceeds streaming limit".into());
        }
        if cur_wav_pos
            .checked_add(sz)
            .map_or(true, |v| v > wav_file_len)
        {
            return Err("truncated WAV header chunk".into());
        }
        let mut body = vec![0u8; sz as usize];
        wr.read_exact(&mut body)
            .map_err(|_| "truncated WAV header chunk")?;
        cur_wav_pos += sz;
        if sz & 1 == 1 {
            let mut pad = [0u8; 1];
            wr.read_exact(&mut pad)
                .map_err(|_| "truncated WAV chunk pad byte")?;
            cur_wav_pos += 1;
        }
        if id == b"ds64" {
            if rf64_ds64.is_some() {
                return Err("duplicate RF64 ds64 chunk".into());
            }
            rf64_ds64 = Some(parse_ds64_chunk(&body)?);
        } else if id == b"fmt " {
            if found_fmt {
                return Err("duplicate WAV fmt chunk".into());
            }
            if body.len() < 16 {
                return Err("invalid WAV fmt chunk".into());
            }
            fmt_tag = u16::from_le_bytes(body[0..2].try_into().unwrap());
            chs = u16::from_le_bytes(body[2..4].try_into().unwrap());
            sr = u32::from_le_bytes(body[4..8].try_into().unwrap());
            block_align = u16::from_le_bytes(body[12..14].try_into().unwrap());
            bps_bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
            valid_bits = bps_bits;
            if fmt_tag == 0xFFFE {
                if body.len() < 40 {
                    return Err("truncated WAVE_FORMAT_EXTENSIBLE fmt chunk".into());
                }
                let cb_size = u16::from_le_bytes(body[16..18].try_into().unwrap());
                if cb_size < 22 {
                    return Err("WAVE_FORMAT_EXTENSIBLE cbSize must be >= 22".into());
                }
                valid_bits = u16::from_le_bytes(body[18..20].try_into().unwrap());
                subfmt.copy_from_slice(&body[24..40]);
            }
            found_fmt = true;
        }
    }
    if !found_fmt || chs == 0 || (chs as usize) > MAX_CHANNELS || sr == 0 {
        return Err("invalid WAV fmt header".into());
    }
    if fmt_tag == 0xFFFE && valid_bits != 0 && valid_bits != bps_bits {
        return Err(format!(
            "unsupported WAVE_FORMAT_EXTENSIBLE valid_bits ({valid_bits}) != container bits_per_sample ({bps_bits})"
        ));
    }
    let is_float = match fmt_tag {
        1 => false,
        3 => true,
        0xFFFE => {
            if subfmt == STREAM_GUID_IEEE_FLOAT {
                true
            } else if subfmt == STREAM_GUID_PCM {
                false
            } else {
                return Err("unsupported WAVE_FORMAT_EXTENSIBLE subformat GUID".into());
            }
        }
        other => {
            return Err(format!(
                "unsupported WAV format tag 0x{other:04X} (only PCM, IEEE float, and extensible PCM/float are supported)"
            ));
        }
    };
    let format = match (is_float, bps_bits) {
        (false, 16) => SampleFormat::Int16,
        (false, 24) => SampleFormat::Int24,
        (false, 32) => SampleFormat::Int32,
        (true, 32) => SampleFormat::Float32,
        (true, 64) => SampleFormat::Float64,
        _ => return Err("unsupported WAV sample format for streaming".into()),
    };
    let bps = format.bytes_per_sample();
    let frame_bytes = (chs as usize)
        .checked_mul(bps)
        .ok_or("WAV frame_bytes overflow")?;
    if block_align as usize != frame_bytes {
        return Err(format!(
            "WAV block_align mismatch: expected {frame_bytes}, got {block_align}"
        ));
    }
    if data_len % frame_bytes as u64 != 0 {
        return Err("WAV data chunk length is not divisible by frame size (partial frame)".into());
    }
    let raw_block_len = block_size
        .checked_mul(frame_bytes)
        .ok_or("block_size * frame_bytes overflow")?;
    let total_frames = data_len / frame_bytes as u64;
    if let Some((_, _, sample_count)) = rf64_ds64 {
        if sample_count != 0 && sample_count != total_frames {
            return Err("RF64 ds64 sampleCount does not match data frame count".into());
        }
    }
    let layout = ChannelLayout::infer(chs);
    let pairs = layout.stereo_pairs(chs as usize);

    // Exclusive unique temp spool file in destination directory so user files are never clobbered.
    let spool_dir = aura_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = aura_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("aura");
    let pid = std::process::id();
    let (spool_file, spool_path) = {
        let mut created = None;
        for attempt in 0u64..64 {
            let seq = SPOOL_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let candidate =
                spool_dir.join(format!(".{stem}.seek.{pid}.{seq}.{nanos}.{attempt}.tmp"));
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(f) => {
                    created = Some((f, candidate));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("create seek spool: {e}")),
            }
        }
        created.ok_or("failed to allocate unique seek spool file")?
    };
    let spool_guard = SpoolGuard(spool_path.clone());
    let mut seek_spool = BufWriter::with_capacity(64 * 1024, spool_file);
    let mut seek_entry_count = 0u64;

    let af = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(aura_path)
        .map_err(|e| format!("create AURA: {e}"))?;
    let mut aw = BufWriter::with_capacity(64 * 1024, af);
    aw.write_all(MAGIC).map_err(|e| e.to_string())?;

    let mut hdr = StreamHeader {
        version_major: VERSION_MAJOR,
        version_minor: VERSION_MINOR,
        flags: 0,
        sample_rate: sr,
        format,
        total_frames,
        block_size: block_size as u32,
        bed_layout: layout,
        bed_channels: chs,
        track_count: 1,
        master_blake3: [0u8; 32],
        tracks: vec![TrackDesc {
            track_id: 0,
            label: "Master Bed".into(),
            layout,
            channels: chs,
            format,
            sample_rate: sr,
            total_frames,
            master_blake3: [0u8; 32],
        }],
    };
    let ahdr_offset = 8u64;
    let ahdr_bytes = encode_header(&hdr);
    let mut ahdr_chunk = Vec::with_capacity(12 + ahdr_bytes.len());
    write_chunk(&mut ahdr_chunk, b"AHDR", &ahdr_bytes);
    aw.write_all(&ahdr_chunk).map_err(|e| e.to_string())?;
    let mut cur_offset = 8 + ahdr_chunk.len() as u64;
    let mut chunk_count = 1u64;

    if let Some(meta) = metadata {
        if !meta.tags.is_empty() {
            let mut mc = Vec::new();
            write_chunk(&mut mc, b"META", &meta.encode());
            aw.write_all(&mc).map_err(|e| e.to_string())?;
            cur_offset += mc.len() as u64;
            chunk_count += 1;
        }
    }

    let mut master_hasher = blake3::Hasher::new();
    let mut stripe_buf: Vec<Vec<u8>> = Vec::new();
    let mut stripe_first = 0u64;
    let mut stripe_id = 0u32;
    let mut sample_offset = 0u64;
    let mut frame_idx = 0u64;
    let mut raw_block = vec![0u8; raw_block_len];

    while sample_offset < total_frames {
        let fcount = (total_frames - sample_offset).min(block_size as u64) as usize;
        let need = fcount * frame_bytes;
        wr.read_exact(&mut raw_block[..need])
            .map_err(|_| "unexpected EOF in WAV data")?;
        master_hasher.update(&raw_block[..need]);

        let mut planar = vec![Vec::with_capacity(fcount); chs as usize];
        let mut dpos = 0usize;
        for _ in 0..fcount {
            for dst in &mut planar {
                let val = match format {
                    SampleFormat::Int16 => {
                        i16::from_le_bytes([raw_block[dpos], raw_block[dpos + 1]]) as i64
                    }
                    SampleFormat::Int24 => {
                        let b0 = raw_block[dpos] as i32;
                        let b1 = (raw_block[dpos + 1] as i32) << 8;
                        let b2 = (raw_block[dpos + 2] as i32) << 16;
                        (((b0 | b1 | b2) << 8) >> 8) as i64
                    }
                    SampleFormat::Int32 => {
                        i32::from_le_bytes(raw_block[dpos..dpos + 4].try_into().unwrap()) as i64
                    }
                    SampleFormat::Float32 => {
                        u32::from_le_bytes(raw_block[dpos..dpos + 4].try_into().unwrap()) as u64
                            as i64
                    }
                    SampleFormat::Float64 => {
                        u64::from_le_bytes(raw_block[dpos..dpos + 8].try_into().unwrap()) as i64
                    }
                };
                dst.push(val);
                dpos += bps;
            }
        }
        let slices: Vec<&[i64]> = planar.iter().map(Vec::as_slice).collect();
        let codec_payload = encode_block(format, &slices, &pairs, opts.level);
        let frame_hash = blake3::hash_128(&raw_block[..need]);

        let mut fpayload = Vec::with_capacity(32 + codec_payload.len());
        fpayload.extend_from_slice(&0u32.to_le_bytes());
        fpayload.extend_from_slice(&sample_offset.to_le_bytes());
        fpayload.extend_from_slice(&(fcount as u32).to_le_bytes());
        fpayload.extend_from_slice(&frame_hash);
        fpayload.extend_from_slice(&codec_payload);

        let mut ch_bytes = Vec::with_capacity(12 + fpayload.len());
        write_chunk(&mut ch_bytes, b"AFRM", &fpayload);
        aw.write_all(&ch_bytes).map_err(|e| e.to_string())?;

        seek_spool
            .write_all(&0u32.to_le_bytes())
            .map_err(|e| e.to_string())?;
        seek_spool
            .write_all(&sample_offset.to_le_bytes())
            .map_err(|e| e.to_string())?;
        seek_spool
            .write_all(&(fcount as u32).to_le_bytes())
            .map_err(|e| e.to_string())?;
        seek_spool
            .write_all(&cur_offset.to_le_bytes())
            .map_err(|e| e.to_string())?;
        seek_spool
            .write_all(&(ch_bytes.len() as u64).to_le_bytes())
            .map_err(|e| e.to_string())?;
        seek_entry_count += 1;

        cur_offset += ch_bytes.len() as u64;
        chunk_count += 1;

        if let Some((k, p)) = opts.parity {
            if stripe_buf.is_empty() {
                stripe_first = frame_idx;
            }
            let cur_stripe_bytes = stripe_buf.iter().try_fold(0u64, |acc, s| {
                acc.checked_add(s.len() as u64)
                    .ok_or("FEC stripe byte count overflow")
            })?;
            let next_stripe_bytes = cur_stripe_bytes
                .checked_add(fpayload.len() as u64)
                .ok_or("FEC stripe byte count overflow")?;
            if next_stripe_bytes > MAX_STRIPE_BYTES {
                return Err("FEC stripe exceeds bounded memory limit".into());
            }
            stripe_buf.push(fpayload);
            if stripe_buf.len() == k {
                let st = FecStripe::build(stripe_id, stripe_first, &stripe_buf, p)?;
                let mut pc = Vec::new();
                write_chunk(&mut pc, b"FPAR", &st.encode());
                aw.write_all(&pc).map_err(|e| e.to_string())?;
                cur_offset += pc.len() as u64;
                chunk_count += 1;
                stripe_id += 1;
                stripe_buf.clear();
            }
        }
        sample_offset += fcount as u64;
        frame_idx += 1;
    }

    if let Some((_, p)) = opts.parity {
        if !stripe_buf.is_empty() {
            let st = FecStripe::build(stripe_id, stripe_first, &stripe_buf, p)?;
            let mut pc = Vec::new();
            write_chunk(&mut pc, b"FPAR", &st.encode());
            aw.write_all(&pc).map_err(|e| e.to_string())?;
            cur_offset += pc.len() as u64;
            chunk_count += 1;
        }
    }

    // Stream SEEK chunk from disk spool in 64 KB blocks.
    seek_spool.flush().map_err(|e| e.to_string())?;
    let mut spool_reader = seek_spool.into_inner().map_err(|e| e.to_string())?;
    spool_reader
        .seek(SeekFrom::Start(0))
        .map_err(|e| e.to_string())?;
    let mut count_var = Vec::new();
    write_varint(&mut count_var, seek_entry_count);
    let seek_payload_len = count_var.len() as u64 + seek_entry_count * 32;
    let seek_offset = cur_offset;
    aw.write_all(b"SEEK").map_err(|e| e.to_string())?;
    aw.write_all(&seek_payload_len.to_le_bytes())
        .map_err(|e| e.to_string())?;
    aw.write_all(&count_var).map_err(|e| e.to_string())?;
    let mut cp_buf = vec![0u8; 64 * 1024];
    loop {
        let n = spool_reader.read(&mut cp_buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        aw.write_all(&cp_buf[..n]).map_err(|e| e.to_string())?;
    }
    drop(spool_reader);
    drop(spool_guard);
    cur_offset += 12 + seek_payload_len;
    chunk_count += 1;

    // Patch AHDR master BLAKE3-256 hash cleanly in-place!
    let master_hash = master_hasher.finalize();
    hdr.master_blake3 = master_hash;
    hdr.tracks[0].master_blake3 = master_hash;
    let patched_ahdr = encode_header(&hdr);
    debug_assert_eq!(patched_ahdr.len(), ahdr_bytes.len());
    aw.flush().map_err(|e| e.to_string())?;
    let mut af_inner = aw.into_inner().map_err(|e| e.to_string())?;
    af_inner
        .seek(SeekFrom::Start(ahdr_offset + 12))
        .map_err(|e| e.to_string())?;
    af_inner
        .write_all(&patched_ahdr)
        .map_err(|e| e.to_string())?;
    af_inner.flush().map_err(|e| e.to_string())?;

    // Stream-hash file prefix `[0..cur_offset)` in 64 KB chunks to sign END! in bounded RAM.
    af_inner
        .seek(SeekFrom::Start(0))
        .map_err(|e| e.to_string())?;
    let mut fhash = blake3::Hasher::new();
    let mut rem = cur_offset;
    while rem > 0 {
        let take = (rem as usize).min(cp_buf.len());
        af_inner
            .read_exact(&mut cp_buf[..take])
            .map_err(|e| e.to_string())?;
        fhash.update(&cp_buf[..take]);
        rem -= take as u64;
    }
    let file_digest = fhash.finalize();
    let mut end_payload = Vec::with_capacity(48);
    end_payload.extend_from_slice(&chunk_count.to_le_bytes());
    end_payload.extend_from_slice(&seek_offset.to_le_bytes());
    end_payload.extend_from_slice(&file_digest);
    let mut end_chunk = Vec::new();
    write_chunk(&mut end_chunk, b"END!", &end_payload);
    af_inner.write_all(&end_chunk).map_err(|e| e.to_string())?;
    let final_size = cur_offset + end_chunk.len() as u64;

    Ok((data_len, final_size, master_hash))
}
