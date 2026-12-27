//! 100% bit-exact IEEE-754 Float32 & Float64 <-> integer grid lifting.
//!
//! Normal audio floats share a small exponent window below `e_ref`, so lifting them onto an
//! exact integer grid lets LPC/LMS + rANS compress float masters dramatically while preserving
//! EVERY SINGLE BIT — including headroom > 0 dBFS, `-0.0`, subnormals, `Inf`, and `NaN` payloads.

use crate::bits::{read_u32_le, read_u64_le, read_varint, write_varint, BitReader, BitWriter};

/// Lifted integer representation of a single float32 channel frame.
pub struct LiftedFloat32 {
    pub grid: Vec<i64>,
    pub sideband: Vec<u8>,
}

/// Lift exact IEEE-754 `u32` bit patterns into a predictable integer grid + lossless sideband.
pub fn lift_f32(raw_bits: &[i64]) -> LiftedFloat32 {
    let n = raw_bits.len();
    if n == 0 {
        return LiftedFloat32 {
            grid: Vec::new(),
            sideband: Vec::new(),
        };
    }

    // Choose reference exponent `e_ref` as the maximum finite normal exponent shared nicely.
    let mut exp_hist = [0usize; 256];
    let mut max_exp = -1i32;
    for &s in raw_bits {
        let bits = s as u32;
        let exp = ((bits >> 23) & 0xFF) as i32;
        if (1..=254).contains(&exp) {
            exp_hist[exp as usize] += 1;
            if exp > max_exp {
                max_exp = exp;
            }
        }
    }

    // Guard against a single wild outlier exponent (e.g. 1e20) destroying grid alignment.
    let e_ref = if max_exp < 0 {
        127i32
    } else {
        let mut best_e = max_exp;
        let mut best_cov = 0usize;
        for cand in (1..=max_exp).rev() {
            let lo = (cand - 23).max(1);
            let cov: usize = exp_hist[lo as usize..=cand as usize].iter().sum();
            if cov > best_cov {
                best_cov = cov;
                best_e = cand;
            }
            if best_cov >= n * 95 / 100 {
                break;
            }
        }
        best_e
    };

    let mut grid = Vec::with_capacity(n);
    let mut low_bw = BitWriter::new();
    let mut any_low_nonzero = false;
    let mut specials: Vec<(usize, u32)> = Vec::new();

    for (i, &s) in raw_bits.iter().enumerate() {
        let bits = s as u32;
        let sign = bits >> 31;
        let exp = ((bits >> 23) & 0xFF) as i32;
        let mant = bits & 0x7F_FFFF;

        if exp >= 1 && exp <= e_ref && (e_ref - exp) <= 23 {
            let shift = (e_ref - exp) as u32;
            let full_mant = (1u32 << 23) | mant;
            let mag = (full_mant >> shift) as i64;
            let q = if sign != 0 { -mag } else { mag };
            grid.push(q);
            if shift > 0 {
                let low_mask = (1u32 << shift) - 1;
                let low = mant & low_mask;
                if low != 0 {
                    any_low_nonzero = true;
                }
                low_bw.write_bits(low as u64, shift);
            }
        } else if bits == 0 {
            // Exact +0.0 maps cleanly to q = 0 with zero exception overhead!
            grid.push(0);
        } else {
            // -0.0, subnormals, very small exponents (< e_ref - 23), > e_ref, Inf, NaN.
            grid.push(0);
            specials.push((i, bits));
        }
    }

    let mut side = Vec::new();
    side.push(e_ref as u8);
    let flags = if any_low_nonzero { 1u8 } else { 0u8 };
    side.push(flags);

    if any_low_nonzero {
        let low_bytes = low_bw.finish();
        write_varint(&mut side, low_bytes.len() as u64);
        side.extend_from_slice(&low_bytes);
    }

    write_varint(&mut side, specials.len() as u64);
    let mut prev = 0usize;
    for (idx, bits) in specials {
        write_varint(&mut side, (idx - prev) as u64);
        side.extend_from_slice(&bits.to_le_bytes());
        prev = idx + 1;
    }

    LiftedFloat32 {
        grid,
        sideband: side,
    }
}

/// Reconstruct exact IEEE-754 `u32` bit patterns from integer grid + sideband.
pub fn unlift_f32(grid: &[i64], sideband: &[u8]) -> Result<Vec<i64>, &'static str> {
    let mut pos = 0usize;
    if pos + 2 > sideband.len() {
        return Err("truncated float32 sideband");
    }
    let e_ref = sideband[pos] as i32;
    let flags = sideband[pos + 1];
    pos += 2;
    let has_low = (flags & 1) != 0;

    let low_bytes = if has_low {
        let len_u64 = read_varint(sideband, &mut pos)?;
        let len = usize::try_from(len_u64).map_err(|_| "float32 low-bits length overflow")?;
        let end = pos
            .checked_add(len)
            .ok_or("float32 low-bits offset overflow")?;
        if end > sideband.len() {
            return Err("truncated float32 low-bits lane");
        }
        let slice = &sideband[pos..end];
        pos = end;
        slice
    } else {
        &[]
    };
    let mut low_br = BitReader::new(low_bytes);

    let spec_u64 = read_varint(sideband, &mut pos)?;
    let spec_count = usize::try_from(spec_u64).map_err(|_| "float32 exception count overflow")?;
    if spec_count > (sideband.len() - pos) / 5 {
        return Err("float32 exception count exceeds sideband size");
    }
    let mut specials = Vec::with_capacity(spec_count);
    let mut idx_acc = 0usize;
    for _ in 0..spec_count {
        let delta_u64 = read_varint(sideband, &mut pos)?;
        let delta = usize::try_from(delta_u64).map_err(|_| "float32 exception delta overflow")?;
        let bits = read_u32_le(sideband, &mut pos)?;
        idx_acc = idx_acc
            .checked_add(delta)
            .ok_or("float32 exception idx overflow")?;
        if idx_acc >= grid.len() {
            return Err("float32 exception index out of bounds");
        }
        specials.push((idx_acc, bits));
        idx_acc += 1;
    }

    let mut out = Vec::with_capacity(grid.len());
    let mut sp = 0usize;
    for (i, &q) in grid.iter().enumerate() {
        if sp < specials.len() && specials[sp].0 == i {
            out.push(specials[sp].1 as u64 as i64);
            sp += 1;
        } else if q == 0 {
            out.push(0); // exact +0.0
        } else {
            let sign = if q < 0 { 1u32 } else { 0u32 };
            let mag = q.unsigned_abs();
            if mag == 0 || mag >= (1u64 << 24) {
                return Err("float32 grid magnitude out of bounds");
            }
            let mag32 = mag as u32;
            let msb = 31 - mag32.leading_zeros();
            let shift = 23 - msb;
            let exp = e_ref - shift as i32;
            if !(1..=254).contains(&exp) {
                return Err("float32 reconstructed exponent out of range");
            }
            let mut mant = (mag32 << shift) & 0x7F_FFFF;
            if has_low && shift > 0 {
                let low = low_br.read_bits(shift)? as u32;
                mant |= low;
            }
            let bits = (sign << 31) | ((exp as u32) << 23) | mant;
            out.push(bits as u64 as i64);
        }
    }
    Ok(out)
}

/// Lifted integer representation of a single float64 channel frame.
pub struct LiftedFloat64 {
    pub grid: Vec<i64>,
    pub sideband: Vec<u8>,
}

/// Lift exact IEEE-754 `u64` bit patterns into a predictable `i64` grid + lossless sideband.
/// Uses up to 52-bit mantissa window (`e_ref - exp <= 52`), fitting cleanly in signed `i64`.
pub fn lift_f64(raw_bits: &[i64]) -> LiftedFloat64 {
    let n = raw_bits.len();
    if n == 0 {
        return LiftedFloat64 {
            grid: Vec::new(),
            sideband: Vec::new(),
        };
    }

    let mut max_exp = -1i32;
    let mut exp_counts = std::collections::BTreeMap::<i32, usize>::new();
    for &s in raw_bits {
        let bits = s as u64;
        let exp = ((bits >> 52) & 0x7FF) as i32;
        if (1..=2046).contains(&exp) {
            *exp_counts.entry(exp).or_insert(0) += 1;
            if exp > max_exp {
                max_exp = exp;
            }
        }
    }

    let e_ref = if max_exp < 0 {
        1023i32
    } else {
        let mut best_e = max_exp;
        let mut best_cov = 0usize;
        for &cand in exp_counts.keys().rev() {
            let lo = (cand - 52).max(1);
            let cov: usize = exp_counts.range(lo..=cand).map(|(_, &c)| c).sum();
            if cov > best_cov {
                best_cov = cov;
                best_e = cand;
            }
            if best_cov >= n * 95 / 100 {
                break;
            }
        }
        best_e
    };

    let mut grid = Vec::with_capacity(n);
    let mut low_bw = BitWriter::new();
    let mut any_low_nonzero = false;
    let mut specials: Vec<(usize, u64)> = Vec::new();

    for (i, &s) in raw_bits.iter().enumerate() {
        let bits = s as u64;
        let sign = bits >> 63;
        let exp = ((bits >> 52) & 0x7FF) as i32;
        let mant = bits & 0xF_FFFF_FFFF_FFFF;

        if exp >= 1 && exp <= e_ref && (e_ref - exp) <= 52 {
            let shift = (e_ref - exp) as u32;
            let full_mant = (1u64 << 52) | mant;
            let mag = (full_mant >> shift) as i64;
            let q = if sign != 0 { -mag } else { mag };
            grid.push(q);
            if shift > 0 {
                let low_mask = (1u64 << shift) - 1;
                let low = mant & low_mask;
                if low != 0 {
                    any_low_nonzero = true;
                }
                low_bw.write_bits(low, shift);
            }
        } else if bits == 0 {
            grid.push(0);
        } else {
            grid.push(0);
            specials.push((i, bits));
        }
    }

    let mut side = Vec::new();
    side.extend_from_slice(&(e_ref as u16).to_le_bytes());
    side.push(if any_low_nonzero { 1 } else { 0 });

    if any_low_nonzero {
        let low_bytes = low_bw.finish();
        write_varint(&mut side, low_bytes.len() as u64);
        side.extend_from_slice(&low_bytes);
    }

    write_varint(&mut side, specials.len() as u64);
    let mut prev = 0usize;
    for (idx, bits) in specials {
        write_varint(&mut side, (idx - prev) as u64);
        side.extend_from_slice(&bits.to_le_bytes());
        prev = idx + 1;
    }

    LiftedFloat64 {
        grid,
        sideband: side,
    }
}

/// Reconstruct exact IEEE-754 `u64` bit patterns from `i64` grid + sideband.
pub fn unlift_f64(grid: &[i64], sideband: &[u8]) -> Result<Vec<i64>, &'static str> {
    let mut pos = 0usize;
    if pos + 3 > sideband.len() {
        return Err("truncated float64 sideband");
    }
    let e_ref = u16::from_le_bytes([sideband[pos], sideband[pos + 1]]) as i32;
    let flags = sideband[pos + 2];
    pos += 3;
    let has_low = (flags & 1) != 0;

    let low_bytes = if has_low {
        let len_u64 = read_varint(sideband, &mut pos)?;
        let len = usize::try_from(len_u64).map_err(|_| "float64 low-bits length overflow")?;
        let end = pos
            .checked_add(len)
            .ok_or("float64 low-bits offset overflow")?;
        if end > sideband.len() {
            return Err("truncated float64 low-bits lane");
        }
        let slice = &sideband[pos..end];
        pos = end;
        slice
    } else {
        &[]
    };
    let mut low_br = BitReader::new(low_bytes);

    let spec_u64 = read_varint(sideband, &mut pos)?;
    let spec_count = usize::try_from(spec_u64).map_err(|_| "float64 exception count overflow")?;
    if spec_count > (sideband.len() - pos) / 9 {
        return Err("float64 exception count exceeds sideband size");
    }
    let mut specials = Vec::with_capacity(spec_count);
    let mut idx_acc = 0usize;
    for _ in 0..spec_count {
        let delta_u64 = read_varint(sideband, &mut pos)?;
        let delta = usize::try_from(delta_u64).map_err(|_| "float64 exception delta overflow")?;
        let bits = read_u64_le(sideband, &mut pos)?;
        idx_acc = idx_acc
            .checked_add(delta)
            .ok_or("float64 exception idx overflow")?;
        if idx_acc >= grid.len() {
            return Err("float64 exception index out of bounds");
        }
        specials.push((idx_acc, bits));
        idx_acc += 1;
    }

    let mut out = Vec::with_capacity(grid.len());
    let mut sp = 0usize;
    for (i, &q) in grid.iter().enumerate() {
        if sp < specials.len() && specials[sp].0 == i {
            out.push(specials[sp].1 as i64);
            sp += 1;
        } else if q == 0 {
            out.push(0);
        } else {
            let sign = if q < 0 { 1u64 } else { 0u64 };
            let mag = q.unsigned_abs();
            if mag == 0 || mag >= (1u64 << 53) {
                return Err("float64 grid magnitude out of bounds");
            }
            let msb = 63 - mag.leading_zeros();
            let shift = 52 - msb;
            let exp = e_ref - shift as i32;
            if !(1..=2046).contains(&exp) {
                return Err("float64 reconstructed exponent out of range");
            }
            let mut mant = (mag << shift) & 0xF_FFFF_FFFF_FFFF;
            if has_low && shift > 0 {
                let low = low_br.read_bits(shift)?;
                mant |= low;
            }
            let bits = (sign << 63) | ((exp as u64) << 52) | mant;
            out.push(bits as i64);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f32_exact_roundtrip_including_specials() {
        let vals = [
            0.0f32.to_bits(),
            (-0.0f32).to_bits(),
            0.25f32.to_bits(),
            (-0.9991234f32).to_bits(),
            3.5f32.to_bits(),   // > 0 dBFS headroom!
            1e-40f32.to_bits(), // subnormal
            f32::INFINITY.to_bits(),
            f32::NEG_INFINITY.to_bits(),
            0x7FC0_1234u32, // custom NaN payload
        ];
        let raw: Vec<i64> = vals.iter().map(|&b| b as u64 as i64).collect();
        let lifted = lift_f32(&raw);
        let restored = unlift_f32(&lifted.grid, &lifted.sideband).unwrap();
        assert_eq!(restored, raw);
    }

    #[test]
    fn f64_exact_roundtrip_including_specials() {
        let vals = [
            0.0f64.to_bits(),
            (-0.0f64).to_bits(),
            0.5f64.to_bits(),
            (-1.23456789012345f64).to_bits(),
            16.75f64.to_bits(),
            f64::MIN_POSITIVE.to_bits() >> 5, // subnormal
            f64::INFINITY.to_bits(),
            0x7FF8_0000_DEAD_BEEFu64, // custom NaN payload
        ];
        let raw: Vec<i64> = vals.iter().map(|&b| b as i64).collect();
        let lifted = lift_f64(&raw);
        let restored = unlift_f64(&lifted.grid, &lifted.sideband).unwrap();
        assert_eq!(restored, raw);
    }
}
