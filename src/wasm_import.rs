//! Zero-dependency, 100% bit-exact lossless importers and magic-byte sniffing for WASM.
//!
//! Supported bit-exact lossless inputs (decoded purely in Rust with zero resampling):
//! - WAV / RF64 (`Int16`, `Int24`, `Int32`, `Float32`, `Float64`, `WAVE_FORMAT_EXTENSIBLE`)
//! - FLAC (`4`–`32`-bit, `1`–`8` ch, any sample rate; preserves `VORBIS_COMMENT` & `PICTURE` art)
//! - AIFF / AIFC (`NONE`, `sowt`, `fl32`, `fl64`)
//! - Sun / NeXT AU (`.au` / `.snd`)
//! - Sony DSF & DSDIFF (`.dff`) 1-bit lossless DSD64–DSD512
//!
//! Lossy/compressed browser formats (`MP3`, `M4A/AAC`, `OGG/Opus`, `WebM`, `WMA`, etc.) are
//! accurately identified by magic bytes so the JS host can decode them via Web Audio API and
//! wrap them into a genuine `.aura` container tagged honestly as `aura_source_lossless=false`.

use crate::container::{Artwork, Chapter, LyricLine, Metadata, RawMetaBlock};
use crate::dsd::DsdBuffer;
use crate::format::{AudioBuffer, ChannelLayout, SampleFormat};
use crate::metadata::{
    extract_metadata_with_sr, parse_flac_picture, parse_vorbis_comment_all, MetadataBundle,
};
use crate::wav::parse_wav;

/// Maximum input bytes accepted into WASM memory.
pub const MAX_IMPORT_BYTES: usize = 256 * 1024 * 1024;
/// Maximum decoded PCM output bytes allocated inside WASM.
pub const MAX_DECODED_BYTES: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SniffedFormat {
    Aura,
    Wav,
    Flac,
    Aiff,
    Au,
    Dsf,
    Dff,
    Mp3,
    M4aAac,
    Ogg,
    Webm,
    Wma,
    Unknown,
}

impl SniffedFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Aura => "AURA",
            Self::Wav => "WAV/RF64",
            Self::Flac => "FLAC",
            Self::Aiff => "AIFF",
            Self::Au => "AU/SND",
            Self::Dsf => "DSF",
            Self::Dff => "DSDIFF",
            Self::Mp3 => "MP3",
            Self::M4aAac => "M4A/AAC",
            Self::Ogg => "OGG/Opus",
            Self::Webm => "WebM/Matroska",
            Self::Wma => "WMA/ASF",
            Self::Unknown => "UNKNOWN",
        }
    }

    pub fn is_native_lossless(self) -> bool {
        matches!(
            self,
            Self::Wav | Self::Flac | Self::Aiff | Self::Au | Self::Dsf | Self::Dff
        )
    }
}

pub enum ImportedAudio {
    Pcm {
        buffer: AudioBuffer,
        metadata: Metadata,
        chapters: Vec<Chapter>,
        lyrics: Vec<LyricLine>,
        artwork: Option<Artwork>,
        raw_metadata: Vec<RawMetaBlock>,
        raw_truncated: bool,
        source_format: &'static str,
        source_label: String,
    },
    Dsd {
        buffer: DsdBuffer,
        metadata: Metadata,
        chapters: Vec<Chapter>,
        lyrics: Vec<LyricLine>,
        artwork: Option<Artwork>,
        raw_metadata: Vec<RawMetaBlock>,
        raw_truncated: bool,
        source_format: &'static str,
        source_label: String,
    },
}

/// Skip optional ID3v2 prefix tags (common on FLAC/MP3 files).
pub fn skip_id3v2_offset(bytes: &[u8]) -> usize {
    if bytes.len() >= 10
        && &bytes[0..3] == b"ID3"
        && bytes[6] < 0x80
        && bytes[7] < 0x80
        && bytes[8] < 0x80
        && bytes[9] < 0x80
    {
        let size = ((bytes[6] as usize) << 21)
            | ((bytes[7] as usize) << 14)
            | ((bytes[8] as usize) << 7)
            | (bytes[9] as usize);
        let footer = if (bytes[5] & 0x10) != 0 { 10 } else { 0 };
        let end = 10usize.saturating_add(size).saturating_add(footer);
        if end < bytes.len() {
            return end;
        }
    }
    0
}

/// Inspect file header magic bytes without trusting the file extension.
pub fn sniff_format(bytes: &[u8]) -> SniffedFormat {
    if bytes.len() >= 8 && &bytes[0..8] == b"AURA\x00\x01\x00\x00" {
        return SniffedFormat::Aura;
    }
    if bytes.len() >= 12
        && (&bytes[0..4] == b"RIFF" || &bytes[0..4] == b"RF64")
        && &bytes[8..12] == b"WAVE"
    {
        return SniffedFormat::Wav;
    }
    let off = skip_id3v2_offset(bytes);
    let body = &bytes[off..];
    if body.len() >= 4 && &body[0..4] == b"fLaC" {
        return SniffedFormat::Flac;
    }
    if bytes.len() >= 12
        && &bytes[0..4] == b"FORM"
        && (&bytes[8..12] == b"AIFF" || &bytes[8..12] == b"AIFC")
    {
        return SniffedFormat::Aiff;
    }
    if bytes.len() >= 24 && &bytes[0..4] == b".snd" {
        return SniffedFormat::Au;
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"DSD " {
        return SniffedFormat::Dsf;
    }
    if bytes.len() >= 16 && &bytes[0..4] == b"FRM8" && &bytes[12..16] == b"DSD " {
        return SniffedFormat::Dff;
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"OggS" {
        return SniffedFormat::Ogg;
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return SniffedFormat::M4aAac;
    }
    if bytes.len() >= 4 && bytes[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return SniffedFormat::Webm;
    }
    if bytes.len() >= 8 && bytes[0..4] == [0x30, 0x26, 0xB2, 0x75] {
        return SniffedFormat::Wma;
    }
    if (bytes.len() >= 3 && &bytes[0..3] == b"ID3")
        || (body.len() >= 2 && body[0] == 0xFF && (body[1] & 0xE0) == 0xE0)
    {
        return SniffedFormat::Mp3;
    }
    SniffedFormat::Unknown
}

/// Import any supported lossless/uncompressed audio byte slice into bit-exact `ImportedAudio`.
pub fn import_lossless_bytes(bytes: &[u8]) -> Result<ImportedAudio, String> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err("Source file exceeds 256 MiB browser WASM limit.".into());
    }
    match sniff_format(bytes) {
        SniffedFormat::Aura => Err("ALREADY_AURA".into()),
        SniffedFormat::Wav => {
            let buf = parse_wav(bytes)?;
            let bundle = extract_metadata_with_sr(bytes, buf.sample_rate);
            let label = format!(
                "WAV/RF64 {}-bit / {} Hz ({} ch)",
                buf.format.bits_per_sample(),
                buf.sample_rate,
                buf.num_channels()
            );
            Ok(ImportedAudio::Pcm {
                buffer: buf,
                metadata: bundle.metadata,
                chapters: bundle.chapters,
                lyrics: bundle.lyrics,
                artwork: bundle.artwork,
                raw_metadata: bundle.raw_metadata,
                raw_truncated: bundle.raw_truncated,
                source_format: "WAV",
                source_label: label,
            })
        }
        SniffedFormat::Flac => {
            let (buf, bundle, orig_bps) = decode_flac(bytes)?;
            let label = if orig_bps == buf.format.bits_per_sample() {
                format!(
                    "FLAC {}-bit / {} Hz ({} ch)",
                    orig_bps,
                    buf.sample_rate,
                    buf.num_channels()
                )
            } else {
                format!(
                    "FLAC {}-bit -> {}-bit lossless / {} Hz ({} ch)",
                    orig_bps,
                    buf.format.bits_per_sample(),
                    buf.sample_rate,
                    buf.num_channels()
                )
            };
            Ok(ImportedAudio::Pcm {
                buffer: buf,
                metadata: bundle.metadata,
                chapters: bundle.chapters,
                lyrics: bundle.lyrics,
                artwork: bundle.artwork,
                raw_metadata: bundle.raw_metadata,
                raw_truncated: bundle.raw_truncated,
                source_format: "FLAC",
                source_label: label,
            })
        }
        SniffedFormat::Aiff => {
            let (buf, orig_tag) = decode_aiff(bytes)?;
            let bundle = extract_metadata_with_sr(bytes, buf.sample_rate);
            let label = format!(
                "AIFF ({orig_tag}) {}-bit / {} Hz ({} ch)",
                buf.format.bits_per_sample(),
                buf.sample_rate,
                buf.num_channels()
            );
            Ok(ImportedAudio::Pcm {
                buffer: buf,
                metadata: bundle.metadata,
                chapters: bundle.chapters,
                lyrics: bundle.lyrics,
                artwork: bundle.artwork,
                raw_metadata: bundle.raw_metadata,
                raw_truncated: bundle.raw_truncated,
                source_format: "AIFF",
                source_label: label,
            })
        }
        SniffedFormat::Au => {
            let buf = decode_au(bytes)?;
            let bundle = extract_metadata_with_sr(bytes, buf.sample_rate);
            let label = format!(
                "AU/SND {}-bit / {} Hz ({} ch)",
                buf.format.bits_per_sample(),
                buf.sample_rate,
                buf.num_channels()
            );
            Ok(ImportedAudio::Pcm {
                buffer: buf,
                metadata: bundle.metadata,
                chapters: bundle.chapters,
                lyrics: bundle.lyrics,
                artwork: bundle.artwork,
                raw_metadata: bundle.raw_metadata,
                raw_truncated: bundle.raw_truncated,
                source_format: "AU",
                source_label: label,
            })
        }
        SniffedFormat::Dsf => {
            let buf = parse_dsf_bytes(bytes)?;
            let bundle = extract_metadata_with_sr(bytes, buf.sample_rate);
            let rate = buf.sample_rate / 44_100;
            let label = format!(
                "DSF DSD{rate} ({} Hz, {} ch 1-bit)",
                buf.sample_rate,
                buf.channels.len()
            );
            Ok(ImportedAudio::Dsd {
                buffer: buf,
                metadata: bundle.metadata,
                chapters: bundle.chapters,
                lyrics: bundle.lyrics,
                artwork: bundle.artwork,
                raw_metadata: bundle.raw_metadata,
                raw_truncated: bundle.raw_truncated,
                source_format: "DSF",
                source_label: label,
            })
        }
        SniffedFormat::Dff => {
            let buf = decode_dff(bytes)?;
            let bundle = extract_metadata_with_sr(bytes, buf.sample_rate);
            let rate = buf.sample_rate / 44_100;
            let label = format!(
                "DSDIFF DSD{rate} ({} Hz, {} ch 1-bit)",
                buf.sample_rate,
                buf.channels.len()
            );
            Ok(ImportedAudio::Dsd {
                buffer: buf,
                metadata: bundle.metadata,
                chapters: bundle.chapters,
                lyrics: bundle.lyrics,
                artwork: bundle.artwork,
                raw_metadata: bundle.raw_metadata,
                raw_truncated: bundle.raw_truncated,
                source_format: "DSDIFF",
                source_label: label,
            })
        }
        other => Err(format!("NEEDS_WEB_AUDIO:{}", other.label())),
    }
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u64,
    bits: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Self {
            data,
            pos,
            acc: 0,
            bits: 0,
        }
    }

    #[inline]
    fn fill(&mut self) {
        while self.bits <= 56 && self.pos < self.data.len() {
            self.acc = (self.acc << 8) | self.data[self.pos] as u64;
            self.pos += 1;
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
        let mask = (1u64 << n) - 1;
        let val = (self.acc >> shift) & mask;
        self.bits -= n;
        self.acc &= if self.bits == 0 {
            0
        } else {
            (1u64 << self.bits) - 1
        };
        Ok(val)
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
            let lz = valid.leading_zeros();
            if lz < self.bits {
                count += lz as u64;
                self.bits -= lz + 1;
                self.acc &= if self.bits == 0 {
                    0
                } else {
                    (1u64 << self.bits) - 1
                };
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
        self.acc &= if self.bits == 0 {
            0
        } else {
            (1u64 << self.bits) - 1
        };
    }

    fn byte_pos(&self) -> usize {
        self.pos - (self.bits / 8) as usize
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

fn decode_flac(bytes: &[u8]) -> Result<(AudioBuffer, MetadataBundle, u16), String> {
    let orig_bytes = bytes;
    let base = skip_id3v2_offset(bytes);
    let bytes = bytes.get(base..).ok_or("Invalid FLAC offset after ID3v2")?;
    if bytes.len() < 42 || &bytes[0..4] != b"fLaC" {
        return Err("Invalid FLAC header".into());
    }
    let mut pos = 4usize;
    let mut sample_rate = 0u32;
    let mut channels = 0usize;
    let mut bps = 0u16;
    let mut total_samples = 0u64;
    let mut streaminfo_seen = false;
    let mut fallback_bundle = MetadataBundle::default();

    loop {
        if pos + 4 > bytes.len() {
            return Err("Truncated FLAC metadata block header".into());
        }
        let is_last = (bytes[pos] & 0x80) != 0;
        let btype = bytes[pos] & 0x7F;
        let blen = ((bytes[pos + 1] as usize) << 16)
            | ((bytes[pos + 2] as usize) << 8)
            | (bytes[pos + 3] as usize);
        pos += 4;
        let end = pos
            .checked_add(blen)
            .ok_or("FLAC metadata block overflow")?;
        if end > bytes.len() {
            return Err("Truncated FLAC metadata block payload".into());
        }
        let blk = &bytes[pos..end];
        pos = end;

        match btype {
            0 => {
                if blk.len() < 34 {
                    return Err("Invalid FLAC STREAMINFO length".into());
                }
                sample_rate =
                    ((blk[10] as u32) << 12) | ((blk[11] as u32) << 4) | ((blk[12] as u32) >> 4);
                channels = (((blk[12] >> 1) & 0x07) + 1) as usize;
                bps = ((((blk[12] & 0x01) as u16) << 4) | ((blk[13] >> 4) as u16)) + 1;
                total_samples = (((blk[13] & 0x0F) as u64) << 32)
                    | ((blk[14] as u64) << 24)
                    | ((blk[15] as u64) << 16)
                    | ((blk[16] as u64) << 8)
                    | (blk[17] as u64);
                streaminfo_seen = true;
            }
            4 => parse_vorbis_comment_all(blk, &mut fallback_bundle, sample_rate),
            6 => {
                if let Some((ptype, art)) = parse_flac_picture(blk) {
                    fallback_bundle.set_artwork(art, ptype == 3);
                }
            }
            _ => {}
        }
        if is_last {
            break;
        }
    }

    if !streaminfo_seen
        || sample_rate == 0
        || !(1..=8).contains(&channels)
        || !(4..=32).contains(&bps)
    {
        return Err("Unsupported or invalid FLAC STREAMINFO parameters".into());
    }

    let bundle = {
        let extracted = extract_metadata_with_sr(orig_bytes, sample_rate);
        if extracted.is_empty() {
            fallback_bundle
        } else {
            extracted
        }
    };

    let (target_fmt, shift_left) = if bps <= 16 {
        (SampleFormat::Int16, 16 - bps)
    } else if bps <= 24 {
        (SampleFormat::Int24, 24 - bps)
    } else {
        (SampleFormat::Int32, 32 - bps)
    };
    let target_bps = target_fmt.bits_per_sample();

    if total_samples > 0 {
        let est = (total_samples as usize)
            .checked_mul(channels)
            .and_then(|v| v.checked_mul(target_fmt.bytes_per_sample()));
        if est.map_or(true, |v| v > MAX_DECODED_BYTES) {
            return Err("Decoded FLAC exceeds 512 MiB WASM memory limit".into());
        }
    }

    let cap = if total_samples > 0 && total_samples < 50_000_000 {
        total_samples as usize
    } else {
        0
    };
    let mut planar = vec![Vec::<i64>::with_capacity(cap); channels];
    let mut decoded_frames = 0usize;
    let mut br = BitReader::new(bytes, pos);

    while br.byte_pos() + 2 <= bytes.len() {
        let bp = br.byte_pos();
        if total_samples == 0 && decoded_frames > 0 {
            let rem = &bytes[bp..];
            if (rem.len() == 128 && rem.starts_with(b"TAG")) || rem.starts_with(b"APETAGEX") {
                break;
            }
        }
        let sync = br.read_u64(14)?;
        if sync != 0x3FFE {
            return Err(format!(
                "FLAC frame sync mismatch at byte {}",
                br.byte_pos()
            ));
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
        if sr_code == 12 {
            let _ = br.read_u64(8)?;
        } else if sr_code == 13 || sr_code == 14 {
            let _ = br.read_u64(16)?;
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
                "FLAC frame bit depth ({frame_bps}) exceeds stream depth ({target_bps})"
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

        let new_bytes = decoded_frames
            .checked_add(block_size)
            .and_then(|f| f.checked_mul(channels))
            .and_then(|v| v.checked_mul(target_fmt.bytes_per_sample()))
            .ok_or("FLAC output size overflow")?;
        if new_bytes > MAX_DECODED_BYTES {
            return Err("Decoded FLAC exceeds 512 MiB WASM memory limit".into());
        }

        let mut subs: Vec<Vec<i64>> = Vec::with_capacity(channels);
        for c in 0..channels {
            let sub_bps = match ch_assign {
                8 if c == 1 => frame_bps + 1,
                9 if c == 0 => frame_bps + 1,
                10 if c == 1 => frame_bps + 1,
                _ => frame_bps,
            };
            subs.push(decode_flac_subframe(&mut br, block_size, sub_bps)?);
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

        let frame_shift = if frame_bps == bps {
            shift_left
        } else {
            target_bps - frame_bps
        };
        for c in 0..channels {
            let dst = &mut planar[c];
            if frame_shift == 0 {
                dst.extend_from_slice(&subs[c]);
            } else {
                for &s in &subs[c] {
                    dst.push(s << frame_shift);
                }
            }
        }
        decoded_frames += block_size;
        if total_samples > 0 && decoded_frames >= total_samples as usize {
            break;
        }
    }

    if decoded_frames == 0 {
        return Err("FLAC contains no audio frames".into());
    }
    if total_samples > 0 && decoded_frames != total_samples as usize {
        return Err(format!(
            "FLAC frame count mismatch: expected {total_samples}, decoded {decoded_frames}"
        ));
    }

    let layout = ChannelLayout::infer(channels as u16);
    let buf = AudioBuffer::new(sample_rate, target_fmt, layout, planar);
    Ok((buf, bundle, bps))
}

fn decode_flac_subframe(
    br: &mut BitReader<'_>,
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
        let res = decode_flac_residual(br, block_size, order)?;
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
            return Err("FLAC invalid LPC coefficient precision".into());
        }
        let qlp_shift = br.read_i64(5)? as i32;
        if qlp_shift < 0 {
            return Err("FLAC negative LPC shift not supported".into());
        }
        let mut coeffs = Vec::with_capacity(order);
        for _ in 0..order {
            coeffs.push(br.read_i64(qlp_prec)? as i128);
        }
        let res = decode_flac_residual(br, block_size, order)?;
        for (i, r) in res.into_iter().enumerate() {
            let idx = order + i;
            let mut sum = 0i128;
            for (j, &c) in coeffs.iter().enumerate() {
                sum += c * v[idx - 1 - j] as i128;
            }
            v.push(((sum >> qlp_shift) + r as i128) as i64);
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

fn decode_flac_residual(
    br: &mut BitReader<'_>,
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
    let total_res = block_size - order;
    let mut out = Vec::with_capacity(total_res);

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
                let u = q
                    .checked_shl(k32)
                    .ok_or("FLAC Rice residual shift overflow")?
                    | r;
                let s = ((u >> 1) as i64) ^ -((u & 1) as i64);
                out.push(s);
            }
        }
    }
    Ok(out)
}

fn parse_f80_be(b: &[u8]) -> f64 {
    let sign = if (b[0] & 0x80) != 0 { -1.0 } else { 1.0 };
    let exp = (((b[0] & 0x7F) as i32) << 8) | (b[1] as i32);
    let mant = u64::from_be_bytes(b[2..10].try_into().unwrap());
    if (exp == 0 && mant == 0) || exp == 0x7FFF {
        return 0.0;
    }
    sign * (mant as f64) * 2.0f64.powi(exp - 16383 - 63)
}

fn decode_aiff(bytes: &[u8]) -> Result<(AudioBuffer, String), String> {
    if bytes.len() < 12 || &bytes[0..4] != b"FORM" {
        return Err("Invalid AIFF header".into());
    }
    let is_aifc = &bytes[8..12] == b"AIFC";
    if &bytes[8..12] != b"AIFF" && !is_aifc {
        return Err("Not an AIFF/AIFC file".into());
    }
    let mut pos = 12usize;
    let mut channels = 0usize;
    let mut num_frames = 0usize;
    let mut bits = 0u16;
    let mut sample_rate = 0u32;
    let mut comp = *b"NONE";
    let mut ssnd: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let sz = u32::from_be_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        let end = pos.checked_add(sz).ok_or("AIFF chunk size overflow")?;
        if end > bytes.len() {
            return Err("Truncated AIFF chunk".into());
        }
        let chunk = &bytes[pos..end];
        if id == b"COMM" {
            if channels != 0 {
                return Err("Duplicate AIFF COMM chunk".into());
            }
            if chunk.len() < 18 {
                return Err("Truncated AIFF COMM chunk".into());
            }
            channels = u16::from_be_bytes(chunk[0..2].try_into().unwrap()) as usize;
            num_frames = u32::from_be_bytes(chunk[2..6].try_into().unwrap()) as usize;
            bits = u16::from_be_bytes(chunk[6..8].try_into().unwrap());
            let sr_f = parse_f80_be(&chunk[8..18]).round();
            if !sr_f.is_finite() || sr_f <= 0.0 || sr_f > u32::MAX as f64 {
                return Err("Invalid AIFF sample rate".into());
            }
            sample_rate = sr_f as u32;
            if is_aifc {
                if chunk.len() < 22 {
                    return Err("Truncated AIFC compression type".into());
                }
                comp.copy_from_slice(&chunk[18..22]);
            }
        } else if id == b"SSND" {
            if ssnd.is_some() {
                return Err("Duplicate AIFF SSND chunk".into());
            }
            if chunk.len() < 8 {
                return Err("Truncated AIFF SSND chunk".into());
            }
            let offset = u32::from_be_bytes(chunk[0..4].try_into().unwrap()) as usize;
            let start = 8usize
                .checked_add(offset)
                .ok_or("AIFF SSND offset overflow")?;
            if start > chunk.len() {
                return Err("Invalid AIFF SSND offset".into());
            }
            ssnd = Some(&chunk[start..]);
        }
        pos = end.saturating_add(sz & 1);
    }

    if channels == 0 || channels > 64 || sample_rate == 0 {
        return Err("Invalid AIFF channel count or sample rate".into());
    }
    let data = ssnd.ok_or("AIFF missing SSND audio chunk")?;
    let (fmt, be) = match (&comp, bits) {
        (b"NONE", 16) | (b"twos", 16) => (SampleFormat::Int16, true),
        (b"NONE", 24) | (b"twos", 24) => (SampleFormat::Int24, true),
        (b"NONE", 32) | (b"twos", 32) => (SampleFormat::Int32, true),
        (b"sowt", 16) => (SampleFormat::Int16, false),
        (b"sowt", 24) => (SampleFormat::Int24, false),
        (b"sowt", 32) => (SampleFormat::Int32, false),
        (b"fl32", 32) | (b"FL32", 32) => (SampleFormat::Float32, true),
        (b"fl64", 64) | (b"FL64", 64) => (SampleFormat::Float64, true),
        _ => {
            let tag = String::from_utf8_lossy(&comp);
            return Err(format!(
                "Unsupported AIFF/AIFC compression '{tag}' ({bits}-bit)."
            ));
        }
    };
    let bps = fmt.bytes_per_sample();
    let total_bytes = num_frames
        .checked_mul(channels)
        .and_then(|v| v.checked_mul(bps))
        .ok_or("AIFF decoded size overflow")?;
    if total_bytes > MAX_DECODED_BYTES || total_bytes > data.len() {
        return Err("AIFF audio payload truncated or exceeds memory limit".into());
    }
    let mut planar = vec![Vec::with_capacity(num_frames); channels];
    let mut p = 0usize;
    for _ in 0..num_frames {
        for ch in &mut planar {
            let val = match (fmt, be) {
                (SampleFormat::Int16, true) => i16::from_be_bytes([data[p], data[p + 1]]) as i64,
                (SampleFormat::Int16, false) => i16::from_le_bytes([data[p], data[p + 1]]) as i64,
                (SampleFormat::Int24, true) => {
                    (((data[p] as i32) << 24
                        | (data[p + 1] as i32) << 16
                        | (data[p + 2] as i32) << 8)
                        >> 8) as i64
                }
                (SampleFormat::Int24, false) => {
                    (((data[p + 2] as i32) << 24
                        | (data[p + 1] as i32) << 16
                        | (data[p] as i32) << 8)
                        >> 8) as i64
                }
                (SampleFormat::Int32, true) => {
                    i32::from_be_bytes(data[p..p + 4].try_into().unwrap()) as i64
                }
                (SampleFormat::Int32, false) => {
                    i32::from_le_bytes(data[p..p + 4].try_into().unwrap()) as i64
                }
                (SampleFormat::Float32, _) => {
                    u32::from_be_bytes(data[p..p + 4].try_into().unwrap()) as u64 as i64
                }
                (SampleFormat::Float64, _) => {
                    u64::from_be_bytes(data[p..p + 8].try_into().unwrap()) as i64
                }
            };
            ch.push(val);
            p += bps;
        }
    }
    let tag = String::from_utf8_lossy(&comp).to_string();
    Ok((
        AudioBuffer::new(
            sample_rate,
            fmt,
            ChannelLayout::infer(channels as u16),
            planar,
        ),
        tag,
    ))
}

fn decode_au(bytes: &[u8]) -> Result<AudioBuffer, String> {
    if bytes.len() < 24 || &bytes[0..4] != b".snd" {
        return Err("Invalid AU/SND header".into());
    }
    let data_offset = u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let data_size = u32::from_be_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let encoding = u32::from_be_bytes(bytes[12..16].try_into().unwrap());
    let sample_rate = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let channels = u32::from_be_bytes(bytes[20..24].try_into().unwrap()) as usize;

    if data_offset < 24
        || data_offset > bytes.len()
        || channels == 0
        || channels > 64
        || sample_rate == 0
    {
        return Err("Invalid AU header bounds".into());
    }
    let fmt = match encoding {
        3 => SampleFormat::Int16,
        4 => SampleFormat::Int24,
        5 => SampleFormat::Int32,
        6 => SampleFormat::Float32,
        7 => SampleFormat::Float64,
        _ => return Err(format!("Unsupported AU encoding {encoding}.")),
    };
    let end = if data_size == 0xFFFF_FFFF {
        bytes.len()
    } else {
        let e = data_offset
            .checked_add(data_size)
            .ok_or("AU size overflow")?;
        if e > bytes.len() {
            return Err("Truncated AU audio payload".into());
        }
        e
    };
    let data = &bytes[data_offset..end];
    let bps = fmt.bytes_per_sample();
    let frame_bytes = channels.checked_mul(bps).ok_or("AU frame size overflow")?;
    if data.len() % frame_bytes != 0 || data.len() > MAX_DECODED_BYTES {
        return Err("AU data size invalid or exceeds memory limit".into());
    }
    let num_frames = data.len() / frame_bytes;
    let mut planar = vec![Vec::with_capacity(num_frames); channels];
    let mut p = 0usize;
    for _ in 0..num_frames {
        for ch in &mut planar {
            let val = match fmt {
                SampleFormat::Int16 => i16::from_be_bytes([data[p], data[p + 1]]) as i64,
                SampleFormat::Int24 => {
                    (((data[p] as i32) << 24
                        | (data[p + 1] as i32) << 16
                        | (data[p + 2] as i32) << 8)
                        >> 8) as i64
                }
                SampleFormat::Int32 => {
                    i32::from_be_bytes(data[p..p + 4].try_into().unwrap()) as i64
                }
                SampleFormat::Float32 => {
                    u32::from_be_bytes(data[p..p + 4].try_into().unwrap()) as u64 as i64
                }
                SampleFormat::Float64 => {
                    u64::from_be_bytes(data[p..p + 8].try_into().unwrap()) as i64
                }
            };
            ch.push(val);
            p += bps;
        }
    }
    Ok(AudioBuffer::new(
        sample_rate,
        fmt,
        ChannelLayout::infer(channels as u16),
        planar,
    ))
}

fn parse_dsf_bytes(bytes: &[u8]) -> Result<DsdBuffer, String> {
    if bytes.len() < 92 || &bytes[0..4] != b"DSD " || &bytes[28..32] != b"fmt " {
        return Err("Invalid DSF header".into());
    }
    let dsd_chunk_size = u64::from_le_bytes(bytes[4..12].try_into().unwrap());
    let total_file_size = u64::from_le_bytes(bytes[12..20].try_into().unwrap());
    if dsd_chunk_size != 28 {
        return Err("Invalid DSF DSD chunk size (expected 28)".into());
    }
    if total_file_size > bytes.len() as u64 {
        return Err("Truncated DSF file".into());
    }
    let fmt_size_u64 = u64::from_le_bytes(bytes[32..40].try_into().unwrap());
    let fmt_ver = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
    let fmt_id = u32::from_le_bytes(bytes[44..48].try_into().unwrap());
    if fmt_size_u64 != 52 || fmt_ver != 1 || fmt_id != 0 {
        return Err("Unsupported or malformed DSF fmt chunk".into());
    }
    let ch_count = u32::from_le_bytes(bytes[52..56].try_into().unwrap()) as usize;
    let sample_rate = u32::from_le_bytes(bytes[56..60].try_into().unwrap());
    let bps = u32::from_le_bytes(bytes[60..64].try_into().unwrap());
    let total_bits = u64::from_le_bytes(bytes[64..72].try_into().unwrap());
    let block_size = u32::from_le_bytes(bytes[72..76].try_into().unwrap()) as usize;
    if !(1..=64).contains(&ch_count)
        || sample_rate == 0
        || bps != 1
        || block_size == 0
        || block_size > 16 * 1024 * 1024
    {
        return Err("Invalid DSF fmt parameters".into());
    }
    let d_off = 28usize + 52usize;
    if d_off + 12 > bytes.len() || &bytes[d_off..d_off + 4] != b"data" {
        return Err("Missing DSF data chunk".into());
    }
    let data_chunk_bytes = u64::from_le_bytes(bytes[d_off + 4..d_off + 12].try_into().unwrap());
    if data_chunk_bytes < 12 {
        return Err("Invalid DSF data chunk size (< 12)".into());
    }
    let data_bytes = usize::try_from(data_chunk_bytes - 12).map_err(|_| "DSF data overflow")?;
    let audio_start = d_off + 12;
    if audio_start
        .checked_add(data_bytes)
        .map_or(true, |e| e > bytes.len())
    {
        return Err("Truncated DSF audio data".into());
    }
    let ch_len = usize::try_from(total_bits.div_ceil(8)).map_err(|_| "DSF length overflow")?;
    let out_bytes = ch_count.checked_mul(ch_len).ok_or("DSF output overflow")?;
    if out_bytes > MAX_DECODED_BYTES {
        return Err("DSF exceeds memory limit".into());
    }
    let stride = block_size
        .checked_mul(ch_count)
        .ok_or("DSF block stride overflow")?;
    if data_bytes % stride != 0 {
        return Err("Truncated or misaligned DSF final channel block".into());
    }
    let blocks = data_bytes / stride;
    let max_ch_bytes = blocks
        .checked_mul(block_size)
        .ok_or("DSF channel length overflow")?;
    if ch_len > max_ch_bytes {
        return Err("DSF sample count exceeds available data blocks".into());
    }
    let mut channels = vec![vec![0u8; ch_len]; ch_count];
    for b in 0..blocks {
        for (c, ch_buf) in channels.iter_mut().enumerate().take(ch_count) {
            let src_start = audio_start + b * stride + c * block_size;
            let dst_start = b * block_size;
            if dst_start >= ch_len {
                break;
            }
            let copy_len = block_size.min(ch_len - dst_start);
            ch_buf[dst_start..dst_start + copy_len]
                .copy_from_slice(&bytes[src_start..src_start + copy_len]);
        }
    }
    Ok(DsdBuffer {
        sample_rate,
        channels,
        total_bits,
    })
}

fn decode_dff(bytes: &[u8]) -> Result<DsdBuffer, String> {
    if bytes.len() < 16 || &bytes[0..4] != b"FRM8" || &bytes[12..16] != b"DSD " {
        return Err("Invalid DSDIFF (.dff) header".into());
    }
    let mut pos = 16usize;
    let mut sample_rate = 0u32;
    let mut channels = 0usize;
    let mut comp = *b"DSD ";
    let mut dsd_slice: Option<&[u8]> = None;

    while pos + 12 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let sz_u64 = u64::from_be_bytes(bytes[pos + 4..pos + 12].try_into().unwrap());
        let sz = usize::try_from(sz_u64).map_err(|_| "DFF chunk length overflow")?;
        pos += 12;
        let end = pos.checked_add(sz).ok_or("DFF chunk overflow")?;
        if end > bytes.len() {
            return Err("Truncated DFF chunk".into());
        }
        let chunk = &bytes[pos..end];
        if id == b"PROP" && chunk.len() >= 4 && &chunk[0..4] == b"SND " {
            let mut sp = 4usize;
            while sp + 12 <= chunk.len() {
                let sid = &chunk[sp..sp + 4];
                let ssz_u64 = u64::from_be_bytes(chunk[sp + 4..sp + 12].try_into().unwrap());
                let ssz =
                    usize::try_from(ssz_u64).map_err(|_| "DFF PROP sub-chunk length overflow")?;
                sp += 12;
                let send = sp.checked_add(ssz).ok_or("DFF PROP overflow")?;
                if send > chunk.len() {
                    return Err("Truncated DFF PROP sub-chunk".into());
                }
                let sub = &chunk[sp..send];
                if sid == b"FS  " && sub.len() >= 4 {
                    sample_rate = u32::from_be_bytes(sub[0..4].try_into().unwrap());
                } else if sid == b"CHNL" && sub.len() >= 2 {
                    channels = u16::from_be_bytes(sub[0..2].try_into().unwrap()) as usize;
                } else if sid == b"CMPR" && sub.len() >= 4 {
                    comp.copy_from_slice(&sub[0..4]);
                }
                sp = send.saturating_add(ssz & 1);
            }
        } else if id == b"DSD " {
            if dsd_slice.is_some() {
                return Err("Duplicate DFF DSD audio chunk".into());
            }
            dsd_slice = Some(chunk);
        } else if id == b"DST " {
            return Err("Compressed DST inside .dff is not supported.".into());
        }
        pos = end.saturating_add(sz & 1);
    }

    if &comp != b"DSD " {
        return Err("Only uncompressed 1-bit DSD inside .dff is supported.".into());
    }
    if !(1..=64).contains(&channels) || sample_rate == 0 {
        return Err("Invalid DFF channel count or sample rate".into());
    }
    let data = dsd_slice.ok_or("DFF missing DSD audio chunk")?;
    if data.len() > MAX_DECODED_BYTES || data.len() % channels != 0 {
        return Err("DFF audio payload invalid or exceeds memory limit".into());
    }
    let ch_len = data.len() / channels;
    let mut planar = vec![vec![0u8; ch_len]; channels];
    for f in 0..ch_len {
        for (c, ch_buf) in planar.iter_mut().enumerate().take(channels) {
            ch_buf[f] = data[f * channels + c].reverse_bits();
        }
    }
    Ok(DsdBuffer {
        sample_rate,
        channels: planar,
        total_bits: (ch_len as u64) * 8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicate_aiff_and_dff_chunks_and_truncation() {
        // AIFF with duplicate COMM chunk
        let mut aiff = Vec::from(&b"FORM\x00\x00\x00\x00AIFF"[..]);
        for _ in 0..2 {
            aiff.extend_from_slice(b"COMM");
            aiff.extend_from_slice(&18u32.to_be_bytes());
            aiff.extend_from_slice(&2u16.to_be_bytes());
            aiff.extend_from_slice(&1u32.to_be_bytes());
            aiff.extend_from_slice(&16u16.to_be_bytes());
            aiff.extend_from_slice(&[0x40, 0x0E, 0xBB, 0x80, 0, 0, 0, 0, 0, 0]);
            // 48000 Hz f80
        }
        aiff.extend_from_slice(b"SSND");
        aiff.extend_from_slice(&12u32.to_be_bytes());
        aiff.extend_from_slice(&0u32.to_be_bytes());
        aiff.extend_from_slice(&0u32.to_be_bytes());
        aiff.extend_from_slice(&[0u8; 4]);
        let sz = (aiff.len() - 8) as u32;
        aiff[4..8].copy_from_slice(&sz.to_be_bytes());
        assert!(decode_aiff(&aiff).is_err());

        // DFF with truncated PROP sub-chunk
        let mut dff = Vec::from(&b"FRM8\x00\x00\x00\x00\x00\x00\x00\x00DSD "[..]);
        let prop_body = b"SND FS  \x00\x00\x00\x00\x00\x00\x00\xFF\x00"; // claims 255 bytes
        dff.extend_from_slice(b"PROP");
        dff.extend_from_slice(&(prop_body.len() as u64).to_be_bytes());
        dff.extend_from_slice(prop_body);
        let dff_sz = (dff.len() - 12) as u64;
        dff[4..12].copy_from_slice(&dff_sz.to_be_bytes());
        assert!(decode_dff(&dff).is_err());

        // DFF with duplicate DSD chunk
        let mut dff2 = Vec::from(&b"FRM8\x00\x00\x00\x00\x00\x00\x00\x00DSD "[..]);
        let mut prop = Vec::from(&b"SND "[..]);
        prop.extend_from_slice(b"FS  ");
        prop.extend_from_slice(&4u64.to_be_bytes());
        prop.extend_from_slice(&2_822_400u32.to_be_bytes());
        prop.extend_from_slice(b"CHNL");
        prop.extend_from_slice(&2u64.to_be_bytes());
        prop.extend_from_slice(&1u16.to_be_bytes());
        prop.extend_from_slice(b"CMPR");
        prop.extend_from_slice(&4u64.to_be_bytes());
        prop.extend_from_slice(b"DSD ");
        dff2.extend_from_slice(b"PROP");
        dff2.extend_from_slice(&(prop.len() as u64).to_be_bytes());
        dff2.extend_from_slice(&prop);
        for _ in 0..2 {
            dff2.extend_from_slice(b"DSD ");
            dff2.extend_from_slice(&4u64.to_be_bytes());
            dff2.extend_from_slice(&[0x69; 4]);
        }
        let dff2_sz = (dff2.len() - 12) as u64;
        dff2[4..12].copy_from_slice(&dff2_sz.to_be_bytes());
        assert!(decode_dff(&dff2).is_err());
    }
}
