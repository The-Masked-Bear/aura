//! Bounded-RAM (< 4 MiB) streaming `.aura` converters for WAV/RF64 and FLAC.
//!
//! Eliminates Android OOM kills on real 3–10+ minute 16/24/32-bit Hi-Res songs,
//! handles ID3v2-wrapped FLACs, 8-bit unsigned WAVs (losslessly widened to Int16),
//! `frame_bps != STREAMINFO bps`, trailing padding, and odd/real-world RIFF headers.

use aura::bits::write_varint;
use aura::blake3;
use aura::codec::{encode_block, CompressionLevel};
use aura::container::{
    verify_aura_stream, Artwork, EncodeOptions, Metadata, StreamHeader, TrackDesc, MAGIC,
    VERSION_MAJOR, VERSION_MINOR,
};
use aura::fec::FecStripe;
use aura::format::{AudioBuffer, ChannelLayout, SampleFormat};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_STRIPE_BYTES: u64 = 64 * 1024 * 1024;
const STREAM_GUID_PCM: [u8; 16] = [
    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];
const STREAM_GUID_IEEE_FLOAT: [u8; 16] = [
    0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];
static SPOOL_SEQ: AtomicU64 = AtomicU64::new(0);

struct SpoolGuard(PathBuf);
impl Drop for SpoolGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct OutFileGuard {
    path: PathBuf,
    armed: bool,
}
impl OutFileGuard {
    fn new(path: &Path) -> Self {
        Self { path: path.to_path_buf(), armed: true }
    }
    fn disarm(&mut self) {
        self.armed = false;
    }
}
impl Drop for OutFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub struct StreamConvertStats {
    pub source_label: String,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub channels: usize,
    pub total_frames: u64,
    pub duration: f64,
    pub raw_bytes: u64,
    pub output_bytes: u64,
    pub fec_stripes: usize,
    pub master_hash: [u8; 32],
    pub title: String,
    pub artist: String,
}

fn write_string_le(out: &mut Vec<u8>, s: &str) {
    write_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

fn write_chunk_bytes(out: &mut Vec<u8>, fourcc: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(fourcc);
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(payload);
}

fn encode_header_bytes(h: &StreamHeader) -> Vec<u8> {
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
        write_string_le(&mut out, &t.label);
        out.push(t.layout as u8);
        out.extend_from_slice(&t.channels.to_le_bytes());
        out.push(t.format as u8);
        out.extend_from_slice(&t.sample_rate.to_le_bytes());
        out.extend_from_slice(&t.total_frames.to_le_bytes());
        out.extend_from_slice(&t.master_blake3);
    }
    out
}

fn encode_meta_bytes(meta: &Metadata) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(&mut out, meta.tags.len() as u64);
    for (k, v) in &meta.tags {
        write_string_le(&mut out, k);
        write_string_le(&mut out, v);
    }
    out
}

/// Bounded-RAM streaming waveform peak accumulator (~256–512 bins max).
struct StreamingPeaks {
    bins: Vec<(i16, i16)>,
    spb: u64,
    cur_min: f64,
    cur_max: f64,
    cur_count: u64,
}

impl StreamingPeaks {
    fn new() -> Self {
        Self {
            bins: Vec::with_capacity(512),
            spb: 256,
            cur_min: 1.0,
            cur_max: -1.0,
            cur_count: 0,
        }
    }

    #[inline]
    fn push_avg(&mut self, avg: f64) {
        let clamped = if avg.is_finite() { avg.clamp(-1.0, 1.0) } else { 0.0 };
        if clamped < self.cur_min {
            self.cur_min = clamped;
        }
        if clamped > self.cur_max {
            self.cur_max = clamped;
        }
        self.cur_count += 1;
        if self.cur_count >= self.spb {
            self.flush_bin();
        }
    }

    fn flush_bin(&mut self) {
        if self.cur_count == 0 {
            return;
        }
        self.bins.push(((self.cur_min * 32767.0) as i16, (self.cur_max * 32767.0) as i16));
        self.cur_min = 1.0;
        self.cur_max = -1.0;
        self.cur_count = 0;
        if self.bins.len() >= 512 {
            let mut merged = Vec::with_capacity(256);
            for pair in self.bins.chunks(2) {
                if pair.len() == 2 {
                    merged.push((pair[0].0.min(pair[1].0), pair[0].1.max(pair[1].1)));
                } else {
                    merged.push(pair[0]);
                }
            }
            self.bins = merged;
            self.spb = self.spb.saturating_mul(2);
        }
    }

    fn encode(mut self) -> Vec<u8> {
        self.flush_bin();
        let mut out = Vec::with_capacity(12 + self.bins.len() * 4);
        out.extend_from_slice(&(self.spb.min(u32::MAX as u64) as u32).to_le_bytes());
        write_varint(&mut out, self.bins.len() as u64);
        for (mn, mx) in self.bins {
            out.extend_from_slice(&mn.to_le_bytes());
            out.extend_from_slice(&mx.to_le_bytes());
        }
        out
    }
}

/// Writes a spec-compliant `.aura` v1.0 file block-by-block in bounded (< 4 MiB) RAM.
pub struct StreamAuraWriter {
    aw: BufWriter<File>,
    seek_spool: BufWriter<File>,
    _spool_guard: SpoolGuard,
    hdr: StreamHeader,
    ahdr_len: usize,
    cur_offset: u64,
    chunk_count: u64,
    seek_entry_count: u64,
    sample_offset: u64,
    frame_idx: u64,
    block_size: usize,
    format: SampleFormat,
    channels: usize,
    pairs: Vec<(usize, usize)>,
    level: CompressionLevel,
    parity: Option<(usize, usize)>,
    stripe_buf: Vec<Vec<u8>>,
    stripe_first: u64,
    stripe_id: u32,
    pending: Vec<Vec<i64>>,
    master_hasher: blake3::Hasher,
    raw_bytes: u64,
    peaks: StreamingPeaks,
    canon_scratch: Vec<u8>,
}

impl StreamAuraWriter {
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        out_path: &Path,
        sample_rate: u32,
        format: SampleFormat,
        channels: usize,
        opts: &EncodeOptions,
        metadata: &Metadata,
        artwork: Option<&Artwork>,
    ) -> Result<Self, String> {
        let block_size = opts.level.default_block_size().clamp(64, 65_536);
        let layout = ChannelLayout::infer(channels as u16);
        let pairs = layout.stereo_pairs(channels);

        let spool_dir = out_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let stem = out_path.file_name().and_then(|n| n.to_str()).unwrap_or("aura");
        let pid = std::process::id();
        let (spool_file, spool_path) = {
            let mut found = None;
            for attempt in 0u64..64 {
                let seq = SPOOL_SEQ.fetch_add(1, Ordering::Relaxed);
                let nanos = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let cand = spool_dir.join(format!(".{stem}.seek.{pid}.{seq}.{nanos}.{attempt}.tmp"));
                match OpenOptions::new().read(true).write(true).create_new(true).open(&cand) {
                    Ok(f) => {
                        found = Some((f, cand));
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(format!("Cannot create temp spool in output dir: {e}")),
                }
            }
            found.ok_or("Failed to allocate unique temp seek spool file")?
        };
        let spool_guard = SpoolGuard(spool_path);
        let seek_spool = BufWriter::with_capacity(64 * 1024, spool_file);

        let af = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(out_path)
            .map_err(|e| format!("Cannot create output .aura: {e}"))?;
        let mut aw = BufWriter::with_capacity(64 * 1024, af);
        aw.write_all(MAGIC).map_err(|e| e.to_string())?;

        let hdr = StreamHeader {
            version_major: VERSION_MAJOR,
            version_minor: VERSION_MINOR,
            flags: 0,
            sample_rate,
            format,
            total_frames: 0, // patched in-place on finish()
            block_size: block_size as u32,
            bed_layout: layout,
            bed_channels: channels as u16,
            track_count: 1,
            master_blake3: [0u8; 32],
            tracks: vec![TrackDesc {
                track_id: 0,
                label: "Master Bed".into(),
                layout,
                channels: channels as u16,
                format,
                sample_rate,
                total_frames: 0, // patched in-place on finish()
                master_blake3: [0u8; 32],
            }],
        };
        let ahdr_bytes = encode_header_bytes(&hdr);
        let mut ahdr_chunk = Vec::with_capacity(12 + ahdr_bytes.len());
        write_chunk_bytes(&mut ahdr_chunk, b"AHDR", &ahdr_bytes);
        aw.write_all(&ahdr_chunk).map_err(|e| e.to_string())?;
        let mut cur_offset = 8 + ahdr_chunk.len() as u64;
        let mut chunk_count = 1u64;

        if !metadata.tags.is_empty() {
            let mut mc = Vec::new();
            write_chunk_bytes(&mut mc, b"META", &encode_meta_bytes(metadata));
            aw.write_all(&mc).map_err(|e| e.to_string())?;
            cur_offset += mc.len() as u64;
            chunk_count += 1;
        }
        if let Some(art) = artwork {
            if !art.bytes.is_empty() && art.bytes.len() <= 4 * 1024 * 1024 {
                let mut ap = Vec::with_capacity(art.mime.len() + art.bytes.len() + 8);
                write_string_le(&mut ap, &art.mime);
                write_varint(&mut ap, art.bytes.len() as u64);
                ap.extend_from_slice(&art.bytes);
                let mut ac = Vec::with_capacity(12 + ap.len());
                write_chunk_bytes(&mut ac, b"ARTW", &ap);
                aw.write_all(&ac).map_err(|e| e.to_string())?;
                cur_offset += ac.len() as u64;
                chunk_count += 1;
            }
        }

        Ok(Self {
            aw,
            seek_spool,
            _spool_guard: spool_guard,
            hdr,
            ahdr_len: ahdr_bytes.len(),
            cur_offset,
            chunk_count,
            seek_entry_count: 0,
            sample_offset: 0,
            frame_idx: 0,
            block_size,
            format,
            channels,
            pairs,
            level: opts.level,
            parity: opts.parity,
            stripe_buf: Vec::new(),
            stripe_first: 0,
            stripe_id: 0,
            pending: vec![Vec::with_capacity(block_size); channels],
            master_hasher: blake3::Hasher::new(),
            raw_bytes: 0,
            peaks: StreamingPeaks::new(),
            canon_scratch: Vec::with_capacity(block_size * channels * format.bytes_per_sample()),
        })
    }

    /// Push planar samples (all channels must have identical length).
    pub fn push_planar(&mut self, chans: &[Vec<i64>]) -> Result<(), String> {
        if chans.len() != self.channels {
            return Err("Channel count mismatch in streaming encoder".into());
        }
        let n = chans[0].len();
        let mut pos = 0usize;
        while pos < n {
            let space = self.block_size - self.pending[0].len();
            let take = space.min(n - pos);
            for c in 0..self.channels {
                self.pending[c].extend_from_slice(&chans[c][pos..pos + take]);
            }
            pos += take;
            if self.pending[0].len() >= self.block_size {
                self.flush_block()?;
            }
        }
        Ok(())
    }

    fn flush_block(&mut self) -> Result<(), String> {
        let fcount = self.pending[0].len();
        if fcount == 0 {
            return Ok(());
        }
        self.canon_scratch.clear();
        let scale = match self.format {
            SampleFormat::Int16 => 1.0 / 32768.0,
            SampleFormat::Int24 => 1.0 / 8_388_608.0,
            SampleFormat::Int32 => 1.0 / 2_147_483_648.0,
            _ => 1.0,
        };
        for f in 0..fcount {
            let mut sum = 0.0f64;
            for c in 0..self.channels {
                let s = self.pending[c][f];
                match self.format {
                    SampleFormat::Int16 => {
                        self.canon_scratch.extend_from_slice(&(s as i16).to_le_bytes());
                        sum += s as f64 * scale;
                    }
                    SampleFormat::Int24 => {
                        let b = (s as i32).to_le_bytes();
                        self.canon_scratch.extend_from_slice(&b[..3]);
                        sum += s as f64 * scale;
                    }
                    SampleFormat::Int32 => {
                        self.canon_scratch.extend_from_slice(&(s as i32).to_le_bytes());
                        sum += s as f64 * scale;
                    }
                    SampleFormat::Float32 => {
                        self.canon_scratch.extend_from_slice(&(s as u32).to_le_bytes());
                        sum += f32::from_bits(s as u32) as f64;
                    }
                    SampleFormat::Float64 => {
                        self.canon_scratch.extend_from_slice(&(s as u64).to_le_bytes());
                        sum += f64::from_bits(s as u64);
                    }
                }
            }
            self.peaks.push_avg(sum / self.channels as f64);
        }

        self.master_hasher.update(&self.canon_scratch);
        self.raw_bytes += self.canon_scratch.len() as u64;
        let frame_hash = blake3::hash_128(&self.canon_scratch);

        let slices: Vec<&[i64]> = self.pending.iter().map(Vec::as_slice).collect();
        let codec_payload = encode_block(self.format, &slices, &self.pairs, self.level);

        let mut fpayload = Vec::with_capacity(32 + codec_payload.len());
        fpayload.extend_from_slice(&0u32.to_le_bytes());
        fpayload.extend_from_slice(&self.sample_offset.to_le_bytes());
        fpayload.extend_from_slice(&(fcount as u32).to_le_bytes());
        fpayload.extend_from_slice(&frame_hash);
        fpayload.extend_from_slice(&codec_payload);

        let mut ch_bytes = Vec::with_capacity(12 + fpayload.len());
        write_chunk_bytes(&mut ch_bytes, b"AFRM", &fpayload);
        self.aw.write_all(&ch_bytes).map_err(|e| e.to_string())?;

        self.seek_spool.write_all(&0u32.to_le_bytes()).map_err(|e| e.to_string())?;
        self.seek_spool.write_all(&self.sample_offset.to_le_bytes()).map_err(|e| e.to_string())?;
        self.seek_spool.write_all(&(fcount as u32).to_le_bytes()).map_err(|e| e.to_string())?;
        self.seek_spool.write_all(&self.cur_offset.to_le_bytes()).map_err(|e| e.to_string())?;
        self.seek_spool.write_all(&(ch_bytes.len() as u64).to_le_bytes()).map_err(|e| e.to_string())?;
        self.seek_entry_count += 1;

        self.cur_offset += ch_bytes.len() as u64;
        self.chunk_count += 1;

        if let Some((k, p)) = self.parity {
            if self.stripe_buf.is_empty() {
                self.stripe_first = self.frame_idx;
            }
            let cur_bytes: u64 = self.stripe_buf.iter().map(|s| s.len() as u64).sum();
            if cur_bytes.saturating_add(fpayload.len() as u64) > MAX_STRIPE_BYTES {
                // Flush early to stay bounded on huge frames
                let st = FecStripe::build(self.stripe_id, self.stripe_first, &self.stripe_buf, p)?;
                let mut pc = Vec::new();
                write_chunk_bytes(&mut pc, b"FPAR", &st.encode());
                self.aw.write_all(&pc).map_err(|e| e.to_string())?;
                self.cur_offset += pc.len() as u64;
                self.chunk_count += 1;
                self.stripe_id += 1;
                self.stripe_buf.clear();
                self.stripe_first = self.frame_idx;
            }
            self.stripe_buf.push(fpayload);
            if self.stripe_buf.len() == k {
                let st = FecStripe::build(self.stripe_id, self.stripe_first, &self.stripe_buf, p)?;
                let mut pc = Vec::new();
                write_chunk_bytes(&mut pc, b"FPAR", &st.encode());
                self.aw.write_all(&pc).map_err(|e| e.to_string())?;
                self.cur_offset += pc.len() as u64;
                self.chunk_count += 1;
                self.stripe_id += 1;
                self.stripe_buf.clear();
            }
        }

        self.sample_offset += fcount as u64;
        self.frame_idx += 1;
        for ch in &mut self.pending {
            ch.clear();
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<(u64, u64, u64, [u8; 32]), String> {
        self.flush_block()?;
        if self.sample_offset == 0 {
            return Err("Source file contained zero audio frames.".into());
        }
        if let Some((_, p)) = self.parity {
            if !self.stripe_buf.is_empty() {
                let st = FecStripe::build(self.stripe_id, self.stripe_first, &self.stripe_buf, p)?;
                let mut pc = Vec::new();
                write_chunk_bytes(&mut pc, b"FPAR", &st.encode());
                self.aw.write_all(&pc).map_err(|e| e.to_string())?;
                self.cur_offset += pc.len() as u64;
                self.chunk_count += 1;
            }
        }

        // Write PEAK waveform chunk for instant scrubber rendering in player
        let peak_payload = self.peaks.encode();
        let mut peak_chunk = Vec::with_capacity(12 + peak_payload.len());
        write_chunk_bytes(&mut peak_chunk, b"PEAK", &peak_payload);
        self.aw.write_all(&peak_chunk).map_err(|e| e.to_string())?;
        self.cur_offset += peak_chunk.len() as u64;
        self.chunk_count += 1;

        // Stream SEEK chunk from disk spool
        self.seek_spool.flush().map_err(|e| e.to_string())?;
        let mut spool_reader = self.seek_spool.into_inner().map_err(|e| e.to_string())?;
        spool_reader.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let mut count_var = Vec::new();
        write_varint(&mut count_var, self.seek_entry_count);
        let seek_payload_len = count_var.len() as u64 + self.seek_entry_count * 32;
        let seek_offset = self.cur_offset;
        self.aw.write_all(b"SEEK").map_err(|e| e.to_string())?;
        self.aw.write_all(&seek_payload_len.to_le_bytes()).map_err(|e| e.to_string())?;
        self.aw.write_all(&count_var).map_err(|e| e.to_string())?;
        let mut cp_buf = vec![0u8; 64 * 1024];
        loop {
            let n = spool_reader.read(&mut cp_buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            self.aw.write_all(&cp_buf[..n]).map_err(|e| e.to_string())?;
        }
        drop(spool_reader);
        self.cur_offset += 12 + seek_payload_len;
        self.chunk_count += 1;

        // Patch AHDR total_frames + master BLAKE3-256 in-place (identical encoded length)
        let master_hash = self.master_hasher.finalize();
        self.hdr.total_frames = self.sample_offset;
        self.hdr.master_blake3 = master_hash;
        self.hdr.tracks[0].total_frames = self.sample_offset;
        self.hdr.tracks[0].master_blake3 = master_hash;
        let patched_ahdr = encode_header_bytes(&self.hdr);
        if patched_ahdr.len() != self.ahdr_len {
            return Err("Internal AHDR size mismatch while finalizing".into());
        }

        self.aw.flush().map_err(|e| e.to_string())?;
        let mut af_inner = self.aw.into_inner().map_err(|e| e.to_string())?;
        af_inner.seek(SeekFrom::Start(8 + 12)).map_err(|e| e.to_string())?;
        af_inner.write_all(&patched_ahdr).map_err(|e| e.to_string())?;
        af_inner.flush().map_err(|e| e.to_string())?;

        // Stream-hash file prefix [0..cur_offset) to sign END!
        af_inner.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let mut fhash = blake3::Hasher::new();
        let mut rem = self.cur_offset;
        while rem > 0 {
            let take = (rem as usize).min(cp_buf.len());
            af_inner.read_exact(&mut cp_buf[..take]).map_err(|e| e.to_string())?;
            fhash.update(&cp_buf[..take]);
            rem -= take as u64;
        }
        let file_digest = fhash.finalize();
        let mut end_payload = Vec::with_capacity(48);
        end_payload.extend_from_slice(&self.chunk_count.to_le_bytes());
        end_payload.extend_from_slice(&seek_offset.to_le_bytes());
        end_payload.extend_from_slice(&file_digest);
        let mut end_chunk = Vec::new();
        write_chunk_bytes(&mut end_chunk, b"END!", &end_payload);
        af_inner.write_all(&end_chunk).map_err(|e| e.to_string())?;
        af_inner.flush().map_err(|e| e.to_string())?;
        let final_size = self.cur_offset + end_chunk.len() as u64;

        Ok((self.sample_offset, self.raw_bytes, final_size, master_hash))
    }
}

/// Stream any in-memory `AudioBuffer` directly through `StreamAuraWriter` (avoids 2x canonical copies).
pub fn stream_write_buffer(
    buf: &AudioBuffer,
    out_path: &Path,
    opts: &EncodeOptions,
    metadata: &Metadata,
    artwork: Option<&Artwork>,
    source_label: String,
) -> Result<StreamConvertStats, String> {
    let mut writer = StreamAuraWriter::create(
        out_path,
        buf.sample_rate,
        buf.format,
        buf.num_channels(),
        opts,
        metadata,
        artwork,
    )?;
    writer.push_planar(&buf.channels)?;
    let (total_frames, raw_bytes, output_bytes, master_hash) = writer.finish()?;
    let (_chunks, _frames, fec_stripes, verified_hash) = match verify_aura_stream(out_path) {
        Ok(v) => v,
        Err(e) => {
            let _ = fs::remove_file(out_path);
            return Err(format!("Post-encode verification failed: {e}"));
        }
    };
    if verified_hash != master_hash {
        let _ = fs::remove_file(out_path);
        return Err("Post-encode master BLAKE3 hash mismatch".into());
    }
    Ok(StreamConvertStats {
        source_label,
        sample_rate: buf.sample_rate,
        bits_per_sample: buf.format.bits_per_sample(),
        channels: buf.num_channels(),
        total_frames,
        duration: total_frames as f64 / buf.sample_rate as f64,
        raw_bytes,
        output_bytes,
        fec_stripes,
        master_hash,
        title: metadata.get("title").unwrap_or("").to_string(),
        artist: metadata.get("artist").unwrap_or("").to_string(),
    })
}

// ============================================================================
// STREAMING WAV / RF64 CONVERTER (8/16/24/32-bit PCM + 32/64-bit IEEE Float)
// ============================================================================

pub fn stream_convert_wav_file(
    in_path: &Path,
    out_path: &Path,
    opts: &EncodeOptions,
    title_override: &str,
    artist_override: &str,
) -> Result<StreamConvertStats, String> {
    let wf = File::open(in_path).map_err(|e| format!("Cannot open WAV: {e}"))?;
    let file_len = wf.metadata().map_err(|e| e.to_string())?.len();
    let mut r = BufReader::with_capacity(64 * 1024, wf);

    let mut riff = [0u8; 12];
    r.read_exact(&mut riff).map_err(|_| "WAV file too short")?;
    let is_rf64 = &riff[0..4] == b"RF64";
    if (&riff[0..4] != b"RIFF" && !is_rf64) || &riff[8..12] != b"WAVE" {
        return Err("Not a valid RIFF/RF64 WAVE file.".into());
    }

    let mut sr = 0u32;
    let mut chs = 0u16;
    let mut block_align = 0u16;
    let mut bps_bits = 0u16;
    let mut fmt_tag = 0u16;
    let mut subfmt = [0u8; 16];
    let mut ds64_data_size: Option<u64> = None;
    let mut found_fmt = false;
    let data_len: u64;
    let mut cur_pos = 12u64;
    let mut metadata = Metadata::default();
    if !title_override.is_empty() {
        metadata.set("title", title_override);
    }
    if !artist_override.is_empty() {
        metadata.set("artist", artist_override);
    }

    loop {
        let mut ch = [0u8; 8];
        if r.read_exact(&mut ch).is_err() {
            return Err("WAV missing 'data' audio chunk.".into());
        }
        cur_pos = cur_pos.saturating_add(8);
        let id = &ch[0..4];
        let sz = u32::from_le_bytes(ch[4..8].try_into().unwrap()) as u64;
        if id == b"data" {
            let rem = file_len.saturating_sub(cur_pos);
            data_len = if is_rf64 && sz == 0xFFFF_FFFF {
                ds64_data_size.unwrap_or(rem).min(rem)
            } else if sz == 0 || sz == 0xFFFF_FFFF || sz > rem {
                // Real-world phone/pipe WAV recorders sometimes leave data size 0/0xFFFFFFFF
                // or over-declare by a pad byte; safely clamp to available bytes on disk.
                rem
            } else {
                sz
            };
            break;
        }
        let skip = sz.saturating_add(sz & 1);
        if id == b"ds64" && sz >= 28 && sz <= 1024 * 1024 {
            let mut body = vec![0u8; sz as usize];
            r.read_exact(&mut body).map_err(|_| "Truncated RF64 ds64 chunk")?;
            ds64_data_size = Some(u64::from_le_bytes(body[8..16].try_into().unwrap()));
            if sz & 1 == 1 {
                r.seek(SeekFrom::Current(1)).map_err(|e| e.to_string())?;
            }
        } else if id == b"fmt " && sz >= 16 && sz <= 1024 * 1024 {
            let mut body = vec![0u8; sz as usize];
            r.read_exact(&mut body).map_err(|_| "Truncated WAV fmt chunk")?;
            fmt_tag = u16::from_le_bytes(body[0..2].try_into().unwrap());
            chs = u16::from_le_bytes(body[2..4].try_into().unwrap());
            sr = u32::from_le_bytes(body[4..8].try_into().unwrap());
            block_align = u16::from_le_bytes(body[12..14].try_into().unwrap());
            bps_bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
            if fmt_tag == 0xFFFE && body.len() >= 40 {
                subfmt.copy_from_slice(&body[24..40]);
            }
            found_fmt = true;
            if sz & 1 == 1 {
                r.seek(SeekFrom::Current(1)).map_err(|e| e.to_string())?;
            }
        } else {
            if cur_pos.saturating_add(skip) > file_len {
                return Err("WAV header chunk truncated past EOF.".into());
            }
            r.seek(SeekFrom::Current(skip as i64)).map_err(|e| e.to_string())?;
        }
        cur_pos = cur_pos.saturating_add(skip);
    }

    if !found_fmt || chs == 0 || chs > 64 || sr == 0 {
        return Err("Invalid WAV fmt header (missing fmt, 0 channels, or 0 Hz).".into());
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
                return Err(format!(
                    "Unsupported/compressed WAV extensible subformat (only PCM & IEEE float are lossless)."
                ));
            }
        }
        other => {
            return Err(format!(
                "Compressed/unsupported WAV format tag 0x{other:04X} (only uncompressed PCM & IEEE float supported)."
            ));
        }
    };

    let (orig_bits, in_bps, target_fmt) = match (is_float, bps_bits) {
        (false, 8) => (8u16, 1usize, SampleFormat::Int16),
        (false, 16) => (16, 2, SampleFormat::Int16),
        (false, 24) => (24, 3, SampleFormat::Int24),
        (false, 32) => (32, 4, SampleFormat::Int32),
        (true, 32) => (32, 4, SampleFormat::Float32),
        (true, 64) => (64, 8, SampleFormat::Float64),
        _ => {
            return Err(format!(
                "Unsupported WAV bit depth ({bps_bits}-bit, float={is_float})."
            ));
        }
    };
    let in_frame_bytes = (chs as usize) * in_bps;
    if block_align != 0 && block_align as usize != in_frame_bytes {
        return Err(format!(
            "WAV block_align mismatch: expected {in_frame_bytes}, got {block_align}"
        ));
    }
    let total_frames = data_len / in_frame_bytes as u64;
    if total_frames == 0 {
        return Err("WAV file contains zero audio frames.".into());
    }

    let mut out_guard = OutFileGuard::new(out_path);
    let mut writer = StreamAuraWriter::create(
        out_path,
        sr,
        target_fmt,
        chs as usize,
        opts,
        &metadata,
        None,
    )?;

    let chunk_frames = 4096usize;
    let mut raw_buf = vec![0u8; chunk_frames * in_frame_bytes];
    let mut planar = vec![Vec::with_capacity(chunk_frames); chs as usize];
    let mut rem = total_frames;

    while rem > 0 {
        let take = (rem.min(chunk_frames as u64)) as usize;
        let need = take * in_frame_bytes;
        r.read_exact(&mut raw_buf[..need])
            .map_err(|_| "Unexpected EOF while streaming WAV samples")?;
        for c in &mut planar {
            c.clear();
        }
        let mut p = 0usize;
        for _ in 0..take {
            for ch_vec in &mut planar {
                let s = match (is_float, orig_bits) {
                    (false, 8) => ((raw_buf[p] as i16 - 128) << 8) as i64,
                    (false, 16) => i16::from_le_bytes([raw_buf[p], raw_buf[p + 1]]) as i64,
                    (false, 24) => {
                        let b0 = raw_buf[p] as i32;
                        let b1 = (raw_buf[p + 1] as i32) << 8;
                        let b2 = (raw_buf[p + 2] as i32) << 16;
                        (((b0 | b1 | b2) << 8) >> 8) as i64
                    }
                    (false, 32) => {
                        i32::from_le_bytes(raw_buf[p..p + 4].try_into().unwrap()) as i64
                    }
                    (true, 32) => {
                        u32::from_le_bytes(raw_buf[p..p + 4].try_into().unwrap()) as u64 as i64
                    }
                    (true, 64) => {
                        u64::from_le_bytes(raw_buf[p..p + 8].try_into().unwrap()) as i64
                    }
                    _ => unreachable!(),
                };
                ch_vec.push(s);
                p += in_bps;
            }
        }
        writer.push_planar(&planar)?;
        rem -= take as u64;
    }

    let (written_frames, raw_bytes, output_bytes, master_hash) = writer.finish()?;
    let (_chunks, _frames, fec_stripes, verified_hash) = verify_aura_stream(out_path)
        .map_err(|e| format!("Post-encode verification failed: {e}"))?;
    if verified_hash != master_hash {
        return Err("Post-encode master BLAKE3 hash mismatch".into());
    }
    out_guard.disarm();

    let label = if orig_bits == 8 {
        format!("WAV 8-bit → 16-bit lossless / {sr} Hz ({chs} ch)")
    } else if is_rf64 {
        format!("RF64 {orig_bits}-bit / {sr} Hz ({chs} ch)")
    } else {
        format!("WAV {orig_bits}-bit / {sr} Hz ({chs} ch)")
    };

    Ok(StreamConvertStats {
        source_label: label,
        sample_rate: sr,
        bits_per_sample: target_fmt.bits_per_sample(),
        channels: chs as usize,
        total_frames: written_frames,
        duration: written_frames as f64 / sr as f64,
        raw_bytes,
        output_bytes,
        fec_stripes,
        master_hash,
        title: metadata.get("title").unwrap_or("").to_string(),
        artist: metadata.get("artist").unwrap_or("").to_string(),
    })
}

// ============================================================================
// STREAMING FLAC CONVERTER (8..32-bit, 1..8 ch, ID3v2-safe, < 4 MiB RAM!)
// ============================================================================

struct StreamBitReader<R: Read> {
    inner: R,
    buf: Vec<u8>,
    bpos: usize,
    blen: usize,
    acc: u64,
    bits: u32,
    eof: bool,
}

impl<R: Read> StreamBitReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            buf: vec![0u8; 64 * 1024],
            bpos: 0,
            blen: 0,
            acc: 0,
            bits: 0,
            eof: false,
        }
    }

    #[inline]
    fn next_byte(&mut self) -> Option<u8> {
        if self.bpos >= self.blen {
            if self.eof {
                return None;
            }
            match self.inner.read(&mut self.buf) {
                Ok(0) | Err(_) => {
                    self.eof = true;
                    return None;
                }
                Ok(n) => {
                    self.bpos = 0;
                    self.blen = n;
                }
            }
        }
        let b = self.buf[self.bpos];
        self.bpos += 1;
        Some(b)
    }

    #[inline]
    fn fill(&mut self) {
        while self.bits <= 56 {
            let Some(b) = self.next_byte() else { break };
            self.acc = (self.acc << 8) | b as u64;
            self.bits += 8;
        }
    }

    #[inline]
    fn read_u64(&mut self, n: u32) -> Result<u64, String> {
        if n == 0 {
            return Ok(0);
        }
        if n > 32 {
            let hi = self.read_u64(n - 32)?;
            let lo = self.read_u64(32)?;
            return Ok((hi << 32) | lo);
        }
        self.fill();
        if self.bits < n {
            return Err("FLAC unexpected end of bitstream".into());
        }
        let shift = self.bits - n;
        let mask = if n == 32 { 0xFFFF_FFFF } else { (1u64 << n) - 1 };
        let val = (self.acc >> shift) & mask;
        self.bits -= n;
        self.acc &= if self.bits == 0 { 0 } else { (1u64 << self.bits) - 1 };
        Ok(val)
    }

    #[inline]
    fn try_read_sync_14(&mut self) -> Option<u64> {
        self.fill();
        if self.bits < 14 {
            return None;
        }
        let shift = self.bits - 14;
        let val = (self.acc >> shift) & 0x3FFF;
        self.bits -= 14;
        self.acc &= if self.bits == 0 { 0 } else { (1u64 << self.bits) - 1 };
        Some(val)
    }

    #[inline]
    fn read_i64(&mut self, n: u32) -> Result<i64, String> {
        let u = self.read_u64(n)?;
        if n == 0 {
            return Ok(0);
        }
        let shift = 64 - n;
        Ok(((u << shift) as i64) >> shift)
    }

    #[inline]
    fn read_bit(&mut self) -> Result<u64, String> {
        self.read_u64(1)
    }

    #[inline]
    fn read_unary_zeros(&mut self) -> Result<u64, String> {
        let mut count = 0u64;
        loop {
            self.fill();
            if self.bits == 0 {
                return Err("FLAC unexpected EOF in unary code".into());
            }
            let valid = self.acc << (64 - self.bits);
            let lz = valid.leading_zeros() as u32;
            if lz < self.bits {
                count += lz as u64;
                self.bits -= lz + 1;
                self.acc &= if self.bits == 0 { 0 } else { (1u64 << self.bits) - 1 };
                return Ok(count);
            }
            count += self.bits as u64;
            if count > (1 << 24) {
                return Err("FLAC corrupted unary code".into());
            }
            self.bits = 0;
            self.acc = 0;
        }
    }

    fn align_byte(&mut self) {
        let drop_bits = self.bits % 8;
        self.bits -= drop_bits;
        self.acc &= if self.bits == 0 { 0 } else { (1u64 << self.bits) - 1 };
    }

    fn read_utf8_uint(&mut self) -> Result<u64, String> {
        let first = self.read_u64(8)? as u8;
        if first & 0x80 == 0 {
            return Ok(first as u64);
        }
        let leading = first.leading_ones() as usize;
        if !(2..=7).contains(&leading) {
            return Err("FLAC invalid UTF-8 frame/sample number".into());
        }
        let mut val = (first & (0x7Fu8 >> leading)) as u64;
        for _ in 1..leading {
            let b = self.read_u64(8)? as u8;
            if b & 0xC0 != 0x80 {
                return Err("FLAC invalid UTF-8 continuation byte".into());
            }
            val = (val << 6) | (b & 0x3F) as u64;
        }
        Ok(val)
    }
}

/// Skip optional ID3v2 header(s) prepended before `fLaC`. Returns start offset of `fLaC`.
pub fn skip_id3v2_offset(head: &[u8]) -> usize {
    let mut off = 0usize;
    while off + 10 <= head.len() && &head[off..off + 3] == b"ID3" {
        let b6 = head[off + 6] as usize;
        let b7 = head[off + 7] as usize;
        let b8 = head[off + 8] as usize;
        let b9 = head[off + 9] as usize;
        if (b6 | b7 | b8 | b9) & 0x80 != 0 {
            break;
        }
        let size = (b6 << 21) | (b7 << 14) | (b8 << 7) | b9;
        let footer = if (head[off + 5] & 0x10) != 0 { 10 } else { 0 };
        off = off.saturating_add(10 + size + footer);
    }
    off
}

pub fn stream_convert_flac_file(
    in_path: &Path,
    out_path: &Path,
    opts: &EncodeOptions,
    title_override: &str,
    artist_override: &str,
) -> Result<StreamConvertStats, String> {
    let mut f = File::open(in_path).map_err(|e| format!("Cannot open FLAC: {e}"))?;
    let mut start_off = 0u64;
    for _ in 0..8 {
        let mut hdr = [0u8; 10];
        let n = f.read(&mut hdr).map_err(|e| e.to_string())?;
        if n < 10 || &hdr[0..3] != b"ID3" {
            break;
        }
        let step = skip_id3v2_offset(&hdr) as u64;
        if step == 0 {
            break;
        }
        start_off = start_off.saturating_add(step);
        f.seek(SeekFrom::Start(start_off)).map_err(|e| e.to_string())?;
    }
    f.seek(SeekFrom::Start(start_off)).map_err(|e| e.to_string())?;

    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).map_err(|_| "Truncated FLAC header")?;
    if &magic != b"fLaC" {
        return Err("Not a valid FLAC stream ('fLaC' magic missing).".into());
    }

    let mut sample_rate = 0u32;
    let mut channels = 0usize;
    let mut bps = 0u16;
    let mut total_samples = 0u64;
    let mut streaminfo_seen = false;
    let mut metadata = Metadata::default();
    let mut artwork: Option<Artwork> = None;

    loop {
        let mut mh = [0u8; 4];
        f.read_exact(&mut mh).map_err(|_| "Truncated FLAC metadata header")?;
        let is_last = (mh[0] & 0x80) != 0;
        let btype = mh[0] & 0x7F;
        let blen = ((mh[1] as usize) << 16) | ((mh[2] as usize) << 8) | (mh[3] as usize);
        match btype {
            0 => {
                if blen < 34 {
                    return Err("Invalid FLAC STREAMINFO length".into());
                }
                let mut blk = vec![0u8; blen];
                f.read_exact(&mut blk).map_err(|_| "Truncated FLAC STREAMINFO")?;
                sample_rate = ((blk[10] as u32) << 12) | ((blk[11] as u32) << 4) | ((blk[12] as u32) >> 4);
                channels = (((blk[12] >> 1) & 0x07) + 1) as usize;
                bps = (((blk[12] & 0x01) as u16) << 4 | ((blk[13] >> 4) as u16)) + 1;
                total_samples = (((blk[13] & 0x0F) as u64) << 32)
                    | ((blk[14] as u64) << 24)
                    | ((blk[15] as u64) << 16)
                    | ((blk[16] as u64) << 8)
                    | (blk[17] as u64);
                streaminfo_seen = true;
            }
            4 if blen <= 4 * 1024 * 1024 => {
                let mut blk = vec![0u8; blen];
                f.read_exact(&mut blk).map_err(|_| "Truncated FLAC Vorbis comment")?;
                crate::import::parse_vorbis_comment_pub(&blk, &mut metadata);
            }
            6 if artwork.is_none() && blen <= 4 * 1024 * 1024 => {
                let mut blk = vec![0u8; blen];
                f.read_exact(&mut blk).map_err(|_| "Truncated FLAC PICTURE block")?;
                artwork = crate::import::parse_flac_picture_pub(&blk);
            }
            _ => {
                f.seek(SeekFrom::Current(blen as i64)).map_err(|e| e.to_string())?;
            }
        }
        if is_last {
            break;
        }
    }

    if !streaminfo_seen || sample_rate == 0 || !(1..=8).contains(&channels) || !(4..=32).contains(&bps) {
        return Err("Invalid or unsupported FLAC STREAMINFO parameters.".into());
    }
    if !title_override.is_empty() {
        metadata.set("title", title_override);
    }
    if !artist_override.is_empty() {
        metadata.set("artist", artist_override);
    }

    let (target_fmt, target_bps) = if bps <= 16 {
        (SampleFormat::Int16, 16u16)
    } else if bps <= 24 {
        (SampleFormat::Int24, 24u16)
    } else {
        (SampleFormat::Int32, 32u16)
    };

    let mut out_guard = OutFileGuard::new(out_path);
    let mut writer = StreamAuraWriter::create(
        out_path,
        sample_rate,
        target_fmt,
        channels,
        opts,
        &metadata,
        artwork.as_ref(),
    )?;

    let mut br = StreamBitReader::new(f);
    let mut decoded_frames = 0u64;

    loop {
        if total_samples > 0 && decoded_frames >= total_samples {
            break;
        }
        let Some(sync) = br.try_read_sync_14() else {
            break;
        };
        if sync != 0x3FFE {
            // Trailing zero-padding / ID3v1 / APE tag after decoded frames when total_samples == 0
            if decoded_frames > 0 && total_samples == 0 {
                break;
            }
            return Err(format!("FLAC frame sync lost at frame {decoded_frames}"));
        }
        let _reserved = br.read_u64(1)?;
        let _blocking = br.read_u64(1)?;
        let bs_code = br.read_u64(4)? as u8;
        let sr_code = br.read_u64(4)? as u8;
        let ch_assign = br.read_u64(4)? as u8;
        let ss_code = br.read_u64(3)? as u8;
        let _zero = br.read_u64(1)?;

        let _num = br.read_utf8_uint()?;
        let block_size = match bs_code {
            1 => 192usize,
            2..=5 => 576usize << (bs_code - 2),
            6 => br.read_u64(8)? as usize + 1,
            7 => br.read_u64(16)? as usize + 1,
            8..=15 => 256usize << (bs_code - 8),
            _ => return Err("FLAC invalid blocksize code".into()),
        };
        let frame_sr = match sr_code {
            0 => sample_rate,
            1 => 88_200,
            2 => 176_400,
            3 => 192_000,
            4 => 8_000,
            5 => 16_000,
            6 => 22_050,
            7 => 24_000,
            8 => 32_000,
            9 => 44_100,
            10 => 48_000,
            11 => 96_000,
            12 => br.read_u64(8)? as u32 * 1000,
            13 => br.read_u64(16)? as u32,
            14 => br.read_u64(16)? as u32 * 10,
            _ => return Err("FLAC invalid sample rate code (15)".into()),
        };
        if frame_sr != 0 && frame_sr != sample_rate {
            return Err(format!(
                "FLAC sample rate changed mid-stream ({sample_rate} Hz -> {frame_sr} Hz)"
            ));
        }
        let frame_bps = match ss_code {
            0 => bps,
            1 => 8,
            2 => 12,
            4 => 16,
            5 => 20,
            6 => 24,
            7 => 32,
            _ => return Err("FLAC reserved sample size code".into()),
        };
        if frame_bps > target_bps {
            return Err(format!(
                "FLAC bit depth increased mid-stream ({target_bps}-bit -> {frame_bps}-bit)"
            ));
        }
        let _crc8 = br.read_u64(8)?;

        let frame_ch = if ch_assign <= 7 {
            (ch_assign + 1) as usize
        } else if ch_assign <= 10 {
            2
        } else {
            return Err("FLAC invalid channel assignment".into());
        };
        if frame_ch != channels {
            return Err("FLAC channel count changed mid-stream".into());
        }

        let mut subs: Vec<Vec<i64>> = Vec::with_capacity(channels);
        for c in 0..channels {
            let sub_bps = match ch_assign {
                8 if c == 1 => frame_bps + 1,
                9 if c == 0 => frame_bps + 1,
                10 if c == 1 => frame_bps + 1,
                _ => frame_bps,
            };
            subs.push(decode_subframe(&mut br, block_size, sub_bps)?);
        }

        match ch_assign {
            8 => {
                for i in 0..block_size {
                    let l = subs[0][i];
                    let s = subs[1][i];
                    subs[1][i] = l - s;
                }
            }
            9 => {
                for i in 0..block_size {
                    let s = subs[0][i];
                    let r = subs[1][i];
                    subs[0][i] = s + r;
                }
            }
            10 => {
                for i in 0..block_size {
                    let mut m = subs[0][i] << 1;
                    let s = subs[1][i];
                    m |= s & 1;
                    subs[0][i] = (m + s) >> 1;
                    subs[1][i] = (m - s) >> 1;
                }
            }
            _ => {}
        }

        br.align_byte();
        let _crc16 = br.read_u64(16)?;

        if frame_bps < target_bps {
            let sh = target_bps - frame_bps;
            for ch in &mut subs {
                for s in ch {
                    *s <<= sh;
                }
            }
        }
        writer.push_planar(&subs)?;
        decoded_frames += block_size as u64;
    }

    if decoded_frames == 0 {
        return Err("FLAC contains no decodable audio frames.".into());
    }
    if total_samples > 0 && decoded_frames != total_samples {
        return Err(format!(
            "FLAC frame count mismatch: expected {total_samples}, decoded {decoded_frames}"
        ));
    }

    let (written_frames, raw_bytes, output_bytes, master_hash) = writer.finish()?;
    let (_chunks, _frames, fec_stripes, verified_hash) = verify_aura_stream(out_path)
        .map_err(|e| format!("Post-encode verification failed: {e}"))?;
    if verified_hash != master_hash {
        return Err("Post-encode master BLAKE3 hash mismatch".into());
    }
    out_guard.disarm();

    let label = if bps == target_bps {
        format!("FLAC {bps}-bit / {sample_rate} Hz ({channels} ch)")
    } else {
        format!("FLAC {bps}-bit → {target_bps}-bit lossless / {sample_rate} Hz ({channels} ch)")
    };

    Ok(StreamConvertStats {
        source_label: label,
        sample_rate,
        bits_per_sample: target_bps,
        channels,
        total_frames: written_frames,
        duration: written_frames as f64 / sample_rate as f64,
        raw_bytes,
        output_bytes,
        fec_stripes,
        master_hash,
        title: metadata.get("title").unwrap_or("").to_string(),
        artist: metadata.get("artist").unwrap_or("").to_string(),
    })
}

fn decode_subframe<R: Read>(
    br: &mut StreamBitReader<R>,
    block_size: usize,
    bps: u16,
) -> Result<Vec<i64>, String> {
    if br.read_bit()? != 0 {
        return Err("FLAC invalid subframe padding bit".into());
    }
    let stype = br.read_u64(6)? as u8;
    let wasted = if br.read_bit()? == 1 {
        br.read_unary_zeros()? as u32 + 1
    } else {
        0
    };
    if wasted >= bps as u32 {
        return Err("FLAC invalid wasted bits count".into());
    }
    let eff_bps = bps as u32 - wasted;

    let mut out = if stype == 0 {
        let v = br.read_i64(eff_bps)?;
        vec![v; block_size]
    } else if stype == 1 {
        let mut v = Vec::with_capacity(block_size);
        for _ in 0..block_size {
            v.push(br.read_i64(eff_bps)?);
        }
        v
    } else if (8..=12).contains(&stype) {
        let order = (stype - 8) as usize;
        if order > block_size {
            return Err("FLAC FIXED order exceeds block size".into());
        }
        let mut v = Vec::with_capacity(block_size);
        for _ in 0..order {
            v.push(br.read_i64(eff_bps)?);
        }
        let res = decode_residual(br, block_size, order)?;
        for (i, r) in res.into_iter().enumerate() {
            let idx = order + i;
            let pred: i128 = match order {
                0 => 0,
                1 => v[idx - 1] as i128,
                2 => 2 * v[idx - 1] as i128 - v[idx - 2] as i128,
                3 => 3 * v[idx - 1] as i128 - 3 * v[idx - 2] as i128 + v[idx - 3] as i128,
                4 => {
                    4 * v[idx - 1] as i128 - 6 * v[idx - 2] as i128 + 4 * v[idx - 3] as i128
                        - v[idx - 4] as i128
                }
                _ => unreachable!(),
            };
            v.push((pred + r as i128) as i64);
        }
        v
    } else if stype >= 32 {
        let order = (stype - 31) as usize;
        if order > block_size {
            return Err("FLAC LPC order exceeds block size".into());
        }
        let mut v = Vec::with_capacity(block_size);
        for _ in 0..order {
            v.push(br.read_i64(eff_bps)?);
        }
        let qlp_prec = br.read_u64(4)? as u32 + 1;
        if qlp_prec == 16 {
            return Err("FLAC invalid LPC precision".into());
        }
        let qlp_shift = br.read_i64(5)? as i32;
        if qlp_shift < -31 || qlp_shift > 31 {
            return Err("FLAC LPC shift out of range".into());
        }
        let mut coeffs = Vec::with_capacity(order);
        for _ in 0..order {
            coeffs.push(br.read_i64(qlp_prec)? as i128);
        }
        let res = decode_residual(br, block_size, order)?;
        for (i, r) in res.into_iter().enumerate() {
            let idx = order + i;
            let mut sum = 0i128;
            for (j, &c) in coeffs.iter().enumerate() {
                sum += c * v[idx - 1 - j] as i128;
            }
            let pred = if qlp_shift >= 0 {
                sum >> qlp_shift
            } else {
                sum << (-qlp_shift)
            };
            v.push((pred + r as i128) as i64);
        }
        v
    } else {
        return Err(format!("FLAC reserved subframe type {stype}"));
    };

    if wasted > 0 {
        for s in &mut out {
            *s <<= wasted;
        }
    }
    Ok(out)
}

fn decode_residual<R: Read>(
    br: &mut StreamBitReader<R>,
    block_size: usize,
    order: usize,
) -> Result<Vec<i64>, String> {
    let method = br.read_u64(2)? as u8;
    let param_bits = match method {
        0 => 4u32,
        1 => 5u32,
        _ => return Err("FLAC reserved residual coding method".into()),
    };
    let esc_param = (1u64 << param_bits) - 1;
    let p_order = br.read_u64(4)? as u32;
    let parts = 1usize << p_order;
    if block_size % parts != 0 {
        return Err("FLAC residual partition does not divide block size".into());
    }
    let part_len = block_size / parts;
    if part_len < order {
        return Err("FLAC partition smaller than predictor order".into());
    }
    let mut out = Vec::with_capacity(block_size - order);
    for p in 0..parts {
        let count = if p == 0 { part_len - order } else { part_len };
        let k = br.read_u64(param_bits)?;
        if k == esc_param {
            let rbits = br.read_u64(5)? as u32;
            for _ in 0..count {
                out.push(if rbits == 0 { 0 } else { br.read_i64(rbits)? });
            }
        } else {
            let k32 = k as u32;
            for _ in 0..count {
                let q = br.read_unary_zeros()?;
                let r = br.read_u64(k32)?;
                let shifted = q.checked_shl(k32).ok_or("FLAC residual quotient overflow")?;
                let u = shifted | r;
                out.push(((u >> 1) as i64) ^ -((u & 1) as i64));
            }
        }
    }
    Ok(out)
}
