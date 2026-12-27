//! Context-modeled 32-bit byte-renormalized rANS entropy coder for integer residuals.
//!
//! Combines sub-exponential hybrid tokenization (exact symbols 0..15 + 2 sub-buckets per octave)
//! with raw bypass extra bits, plus direct competition against partitioned Golomb-Rice
//! so both long music frames and tiny low-latency blocks achieve near-Shannon-optimal bitrate.

use crate::bits::{
    read_u32_le, read_varint, write_varint, zigzag_decode, zigzag_encode, BitReader, BitWriter,
};

const PROB_BITS: u32 = 12;
const PROB_SCALE: u32 = 1 << PROB_BITS; // 4096
const RANS_L: u32 = 1 << 23; // 8,388,608 — strictly overflow-free for byte-renorm u32 state
const MAX_SYMS: usize = 256; // covers full u64 zigzag range with 4 sub-buckets/octave

const ENTROPY_RAW_LE: u8 = 0;
const ENTROPY_RANS: u8 = 1;
const ENTROPY_RICE: u8 = 2;

/// Map unsigned integer `u` to `(token, extra_bits, nbits)`.
/// Exact tokens `0..15`, then 4 sub-buckets per octave (`msb >= 4`) for near-exact
/// modeling of both Laplacian and Gaussian audio residual tails.
#[inline]
pub fn tokenize(u: u64) -> (u8, u64, u32) {
    if u < 16 {
        (u as u8, 0, 0)
    } else {
        let msb = 63 - u.leading_zeros(); // >= 4
        let sub = (u >> (msb - 2)) & 0b11;
        let token = 16 + ((msb - 4) * 4 + sub as u32) as u8;
        let nbits = msb - 2;
        let extra = if nbits > 0 {
            u & ((1u64 << nbits) - 1)
        } else {
            0
        };
        (token, extra, nbits)
    }
}

/// Reconstruct unsigned integer `u` from `(token, extra_bits)`.
#[inline]
pub fn detokenize_nbits(token: u8) -> u32 {
    if token < 16 {
        0
    } else {
        let t = (token - 16) as u32;
        let msb = 4 + (t >> 2);
        msb - 2
    }
}

#[inline]
pub fn detokenize(token: u8, extra_bits: u64) -> Result<u64, &'static str> {
    if token < 16 {
        Ok(token as u64)
    } else if (token as usize) < MAX_SYMS {
        let t = (token - 16) as u32;
        let msb = 4 + (t >> 2);
        let sub = (t & 0b11) as u64;
        if msb > 63 {
            return Err("invalid rANS token exponent");
        }
        Ok((1u64 << msb) | (sub << (msb - 2)) | extra_bits)
    } else {
        Err("invalid rANS token")
    }
}

/// Normalize symbol counts into integer frequencies summing strictly to `PROB_SCALE` (4096).
/// Every symbol with `count > 0` receives at least `freq = 1`.
fn normalize_freqs(counts: &[u32; MAX_SYMS]) -> ([u16; MAX_SYMS], [u16; MAX_SYMS], usize) {
    let mut freqs = [0u16; MAX_SYMS];
    let mut cum = [0u16; MAX_SYMS];
    let mut total: u64 = 0;
    let mut present: usize = 0;

    for &c in counts.iter() {
        if c > 0 {
            total += c as u64;
            present += 1;
        }
    }
    if present == 0 {
        return (freqs, cum, 0);
    }
    if present == 1 {
        for (i, &c) in counts.iter().enumerate() {
            if c > 0 {
                freqs[i] = PROB_SCALE as u16;
                cum[i] = 0;
                return (freqs, cum, 1);
            }
        }
    }

    // Reserve 1 slot per present symbol, distribute remaining proportionally via largest remainder.
    let remaining_scale = (PROB_SCALE as usize - present) as u64;
    let mut sum: u32 = 0;
    let mut remainders: Vec<(u64, usize)> = Vec::with_capacity(present);

    for (i, &c) in counts.iter().enumerate() {
        if c > 0 {
            let num = (c as u64) * remaining_scale;
            let base = (num / total) as u16 + 1;
            let rem = num % total;
            freqs[i] = base;
            sum += base as u32;
            remainders.push((rem, i));
        }
    }

    let mut diff = PROB_SCALE as i32 - sum as i32;
    if diff > 0 {
        remainders.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let mut idx = 0;
        while diff > 0 {
            let sym = remainders[idx % remainders.len()].1;
            freqs[sym] += 1;
            diff -= 1;
            idx += 1;
        }
    }

    let mut acc: u16 = 0;
    for i in 0..MAX_SYMS {
        if freqs[i] > 0 {
            cum[i] = acc;
            acc += freqs[i];
        }
    }
    debug_assert_eq!(acc as u32, PROB_SCALE);
    (freqs, cum, present)
}

#[inline]
fn ema_to_ctx(ema: u64, num_ctx: usize) -> usize {
    if num_ctx <= 1 {
        return 0;
    }
    // `ema` tracks smoothed zigzag magnitude scaled by 16.
    let mag = ema >> 4;
    let log = if mag == 0 {
        0
    } else {
        63 - mag.leading_zeros()
    };
    match num_ctx {
        2 => (log >= 5) as usize,
        4 => match log {
            0..=2 => 0,
            3..=6 => 1,
            7..=11 => 2,
            _ => 3,
        },
        8 => match log {
            0 => 0,
            1..=2 => 1,
            3..=4 => 2,
            5..=6 => 3,
            7..=9 => 4,
            10..=12 => 5,
            13..=16 => 6,
            _ => 7,
        },
        _ => (log as usize).min(num_ctx - 1),
    }
}

#[inline]
fn update_ema(ema: u64, u: u64) -> u64 {
    // Integer leaky integrator: alpha = 1/4, avoids overflow on huge values.
    let scaled = u.saturating_mul(16);
    ema - (ema >> 2) + (scaled >> 2)
}

/// Encode residuals using context-modeled rANS with `num_ctx` in {1, 2, 4, 8}.
fn encode_rans_ctx(residuals: &[i64], num_ctx: usize) -> Vec<u8> {
    let n = residuals.len();
    let mut tokens = Vec::with_capacity(n);
    let mut ctxs = Vec::with_capacity(n);
    let mut raw_bw = BitWriter::with_capacity(n);
    let mut counts = vec![[0u32; MAX_SYMS]; num_ctx];

    let mut ema = 0u64;
    for &r in residuals {
        let u = zigzag_encode(r);
        let ctx = ema_to_ctx(ema, num_ctx);
        let (tok, extra, nbits) = tokenize(u);
        tokens.push(tok);
        ctxs.push(ctx as u8);
        counts[ctx][tok as usize] += 1;
        if nbits > 0 {
            raw_bw.write_bits(extra, nbits);
        }
        ema = update_ema(ema, u);
    }

    let mut out = Vec::with_capacity(n + 64);
    out.push(ENTROPY_RANS);
    out.push(num_ctx as u8);

    let mut freqs_vec = Vec::with_capacity(num_ctx);
    let mut cums_vec = Vec::with_capacity(num_ctx);

    for cnt in counts.iter().take(num_ctx) {
        let (freqs, cum, present) = normalize_freqs(cnt);
        write_varint(&mut out, present as u64);
        if present == 1 {
            let sym = freqs.iter().position(|&f| f > 0).unwrap();
            out.push(sym as u8);
        } else if present > 1 {
            // Serialize sparse (delta_sym, freq - 1) pairs compactly.
            let mut prev_sym = 0usize;
            for (s, &f) in freqs.iter().enumerate() {
                if f > 0 {
                    write_varint(&mut out, (s - prev_sym) as u64);
                    write_varint(&mut out, (f - 1) as u64);
                    prev_sym = s + 1;
                }
            }
        }
        freqs_vec.push(freqs);
        cums_vec.push(cum);
    }

    // Encode tokens in reverse order for forward single-pass decoding.
    let mut state: u32 = RANS_L;
    let mut rans_rev = Vec::with_capacity(n);

    for i in (0..n).rev() {
        let ctx = ctxs[i] as usize;
        let sym = tokens[i] as usize;
        let freq = freqs_vec[ctx][sym] as u32;
        let cum = cums_vec[ctx][sym] as u32;
        debug_assert!(freq > 0);
        // x_max = ((RANS_L >> PROB_BITS) << 8) * freq; max is 2^31 < u32::MAX.
        let x_max = ((RANS_L >> PROB_BITS) << 8) * freq;
        while state >= x_max {
            rans_rev.push((state & 0xFF) as u8);
            state >>= 8;
        }
        state = ((state / freq) << PROB_BITS) + (state % freq) + cum;
    }

    let rans_len = 4 + rans_rev.len();
    write_varint(&mut out, rans_len as u64);
    out.extend_from_slice(&state.to_le_bytes());
    for &b in rans_rev.iter().rev() {
        out.push(b);
    }

    let raw_bytes = raw_bw.finish();
    write_varint(&mut out, raw_bytes.len() as u64);
    out.extend_from_slice(&raw_bytes);
    out
}

/// Partitioned Golomb-Rice coding (FLAC-style) competed directly against rANS for small blocks.
fn encode_rice_partitioned(residuals: &[i64], order: u32) -> Vec<u8> {
    let n = residuals.len();
    let num_parts = 1usize << order;
    let mut bw = BitWriter::with_capacity(n + 16);
    bw.write_bits(order as u64, 4);

    let base_len = n / num_parts;
    let rem = n % num_parts;
    let mut offset = 0usize;

    for p in 0..num_parts {
        let plen = base_len + usize::from(p < rem);
        if plen == 0 {
            continue;
        }
        // Estimate optimal Rice parameter k from mean magnitude.
        let mut sum: u128 = 0;
        for &r in &residuals[offset..offset + plen] {
            sum += zigzag_encode(r) as u128;
        }
        let mean = sum / (plen as u128);
        let mut k = if mean == 0 {
            0u32
        } else {
            (127 - mean.leading_zeros()).min(31)
        };
        // Local search around estimate for exact best bit cost.
        let mut best_k = k;
        let mut best_cost = u64::MAX;
        let k_lo = k.saturating_sub(2);
        let k_hi = (k + 2).min(31);
        for cand in k_lo..=k_hi {
            let mut cost = 0u64;
            let mut overflow = false;
            for &r in &residuals[offset..offset + plen] {
                let u = zigzag_encode(r);
                let q = u >> cand;
                if q > 1024 {
                    overflow = true;
                    break;
                }
                cost += q + 1 + cand as u64;
            }
            if !overflow && cost < best_cost {
                best_cost = cost;
                best_k = cand;
            }
        }
        k = best_k;

        if best_cost == u64::MAX {
            // Escape sentinel k=31 -> indicate raw 64-bit zigzag fallback.
            bw.write_bits(32, 6);
            for &r in &residuals[offset..offset + plen] {
                bw.write_bits(zigzag_encode(r), 64);
            }
        } else {
            bw.write_bits(k as u64, 6);
            let mask = if k == 0 { 0 } else { (1u64 << k) - 1 };
            for &r in &residuals[offset..offset + plen] {
                let u = zigzag_encode(r);
                let q = u >> k;
                bw.write_unary_zeros(q);
                if k > 0 {
                    bw.write_bits(u & mask, k);
                }
            }
        }
        offset += plen;
    }

    let payload = bw.finish();
    let mut out = Vec::with_capacity(1 + payload.len());
    out.push(ENTROPY_RICE);
    out.extend_from_slice(&payload);
    out
}

fn encode_raw(residuals: &[i64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + residuals.len() * 8);
    out.push(ENTROPY_RAW_LE);
    for &r in residuals {
        out.extend_from_slice(&r.to_le_bytes());
    }
    out
}

/// Encode residuals using the strictly smallest entropy coder candidate.
/// `try_multi_ctx`: `true` competes 1, 2, 4, and 8 context rANS models plus Rice.
pub fn encode_residuals(residuals: &[i64], try_multi_ctx: bool) -> Vec<u8> {
    if residuals.is_empty() {
        return vec![ENTROPY_RAW_LE];
    }

    let mut best = encode_rans_ctx(residuals, 1);

    let ctx_choices: &[usize] = if try_multi_ctx && residuals.len() >= 128 {
        if residuals.len() >= 1024 {
            &[2, 4, 8]
        } else {
            &[2, 4]
        }
    } else if residuals.len() >= 256 {
        &[4]
    } else {
        &[]
    };

    for &c in ctx_choices {
        let cand = encode_rans_ctx(residuals, c);
        if cand.len() < best.len() {
            best = cand;
        }
    }

    // Also compete Rice on small/medium blocks or when rANS table overhead matters.
    let rice_orders: &[u32] = if residuals.len() <= 512 {
        &[0, 1, 2]
    } else if try_multi_ctx {
        &[3, 4, 5, 6]
    } else {
        &[]
    };
    for &ord in rice_orders {
        let cand = encode_rice_partitioned(residuals, ord);
        if cand.len() < best.len() {
            best = cand;
        }
    }

    // Raw safety fallback (never expands beyond raw 64-bit representation).
    if best.len() > 1 + residuals.len() * 8 {
        return encode_raw(residuals);
    }

    best
}

struct RansTable {
    freqs: [u16; MAX_SYMS],
    cum: [u16; MAX_SYMS],
    slot_to_sym: Vec<u8>, // empty if single symbol
    single_sym: Option<u8>,
}

/// Decode `count` residuals produced by `encode_residuals`.
pub fn decode_residuals(data: &[u8], count: usize) -> Result<Vec<i64>, &'static str> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if data.is_empty() {
        return Err("empty entropy payload");
    }
    let mode = data[0];
    let body = &data[1..];

    match mode {
        ENTROPY_RAW_LE => {
            let expected = count.checked_mul(8).ok_or("raw residual size overflow")?;
            if body.len() != expected {
                return Err("raw residual length mismatch");
            }
            let mut out = Vec::with_capacity(count);
            for i in 0..count {
                let mut b = [0u8; 8];
                b.copy_from_slice(&body[i * 8..i * 8 + 8]);
                out.push(i64::from_le_bytes(b));
            }
            Ok(out)
        }
        ENTROPY_RANS => {
            let mut pos = 0usize;
            if pos >= body.len() {
                return Err("truncated rANS header");
            }
            let num_ctx = body[pos] as usize;
            pos += 1;
            if num_ctx == 0 || num_ctx > 16 {
                return Err("invalid rANS context count");
            }

            let mut tables = Vec::with_capacity(num_ctx);
            for _ in 0..num_ctx {
                let present_u64 = read_varint(body, &mut pos)?;
                let present =
                    usize::try_from(present_u64).map_err(|_| "rANS symbol count overflow")?;
                if present > MAX_SYMS {
                    return Err("rANS symbol count exceeds alphabet size");
                }
                let mut freqs = [0u16; MAX_SYMS];
                let mut cum = [0u16; MAX_SYMS];
                if present == 0 {
                    tables.push(RansTable {
                        freqs,
                        cum,
                        slot_to_sym: Vec::new(),
                        single_sym: None,
                    });
                } else if present == 1 {
                    if pos >= body.len() {
                        return Err("truncated single-sym rANS table");
                    }
                    let sym = body[pos];
                    pos += 1;
                    if sym as usize >= MAX_SYMS {
                        return Err("invalid rANS symbol");
                    }
                    freqs[sym as usize] = PROB_SCALE as u16;
                    tables.push(RansTable {
                        freqs,
                        cum,
                        slot_to_sym: Vec::new(),
                        single_sym: Some(sym),
                    });
                } else {
                    let mut sym_idx = 0usize;
                    let mut acc: u32 = 0;
                    let mut slot_to_sym = vec![0u8; PROB_SCALE as usize];
                    for _ in 0..present {
                        let delta_u64 = read_varint(body, &mut pos)?;
                        let delta =
                            usize::try_from(delta_u64).map_err(|_| "rANS sym delta overflow")?;
                        let freq_m1 = read_varint(body, &mut pos)?;
                        sym_idx = sym_idx.checked_add(delta).ok_or("rANS sym overflow")?;
                        if sym_idx >= MAX_SYMS {
                            return Err("rANS symbol out of range");
                        }
                        let freq_u64 = freq_m1.checked_add(1).ok_or("rANS frequency overflow")?;
                        if freq_u64 == 0 || freq_u64 > PROB_SCALE as u64 {
                            return Err("invalid rANS frequency value");
                        }
                        let freq = freq_u64 as u32;
                        if acc + freq > PROB_SCALE {
                            return Err("invalid rANS frequency sum");
                        }
                        freqs[sym_idx] = freq as u16;
                        cum[sym_idx] = acc as u16;
                        for slot in acc..(acc + freq) {
                            slot_to_sym[slot as usize] = sym_idx as u8;
                        }
                        acc += freq;
                        sym_idx += 1;
                    }
                    if acc != PROB_SCALE {
                        return Err("rANS frequency table does not sum to PROB_SCALE");
                    }
                    tables.push(RansTable {
                        freqs,
                        cum,
                        slot_to_sym,
                        single_sym: None,
                    });
                }
            }

            let rans_len = usize::try_from(read_varint(body, &mut pos)?)
                .map_err(|_| "rANS length overflow")?;
            let rans_end = pos
                .checked_add(rans_len)
                .ok_or("rANS stream offset overflow")?;
            if rans_len < 4 || rans_end > body.len() {
                return Err("truncated rANS stream");
            }
            let rans_data = &body[pos..rans_end];
            pos = rans_end;

            let raw_len = usize::try_from(read_varint(body, &mut pos)?)
                .map_err(|_| "rANS raw bypass length overflow")?;
            let raw_end = pos
                .checked_add(raw_len)
                .ok_or("rANS raw bypass offset overflow")?;
            if raw_end > body.len() {
                return Err("truncated rANS raw bypass lane");
            }
            let raw_data = &body[pos..raw_end];
            let mut raw_br = BitReader::new(raw_data);

            let mut rpos = 0usize;
            let mut state = read_u32_le(rans_data, &mut rpos)?;

            let mut out = Vec::with_capacity(count);
            let mut ema = 0u64;
            let mask = PROB_SCALE - 1;

            for _ in 0..count {
                let ctx = ema_to_ctx(ema, num_ctx);
                let table = &tables[ctx];
                let slot = state & mask;
                let sym = if let Some(s) = table.single_sym {
                    s
                } else {
                    if table.slot_to_sym.is_empty() {
                        return Err("rANS decoded from empty context");
                    }
                    table.slot_to_sym[slot as usize]
                };
                let freq = table.freqs[sym as usize] as u32;
                let cum = table.cum[sym as usize] as u32;
                state = freq * (state >> PROB_BITS) + (slot - cum);
                while state < RANS_L {
                    if rpos >= rans_data.len() {
                        return Err("rANS stream underflow");
                    }
                    state = (state << 8) | rans_data[rpos] as u32;
                    rpos += 1;
                }

                let nbits = detokenize_nbits(sym);
                let extra = if nbits > 0 {
                    raw_br.read_bits(nbits)?
                } else {
                    0
                };
                let u = detokenize(sym, extra)?;
                out.push(zigzag_decode(u));
                ema = update_ema(ema, u);
            }
            Ok(out)
        }
        ENTROPY_RICE => {
            let mut br = BitReader::new(body);
            let order = br.read_bits(4)? as u32;
            let num_parts = 1usize << order;
            let base_len = count / num_parts;
            let rem = count % num_parts;
            let mut out = Vec::with_capacity(count);

            for p in 0..num_parts {
                let plen = base_len + usize::from(p < rem);
                if plen == 0 {
                    continue;
                }
                let k = br.read_bits(6)? as u32;
                if k == 32 {
                    for _ in 0..plen {
                        let u = br.read_bits(64)?;
                        out.push(zigzag_decode(u));
                    }
                } else if k < 32 {
                    for _ in 0..plen {
                        let q = br.read_unary_zeros()?;
                        let r = if k > 0 { br.read_bits(k)? } else { 0 };
                        let shifted = q.checked_shl(k).ok_or("Rice quotient shift overflow")?;
                        if (shifted >> k) != q {
                            return Err("Rice quotient overflow");
                        }
                        let u = shifted | r;
                        out.push(zigzag_decode(u));
                    }
                } else {
                    return Err("invalid Rice parameter");
                }
            }
            Ok(out)
        }
        _ => Err("unknown entropy mode"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenize_roundtrip() {
        for u in [
            0u64,
            1,
            15,
            16,
            17,
            23,
            24,
            31,
            32,
            63,
            64,
            123456789,
            u32::MAX as u64,
            u64::MAX / 2,
            u64::MAX,
        ] {
            let (tok, extra, nbits) = tokenize(u);
            assert_eq!(detokenize_nbits(tok), nbits);
            assert_eq!(detokenize(tok, extra).unwrap(), u);
        }
    }

    #[test]
    fn rans_and_rice_roundtrip() {
        let mut samples = Vec::with_capacity(4096);
        for i in 0..4096i64 {
            let val = if i < 1000 {
                (i % 5) - 2
            } else if i < 2000 {
                ((i * 17) % 1000) - 500
            } else if i < 2100 {
                ((i * 9973) % 1_000_000) - 500_000
            } else {
                0
            };
            samples.push(val);
        }
        for nc in [1, 2, 4, 8] {
            let enc = encode_rans_ctx(&samples, nc);
            let dec = decode_residuals(&enc, samples.len()).unwrap();
            assert_eq!(dec, samples);
        }
        let rice = encode_rice_partitioned(&samples, 3);
        assert_eq!(decode_residuals(&rice, samples.len()).unwrap(), samples);
        let best = encode_residuals(&samples, true);
        assert_eq!(decode_residuals(&best, samples.len()).unwrap(), samples);
    }
}
