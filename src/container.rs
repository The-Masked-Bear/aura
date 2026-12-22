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
//! - `AFRM`: Lossless compressed audio frames with per-frame BLAKE3-128 bit-rot hash
//! - `SEEK`: Random-access seek table for O(log N) sample-accurate seeking
//! - `END!`: Footer with chunk count, seek offset, and whole-file BLAKE3-256 hash

use crate::bits::{
    read_f32_le, read_i16_le, read_string, read_u16_le, read_u32_le, read_u64_le, read_varint,
    write_string, write_varint,
};
use crate::blake3;
use crate::codec::{decode_block, encode_block, CompressionLevel};
use crate::format::{AudioBuffer, ChannelLayout, SampleFormat};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const MAGIC: &[u8; 8] = b"AURA\x00\x01\x00\x00";
pub const VERSION_MAJOR: u16 = 1;
pub const VERSION_MINOR: u16 = 0;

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

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_varint(&mut out, self.tags.len() as u64);
        for (k, v) in &self.tags {
            write_string(&mut out, k);
            write_string(&mut out, v);
        }
        out
    }

    fn decode(data: &[u8]) -> Result<Self, &'static str> {
        let mut pos = 0;
        let count = read_varint(data, &mut pos)? as usize;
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

#[derive(Debug, Clone)]
pub struct Artwork {
    pub mime: String,
    pub bytes: Vec<u8>,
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
                    sum += buf.sample_as_f64(c, i);
                }
                let avg = (sum / chs as f64).clamp(-1.0, 1.0);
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
    pub seek_table: Vec<SeekEntry>,
    pub file_size: u64,
    pub chunk_count: u64,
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
    let mut pos = 0;
    let version_major = read_u16_le(data, &mut pos)?;
    let version_minor = read_u16_le(data, &mut pos)?;
    let flags = read_u32_le(data, &mut pos)?;
    let sample_rate = read_u32_le(data, &mut pos)?;
    if pos >= data.len() {
        return Err("truncated header format");
    }
    let format = SampleFormat::from_u8(data[pos])?;
    pos += 1;
    let total_frames = read_u64_le(data, &mut pos)?;
    let block_size = read_u32_le(data, &mut pos)?;
    if pos >= data.len() {
        return Err("truncated header layout");
    }
    let bed_layout = ChannelLayout::from_u8(data[pos]);
    pos += 1;
    let bed_channels = read_u16_le(data, &mut pos)?;
    let track_count = read_u16_le(data, &mut pos)?;
    if pos + 32 > data.len() {
        return Err("truncated header master hash");
    }
    let mut master_blake3 = [0u8; 32];
    master_blake3.copy_from_slice(&data[pos..pos + 32]);
    pos += 32;

    let mut tracks = Vec::with_capacity(track_count as usize);
    for _ in 0..track_count {
        let track_id = read_u32_le(data, &mut pos)?;
        let label = read_string(data, &mut pos)?;
        if pos >= data.len() {
            return Err("truncated track layout");
        }
        let layout = ChannelLayout::from_u8(data[pos]);
        pos += 1;
        let channels = read_u16_le(data, &mut pos)?;
        if pos >= data.len() {
            return Err("truncated track format");
        }
        let t_fmt = SampleFormat::from_u8(data[pos])?;
        pos += 1;
        let t_sr = read_u32_le(data, &mut pos)?;
        let t_frames = read_u64_le(data, &mut pos)?;
        if pos + 32 > data.len() {
            return Err("truncated track hash");
        }
        let mut t_hash = [0u8; 32];
        t_hash.copy_from_slice(&data[pos..pos + 32]);
        pos += 32;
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
    let count = read_varint(data, &mut pos)? as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let id = read_u32_le(data, &mut pos)?;
        let track_id = read_u32_le(data, &mut pos)?;
        let name = read_string(data, &mut pos)?;
        if pos >= data.len() {
            return Err("truncated stem role");
        }
        let role = StemRole::from_u8(data[pos]);
        pos += 1;
        let default_gain = read_f32_le(data, &mut pos)?;
        if pos >= data.len() {
            return Err("truncated stem mute flag");
        }
        let muted_by_default = data[pos] != 0;
        pos += 1;
        out.push(StemDef {
            id,
            track_id,
            name,
            role,
            default_gain,
            muted_by_default,
        });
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
    let count = read_varint(data, &mut pos)? as usize;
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
        out.push(SpatialObject {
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
        });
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
    let count = read_varint(data, &mut pos)? as usize;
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
        if pos >= data.len() {
            return Err("truncated keyframe interp");
        }
        let interp = InterpMode::from_u8(data[pos]);
        pos += 1;
        out.push(ObjectKeyframe {
            object_id,
            frame,
            azimuth_deg,
            elevation_deg,
            distance_m,
            spread,
            gain,
            room_send,
            interp,
        });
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
    let count = read_varint(data, &mut pos)? as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(DrcProfile {
            name: read_string(data, &mut pos)?,
            description: read_string(data, &mut pos)?,
            threshold_db: read_f32_le(data, &mut pos)?,
            ratio: read_f32_le(data, &mut pos)?,
            knee_db: read_f32_le(data, &mut pos)?,
            attack_ms: read_f32_le(data, &mut pos)?,
            release_ms: read_f32_le(data, &mut pos)?,
            makeup_db: read_f32_le(data, &mut pos)?,
            target_lufs: read_f32_le(data, &mut pos)?,
        });
    }
    Ok(out)
}

fn encode_chapters(ch: &[Chapter]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, ch.len() as u64);
    for c in ch {
        out.extend_from_slice(&c.start_frame.to_le_bytes());
        write_string(&mut out, &c.title);
    }
    out
}

fn decode_chapters(data: &[u8]) -> Result<Vec<Chapter>, &'static str> {
    let mut pos = 0;
    let count = read_varint(data, &mut pos)? as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(Chapter {
            start_frame: read_u64_le(data, &mut pos)?,
            title: read_string(data, &mut pos)?,
        });
    }
    Ok(out)
}

fn encode_lyrics(ly: &[LyricLine]) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, ly.len() as u64);
    for l in ly {
        out.extend_from_slice(&l.start_frame.to_le_bytes());
        out.extend_from_slice(&l.end_frame.to_le_bytes());
        write_string(&mut out, &l.text);
    }
    out
}

fn decode_lyrics(data: &[u8]) -> Result<Vec<LyricLine>, &'static str> {
    let mut pos = 0;
    let count = read_varint(data, &mut pos)? as usize;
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
    let count = read_varint(data, &mut pos)? as usize;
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
    let count = read_varint(data, &mut pos)? as usize;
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
    Ok(out)
}

/// Encode an `AuraDocument` into complete `.aura` container bytes.
pub fn encode_aura(doc: &mut AuraDocument, level: CompressionLevel) -> Result<Vec<u8>, String> {
    doc.refresh_integrity_hashes();
    let block_size = (doc.header.block_size as usize).max(64);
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
        let mut ap = Vec::with_capacity(art.mime.len() + art.bytes.len() + 8);
        write_string(&mut ap, &art.mime);
        write_varint(&mut ap, art.bytes.len() as u64);
        ap.extend_from_slice(&art.bytes);
        write_chunk(&mut out, b"ARTW", &ap);
        chunk_count += 1;
    }

    // AFRM chunks — compress every track losslessly with per-frame BLAKE3-128 hash.
    let mut seek_table = Vec::new();
    for (&tid, buf) in &doc.tracks_audio {
        let frames = buf.num_frames();
        let chs = buf.num_channels();
        let pairs = buf.layout.stereo_pairs(chs);
        let mut offset = 0usize;
        while offset < frames {
            let end = (offset + block_size).min(frames);
            let fcount = end - offset;

            let slices: Vec<&[i64]> = buf.channels.iter().map(|c| &c[offset..end]).collect();
            let codec_payload = encode_block(buf.format, &slices, &pairs, level);
            let canonical = buf.canonical_slice_bytes(offset, end);
            let frame_hash = blake3::hash_128(&canonical);

            let mut fpayload = Vec::with_capacity(32 + codec_payload.len());
            fpayload.extend_from_slice(&tid.to_le_bytes());
            fpayload.extend_from_slice(&(offset as u64).to_le_bytes());
            fpayload.extend_from_slice(&(fcount as u32).to_le_bytes());
            fpayload.extend_from_slice(&frame_hash);
            fpayload.extend_from_slice(&codec_payload);

            let byte_offset = out.len() as u64;
            write_chunk(&mut out, b"AFRM", &fpayload);
            let chunk_total_len = out.len() as u64 - byte_offset;
            seek_table.push(SeekEntry {
                track_id: tid,
                sample_offset: offset as u64,
                frame_count: fcount as u32,
                byte_offset,
                chunk_total_len,
            });
            chunk_count += 1;
            offset = end;
        }
    }

    // SEEK
    let seek_offset = out.len() as u64;
    write_chunk(&mut out, b"SEEK", &encode_seek(&seek_table));
    chunk_count += 1;

    // END! (digest hashes everything prior to the END! payload's digest bytes)
    let file_digest = blake3::hash(&out);
    let mut end_payload = Vec::with_capacity(48);
    end_payload.extend_from_slice(&chunk_count.to_le_bytes());
    end_payload.extend_from_slice(&seek_offset.to_le_bytes());
    end_payload.extend_from_slice(&file_digest);
    write_chunk(&mut out, b"END!", &end_payload);

    Ok(out)
}

pub fn write_aura_file(
    path: &Path,
    doc: &mut AuraDocument,
    level: CompressionLevel,
) -> Result<usize, String> {
    let bytes = encode_aura(doc, level)?;
    let mut f =
        File::create(path).map_err(|e| format!("failed to create {}: {e}", path.display()))?;
    f.write_all(&bytes)
        .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    Ok(bytes.len())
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
    let mut seek_table = Vec::new();
    let mut tracks_audio: BTreeMap<u32, Vec<Vec<i64>>> = BTreeMap::new();
    let mut chunk_count = 0u64;
    let mut file_digest_valid = false;
    let mut end_seen = false;

    while pos + 12 <= bytes.len() {
        let chunk_start = pos;
        let fourcc = &bytes[pos..pos + 4];
        let mut len_b = [0u8; 8];
        len_b.copy_from_slice(&bytes[pos + 4..pos + 12]);
        let payload_len = u64::from_le_bytes(len_b) as usize;
        pos += 12;
        if pos + payload_len > bytes.len() {
            return Err(format!("truncated chunk {:?}", std::str::from_utf8(fourcc)));
        }
        let payload = &bytes[pos..pos + payload_len];
        pos += payload_len;

        match fourcc {
            b"AHDR" => {
                let h = decode_header(payload).map_err(|e| format!("AHDR: {e}"))?;
                for t in &h.tracks {
                    tracks_audio.insert(
                        t.track_id,
                        vec![Vec::with_capacity(t.total_frames as usize); t.channels as usize],
                    );
                }
                header = Some(h);
                chunk_count += 1;
            }
            b"META" => {
                metadata = Metadata::decode(payload).map_err(|e| format!("META: {e}"))?;
                chunk_count += 1;
            }
            b"STEM" => {
                stems = decode_stems(payload).map_err(|e| format!("STEM: {e}"))?;
                chunk_count += 1;
            }
            b"OBJD" => {
                objects = decode_objects(payload).map_err(|e| format!("OBJD: {e}"))?;
                chunk_count += 1;
            }
            b"OBJM" => {
                keyframes = decode_keyframes(payload).map_err(|e| format!("OBJM: {e}"))?;
                chunk_count += 1;
            }
            b"DRCP" => {
                drc_profiles = decode_drc(payload).map_err(|e| format!("DRCP: {e}"))?;
                chunk_count += 1;
            }
            b"CHAP" => {
                chapters = decode_chapters(payload).map_err(|e| format!("CHAP: {e}"))?;
                chunk_count += 1;
            }
            b"LYRC" => {
                lyrics = decode_lyrics(payload).map_err(|e| format!("LYRC: {e}"))?;
                chunk_count += 1;
            }
            b"PEAK" => {
                peaks = Some(decode_peaks(payload).map_err(|e| format!("PEAK: {e}"))?);
                chunk_count += 1;
            }
            b"ARTW" => {
                let mut ap = 0;
                let mime = read_string(payload, &mut ap).map_err(|e| format!("ARTW: {e}"))?;
                let blen =
                    read_varint(payload, &mut ap).map_err(|e| format!("ARTW: {e}"))? as usize;
                if ap + blen > payload.len() {
                    return Err("ARTW truncated image bytes".into());
                }
                artwork = Some(Artwork {
                    mime,
                    bytes: payload[ap..ap + blen].to_vec(),
                });
                chunk_count += 1;
            }
            b"AFRM" => {
                let hdr = header.as_ref().ok_or("AFRM encountered before AHDR")?;
                let mut fp = 0;
                let tid = read_u32_le(payload, &mut fp).map_err(|e| format!("AFRM: {e}"))?;
                let sample_offset =
                    read_u64_le(payload, &mut fp).map_err(|e| format!("AFRM: {e}"))?;
                let fcount =
                    read_u32_le(payload, &mut fp).map_err(|e| format!("AFRM: {e}"))? as usize;
                if fp + 16 > payload.len() {
                    return Err("AFRM truncated frame hash".into());
                }
                let mut expected_hash = [0u8; 16];
                expected_hash.copy_from_slice(&payload[fp..fp + 16]);
                fp += 16;

                let tdesc = hdr
                    .tracks
                    .iter()
                    .find(|t| t.track_id == tid)
                    .ok_or("AFRM references unknown track ID")?;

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

                let dst = tracks_audio.get_mut(&tid).unwrap();
                for (c, ch_vec) in temp_buf.channels.into_iter().enumerate() {
                    dst[c].extend_from_slice(&ch_vec);
                }
                chunk_count += 1;
            }
            b"SEEK" => {
                seek_table = decode_seek(payload).map_err(|e| format!("SEEK: {e}"))?;
                chunk_count += 1;
            }
            b"END!" => {
                if payload.len() < 48 {
                    return Err("truncated END! chunk".into());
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

    // Reconstruct AudioBuffers & verify per-track and whole-master BLAKE3-256 hashes!
    let mut final_tracks = BTreeMap::new();
    let mut master_hasher = blake3::Hasher::new();
    for t in &hdr.tracks {
        let planar = tracks_audio
            .remove(&t.track_id)
            .ok_or("missing track audio data")?;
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
        seek_table,
        file_size: bytes.len() as u64,
        chunk_count,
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
        tracks_audio: final_tracks,
    };

    Ok((doc, index))
}

pub fn read_aura_file(path: &Path) -> Result<(AuraDocument, AuraIndex), String> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| format!("failed to open {}: {e}", path.display()))?
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    decode_aura(&bytes)
}

/// Fast O(log N) sample-accurate random-access slice decoder using the SEEK chunk directly from disk!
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

    // Read END! footer (last 60 bytes: 4 FourCC + 8 len + 48 payload)
    f.seek(SeekFrom::End(-60)).map_err(|e| e.to_string())?;
    let mut footer = [0u8; 60];
    f.read_exact(&mut footer).map_err(|e| e.to_string())?;
    if &footer[0..4] != b"END!" {
        return Err("missing END! footer".into());
    }
    let seek_offset = u64::from_le_bytes(footer[20..28].try_into().unwrap());

    // Read AHDR right after MAGIC
    f.seek(SeekFrom::Start(8)).map_err(|e| e.to_string())?;
    let mut chdr = [0u8; 12];
    f.read_exact(&mut chdr).map_err(|e| e.to_string())?;
    if &chdr[0..4] != b"AHDR" {
        return Err("expected AHDR at offset 8".into());
    }
    let ahdr_len = u64::from_le_bytes(chdr[4..12].try_into().unwrap()) as usize;
    let mut ahdr_buf = vec![0u8; ahdr_len];
    f.read_exact(&mut ahdr_buf).map_err(|e| e.to_string())?;
    let hdr = decode_header(&ahdr_buf).map_err(|e| e.to_string())?;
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
    let seek_len = u64::from_le_bytes(chdr[4..12].try_into().unwrap()) as usize;
    let mut seek_buf = vec![0u8; seek_len];
    f.read_exact(&mut seek_buf).map_err(|e| e.to_string())?;
    let seek_table = decode_seek(&seek_buf).map_err(|e| e.to_string())?;

    let end_frame = (start_frame + num_frames).min(tdesc.total_frames);
    let mut out_channels = vec![
        Vec::with_capacity((end_frame.saturating_sub(start_frame)) as usize);
        tdesc.channels as usize
    ];

    for entry in seek_table.iter().filter(|e| e.track_id == track_id) {
        let e_start = entry.sample_offset;
        let e_end = e_start + entry.frame_count as u64;
        if e_end <= start_frame || e_start >= end_frame {
            continue;
        }
        f.seek(SeekFrom::Start(entry.byte_offset))
            .map_err(|e| e.to_string())?;
        let mut frame_chunk = vec![0u8; entry.chunk_total_len as usize];
        f.read_exact(&mut frame_chunk).map_err(|e| e.to_string())?;
        let payload = &frame_chunk[12..];
        let mut fp = 0;
        let _tid = read_u32_le(payload, &mut fp).map_err(|e| e.to_string())?;
        let _off = read_u64_le(payload, &mut fp).map_err(|e| e.to_string())?;
        let fcount = read_u32_le(payload, &mut fp).map_err(|e| e.to_string())? as usize;
        let expected_hash: [u8; 16] = payload[fp..fp + 16].try_into().unwrap();
        fp += 16;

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
        for c in 0..tdesc.channels as usize {
            out_channels[c].extend_from_slice(&tmp.channels[c][slice_lo..slice_hi]);
        }
    }

    Ok(AudioBuffer::new(
        tdesc.sample_rate,
        tdesc.format,
        tdesc.layout,
        out_channels,
    ))
}
