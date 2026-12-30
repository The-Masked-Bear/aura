//! Lossless 1-bit DSD / SACD compression & Sony DSF container I/O.
//!
//! Supports DSD64 (2.8224 MHz), DSD128 (5.6448 MHz), DSD256 (11.2896 MHz), and DSD512 (22.5792 MHz).
//! Compresses raw 1-bit PDM streams strictly bit-for-bit using a zero-dependency
//! Order-10 adaptive binary range coder (1024 context states) competed against raw bytes
//! and stereo XOR decorrelation (`L ^ R`).

use crate::bits::{read_u32_le, read_u64_le, read_varint, write_varint};
use crate::blake3;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

const MODE_RAW: u8 = 0;
const MODE_ARITH_O10: u8 = 1;
const MODE_ARITH_O10_XOR: u8 = 2;

/// Lossless planar DSD container (8 packed LSB-first DSD bits per byte, per Sony DSF).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DsdBuffer {
    /// 1-bit DSD sample rate in Hz (e.g., `2_822_400` for DSD64).
    pub sample_rate: u32,
    pub channels: Vec<Vec<u8>>,
    /// Exact total 1-bit samples per channel.
    pub total_bits: u64,
}

impl DsdBuffer {
    pub fn num_channels(&self) -> usize {
        self.channels.len()
    }

    pub fn raw_bytes_len(&self) -> u64 {
        self.channels.iter().map(|c| c.len() as u64).sum()
    }

    pub fn to_canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.raw_bytes_len() as usize);
        for ch in &self.channels {
            out.extend_from_slice(ch);
        }
        out
    }

    pub fn name(&self) -> &'static str {
        match self.sample_rate {
            2_822_400 => "DSD64 (2.8224 MHz)",
            5_644_800 => "DSD128 (5.6448 MHz)",
            11_289_600 => "DSD256 (11.2896 MHz)",
            22_579_200 => "DSD512 (22.5792 MHz)",
            _ => "DSD 1-bit PDM",
        }
    }
}

/// Textbook Witten-Neal-Cleary 32-bit E1/E2/E3 binary arithmetic encoder.
/// Strictly lossless and mathematically carry-safe for any stream length.
struct BinRangeEnc {
    low: u64,
    high: u64,
    pending: usize,
    out: Vec<u8>,
    cur_byte: u8,
    cur_bits: u8,
}

const AC_MAX: u64 = 0xFFFF_FFFF;
const AC_HALF: u64 = 1u64 << 31;
const AC_QUARTER: u64 = 1u64 << 30;
const AC_THREE_Q: u64 = 3u64 << 30;

impl BinRangeEnc {
    fn new(cap: usize) -> Self {
        Self {
            low: 0,
            high: AC_MAX,
            pending: 0,
            out: Vec::with_capacity(cap),
            cur_byte: 0,
            cur_bits: 0,
        }
    }

    #[inline]
    fn put_bit(&mut self, b: u8) {
        self.cur_byte = (self.cur_byte << 1) | (b & 1);
        self.cur_bits += 1;
        if self.cur_bits == 8 {
            self.out.push(self.cur_byte);
            self.cur_byte = 0;
            self.cur_bits = 0;
        }
    }

    #[inline]
    fn put_bit_plus_pending(&mut self, b: u8) {
        self.put_bit(b);
        let opp = b ^ 1;
        while self.pending > 0 {
            self.put_bit(opp);
            self.pending -= 1;
        }
    }

    #[inline]
    fn encode_bit(&mut self, bit: u8, prob_zero: u16) {
        let p = prob_zero.clamp(16, 4080) as u64;
        let range = self.high - self.low + 1;
        let split = self.low + ((range * p) >> 12);
        if bit == 0 {
            self.high = split - 1;
        } else {
            self.low = split;
        }
        loop {
            if self.high < AC_HALF {
                self.put_bit_plus_pending(0);
            } else if self.low >= AC_HALF {
                self.put_bit_plus_pending(1);
                self.low -= AC_HALF;
                self.high -= AC_HALF;
            } else if self.low >= AC_QUARTER && self.high < AC_THREE_Q {
                self.pending += 1;
                self.low -= AC_QUARTER;
                self.high -= AC_QUARTER;
            } else {
                break;
            }
            self.low <<= 1;
            self.high = (self.high << 1) | 1;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        self.pending += 1;
        if self.low < AC_QUARTER {
            self.put_bit_plus_pending(0);
        } else {
            self.put_bit_plus_pending(1);
        }
        if self.cur_bits > 0 {
            self.cur_byte <<= 8 - self.cur_bits;
            self.out.push(self.cur_byte);
        }
        self.out
    }
}

struct BinRangeDec<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_pos: u8,
    overrun_bits: usize,
    low: u64,
    high: u64,
    code: u64,
}

impl<'a> BinRangeDec<'a> {
    #[inline]
    fn next_bit(
        data: &[u8],
        byte_pos: &mut usize,
        bit_pos: &mut u8,
        overrun_bits: &mut usize,
    ) -> u64 {
        if *byte_pos >= data.len() {
            *overrun_bits = overrun_bits.saturating_add(1);
            return 0;
        }
        let b = ((data[*byte_pos] >> (7 - *bit_pos)) & 1) as u64;
        *bit_pos += 1;
        if *bit_pos == 8 {
            *bit_pos = 0;
            *byte_pos += 1;
        }
        b
    }

    fn new(data: &'a [u8]) -> Self {
        let mut byte_pos = 0usize;
        let mut bit_pos = 0u8;
        let mut overrun_bits = 0usize;
        let mut code = 0u64;
        for _ in 0..32 {
            code =
                (code << 1) | Self::next_bit(data, &mut byte_pos, &mut bit_pos, &mut overrun_bits);
        }
        Self {
            data,
            byte_pos,
            bit_pos,
            overrun_bits,
            low: 0,
            high: AC_MAX,
            code,
        }
    }

    #[inline]
    fn decode_bit(&mut self, prob_zero: u16) -> Result<u8, &'static str> {
        let p = prob_zero.clamp(16, 4080) as u64;
        let range = self.high - self.low + 1;
        let split = self.low + ((range * p) >> 12);
        let bit = if self.code < split {
            self.high = split - 1;
            0u8
        } else {
            self.low = split;
            1u8
        };
        loop {
            if self.high < AC_HALF {
                // nothing to subtract
            } else if self.low >= AC_HALF {
                self.low -= AC_HALF;
                self.high -= AC_HALF;
                self.code -= AC_HALF;
            } else if self.low >= AC_QUARTER && self.high < AC_THREE_Q {
                self.low -= AC_QUARTER;
                self.high -= AC_QUARTER;
                self.code -= AC_QUARTER;
            } else {
                break;
            }
            self.low <<= 1;
            self.high = (self.high << 1) | 1;
            let nb = Self::next_bit(
                self.data,
                &mut self.byte_pos,
                &mut self.bit_pos,
                &mut self.overrun_bits,
            );
            // BinRangeEnc::finish writes 32 flush bits; allow modest trailing zero padding (<= 128 bits)
            // while cutting off crafted truncated payloads immediately instead of zero-filling hundreds of MiB.
            if self.overrun_bits > 128 {
                return Err("truncated DSD1 arithmetic bitstream");
            }
            self.code = ((self.code << 1) | nb) & AC_MAX;
        }
        Ok(bit)
    }
}

/// Encode one DSD byte stream using a 10-bit context (1024 states) adaptive binary range coder.
fn encode_o10(bytes: &[u8]) -> Vec<u8> {
    let mut probs = [2048u16; 1024];
    let mut enc = BinRangeEnc::new(bytes.len() / 2 + 16);
    let mut ctx: usize = 0;

    for &b in bytes {
        for bit_idx in 0..8 {
            let bit = (b >> bit_idx) & 1; // LSB-first matching Sony DSF
            let p = probs[ctx];
            enc.encode_bit(bit, p);
            let target = if bit == 0 { 4096i32 } else { 0i32 };
            probs[ctx] = (p as i32 + ((target - p as i32) >> 5)).clamp(16, 4080) as u16;
            ctx = ((ctx << 1) | bit as usize) & 0x3FF;
        }
    }
    enc.finish()
}

fn decode_o10(data: &[u8], byte_len: usize) -> Result<Vec<u8>, &'static str> {
    // Reject absurd expansion ratios before allocating large output buffers.
    // Even pure all-zero DSD compresses to ~1 bit per ~100 bits via adaptive p=4080/4096 (~1:256 max practical).
    if byte_len > 1024 && (data.len() as u64).saturating_mul(1024) < byte_len as u64 {
        return Err("DSD1 arithmetic payload too small for declared output size");
    }
    let mut probs = [2048u16; 1024];
    let mut dec = BinRangeDec::new(data);
    let mut ctx: usize = 0;
    let mut out = vec![0u8; byte_len];

    for byte_slot in &mut out {
        let mut b = 0u8;
        for bit_idx in 0..8 {
            let p = probs[ctx];
            let bit = dec.decode_bit(p)?;
            b |= bit << bit_idx;
            let target = if bit == 0 { 4096i32 } else { 0i32 };
            probs[ctx] = (p as i32 + ((target - p as i32) >> 5)).clamp(16, 4080) as u16;
            ctx = ((ctx << 1) | bit as usize) & 0x3FF;
        }
        *byte_slot = b;
    }
    Ok(out)
}

/// Compress a `DsdBuffer` into a compact `DSD1` chunk payload with BLAKE3-256 verification.
pub fn encode_dsd_chunk(buf: &DsdBuffer) -> Vec<u8> {
    let ch_count = buf.num_channels();
    let ch_len = buf.channels.first().map_or(0, Vec::len);
    let digest = blake3::hash(&buf.to_canonical_bytes());

    let mut out = Vec::new();
    out.extend_from_slice(&buf.sample_rate.to_le_bytes());
    out.extend_from_slice(&(ch_count as u16).to_le_bytes());
    out.extend_from_slice(&buf.total_bits.to_le_bytes());
    out.extend_from_slice(&(ch_len as u64).to_le_bytes());
    out.extend_from_slice(&digest);

    // Choose best mode across whole chunk (for stereo, also compete L ^ R XOR decorrelation).
    let mut raw_payload = Vec::new();
    for ch in &buf.channels {
        raw_payload.extend_from_slice(ch);
    }

    let mut o10_parts = Vec::with_capacity(ch_count);
    for ch in &buf.channels {
        o10_parts.push(encode_o10(ch));
    }
    let o10_size: usize = o10_parts.iter().map(|p| p.len() + 4).sum();

    let mut best_mode = MODE_RAW;
    let mut best_size = raw_payload.len();
    let mut best_parts: Vec<Vec<u8>> = Vec::new();

    if o10_size < best_size {
        best_mode = MODE_ARITH_O10;
        best_size = o10_size;
        best_parts = o10_parts;
    }

    if ch_count == 2 {
        let xored: Vec<u8> = buf.channels[0]
            .iter()
            .zip(buf.channels[1].iter())
            .map(|(&a, &b)| a ^ b)
            .collect();
        let p0 = encode_o10(&buf.channels[0]);
        let p1 = encode_o10(&xored);
        let xor_size = p0.len() + p1.len() + 8;
        if xor_size < best_size {
            best_mode = MODE_ARITH_O10_XOR;
            best_parts = vec![p0, p1];
        }
    }

    out.push(best_mode);
    if best_mode == MODE_RAW {
        out.extend_from_slice(&raw_payload);
    } else {
        for part in &best_parts {
            write_varint(&mut out, part.len() as u64);
            out.extend_from_slice(part);
        }
    }
    out
}

/// Maximum channels accepted by the DSD1 chunk decoder.
pub const MAX_DSD_CHANNELS: usize = 64;
/// Maximum total decoded DSD byte output per `DSD1` chunk (`128 MiB` on WASM, `512 MiB` native).
pub const MAX_DSD_OUTPUT_BYTES: usize = if cfg!(target_arch = "wasm32") {
    128 * 1024 * 1024
} else {
    512 * 1024 * 1024
};

/// Decode and BLAKE3-verify a `DSD1` chunk payload back to exact 1-bit DSD bytes.
pub fn decode_dsd_chunk(data: &[u8]) -> Result<DsdBuffer, &'static str> {
    let mut pos = 0usize;
    let sample_rate = read_u32_le(data, &mut pos)?;
    if sample_rate == 0 {
        return Err("invalid DSD1 sample rate");
    }
    let ch_count = crate::bits::read_u16_le(data, &mut pos)? as usize;
    if !(1..=MAX_DSD_CHANNELS).contains(&ch_count) {
        return Err("DSD1 channel count out of range (must be 1..=64)");
    }
    let total_bits = read_u64_le(data, &mut pos)?;
    let ch_len_u64 = read_u64_le(data, &mut pos)?;
    let expected_ch_len_u64 = total_bits.div_ceil(8);
    if ch_len_u64 != expected_ch_len_u64 {
        return Err("DSD1 ch_len does not match ceil(total_bits / 8)");
    }
    let ch_len = usize::try_from(ch_len_u64).map_err(|_| "DSD1 channel length overflow")?;
    let total_out = ch_count
        .checked_mul(ch_len)
        .ok_or("DSD1 decoded byte length overflow")?;
    if total_out > MAX_DSD_OUTPUT_BYTES {
        return Err("DSD1 decoded output exceeds resource limit");
    }
    let digest_end = pos.checked_add(32).ok_or("DSD1 header offset overflow")?;
    if digest_end > data.len() {
        return Err("truncated DSD1 digest");
    }
    let mut expected = [0u8; 32];
    expected.copy_from_slice(&data[pos..digest_end]);
    pos = digest_end;
    if pos >= data.len() {
        return Err("truncated DSD1 mode");
    }
    let mode = data[pos];
    pos += 1;

    let mut channels = Vec::with_capacity(ch_count);
    match mode {
        MODE_RAW => {
            let payload_end = pos
                .checked_add(total_out)
                .ok_or("DSD1 raw payload offset overflow")?;
            if payload_end > data.len() {
                return Err("truncated raw DSD1 payload");
            }
            for _ in 0..ch_count {
                let end = pos
                    .checked_add(ch_len)
                    .ok_or("DSD1 raw channel offset overflow")?;
                channels.push(data[pos..end].to_vec());
                pos = end;
            }
        }
        MODE_ARITH_O10 | MODE_ARITH_O10_XOR => {
            if mode == MODE_ARITH_O10_XOR && ch_count != 2 {
                return Err("DSD1 XOR mode requires exactly 2 channels");
            }
            for _ in 0..ch_count {
                let len_u64 = read_varint(data, &mut pos)?;
                let len =
                    usize::try_from(len_u64).map_err(|_| "DSD1 arithmetic length overflow")?;
                let end = pos
                    .checked_add(len)
                    .ok_or("DSD1 arithmetic offset overflow")?;
                if end > data.len() {
                    return Err("truncated DSD1 arithmetic payload");
                }
                channels.push(decode_o10(&data[pos..end], ch_len)?);
                pos = end;
            }
            if mode == MODE_ARITH_O10_XOR {
                let ch0 = channels[0].clone();
                for (dst, &a) in channels[1].iter_mut().zip(ch0.iter()) {
                    *dst ^= a;
                }
            }
        }
        _ => return Err("unknown DSD1 compression mode"),
    }
    if pos != data.len() {
        return Err("trailing bytes in DSD1 payload");
    }

    let buf = DsdBuffer {
        sample_rate,
        channels,
        total_bits,
    };
    if blake3::hash(&buf.to_canonical_bytes()) != expected {
        return Err("DSD1 BLAKE3-256 verification failed");
    }
    Ok(buf)
}

/// Read a standard Sony `.dsf` file (DSD64..DSD512), rejecting malformed or truncated inputs.
pub fn read_dsf(path: &Path) -> Result<DsdBuffer, String> {
    const MAX_DSF_BYTES: u64 = 1024 * 1024 * 1024;
    let f = File::open(path).map_err(|e| format!("failed to open DSF {}: {e}", path.display()))?;
    let meta_len = f.metadata().map_err(|e| e.to_string())?.len();
    if meta_len > MAX_DSF_BYTES {
        return Err("DSF file exceeds resource limit".into());
    }
    let mut bytes = Vec::new();
    f.take(MAX_DSF_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed to read DSF {}: {e}", path.display()))?;
    if bytes.len() < 92 || &bytes[0..4] != b"DSD " || &bytes[28..32] != b"fmt " {
        return Err("not a valid Sony DSF file".into());
    }
    let dsd_chunk_size = u64::from_le_bytes(bytes[4..12].try_into().unwrap());
    let total_file_size = u64::from_le_bytes(bytes[12..20].try_into().unwrap());
    if dsd_chunk_size != 28 {
        return Err("invalid DSF header chunk size (expected 28)".into());
    }
    if total_file_size > bytes.len() as u64 {
        return Err("truncated DSF file (shorter than declared header file size)".into());
    }
    let fmt_chunk_size = u64::from_le_bytes(bytes[32..40].try_into().unwrap());
    let fmt_version = u32::from_le_bytes(bytes[40..44].try_into().unwrap());
    let fmt_id = u32::from_le_bytes(bytes[44..48].try_into().unwrap());
    if fmt_chunk_size != 52 || fmt_version != 1 || fmt_id != 0 {
        return Err("unsupported or malformed DSF fmt chunk".into());
    }
    let ch_count = u32::from_le_bytes(bytes[52..56].try_into().unwrap()) as usize;
    let sample_rate = u32::from_le_bytes(bytes[56..60].try_into().unwrap());
    let bits_per_sample = u32::from_le_bytes(bytes[60..64].try_into().unwrap());
    let total_bits = u64::from_le_bytes(bytes[64..72].try_into().unwrap());
    let block_size = u32::from_le_bytes(bytes[72..76].try_into().unwrap()) as usize;
    if &bytes[80..84] != b"data"
        || ch_count == 0
        || ch_count > 64
        || sample_rate == 0
        || bits_per_sample != 1
        || block_size == 0
        || block_size > 1_048_576
    {
        return Err("malformed DSF fmt/data header".into());
    }
    let data_chunk_bytes = u64::from_le_bytes(bytes[84..92].try_into().unwrap());
    if data_chunk_bytes < 12 {
        return Err("invalid DSF data chunk size (< 12)".into());
    }
    let sample_data_len_u64 = data_chunk_bytes - 12;
    let sample_data_len =
        usize::try_from(sample_data_len_u64).map_err(|_| "DSF data length overflow")?;
    let data_end = 92usize
        .checked_add(sample_data_len)
        .ok_or("DSF data offset overflow")?;
    if data_end > bytes.len() {
        return Err("truncated DSF data chunk (file ends before declared data length)".into());
    }
    let data = &bytes[92..data_end];
    let stride = ch_count
        .checked_mul(block_size)
        .ok_or("DSF block stride overflow")?;
    if data.len() % stride != 0 {
        return Err("truncated or misaligned DSF final channel block".into());
    }
    let num_blocks = data.len() / stride;
    let ch_byte_len_u64 = total_bits.div_ceil(8);
    let max_ch_bytes = num_blocks
        .checked_mul(block_size)
        .ok_or("DSF channel length overflow")?;
    let ch_byte_len = usize::try_from(ch_byte_len_u64).map_err(|_| "DSF sample count overflow")?;
    if ch_byte_len > max_ch_bytes {
        return Err("DSF sample count exceeds available data blocks".into());
    }
    let mut channels = vec![Vec::with_capacity(max_ch_bytes); ch_count];

    for b in 0..num_blocks {
        let base = b * stride;
        for (c, dst) in channels.iter_mut().enumerate() {
            let off = base + c * block_size;
            dst.extend_from_slice(&data[off..off + block_size]);
        }
    }
    for ch in &mut channels {
        ch.truncate(ch_byte_len);
    }
    Ok(DsdBuffer {
        sample_rate,
        channels,
        total_bits,
    })
}

/// Write a standard Sony `.dsf` file (4096-byte interleaved channel blocks, LSB-first).
pub fn write_dsf(path: &Path, buf: &DsdBuffer) -> Result<(), String> {
    use std::io::BufWriter;
    let ch_count = buf.num_channels();
    if ch_count == 0 || ch_count > MAX_DSD_CHANNELS {
        return Err("DSF channel count out of range".into());
    }
    let block_size = 4096usize;
    let ch_bytes = buf.channels.first().map_or(0, Vec::len);
    let num_blocks = ch_bytes.div_ceil(block_size);
    let sample_data_len = (num_blocks as u64)
        .checked_mul(ch_count as u64)
        .and_then(|v| v.checked_mul(block_size as u64))
        .ok_or("DSF sample data size overflow")?;
    let total_size = 92u64
        .checked_add(sample_data_len)
        .ok_or("DSF total file size overflow")?;
    let channel_type: u32 = match ch_count {
        1 => 1, // mono
        2 => 2, // stereo
        3 => 3, // 3 channels
        4 => 4, // quad
        5 => 6, // 5 channels
        6 => 7, // 5.1 channels
        _ => 2, // Sony DSF defines 1..=7; fall back cleanly for higher counts
    };

    let f =
        File::create(path).map_err(|e| format!("failed to create DSF {}: {e}", path.display()))?;
    let mut w = BufWriter::with_capacity(64 * 1024, f);
    let write_err = |e: std::io::Error| format!("failed to write DSF {}: {e}", path.display());

    // DSD chunk (28 bytes)
    w.write_all(b"DSD ").map_err(write_err)?;
    w.write_all(&28u64.to_le_bytes()).map_err(write_err)?;
    w.write_all(&total_size.to_le_bytes()).map_err(write_err)?;
    w.write_all(&0u64.to_le_bytes()).map_err(write_err)?; // no ID3v2 pointer

    // fmt chunk (52 bytes)
    w.write_all(b"fmt ").map_err(write_err)?;
    w.write_all(&52u64.to_le_bytes()).map_err(write_err)?;
    w.write_all(&1u32.to_le_bytes()).map_err(write_err)?; // format version
    w.write_all(&0u32.to_le_bytes()).map_err(write_err)?; // DSD raw
    w.write_all(&channel_type.to_le_bytes())
        .map_err(write_err)?;
    w.write_all(&(ch_count as u32).to_le_bytes())
        .map_err(write_err)?;
    w.write_all(&buf.sample_rate.to_le_bytes())
        .map_err(write_err)?;
    w.write_all(&1u32.to_le_bytes()).map_err(write_err)?; // 1 bit per sample
    w.write_all(&buf.total_bits.to_le_bytes())
        .map_err(write_err)?;
    w.write_all(&(block_size as u32).to_le_bytes())
        .map_err(write_err)?;
    w.write_all(&0u32.to_le_bytes()).map_err(write_err)?;

    // data chunk (12 + payload)
    w.write_all(b"data").map_err(write_err)?;
    w.write_all(&(12 + sample_data_len).to_le_bytes())
        .map_err(write_err)?;
    let zeros = [0u8; 4096];
    for b in 0..num_blocks {
        let off = b * block_size;
        for ch in &buf.channels {
            let end = (off + block_size).min(ch.len());
            if off < ch.len() {
                w.write_all(&ch[off..end]).map_err(write_err)?;
            }
            let pad = block_size - end.saturating_sub(off);
            if pad > 0 {
                w.write_all(&zeros[..pad]).map_err(write_err)?;
            }
        }
    }
    w.flush().map_err(write_err)
}

/// Generate a realistic 1-bit sigma-delta DSD64 test buffer (2nd-order noise-shaped sine).
pub fn generate_demo_dsd64(duration_secs: f64) -> DsdBuffer {
    let sr = 2_822_400u32;
    let total_bits = (sr as f64 * duration_secs) as u64;
    let n_bytes = total_bits.div_ceil(8) as usize;
    let mut l_bytes = vec![0u8; n_bytes];
    let mut r_bytes = vec![0u8; n_bytes];
    let (mut int1_l, mut int2_l) = (0.0f64, 0.0f64);
    let (mut int1_r, mut int2_r) = (0.0f64, 0.0f64);
    let (mut q_l, mut q_r) = (0.0f64, 0.0f64);
    let two_pi = std::f64::consts::TAU;

    for bit_i in 0..total_bits {
        let t = bit_i as f64 / sr as f64;
        let xl = 0.45 * (two_pi * 440.0 * t).sin() + 0.2 * (two_pi * 659.25 * t).sin();
        let xr = 0.45 * (two_pi * 440.0 * t + 0.08).sin() + 0.2 * (two_pi * 659.25 * t).sin();

        int1_l += xl - q_l;
        int2_l += int1_l - 1.5 * q_l;
        let bl = if int2_l >= 0.0 { 1u8 } else { 0u8 };
        q_l = if bl == 1 { 1.0 } else { -1.0 };

        int1_r += xr - q_r;
        int2_r += int1_r - 1.5 * q_r;
        let br = if int2_r >= 0.0 { 1u8 } else { 0u8 };
        q_r = if br == 1 { 1.0 } else { -1.0 };

        let byte_idx = (bit_i / 8) as usize;
        let shift = (bit_i % 8) as u8;
        l_bytes[byte_idx] |= bl << shift;
        r_bytes[byte_idx] |= br << shift;
    }

    DsdBuffer {
        sample_rate: sr,
        channels: vec![l_bytes, r_bytes],
        total_bits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsd64_lossless_roundtrip_and_compression() {
        let dsd = generate_demo_dsd64(0.05); // 141,120 bits per channel
        let raw = dsd.raw_bytes_len();
        let enc = encode_dsd_chunk(&dsd);
        let dec = decode_dsd_chunk(&enc).unwrap();
        assert_eq!(dec, dsd);
        assert!(
            (enc.len() as u64) < raw,
            "expected DSD64 compression ({} >= {})",
            enc.len(),
            raw
        );
    }
}
