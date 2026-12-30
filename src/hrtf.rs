//! Pure-Rust radix-2 Cooley-Tukey FFT & HRTF impulse-response convolution engine.
//!
//! Includes:
//! - Analytical pinna/concha/head-shadow HRIR generator (252 directions: 36 az × 7 el)
//! - External measured HRIR bank loader (`.ahri` binary format for custom KEMAR/SOFA exports)
//! - Overlap-add partitioned FFT binaural convolution

use std::f64::consts::PI;
use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct Cpx {
    pub re: f64,
    pub im: f64,
}

impl Cpx {
    #[inline]
    pub const fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }
}

/// In-place radix-2 Cooley-Tukey FFT (`len` must be a power of 2).
pub fn fft(buf: &mut [Cpx], inverse: bool) {
    let n = buf.len();
    debug_assert!(n.is_power_of_two());

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            buf.swap(i, j);
        }
    }

    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2usize;
    while len <= n {
        let ang = sign * 2.0 * PI / len as f64;
        let wlen = Cpx::new(ang.cos(), ang.sin());
        let half = len >> 1;
        let mut i = 0;
        while i < n {
            let mut w = Cpx::new(1.0, 0.0);
            for k in 0..half {
                let u = buf[i + k];
                let t = buf[i + k + half];
                let v = Cpx::new(t.re * w.re - t.im * w.im, t.re * w.im + t.im * w.re);
                buf[i + k] = Cpx::new(u.re + v.re, u.im + v.im);
                buf[i + k + half] = Cpx::new(u.re - v.re, u.im - v.im);
                let next_re = w.re * wlen.re - w.im * wlen.im;
                let next_im = w.re * wlen.im + w.im * wlen.re;
                w = Cpx::new(next_re, next_im);
            }
            i += len;
        }
        len <<= 1;
    }

    if inverse {
        let inv_n = 1.0 / n as f64;
        for c in buf.iter_mut() {
            c.re *= inv_n;
            c.im *= inv_n;
        }
    }
}

/// One stereo Head-Related Impulse Response pair `(left_ir, right_ir)`.
#[derive(Debug, Clone)]
pub struct HrirPair {
    pub azimuth_deg: f64,
    pub elevation_deg: f64,
    pub left: Vec<f64>,
    pub right: Vec<f64>,
}

/// Complete HRIR bank used for FFT binaural convolution.
#[derive(Debug, Clone)]
pub struct HrirBank {
    pub sample_rate: u32,
    pub ir_len: usize,
    pub pairs: Vec<HrirPair>,
    pub source_name: String,
}

impl HrirBank {
    /// Built-in parametric pinna + head-shadow diffraction HRIR bank (252 directions).
    /// Note: analytical model (not a third-party measured KEMAR dataset); swap in any real
    /// measured HRIR bank via `load_ahri`.
    pub fn parametric(sample_rate: u32, ir_len: usize) -> Self {
        let sr = sample_rate as f64;
        let head_r = 0.0875;
        let speed = 343.0;
        let max_itd_samples = ((head_r / speed) * (PI * 0.5 + 1.0) * sr).ceil() as usize;
        // Scale impulse length and FFT window so high sample rates (88.2–384 kHz) never wrap or truncate ITD.
        let min_ir_len = max_itd_samples
            .saturating_mul(2)
            .saturating_add(32)
            .next_power_of_two()
            .max(64);
        let ir_len = ir_len.max(min_ir_len);
        let n_fft = ir_len.next_power_of_two().max(64);
        let mut pairs = Vec::with_capacity(36 * 7);
        let elevs = [-30.0, -15.0, 0.0, 15.0, 30.0, 50.0, 75.0];

        for &el_deg in &elevs {
            for az_i in 0..36 {
                let az_deg = -180.0 + az_i as f64 * 10.0;
                let az = az_deg * PI / 180.0;
                let el = el_deg * PI / 180.0;
                let eff_sin = (az.sin() * el.cos()).clamp(-1.0, 1.0);
                let itd_sec = (head_r / speed) * (eff_sin + eff_sin.asin());
                let base_delay = (ir_len as f64 * 0.25).max(8.0);
                let (d_l, d_r) = if itd_sec >= 0.0 {
                    (base_delay + itd_sec * sr, base_delay)
                } else {
                    (base_delay, base_delay - itd_sec * sr)
                };

                // Spectral pinna + head-shadow shaping synthesized via IFFT for smooth phase.
                let make_ear = |delay: f64, contra: f64| -> Vec<f64> {
                    let mut spec = vec![Cpx::new(0.0, 0.0); n_fft];
                    let fc_shadow = 1600.0 + (1.0 - contra) * 14000.0;
                    // Elevation-dependent concha/pinna notch (6.5 kHz low -> 10.5 kHz overhead)
                    let f_notch = 7200.0 + el.sin() * 3200.0;
                    let front_boost = if az.cos() > 0.0 { 1.0 } else { 0.80 };
                    for (k, slot) in spec.iter_mut().enumerate().take(n_fft / 2 + 1) {
                        let freq = k as f64 * sr / n_fft as f64;
                        let shadow = 1.0 / (1.0 + (freq / fc_shadow).powi(2)).sqrt();
                        let notch_d = (freq - f_notch) / 1400.0;
                        let pinna = 1.0 - 0.36 * (-notch_d * notch_d).exp();
                        let rear_hf = if az.cos() < 0.0 {
                            1.0 - 0.25 * (-az.cos()) * (freq / (sr * 0.5))
                        } else {
                            1.0
                        };
                        let mag = (shadow * pinna * rear_hf * front_boost * (1.0 - 0.48 * contra))
                            .clamp(0.04, 1.3);
                        let ph = -2.0 * PI * k as f64 * delay / n_fft as f64;
                        let im = if k == 0 || k == n_fft / 2 {
                            0.0
                        } else {
                            mag * ph.sin()
                        };
                        *slot = Cpx::new(mag * ph.cos(), im);
                    }
                    for k in 1..(n_fft / 2) {
                        spec[n_fft - k] = Cpx::new(spec[k].re, -spec[k].im);
                    }
                    fft(&mut spec, true);
                    let mut ir = Vec::with_capacity(ir_len);
                    for (i, c) in spec.iter().enumerate().take(ir_len) {
                        // Gentle Tukey end taper to avoid truncation clicks
                        let w = if i + 8 > ir_len {
                            0.5 * (1.0 + ((ir_len - 1 - i) as f64 / 8.0 * PI).cos())
                        } else {
                            1.0
                        };
                        ir.push(c.re * w);
                    }
                    ir
                };

                let contra_l = eff_sin.max(0.0);
                let contra_r = (-eff_sin).max(0.0);
                pairs.push(HrirPair {
                    azimuth_deg: az_deg,
                    elevation_deg: el_deg,
                    left: make_ear(d_l, contra_l),
                    right: make_ear(d_r, contra_r),
                });
            }
        }

        Self {
            sample_rate,
            ir_len,
            pairs,
            source_name: "parametric-pinna-v1".into(),
        }
    }

    /// Load a simple binary `.ahri` measured HRIR bank (`b"AHRI"`, u32 sr, u32 ir_len, u32 count,
    /// then `count` entries of `[f32 az, f32 el, f32 left[ir_len], f32 right[ir_len]]`).
    pub fn load_ahri(path: &Path) -> Result<Self, String> {
        const MAX_IR_LEN: usize = 16_384;
        const MAX_ENTRIES: usize = 65_536;
        const MAX_AHRI_BYTES: u64 = 256 * 1024 * 1024;
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|e| format!("failed to open HRIR {}: {e}", path.display()))?
            .take(MAX_AHRI_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("failed to read HRIR {}: {e}", path.display()))?;
        if bytes.len() as u64 > MAX_AHRI_BYTES {
            return Err(format!(
                ".ahri HRIR file exceeds {MAX_AHRI_BYTES} byte safety limit"
            ));
        }
        if bytes.len() < 16 || &bytes[0..4] != b"AHRI" {
            return Err("invalid .ahri HRIR file (expected AHRI magic)".into());
        }
        let sample_rate = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        let ir_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let count = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        if sample_rate == 0 {
            return Err("invalid .ahri HRIR sample rate (must be non-zero)".into());
        }
        if ir_len == 0 || ir_len > MAX_IR_LEN {
            return Err(format!(
                "invalid .ahri IR length {ir_len} (must be in 1..={MAX_IR_LEN})"
            ));
        }
        if count == 0 || count > MAX_ENTRIES {
            return Err(format!(
                "invalid .ahri direction count {count} (must be in 1..={MAX_ENTRIES})"
            ));
        }
        let mut pos = 16usize;
        let entry_bytes = ir_len
            .checked_mul(8)
            .and_then(|v| v.checked_add(8))
            .ok_or("invalid .ahri entry size overflow")?;
        let total_needed = count
            .checked_mul(entry_bytes)
            .and_then(|v| v.checked_add(pos))
            .ok_or("invalid .ahri total size overflow")?;
        if total_needed > bytes.len() {
            return Err("truncated .ahri HRIR entries".into());
        }
        let mut pairs = Vec::with_capacity(count);
        for _ in 0..count {
            let az = f32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as f64;
            let el = f32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as f64;
            if !az.is_finite() || !el.is_finite() {
                return Err("non-finite azimuth/elevation in .ahri bank".into());
            }
            pos += 8;
            let mut left = Vec::with_capacity(ir_len);
            let mut right = Vec::with_capacity(ir_len);
            for _ in 0..ir_len {
                let s = f32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as f64;
                if !s.is_finite() {
                    return Err("non-finite left HRIR tap in .ahri bank".into());
                }
                left.push(s);
                pos += 4;
            }
            for _ in 0..ir_len {
                let s = f32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as f64;
                if !s.is_finite() {
                    return Err("non-finite right HRIR tap in .ahri bank".into());
                }
                right.push(s);
                pos += 4;
            }
            pairs.push(HrirPair {
                azimuth_deg: az,
                elevation_deg: el,
                left,
                right,
            });
        }
        Ok(Self {
            sample_rate,
            ir_len,
            pairs,
            source_name: path.display().to_string(),
        })
    }

    /// Find nearest HRIR pair for `(az_deg, el_deg)` on the unit sphere.
    pub fn nearest(&self, az_deg: f64, el_deg: f64) -> &HrirPair {
        let to_vec = |az: f64, el: f64| {
            let a = az * PI / 180.0;
            let e = el * PI / 180.0;
            [e.cos() * a.sin(), e.cos() * a.cos(), e.sin()]
        };
        let target = to_vec(az_deg, el_deg);
        let mut best_idx = 0usize;
        let mut best_dot = f64::NEG_INFINITY;
        for (i, p) in self.pairs.iter().enumerate() {
            let v = to_vec(p.azimuth_deg, p.elevation_deg);
            let dot = target[0] * v[0] + target[1] * v[1] + target[2] * v[2];
            if dot > best_dot {
                best_dot = dot;
                best_idx = i;
            }
        }
        &self.pairs[best_idx]
    }
}

/// Convolve one mono block with an HRIR pair using overlap-add FFT and accumulate into `(out_l, out_r)`.
pub fn convolve_block_fft_add(
    mono: &[f64],
    ir: &HrirPair,
    gain: f64,
    out_l: &mut [f64],
    out_r: &mut [f64],
    out_offset: usize,
) {
    let n = mono.len();
    let ir_len = ir.left.len();
    if n == 0 || ir_len == 0 {
        return;
    }
    let fft_len = (n + ir_len).next_power_of_two();
    let mut x_spec = vec![Cpx::new(0.0, 0.0); fft_len];
    for (i, &s) in mono.iter().enumerate() {
        x_spec[i] = Cpx::new(s * gain, 0.0);
    }
    fft(&mut x_spec, false);

    let run_ear = |ear_ir: &[f64], dst: &mut [f64]| {
        let mut h_spec = vec![Cpx::new(0.0, 0.0); fft_len];
        for (i, &h) in ear_ir.iter().enumerate() {
            h_spec[i] = Cpx::new(h, 0.0);
        }
        fft(&mut h_spec, false);
        for (h, x) in h_spec.iter_mut().zip(x_spec.iter()) {
            let re = x.re * h.re - x.im * h.im;
            let im = x.re * h.im + x.im * h.re;
            *h = Cpx::new(re, im);
        }
        fft(&mut h_spec, true);
        let limit = (n + ir_len - 1).min(dst.len().saturating_sub(out_offset));
        for (i, c) in h_spec.iter().enumerate().take(limit) {
            dst[out_offset + i] += c.re;
        }
    };

    run_ear(&ir.left, out_l);
    run_ear(&ir.right, out_r);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_roundtrip_and_hrir_itd_direction() {
        let mut buf: Vec<Cpx> = (0..64)
            .map(|i| Cpx::new((i as f64 * 0.37).sin(), 0.0))
            .collect();
        let orig = buf.clone();
        fft(&mut buf, false);
        fft(&mut buf, true);
        for (a, b) in buf.iter().zip(orig.iter()) {
            assert!((a.re - b.re).abs() < 1e-10 && a.im.abs() < 1e-10);
        }

        // Source hard right (+90°) should hit right ear earlier / louder than left ear.
        let bank = HrirBank::parametric(48_000, 64);
        let pair = bank.nearest(90.0, 0.0);
        let e_l: f64 = pair.left.iter().map(|v| v * v).sum();
        let e_r: f64 = pair.right.iter().map(|v| v * v).sum();
        assert!(e_r > e_l * 1.8, "expected right-ear energy dominance");

        // At 96 kHz, ir_len must scale beyond 64 so ITD delay never truncates or wraps.
        let bank96 = HrirBank::parametric(96_000, 64);
        assert!(bank96.ir_len >= 128, "ir_len={}", bank96.ir_len);
        let p96 = bank96.nearest(90.0, 0.0);
        let el96: f64 = p96.left.iter().map(|v| v * v).sum();
        let er96: f64 = p96.right.iter().map(|v| v * v).sum();
        assert!(er96 > el96 * 1.8, "expected 96 kHz right-ear dominance");
        assert!(p96
            .left
            .iter()
            .chain(p96.right.iter())
            .all(|v| v.is_finite()));
    }
}
