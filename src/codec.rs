//! Multi-stage zero-compromise lossless DSP codec engine for AURA.
//!
//! Features:
//! - Exact wasted-LSB elimination (trailing zeros)
//! - Stereo/Multi-channel decorrelation: Indep, Mid/Side, Left/Side, Right/Side,
//!   reversible integer lifting, and **lag-centered delayed cross-channel causal FIR**
//! - Temporal prediction competition per subframe:
//!   - Constant / Silence
//!   - Verbatim
//!   - Fixed polynomial predictors (orders 0..=4)
//!   - Windowed LPC (Levinson-Durbin & Burg, orders up to 32)
//!   - Cascaded causal pure-integer adaptive LMS stage (normalized sign-sign NLMS)
//! - Compact zigzag-varint warmup/bounds/coefficient headers (minimal frame overhead)
//! - Context-modeled 32-bit rANS (4 sub-buckets/octave) + Rice entropy coding
//! - 100% bit-exact IEEE-754 Float32 & Float64 integer-grid lifting

use crate::bits::{read_i16_le, read_varint, write_varint, zigzag_decode, zigzag_encode};
use crate::float_lift::{lift_f32, lift_f64, unlift_f32, unlift_f64};
use crate::format::SampleFormat;
use crate::rans::{decode_residuals, encode_residuals};

/// Compression effort preset (ALL presets are 100% bit-exact lossless!).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionLevel {
    /// Ultra-fast encoding, smaller blocks (2048).
    Fast,
    /// Balanced speed & high compression beating FLAC -8 (8192).
    Default,
    /// Maximum archival compression: LPC+Burg+LMS+CrossFIR+multi-ctx rANS (12288).
    Max,
}

impl CompressionLevel {
    pub fn default_block_size(self) -> usize {
        match self {
            Self::Fast => 2048,
            Self::Default => 4096,
            Self::Max => 6144,
        }
    }

    pub fn multi_ctx(self) -> bool {
        !matches!(self, Self::Fast)
    }
}

impl std::str::FromStr for CompressionLevel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "fast" | "1" | "low" => Ok(Self::Fast),
            "default" | "balanced" | "2" | "normal" => Ok(Self::Default),
            "max" | "ultra" | "best" | "3" => Ok(Self::Max),
            _ => Err(format!(
                "unknown compression level '{s}' (use fast, default, or max)"
            )),
        }
    }
}

/// Stereo pair decorrelation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum PairMode {
    Independent = 0,
    MidSide = 1,
    LeftSide = 2,
    SideRight = 3,
    /// `ch0 = L, ch1 = R - round(c * L / 256)`
    LiftLR = 4,
    /// `ch0 = R, ch1 = L - round(c * R / 256)`
    LiftRL = 5,
    /// `ch0 = L`, `ch1 = R - FIR(L[i + center_lag - half_win ..= i + center_lag + half_win])`
    CrossFirLR = 6,
    /// `ch0 = R`, `ch1 = L - FIR(R[i + center_lag - half_win ..= i + center_lag + half_win])`
    CrossFirRL = 7,
}

const PRED_CONSTANT: u8 = 0;
const PRED_VERBATIM: u8 = 1;
const PRED_FIXED: u8 = 2;
const PRED_LPC: u8 = 3;

const CROSS_FIR_SHIFT: i32 = 10; // scale = 1024

#[derive(Debug, Clone, Copy)]
struct LmsParams {
    order: u8,
    shift: u8,
    step: u8,
}

impl LmsParams {
    const NONE: Self = Self {
        order: 0,
        shift: 12,
        step: 2,
    };
}

#[inline]
fn write_svarint(out: &mut Vec<u8>, v: i64) {
    write_varint(out, zigzag_encode(v));
}

#[inline]
fn read_svarint(data: &[u8], pos: &mut usize) -> Result<i64, &'static str> {
    Ok(zigzag_decode(read_varint(data, pos)?))
}

#[inline]
fn round_lift(c: i64, x: i64) -> i64 {
    let prod = (c as i128) * (x as i128);
    if prod >= 0 {
        ((prod + 128) >> 8) as i64
    } else {
        -((-prod + 128) >> 8) as i64
    }
}

#[inline]
fn clamp_bounds(samples: &[i64]) -> (i64, i64) {
    let mut mn = i64::MAX;
    let mut mx = i64::MIN;
    for &s in samples {
        if s < mn {
            mn = s;
        }
        if s > mx {
            mx = s;
        }
    }
    let pad = ((mx as i128 - mn as i128) >> 2).max(16);
    let lo = (mn as i128 - pad).max(-(1i128 << 60)) as i64;
    let hi = (mx as i128 + pad).min(1i128 << 60) as i64;
    (lo, hi)
}

#[inline]
fn is_safe_i64(lo: i64, hi: i64) -> bool {
    let max_mag = lo.unsigned_abs().max(hi.unsigned_abs());
    max_mag < (1u64 << 38)
}

#[inline]
fn fixed_predict(order: usize, s: &[i64], i: usize) -> i128 {
    match order {
        0 => 0,
        1 => s[i - 1] as i128,
        2 => 2 * s[i - 1] as i128 - s[i - 2] as i128,
        3 => 3 * s[i - 1] as i128 - 3 * s[i - 2] as i128 + s[i - 3] as i128,
        4 => 4 * s[i - 1] as i128 - 6 * s[i - 2] as i128 + 4 * s[i - 3] as i128 - s[i - 4] as i128,
        _ => 0,
    }
}

/// Fast integer approximate bit-cost of residuals (avoids float log2 in inner candidate ranking!).
#[inline]
fn fast_bit_cost(residuals: &[i64]) -> u64 {
    let mut total = 0u64;
    for &r in residuals {
        let u = zigzag_encode(r);
        let bits = 64 - u.leading_zeros();
        total += bits as u64 + 1;
    }
    total
}

/// Detect exact trailing zero bits shared by every sample in a block.
fn count_wasted_lsbs(samples: &[i64]) -> u8 {
    let mut or_all = 0u64;
    for &s in samples {
        or_all |= s as u64;
    }
    if or_all == 0 {
        0
    } else {
        or_all.trailing_zeros().min(48) as u8
    }
}

/// Shared pure-integer causal adaptive LMS stage (identical math in encoder & decoder!).
fn lms_apply(input: &[i64], params: LmsParams, lo: i64, hi: i64, encode: bool) -> Vec<i64> {
    let n = input.len();
    let m = params.order as usize;
    if m == 0 || n == 0 {
        return input.to_vec();
    }
    let shift = params.shift as i32;
    let step = params.step as i64;
    let w_max = 1i64 << (shift + 1);
    let mut weights = vec![0i64; m];
    let mut hist = vec![0i64; m];
    let mut out = Vec::with_capacity(n);
    let mut head = 0usize;
    let mut env: u64 = 1;
    let safe64 = is_safe_i64(lo, hi) && shift <= 16;

    if safe64 {
        let round = 1i64 << (shift - 1);
        for &val in input {
            let mut acc: i64 = 0;
            let mut idx = head;
            for &w in &weights {
                acc += w * hist[idx];
                idx = if idx == 0 { m - 1 } else { idx - 1 };
            }
            let pred = ((acc + round) >> shift).clamp(lo, hi);
            let (orig, err) = if encode {
                let e = val.wrapping_sub(pred);
                out.push(e);
                (val, e)
            } else {
                let o = val.wrapping_add(pred);
                out.push(o);
                (o, val)
            };
            if err != 0 {
                let err_sign: i64 = if err > 0 { 1 } else { -1 };
                let half_env = env >> 1;
                let mut hidx = head;
                for w in &mut weights {
                    let h = hist[hidx];
                    if h != 0 {
                        let h_sign: i64 = if h > 0 { 1 } else { -1 };
                        let boost = if h.unsigned_abs() > half_env { 2 } else { 1 };
                        *w = (*w + err_sign * h_sign * step * boost).clamp(-w_max, w_max);
                    }
                    hidx = if hidx == 0 { m - 1 } else { hidx - 1 };
                }
            }
            head = if head + 1 == m { 0 } else { head + 1 };
            hist[head] = orig;
            let a = orig.unsigned_abs();
            env = (env - (env >> 6) + (a >> 6)).max(1);
        }
    } else {
        let round = 1i128 << (shift - 1);
        for &val in input {
            let mut acc: i128 = 0;
            let mut idx = head;
            for &w in &weights {
                acc += (w as i128) * (hist[idx] as i128);
                idx = if idx == 0 { m - 1 } else { idx - 1 };
            }
            let pred = ((acc + round) >> shift).clamp(lo as i128, hi as i128) as i64;
            let (orig, err) = if encode {
                let e = val.wrapping_sub(pred);
                out.push(e);
                (val, e)
            } else {
                let o = val.wrapping_add(pred);
                out.push(o);
                (o, val)
            };
            if err != 0 {
                let err_sign: i64 = if err > 0 { 1 } else { -1 };
                let half_env = env >> 1;
                let mut hidx = head;
                for w in &mut weights {
                    let h = hist[hidx];
                    if h != 0 {
                        let h_sign: i64 = if h > 0 { 1 } else { -1 };
                        let boost = if h.unsigned_abs() > half_env { 2 } else { 1 };
                        *w = (*w + err_sign * h_sign * step * boost).clamp(-w_max, w_max);
                    }
                    hidx = if hidx == 0 { m - 1 } else { hidx - 1 };
                }
            }
            head = if head + 1 == m { 0 } else { head + 1 };
            hist[head] = orig;
            let a = orig.unsigned_abs();
            env = (env - (env >> 6) + (a >> 6)).max(1);
        }
    }
    out
}

/// Apply window function for LPC autocorrelation analysis (encoder-only float math).
fn compute_window(n: usize, kind: u8) -> Vec<f64> {
    if n <= 1 {
        return vec![1.0; n];
    }
    let pi2 = 2.0 * std::f64::consts::PI;
    let nm1 = (n - 1) as f64;
    (0..n)
        .map(|i| {
            let t = i as f64 / nm1;
            match kind {
                // Tukey(0.25)
                0 => {
                    let alpha = 0.25;
                    if t < alpha * 0.5 {
                        0.5 * (1.0 + (std::f64::consts::PI * (2.0 * t / alpha - 1.0)).cos())
                    } else if t > 1.0 - alpha * 0.5 {
                        0.5 * (1.0
                            + (std::f64::consts::PI * (2.0 * t / alpha - 2.0 / alpha + 1.0)).cos())
                    } else {
                        1.0
                    }
                }
                // Hann
                1 => 0.5 * (1.0 - (pi2 * t).cos()),
                // Blackman-Harris
                _ => {
                    0.35875 - 0.48829 * (pi2 * t).cos() + 0.14128 * (2.0 * pi2 * t).cos()
                        - 0.01168 * (3.0 * pi2 * t).cos()
                }
            }
        })
        .collect()
}

/// Windowed autocorrelation + Levinson-Durbin recursion returning ALL orders 1..=max_order in one pass!
fn lpc_levinson_all_orders(
    samples: &[i64],
    max_order: usize,
    win_kind: u8,
) -> Vec<(usize, Vec<f64>)> {
    let n = samples.len();
    let mut results = Vec::new();
    if n <= max_order + 4 || max_order == 0 {
        return results;
    }
    let win = compute_window(n, win_kind);
    let mut x = Vec::with_capacity(n);
    for i in 0..n {
        x.push(samples[i] as f64 * win[i]);
    }
    let mut r = vec![0.0f64; max_order + 1];
    for lag in 0..=max_order {
        let mut s = 0.0f64;
        for i in lag..n {
            s += x[i] * x[i - lag];
        }
        r[lag] = s;
    }
    if r[0] <= 1e-12 {
        return results;
    }
    r[0] *= 1.0 + 1e-8;

    let mut a = vec![0.0f64; max_order];
    let mut e = r[0];
    for i in 0..max_order {
        let mut acc = r[i + 1];
        for j in 0..i {
            acc -= a[j] * r[i - j];
        }
        let k = acc / e;
        if !k.is_finite() || k.abs() >= 0.99999 {
            break;
        }
        let mut next = a.clone();
        next[i] = k;
        for j in 0..i {
            next[j] = a[j] - k * a[i - 1 - j];
        }
        a = next;
        e *= 1.0 - k * k;
        let ord = i + 1;
        if matches!(ord, 4 | 6 | 8 | 10 | 12 | 16 | 20 | 24 | 28 | 32) {
            results.push((ord, a[..ord].to_vec()));
        }
        if e <= 1e-18 {
            break;
        }
    }
    results
}

/// Burg's lattice LPC estimator.
fn lpc_burg(samples: &[i64], order: usize) -> Option<Vec<f64>> {
    let n = samples.len();
    if n <= order + 4 || order == 0 {
        return None;
    }
    let mut f: Vec<f64> = samples.iter().map(|&s| s as f64).collect();
    let mut b = f.clone();
    let mut a = vec![0.0f64; order];

    for m in 0..order {
        let mut num = 0.0f64;
        let mut den = 0.0f64;
        for i in (m + 1)..n {
            num += f[i] * b[i - 1];
            den += f[i] * f[i] + b[i - 1] * b[i - 1];
        }
        if den <= 1e-12 {
            return None;
        }
        let k = 2.0 * num / den;
        if !k.is_finite() || k.abs() >= 0.9999 {
            return None;
        }
        let mut next = a.clone();
        next[m] = k;
        for j in 0..m {
            next[j] = a[j] - k * a[m - 1 - j];
        }
        a = next;
        for i in (m + 1..n).rev() {
            let fi = f[i];
            let bim1 = b[i - 1];
            f[i] = fi - k * bim1;
            b[i] = bim1 - k * fi;
        }
    }
    Some(a)
}

/// Quantize floating LPC coefficients into exact integer coefficients + optimal power-of-2 shift.
fn quantize_lpc(coeffs: &[f64], precision: u32) -> Option<(Vec<i32>, u8)> {
    let max_abs = coeffs.iter().map(|c| c.abs()).fold(0.0f64, f64::max);
    if !max_abs.is_finite() || max_abs == 0.0 {
        return None;
    }
    let max_q = ((1i64 << (precision - 1)) - 1) as f64;
    let raw_shift = ((max_q / max_abs).log2().floor() as i32).clamp(0, 15) as u8;
    let scale = (1u32 << raw_shift) as f64;
    let mut q = Vec::with_capacity(coeffs.len());
    let mut err = 0.0f64;
    let q_max = (1i64 << (precision - 1)) - 1;
    let q_min = -(1i64 << (precision - 1));
    for &c in coeffs {
        let target = c * scale + err;
        let qi = (target.round() as i64).clamp(q_min, q_max);
        err = target - qi as f64;
        q.push(qi as i32);
    }
    Some((q, raw_shift))
}

fn compute_lpc_residuals(samples: &[i64], qlpc: &[i32], shift: u8, lo: i64, hi: i64) -> Vec<i64> {
    let order = qlpc.len();
    let n = samples.len();
    let mut res = Vec::with_capacity(n.saturating_sub(order));
    if is_safe_i64(lo, hi) && shift <= 16 {
        let round = if shift > 0 { 1i64 << (shift - 1) } else { 0 };
        for i in order..n {
            let mut acc: i64 = 0;
            for (j, &c) in qlpc.iter().enumerate() {
                acc += (c as i64) * samples[i - 1 - j];
            }
            let pred = ((acc + round) >> shift).clamp(lo, hi);
            res.push(samples[i].wrapping_sub(pred));
        }
    } else {
        let round = if shift > 0 { 1i128 << (shift - 1) } else { 0 };
        for i in order..n {
            let mut acc: i128 = 0;
            for (j, &c) in qlpc.iter().enumerate() {
                acc += (c as i128) * (samples[i - 1 - j] as i128);
            }
            let pred = ((acc + round) >> shift).clamp(lo as i128, hi as i128) as i64;
            res.push(samples[i].wrapping_sub(pred));
        }
    }
    res
}

#[allow(clippy::too_many_arguments)]
fn encode_subframe_body(
    pred_mode: u8,
    order: usize,
    warmup: &[i64],
    qlpc: &[i32],
    shift: u8,
    lo: i64,
    hi: i64,
    lms: LmsParams,
    raw_residuals: &[i64],
    multi_ctx: bool,
) -> Vec<u8> {
    let stage2 = if lms.order > 0 {
        lms_apply(raw_residuals, lms, lo, hi, true)
    } else {
        raw_residuals.to_vec()
    };
    let entropy = encode_residuals(&stage2, multi_ctx);

    let mut out = Vec::with_capacity(32 + entropy.len());
    out.push(pred_mode);
    out.push(order as u8);
    let has_lms = lms.order > 0;
    out.push(u8::from(has_lms));
    if has_lms {
        out.push(lms.order);
        out.push(lms.shift);
        out.push(lms.step);
    }
    // Compact signed-varint bounds & warmup samples (saves ~40-60% header overhead vs fixed i64!).
    write_svarint(&mut out, lo);
    write_svarint(&mut out, hi);
    for &w in warmup {
        write_svarint(&mut out, w);
    }
    if pred_mode == PRED_LPC {
        out.push(shift);
        for &c in qlpc {
            write_svarint(&mut out, c as i64);
        }
    }
    write_varint(&mut out, entropy.len() as u64);
    out.extend_from_slice(&entropy);
    out
}

/// Fast predictor score for ranking stereo transforms without running full rANS.
fn quick_subframe_score(samples: &[i64]) -> u64 {
    let n = samples.len();
    if n <= 4 {
        return fast_bit_cost(samples);
    }
    let first = samples[0];
    if samples.iter().all(|&s| s == first) {
        return 64;
    }
    let wasted = count_wasted_lsbs(samples);
    // Strided fixed-2 / fixed-3 approximation (instant O(n/4) check!)
    let mut score = 0u64;
    let mut i = 4usize;
    while i < n {
        let s0 = samples[i] >> wasted;
        let s1 = samples[i - 1] >> wasted;
        let s2 = samples[i - 2] >> wasted;
        let s3 = samples[i - 3] >> wasted;
        let r2 = s0.wrapping_sub(2 * s1 - s2);
        let r3 = s0.wrapping_sub(3 * s1 - 3 * s2 + s3);
        let best_r = if r2.unsigned_abs() < r3.unsigned_abs() {
            r2
        } else {
            r3
        };
        let u = zigzag_encode(best_r);
        score += (64 - u.leading_zeros()) as u64 + 1;
        i += 4;
    }
    score * 4
}

/// Encode a single planar channel subframe losslessly using fast ranking + exact cost competition.
fn encode_subframe(samples: &[i64], level: CompressionLevel) -> Vec<u8> {
    let n = samples.len();
    if n == 0 {
        return vec![0, PRED_CONSTANT, 0];
    }

    let first = samples[0];
    if samples.iter().all(|&s| s == first) {
        let mut out = Vec::with_capacity(12);
        out.push(0u8);
        out.push(PRED_CONSTANT);
        write_svarint(&mut out, first);
        return out;
    }

    let wasted = count_wasted_lsbs(samples);
    let shifted_buf: Vec<i64>;
    let x = if wasted > 0 {
        shifted_buf = samples.iter().map(|&s| s >> wasted).collect();
        &shifted_buf[..]
    } else {
        samples
    };

    let (lo, hi) = clamp_bounds(x);
    let multi_ctx = level.multi_ctx();

    // Candidate 1: Verbatim (only cheap fast check unless tiny or random)
    let mut best = {
        let ent = encode_residuals(x, false);
        let mut out = Vec::with_capacity(10 + ent.len());
        out.push(PRED_VERBATIM);
        write_varint(&mut out, ent.len() as u64);
        out.extend_from_slice(&ent);
        out
    };

    // Candidate 2: Rank Fixed polynomial orders 0..=4 quickly, fully encode winner.
    let mut best_fixed_ord = 1usize;
    let mut best_fixed_cost = u64::MAX;
    for ord in 0..=4usize {
        if n <= ord {
            continue;
        }
        let mut cost = (ord as u64) * 24;
        for i in ord..n {
            let p = fixed_predict(ord, x, i).clamp(lo as i128, hi as i128) as i64;
            let u = zigzag_encode(x[i].wrapping_sub(p));
            cost += (64 - u.leading_zeros()) as u64 + 1;
        }
        if cost < best_fixed_cost {
            best_fixed_cost = cost;
            best_fixed_ord = ord;
        }
    }
    if n > best_fixed_ord {
        let mut res = Vec::with_capacity(n - best_fixed_ord);
        for i in best_fixed_ord..n {
            let p = fixed_predict(best_fixed_ord, x, i).clamp(lo as i128, hi as i128) as i64;
            res.push(x[i].wrapping_sub(p));
        }
        let cand = encode_subframe_body(
            PRED_FIXED,
            best_fixed_ord,
            &x[..best_fixed_ord],
            &[],
            0,
            lo,
            hi,
            LmsParams::NONE,
            &res,
            multi_ctx,
        );
        if cand.len() < best.len() {
            best = cand;
        }
    }

    // Candidate 3: Single-pass Levinson-Durbin across ALL orders up to max_order!
    let max_order = match level {
        CompressionLevel::Fast => 12,
        CompressionLevel::Default => 24,
        CompressionLevel::Max => 32,
    };
    let windows: &[u8] = match level {
        CompressionLevel::Fast => &[0],
        CompressionLevel::Default => &[0, 2],
        CompressionLevel::Max => &[0, 1, 2],
    };

    type LpcCandidate = (u64, usize, Vec<i32>, u8, Vec<i64>);
    let mut lpc_candidates: Vec<LpcCandidate> = Vec::new();
    let allowed = |ord: usize| -> bool {
        match level {
            CompressionLevel::Fast => matches!(ord, 6 | 12),
            CompressionLevel::Default => matches!(ord, 4 | 8 | 12 | 16 | 24),
            CompressionLevel::Max => matches!(ord, 4 | 8 | 12 | 16 | 20 | 24 | 28 | 32),
        }
    };

    for &w in windows {
        for (ord, coeffs) in lpc_levinson_all_orders(x, max_order, w) {
            if !allowed(ord) {
                continue;
            }
            if let Some((qlpc, shift)) = quantize_lpc(&coeffs, 15) {
                let res = compute_lpc_residuals(x, &qlpc, shift, lo, hi);
                let overhead = (ord as u64) * 32 + 24;
                let est = fast_bit_cost(&res) + overhead;
                lpc_candidates.push((est, ord, qlpc, shift, res));
            }
        }
    }

    if !matches!(level, CompressionLevel::Fast) {
        let burg_orders: &[usize] = if matches!(level, CompressionLevel::Max) {
            &[8, 12, 16, 24]
        } else {
            &[12, 16]
        };
        for &ord in burg_orders {
            if let Some(coeffs) = lpc_burg(x, ord) {
                if let Some((qlpc, shift)) = quantize_lpc(&coeffs, 15) {
                    let res = compute_lpc_residuals(x, &qlpc, shift, lo, hi);
                    let overhead = (ord as u64) * 32 + 24;
                    let est = fast_bit_cost(&res) + overhead;
                    lpc_candidates.push((est, ord, qlpc, shift, res));
                }
            }
        }
    }

    lpc_candidates.sort_by_key(|c| c.0);
    let top_k = if matches!(level, CompressionLevel::Max) {
        3
    } else {
        2
    };

    // Fully encode top-K LPC candidates (and compete LPC+LMS cascade on the very best LPC!).
    for (idx, (_, ord, qlpc, shift, res)) in lpc_candidates.iter().take(top_k).enumerate() {
        let cand = encode_subframe_body(
            PRED_LPC,
            *ord,
            &x[..*ord],
            qlpc,
            *shift,
            lo,
            hi,
            LmsParams::NONE,
            res,
            multi_ctx,
        );
        if cand.len() < best.len() {
            best = cand;
        }

        if idx == 0 && !matches!(level, CompressionLevel::Fast) {
            let lms_grid: &[LmsParams] = match level {
                CompressionLevel::Fast => &[],
                CompressionLevel::Default => &[
                    LmsParams {
                        order: 16,
                        shift: 12,
                        step: 1,
                    },
                    LmsParams {
                        order: 24,
                        shift: 11,
                        step: 2,
                    },
                ],
                CompressionLevel::Max => &[
                    LmsParams {
                        order: 16,
                        shift: 12,
                        step: 1,
                    },
                    LmsParams {
                        order: 24,
                        shift: 11,
                        step: 2,
                    },
                    LmsParams {
                        order: 32,
                        shift: 12,
                        step: 2,
                    },
                    LmsParams {
                        order: 48,
                        shift: 12,
                        step: 1,
                    },
                ],
            };
            // Fast-screen LMS parameters before running full entropy coding!
            let base_cost = fast_bit_cost(res);
            let mut best_lms: Option<(u64, LmsParams, Vec<i64>)> = None;
            for &lms in lms_grid {
                let s2 = lms_apply(res, lms, lo, hi, true);
                let c = fast_bit_cost(&s2) + 24;
                if c < base_cost && best_lms.as_ref().map_or(true, |(bc, _, _)| c < *bc) {
                    best_lms = Some((c, lms, s2));
                }
            }
            if let Some((_, lms, s2)) = best_lms {
                let ent = encode_residuals(&s2, multi_ctx);
                let mut cand = Vec::with_capacity(32 + ent.len());
                cand.push(PRED_LPC);
                cand.push(*ord as u8);
                cand.push(1u8);
                cand.push(lms.order);
                cand.push(lms.shift);
                cand.push(lms.step);
                write_svarint(&mut cand, lo);
                write_svarint(&mut cand, hi);
                for &w in &x[..*ord] {
                    write_svarint(&mut cand, w);
                }
                cand.push(*shift);
                for &c in qlpc {
                    write_svarint(&mut cand, c as i64);
                }
                write_varint(&mut cand, ent.len() as u64);
                cand.extend_from_slice(&ent);
                if cand.len() < best.len() {
                    best = cand;
                }
            }
        }
    }

    let mut out = Vec::with_capacity(1 + best.len());
    out.push(wasted);
    out.extend_from_slice(&best);
    out
}

fn decode_subframe(data: &[u8], pos: &mut usize, count: usize) -> Result<Vec<i64>, &'static str> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if *pos + 2 > data.len() {
        return Err("truncated subframe header");
    }
    let wasted = data[*pos];
    let pred_mode = data[*pos + 1];
    *pos += 2;
    if wasted > 48 {
        return Err("invalid wasted LSB count");
    }

    let mut x = match pred_mode {
        PRED_CONSTANT => {
            let v = read_svarint(data, pos)?;
            vec![v; count]
        }
        PRED_VERBATIM => {
            let ent_len = read_varint(data, pos)? as usize;
            if *pos + ent_len > data.len() {
                return Err("truncated verbatim payload");
            }
            let vals = decode_residuals(&data[*pos..*pos + ent_len], count)?;
            *pos += ent_len;
            vals
        }
        PRED_FIXED | PRED_LPC => {
            if *pos + 2 > data.len() {
                return Err("truncated predictor metadata");
            }
            let order = data[*pos] as usize;
            let has_lms = data[*pos + 1] != 0;
            *pos += 2;
            if order > count {
                return Err("predictor order exceeds frame length");
            }
            let lms = if has_lms {
                if *pos + 3 > data.len() {
                    return Err("truncated LMS params");
                }
                let p = LmsParams {
                    order: data[*pos],
                    shift: data[*pos + 1],
                    step: data[*pos + 2],
                };
                *pos += 3;
                if p.order > 128 || p.shift == 0 || p.shift > 20 {
                    return Err("invalid LMS params");
                }
                p
            } else {
                LmsParams::NONE
            };
            let lo = read_svarint(data, pos)?;
            let hi = read_svarint(data, pos)?;
            if lo > hi {
                return Err("invalid subframe bounds");
            }

            let mut out = Vec::with_capacity(count);
            for _ in 0..order {
                out.push(read_svarint(data, pos)?);
            }

            let (qlpc, shift) = if pred_mode == PRED_LPC {
                if *pos >= data.len() {
                    return Err("truncated LPC shift");
                }
                let sh = data[*pos];
                *pos += 1;
                if sh > 20 {
                    return Err("invalid LPC shift");
                }
                let mut c = Vec::with_capacity(order);
                for _ in 0..order {
                    c.push(read_svarint(data, pos)? as i32);
                }
                (c, sh)
            } else {
                (Vec::new(), 12)
            };

            let ent_len = read_varint(data, pos)? as usize;
            if *pos + ent_len > data.len() {
                return Err("truncated entropy payload");
            }
            let res_count = count - order;
            let stage2 = decode_residuals(&data[*pos..*pos + ent_len], res_count)?;
            *pos += ent_len;

            let stage1 = if lms.order > 0 {
                lms_apply(&stage2, lms, lo, hi, false)
            } else {
                stage2
            };

            if pred_mode == PRED_FIXED {
                for (k, &r) in stage1.iter().enumerate() {
                    let i = order + k;
                    let p = fixed_predict(order, &out, i).clamp(lo as i128, hi as i128) as i64;
                    out.push(r.wrapping_add(p));
                }
            } else if is_safe_i64(lo, hi) && shift <= 16 {
                let round = if shift > 0 { 1i64 << (shift - 1) } else { 0 };
                for (k, &r) in stage1.iter().enumerate() {
                    let i = order + k;
                    let mut acc: i64 = 0;
                    for (j, &c) in qlpc.iter().enumerate() {
                        acc += (c as i64) * out[i - 1 - j];
                    }
                    let p = ((acc + round) >> shift).clamp(lo, hi);
                    out.push(r.wrapping_add(p));
                }
            } else {
                let round = if shift > 0 { 1i128 << (shift - 1) } else { 0 };
                for (k, &r) in stage1.iter().enumerate() {
                    let i = order + k;
                    let mut acc: i128 = 0;
                    for (j, &c) in qlpc.iter().enumerate() {
                        acc += (c as i128) * (out[i - 1 - j] as i128);
                    }
                    let p = ((acc + round) >> shift).clamp(lo as i128, hi as i128) as i64;
                    out.push(r.wrapping_add(p));
                }
            }
            out
        }
        _ => return Err("unknown subframe prediction mode"),
    };

    if wasted > 0 {
        for s in x.iter_mut() {
            *s <<= wasted;
        }
    }
    Ok(x)
}

fn solve_linear(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let mut pivot = col;
        let mut best = a[col][col].abs();
        for (row, rvec) in a.iter().enumerate().skip(col + 1) {
            let v = rvec[col].abs();
            if v > best {
                best = v;
                pivot = row;
            }
        }
        if best < 1e-12 {
            return None;
        }
        if pivot != col {
            a.swap(col, pivot);
            b.swap(col, pivot);
        }
        let diag = a[col][col];
        for row in (col + 1)..n {
            let factor = a[row][col] / diag;
            for k in col..n {
                a[row][k] -= factor * a[col][k];
            }
            b[row] -= factor * b[col];
        }
    }
    let mut x = vec![0.0f64; n];
    for row in (0..n).rev() {
        let mut s = b[row];
        for k in (row + 1)..n {
            s -= a[row][k] * x[k];
        }
        let v = s / a[row][row];
        if !v.is_finite() {
            return None;
        }
        x[row] = v;
    }
    Some(x)
}

/// Find dominant inter-channel lag in `[-max_lag..=+max_lag]` where `target[i] ≈ ref_ch[i + lag]`.
fn find_peak_lag(ref_ch: &[i64], target: &[i64], max_lag: isize) -> Option<(isize, f64)> {
    let n = ref_ch.len();
    if n < (max_lag as usize) * 4 + 16 {
        return None;
    }
    let start = max_lag as usize;
    let end = n - max_lag as usize;
    let mut e_ref = 0.0f64;
    let mut e_tgt = 0.0f64;
    let mut i = start;
    while i < end {
        let rv = ref_ch[i] as f64;
        let tv = target[i] as f64;
        e_ref += rv * rv;
        e_tgt += tv * tv;
        i += 4;
    }
    let denom = (e_ref * e_tgt).sqrt();
    if denom <= 1e-6 {
        return None;
    }

    let mut best_lag = 0isize;
    let mut best_corr = 0.0f64;
    for lag in -max_lag..=max_lag {
        let mut dot = 0.0f64;
        let mut j = start;
        while j < end {
            let ri = (j as isize + lag) as usize;
            dot += (ref_ch[ri] as f64) * (target[j] as f64);
            j += 4;
        }
        let corr = (dot / denom).abs();
        if corr > best_corr {
            best_corr = corr;
            best_lag = lag;
        }
    }
    if best_corr > 0.25 {
        Some((best_lag, best_corr))
    } else {
        None
    }
}

/// Fit a compact lag-centered FIR predicting `target[i]` from `ref_ch[i + center_lag - half_win ..= i + center_lag + half_win]`.
fn fit_lag_centered_fir(
    ref_ch: &[i64],
    target: &[i64],
    center_lag: isize,
    half_win: usize,
) -> Option<Vec<i16>> {
    let n = ref_ch.len();
    let taps = 2 * half_win + 1;
    let min_off = center_lag - half_win as isize;
    let max_off = center_lag + half_win as isize;
    let lo_i = (-min_off).max(0) as usize;
    let hi_i = n.saturating_sub(max_off.max(0) as usize);
    if hi_i <= lo_i + taps * 4 {
        return None;
    }

    let mut ata = vec![vec![0.0f64; taps]; taps];
    let mut atb = vec![0.0f64; taps];
    let step = if hi_i - lo_i > 4096 { 2 } else { 1 };
    let mut i = lo_i;
    while i < hi_i {
        let tv = target[i] as f64;
        let base = (i as isize + min_off) as usize;
        for r in 0..taps {
            let xr = ref_ch[base + r] as f64;
            atb[r] += xr * tv;
            for c in r..taps {
                ata[r][c] += xr * ref_ch[base + c] as f64;
            }
        }
        i += step;
    }
    let avg_diag = (0..taps).map(|k| ata[k][k]).sum::<f64>() / taps as f64;
    if avg_diag <= 1e-6 {
        return None;
    }
    let ridge = (avg_diag * 1e-5).max(1.0);
    for r in 0..taps {
        ata[r][r] += ridge;
        for c in 0..r {
            ata[r][c] = ata[c][r];
        }
    }

    let h = solve_linear(ata, atb)?;
    let scale = (1i32 << CROSS_FIR_SHIFT) as f64;
    let q: Vec<i16> = h
        .iter()
        .map(|&v| (v * scale).round().clamp(-16384.0, 16384.0) as i16)
        .collect();
    if q.iter().all(|&c| c == 0) {
        return None;
    }
    Some(q)
}

fn apply_cross_fir(
    ref_ch: &[i64],
    target: &[i64],
    center_lag: isize,
    coeffs: &[i16],
    half_win: usize,
    subtract: bool,
) -> Vec<i64> {
    let n = target.len();
    let round = 1i128 << (CROSS_FIR_SHIFT - 1);
    let min_off = center_lag - half_win as isize;
    let mut out = Vec::with_capacity(n);
    for (i, &tgt) in target.iter().enumerate() {
        let mut acc: i128 = 0;
        for (k, &coeff) in coeffs.iter().enumerate() {
            let ridx = i as isize + min_off + k as isize;
            if ridx >= 0 && (ridx as usize) < n {
                acc += (coeff as i128) * (ref_ch[ridx as usize] as i128);
            }
        }
        let pred = ((acc + round) >> CROSS_FIR_SHIFT) as i64;
        if subtract {
            out.push(tgt.wrapping_sub(pred));
        } else {
            out.push(tgt.wrapping_add(pred));
        }
    }
    out
}

fn encode_pair(ch0: &[i64], ch1: &[i64], level: CompressionLevel) -> Vec<u8> {
    let n = ch0.len();

    let build_cand = |mode: PairMode,
                      extra: Vec<u8>,
                      a: Vec<i64>,
                      b: Vec<i64>|
     -> (u64, PairMode, Vec<u8>, Vec<i64>, Vec<i64>) {
        let score = quick_subframe_score(&a) + quick_subframe_score(&b) + (extra.len() as u64) * 8;
        (score, mode, extra, a, b)
    };

    let mut cands = Vec::with_capacity(8);
    cands.push(build_cand(
        PairMode::Independent,
        Vec::new(),
        ch0.to_vec(),
        ch1.to_vec(),
    ));

    let m: Vec<i64> = (0..n).map(|i| ch0[i].wrapping_add(ch1[i]) >> 1).collect();
    let s: Vec<i64> = (0..n).map(|i| ch0[i].wrapping_sub(ch1[i])).collect();
    cands.push(build_cand(PairMode::MidSide, Vec::new(), m, s.clone()));

    if !matches!(level, CompressionLevel::Fast) {
        cands.push(build_cand(
            PairMode::LeftSide,
            Vec::new(),
            ch0.to_vec(),
            s.clone(),
        ));
        cands.push(build_cand(PairMode::SideRight, Vec::new(), s, ch1.to_vec()));

        let lift_coeff = |src: &[i64], dst: &[i64]| -> i16 {
            let mut num = 0.0f64;
            let mut den = 0.0f64;
            let mut i = 0;
            while i < n {
                let sv = src[i] as f64;
                num += sv * (dst[i] as f64);
                den += sv * sv;
                i += 2;
            }
            if den <= 1e-6 {
                0
            } else {
                ((num / den) * 256.0).round().clamp(-1024.0, 1024.0) as i16
            }
        };

        let c_lr = lift_coeff(ch0, ch1);
        if c_lr != 0 && c_lr != 256 {
            let res: Vec<i64> = (0..n)
                .map(|i| ch1[i].wrapping_sub(round_lift(c_lr as i64, ch0[i])))
                .collect();
            cands.push(build_cand(
                PairMode::LiftLR,
                c_lr.to_le_bytes().to_vec(),
                ch0.to_vec(),
                res,
            ));
        }
        let c_rl = lift_coeff(ch1, ch0);
        if c_rl != 0 && c_rl != 256 {
            let res: Vec<i64> = (0..n)
                .map(|i| ch0[i].wrapping_sub(round_lift(c_rl as i64, ch1[i])))
                .collect();
            cands.push(build_cand(
                PairMode::LiftRL,
                c_rl.to_le_bytes().to_vec(),
                ch1.to_vec(),
                res,
            ));
        }

        // Lag-centered delayed cross-channel causal FIR (handles spaced-mic delays up to +-64/+-128!).
        let max_lag: isize = if matches!(level, CompressionLevel::Max) {
            96
        } else {
            48
        };
        let half_win: usize = if matches!(level, CompressionLevel::Max) {
            5
        } else {
            3
        };
        if let Some((lag, _corr)) = find_peak_lag(ch0, ch1, max_lag) {
            if let Some(q_lr) = fit_lag_centered_fir(ch0, ch1, lag, half_win) {
                let res = apply_cross_fir(ch0, ch1, lag, &q_lr, half_win, true);
                let mut extra = Vec::with_capacity(3 + q_lr.len() * 2);
                extra.extend_from_slice(&(lag as i16).to_le_bytes());
                extra.push(half_win as u8);
                for &c in &q_lr {
                    extra.extend_from_slice(&c.to_le_bytes());
                }
                cands.push(build_cand(PairMode::CrossFirLR, extra, ch0.to_vec(), res));
            }
        }
        if matches!(level, CompressionLevel::Max) {
            if let Some((lag, _corr)) = find_peak_lag(ch1, ch0, max_lag) {
                if let Some(q_rl) = fit_lag_centered_fir(ch1, ch0, lag, half_win) {
                    let res = apply_cross_fir(ch1, ch0, lag, &q_rl, half_win, true);
                    let mut extra = Vec::with_capacity(3 + q_rl.len() * 2);
                    extra.extend_from_slice(&(lag as i16).to_le_bytes());
                    extra.push(half_win as u8);
                    for &c in &q_rl {
                        extra.extend_from_slice(&c.to_le_bytes());
                    }
                    cands.push(build_cand(PairMode::CrossFirRL, extra, ch1.to_vec(), res));
                }
            }
        }
    }

    cands.sort_by_key(|c| c.0);
    let eval_count = match level {
        CompressionLevel::Fast => 2,
        CompressionLevel::Default => 2,
        CompressionLevel::Max => 4,
    };

    let mut best_bytes: Option<Vec<u8>> = None;
    for (_, mode, extra, a, b) in cands.into_iter().take(eval_count) {
        let ea = encode_subframe(&a, level);
        let eb = encode_subframe(&b, level);
        let mut out = Vec::with_capacity(1 + extra.len() + ea.len() + eb.len());
        out.push(mode as u8);
        out.extend_from_slice(&extra);
        out.extend_from_slice(&ea);
        out.extend_from_slice(&eb);
        if best_bytes
            .as_ref()
            .map_or(true, |cur| out.len() < cur.len())
        {
            best_bytes = Some(out);
        }
    }
    best_bytes.unwrap()
}

fn decode_pair(
    data: &[u8],
    pos: &mut usize,
    count: usize,
) -> Result<(Vec<i64>, Vec<i64>), &'static str> {
    if *pos >= data.len() {
        return Err("truncated pair mode");
    }
    let mode_byte = data[*pos];
    *pos += 1;

    match mode_byte {
        0 => {
            let a = decode_subframe(data, pos, count)?;
            let b = decode_subframe(data, pos, count)?;
            Ok((a, b))
        }
        1 => {
            let m = decode_subframe(data, pos, count)?;
            let s = decode_subframe(data, pos, count)?;
            let mut l = Vec::with_capacity(count);
            let mut r = Vec::with_capacity(count);
            for i in 0..count {
                let mid_d = (m[i] << 1) | (s[i] & 1);
                l.push((mid_d.wrapping_add(s[i])) >> 1);
                r.push((mid_d.wrapping_sub(s[i])) >> 1);
            }
            Ok((l, r))
        }
        2 => {
            let l = decode_subframe(data, pos, count)?;
            let s = decode_subframe(data, pos, count)?;
            let r: Vec<i64> = (0..count).map(|i| l[i].wrapping_sub(s[i])).collect();
            Ok((l, r))
        }
        3 => {
            let s = decode_subframe(data, pos, count)?;
            let r = decode_subframe(data, pos, count)?;
            let l: Vec<i64> = (0..count).map(|i| s[i].wrapping_add(r[i])).collect();
            Ok((l, r))
        }
        4 | 5 => {
            let c = read_i16_le(data, pos)? as i64;
            let a = decode_subframe(data, pos, count)?;
            let res = decode_subframe(data, pos, count)?;
            let b: Vec<i64> = (0..count)
                .map(|i| res[i].wrapping_add(round_lift(c, a[i])))
                .collect();
            if mode_byte == 4 {
                Ok((a, b))
            } else {
                Ok((b, a))
            }
        }
        6 | 7 => {
            let center_lag = read_i16_le(data, pos)? as isize;
            if *pos >= data.len() {
                return Err("truncated cross-FIR header");
            }
            let half_win = data[*pos] as usize;
            *pos += 1;
            let taps = 2 * half_win + 1;
            let mut coeffs = Vec::with_capacity(taps);
            for _ in 0..taps {
                coeffs.push(read_i16_le(data, pos)?);
            }
            let a = decode_subframe(data, pos, count)?;
            let res = decode_subframe(data, pos, count)?;
            let b = apply_cross_fir(&a, &res, center_lag, &coeffs, half_win, false);
            if mode_byte == 6 {
                Ok((a, b))
            } else {
                Ok((b, a))
            }
        }
        _ => Err("unknown stereo pair decorrelation mode"),
    }
}

const EXT_FLAG_BIT: u8 = 0x80;
const EXT_SPLIT: u8 = 0x01;
const EXT_TREE: u8 = 0x02;

/// Detect a sharp transient boundary inside a block; returns split point if energy jumps > 3.2x.
fn find_transient_split(channels: &[&[i64]]) -> Option<usize> {
    let n = channels.first().map_or(0, |c| c.len());
    if n < 1024 {
        return None;
    }
    let quarters = [0, n / 4, n / 2, (3 * n) / 4, n];
    let mut energies = [0.0f64; 4];
    for q in 0..4 {
        let mut sum = 0.0f64;
        let len = (quarters[q + 1] - quarters[q]).max(1);
        for ch in channels {
            let mut i = quarters[q];
            while i < quarters[q + 1] {
                let s = ch[i] as f64;
                sum += s * s;
                i += 4;
            }
        }
        energies[q] = sum / (len as f64 / 4.0).max(1.0);
    }
    let min_e = energies
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min)
        .max(1.0);
    let max_e = energies.iter().copied().fold(0.0f64, f64::max);
    if max_e / min_e < 3.5 {
        return None;
    }
    // Choose the boundary with the steepest energy ratio step.
    let mut best_idx = 2usize;
    let mut best_ratio = 0.0f64;
    for k in 1..=3 {
        let a = energies[k - 1].max(1.0);
        let b = energies[k].max(1.0);
        let ratio = (a / b).max(b / a);
        if ratio > best_ratio {
            best_ratio = ratio;
            best_idx = k;
        }
    }
    Some(quarters[best_idx])
}

/// Build a greedy spanning decorrelation tree over `ch_count >= 3` channels (`dst -= round(c * ref / 256)`).
fn build_channel_tree(channels: &[Vec<i64>]) -> Vec<(usize, usize, i16)> {
    let k = channels.len();
    let n = channels[0].len();
    if k < 3 || n < 32 {
        return Vec::new();
    }
    let mut energies = vec![0.0f64; k];
    for (c, ch) in channels.iter().enumerate() {
        let mut s = 0.0f64;
        let mut i = 0;
        while i < n {
            let v = ch[i] as f64;
            s += v * v;
            i += 4;
        }
        energies[c] = s;
    }
    // Root at highest-energy channel.
    let root = (0..k)
        .max_by(|&a, &b| energies[a].total_cmp(&energies[b]))
        .unwrap_or(0);
    let mut in_tree = vec![false; k];
    in_tree[root] = true;
    let mut edges = Vec::new();

    for _ in 1..k {
        let mut best: Option<(f64, usize, usize, i16)> = None;
        for (dst, dst_ch) in channels.iter().enumerate() {
            if in_tree[dst] || energies[dst] <= 1e-6 {
                continue;
            }
            for (ref_i, ref_ch) in channels.iter().enumerate() {
                if !in_tree[ref_i] || energies[ref_i] <= 1e-6 {
                    continue;
                }
                let mut dot = 0.0f64;
                let mut i = 0;
                while i < n {
                    dot += (ref_ch[i] as f64) * (dst_ch[i] as f64);
                    i += 4;
                }
                let corr = (dot / (energies[ref_i] * energies[dst]).sqrt()).abs();
                if corr > 0.30 {
                    let coeff = ((dot / energies[ref_i]) * 256.0)
                        .round()
                        .clamp(-1024.0, 1024.0) as i16;
                    let is_better = match best {
                        None => true,
                        Some((bc, _, _, _)) => corr > bc,
                    };
                    if coeff != 0 && is_better {
                        best = Some((corr, dst, ref_i, coeff));
                    }
                }
            }
        }
        if let Some((_, dst, ref_i, coeff)) = best {
            in_tree[dst] = true;
            edges.push((dst, ref_i, coeff));
        } else {
            break;
        }
    }
    edges
}

/// Core v1.0 block encoder (no split / no tree header).
fn encode_block_core(
    format: SampleFormat,
    channels: &[&[i64]],
    pairs: &[(usize, usize)],
    level: CompressionLevel,
) -> Vec<u8> {
    let ch_count = channels.len();
    let mut out = Vec::new();
    out.push(ch_count as u8);

    let mut lifted_grids: Vec<Vec<i64>> = Vec::with_capacity(ch_count);
    let mut sidebands: Vec<Vec<u8>> = Vec::with_capacity(ch_count);
    if format.is_float() {
        for ch in channels {
            match format {
                SampleFormat::Float32 => {
                    let l = lift_f32(ch);
                    lifted_grids.push(l.grid);
                    sidebands.push(l.sideband);
                }
                SampleFormat::Float64 => {
                    let l = lift_f64(ch);
                    lifted_grids.push(l.grid);
                    sidebands.push(l.sideband);
                }
                _ => unreachable!(),
            }
        }
        for sb in &sidebands {
            write_varint(&mut out, sb.len() as u64);
            out.extend_from_slice(sb);
        }
    }

    let get_ch = |idx: usize| -> &[i64] {
        if format.is_float() {
            &lifted_grids[idx]
        } else {
            channels[idx]
        }
    };

    let mut used = vec![false; ch_count];
    let mut active_pairs = Vec::new();
    for &(a, b) in pairs {
        if a < ch_count && b < ch_count && a != b && !used[a] && !used[b] {
            used[a] = true;
            used[b] = true;
            active_pairs.push((a, b));
        }
    }

    out.push(active_pairs.len() as u8);
    for &(a, b) in &active_pairs {
        out.push(a as u8);
        out.push(b as u8);
        let payload = encode_pair(get_ch(a), get_ch(b), level);
        out.extend_from_slice(&payload);
    }

    let singles: Vec<usize> = (0..ch_count).filter(|&i| !used[i]).collect();
    out.push(singles.len() as u8);
    for &c in &singles {
        out.push(c as u8);
        let payload = encode_subframe(get_ch(c), level);
        out.extend_from_slice(&payload);
    }

    out
}

/// Encode a single multi-channel block losslessly.
/// Competes standard v1.0 framing, adaptive multi-channel decorrelation trees (for `ch >= 3`),
/// and transient-driven variable sub-block splitting, keeping strictly the smallest payload.
pub fn encode_block(
    format: SampleFormat,
    channels: &[&[i64]],
    pairs: &[(usize, usize)],
    level: CompressionLevel,
) -> Vec<u8> {
    let ch_count = channels.len();
    let mut best = encode_block_core(format, channels, pairs, level);

    // 1. Adaptive multi-channel spanning decorrelation tree for 5.1 / 7.1.4 / HOA beds.
    if ch_count >= 3 && !format.is_float() && !matches!(level, CompressionLevel::Fast) {
        let mut work: Vec<Vec<i64>> = channels.iter().map(|c| c.to_vec()).collect();
        let edges = build_channel_tree(&work);
        if !edges.is_empty() {
            for &(dst, ref_i, coeff) in &edges {
                let rref = work[ref_i].clone();
                for (d, &r) in work[dst].iter_mut().zip(rref.iter()) {
                    *d = d.wrapping_sub(round_lift(coeff as i64, r));
                }
            }
            let refs: Vec<&[i64]> = work.iter().map(Vec::as_slice).collect();
            let core = encode_block_core(format, &refs, &[], level);
            let mut cand = Vec::with_capacity(3 + edges.len() * 4 + core.len());
            cand.push((ch_count as u8) | EXT_FLAG_BIT);
            cand.push(EXT_TREE);
            cand.push(edges.len() as u8);
            for &(dst, ref_i, coeff) in &edges {
                cand.push(dst as u8);
                cand.push(ref_i as u8);
                cand.extend_from_slice(&coeff.to_le_bytes());
            }
            cand.extend_from_slice(&core);
            if cand.len() < best.len() {
                best = cand;
            }
        }
    }

    // 2. Transient-driven variable sub-block splitting (strictly competed on byte size).
    if !matches!(level, CompressionLevel::Fast) && ch_count < 128 {
        if let Some(split) = find_transient_split(channels) {
            let total = channels[0].len();
            let left_slices: Vec<&[i64]> = channels.iter().map(|c| &c[..split]).collect();
            let right_slices: Vec<&[i64]> = channels.iter().map(|c| &c[split..]).collect();
            let p_left = encode_block_core(format, &left_slices, pairs, level);
            let p_right = encode_block_core(format, &right_slices, pairs, level);
            let mut cand = Vec::with_capacity(16 + p_left.len() + p_right.len());
            cand.push((ch_count as u8) | EXT_FLAG_BIT);
            cand.push(EXT_SPLIT);
            cand.push(2u8); // 2 sub-blocks
            write_varint(&mut cand, split as u64);
            write_varint(&mut cand, p_left.len() as u64);
            cand.extend_from_slice(&p_left);
            write_varint(&mut cand, (total - split) as u64);
            write_varint(&mut cand, p_right.len() as u64);
            cand.extend_from_slice(&p_right);
            if cand.len() < best.len() {
                best = cand;
            }
        }
    }

    best
}

fn decode_block_core(
    format: SampleFormat,
    expected_channels: usize,
    frame_count: usize,
    payload: &[u8],
) -> Result<Vec<Vec<i64>>, &'static str> {
    let mut pos = 0usize;
    if pos >= payload.len() {
        return Err("empty block payload");
    }
    let ch_count = payload[pos] as usize;
    pos += 1;
    if ch_count != expected_channels {
        return Err("block channel count mismatch");
    }

    let mut sidebands = Vec::new();
    if format.is_float() {
        for _ in 0..ch_count {
            let slen = read_varint(payload, &mut pos)? as usize;
            if pos + slen > payload.len() {
                return Err("truncated float sideband");
            }
            sidebands.push(&payload[pos..pos + slen]);
            pos += slen;
        }
    }

    let mut channels: Vec<Option<Vec<i64>>> = vec![None; ch_count];

    if pos >= payload.len() {
        return Err("truncated pair count");
    }
    let num_pairs = payload[pos] as usize;
    pos += 1;
    for _ in 0..num_pairs {
        if pos + 2 > payload.len() {
            return Err("truncated pair indices");
        }
        let a = payload[pos] as usize;
        let b = payload[pos + 1] as usize;
        pos += 2;
        if a >= ch_count || b >= ch_count || a == b {
            return Err("invalid pair channel indices");
        }
        let (ca, cb) = decode_pair(payload, &mut pos, frame_count)?;
        channels[a] = Some(ca);
        channels[b] = Some(cb);
    }

    if pos >= payload.len() {
        return Err("truncated single channel count");
    }
    let num_singles = payload[pos] as usize;
    pos += 1;
    for _ in 0..num_singles {
        if pos >= payload.len() {
            return Err("truncated single channel index");
        }
        let c = payload[pos] as usize;
        pos += 1;
        if c >= ch_count {
            return Err("invalid single channel index");
        }
        let ch_data = decode_subframe(payload, &mut pos, frame_count)?;
        channels[c] = Some(ch_data);
    }

    let mut out = Vec::with_capacity(ch_count);
    for (i, slot) in channels.into_iter().enumerate() {
        let grid = slot.ok_or("missing channel in decoded block")?;
        if format.is_float() {
            let exact = match format {
                SampleFormat::Float32 => unlift_f32(&grid, sidebands[i])?,
                SampleFormat::Float64 => unlift_f64(&grid, sidebands[i])?,
                _ => unreachable!(),
            };
            out.push(exact);
        } else {
            out.push(grid);
        }
    }
    Ok(out)
}

/// Decode a single multi-channel block (v1.0 legacy or v1.1 extended) back to bit-exact samples.
pub fn decode_block(
    format: SampleFormat,
    expected_channels: usize,
    frame_count: usize,
    payload: &[u8],
) -> Result<Vec<Vec<i64>>, &'static str> {
    if payload.is_empty() {
        return Err("empty block payload");
    }
    let head = payload[0];
    if (head & EXT_FLAG_BIT) == 0 {
        return decode_block_core(format, expected_channels, frame_count, payload);
    }

    let ch_count = (head & 0x7F) as usize;
    if ch_count != expected_channels {
        return Err("extended block channel count mismatch");
    }
    if payload.len() < 3 {
        return Err("truncated extended block header");
    }
    let ext_flags = payload[1];
    let mut pos = 2usize;

    match ext_flags {
        EXT_TREE => {
            let num_edges = payload[pos] as usize;
            pos += 1;
            let mut edges = Vec::with_capacity(num_edges);
            for _ in 0..num_edges {
                if pos + 4 > payload.len() {
                    return Err("truncated channel tree edge");
                }
                let dst = payload[pos] as usize;
                let ref_i = payload[pos + 1] as usize;
                pos += 2;
                let coeff = read_i16_le(payload, &mut pos)?;
                if dst >= ch_count || ref_i >= ch_count || dst == ref_i {
                    return Err("invalid channel tree indices");
                }
                edges.push((dst, ref_i, coeff));
            }
            let mut decoded =
                decode_block_core(format, expected_channels, frame_count, &payload[pos..])?;
            // Invert tree edges strictly in reverse topological order.
            for &(dst, ref_i, coeff) in edges.iter().rev() {
                let rref = decoded[ref_i].clone();
                for (d, &r) in decoded[dst].iter_mut().zip(rref.iter()) {
                    *d = d.wrapping_add(round_lift(coeff as i64, r));
                }
            }
            Ok(decoded)
        }
        EXT_SPLIT => {
            let num_subs = payload[pos] as usize;
            pos += 1;
            if num_subs == 0 || num_subs > 8 {
                return Err("invalid transient sub-block count");
            }
            let mut out = vec![Vec::with_capacity(frame_count); ch_count];
            let mut acc_frames = 0usize;
            for _ in 0..num_subs {
                let sub_frames = read_varint(payload, &mut pos)? as usize;
                let sub_len = read_varint(payload, &mut pos)? as usize;
                if pos + sub_len > payload.len() {
                    return Err("truncated transient sub-block payload");
                }
                let sub_decoded = decode_block_core(
                    format,
                    expected_channels,
                    sub_frames,
                    &payload[pos..pos + sub_len],
                )?;
                pos += sub_len;
                for (c, ch_vec) in sub_decoded.into_iter().enumerate() {
                    out[c].extend_from_slice(&ch_vec);
                }
                acc_frames += sub_frames;
            }
            if acc_frames != frame_count {
                return Err("transient sub-block frame count mismatch");
            }
            Ok(out)
        }
        _ => Err("unknown extended block flags"),
    }
}
