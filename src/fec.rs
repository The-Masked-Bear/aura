//! Systematic Cauchy Reed-Solomon Forward Error Correction over GF(2^8) (`FPAR` chunks).
//!
//! Protects groups ("stripes") of `K` lossless `AFRM` chunks with `P` parity shards.
//! When silent bit-rot or truncation damages ANY `1..=P` frames in a stripe (detected via
//! each frame's `BLAKE3-128` hash), `repair_stripe` mathematically reconstructs the exact
//! original bytes — turning AURA from bit-rot *detecting* into bit-rot *self-healing*.

use crate::bits::{read_u32_le, read_u64_le, read_varint, write_varint};
use crate::blake3;
use std::sync::OnceLock;

const GF_POLY: u16 = 0x11D; // x^8 + x^4 + x^3 + x^2 + 1

struct GfTables {
    exp: [u8; 512],
    log: [u8; 256],
}

fn gf_tables() -> &'static GfTables {
    static TABLES: OnceLock<GfTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut exp = [0u8; 512];
        let mut log = [0u8; 256];
        let mut x: u16 = 1;
        for i in 0..255usize {
            exp[i] = x as u8;
            exp[i + 255] = x as u8;
            log[x as usize] = i as u8;
            x <<= 1;
            if (x & 0x100) != 0 {
                x ^= GF_POLY;
            }
        }
        exp[510] = exp[0];
        exp[511] = exp[1];
        GfTables { exp, log }
    })
}

#[inline]
pub fn gf_mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    let t = gf_tables();
    t.exp[t.log[a as usize] as usize + t.log[b as usize] as usize]
}

#[inline]
pub fn gf_inv(a: u8) -> u8 {
    assert_ne!(a, 0, "division by zero in GF(2^8)");
    let t = gf_tables();
    t.exp[255 - t.log[a as usize] as usize]
}

/// Cauchy matrix entry `C[r][c] = 1 / (r ^ (p + c))`. Every square submatrix is invertible!
#[inline]
fn cauchy_entry(p: usize, r: usize, c: usize) -> u8 {
    let x = r as u8;
    let y = (p + c) as u8;
    debug_assert_ne!(x, y);
    gf_inv(x ^ y)
}

/// Invert a square `n x n` matrix over GF(2^8) via Gauss-Jordan elimination.
fn gf_invert_matrix(mut m: Vec<Vec<u8>>) -> Result<Vec<Vec<u8>>, &'static str> {
    let n = m.len();
    let mut inv = vec![vec![0u8; n]; n];
    for (i, row) in inv.iter_mut().enumerate() {
        row[i] = 1;
    }

    for col in 0..n {
        let pivot = (col..n)
            .find(|&r| m[r][col] != 0)
            .ok_or("singular Reed-Solomon matrix")?;
        if pivot != col {
            m.swap(col, pivot);
            inv.swap(col, pivot);
        }
        let inv_p = gf_inv(m[col][col]);
        for j in 0..n {
            m[col][j] = gf_mul(m[col][j], inv_p);
            inv[col][j] = gf_mul(inv[col][j], inv_p);
        }
        for row in 0..n {
            if row == col || m[row][col] == 0 {
                continue;
            }
            let factor = m[row][col];
            for j in 0..n {
                m[row][j] ^= gf_mul(factor, m[col][j]);
                inv[row][j] ^= gf_mul(factor, inv[col][j]);
            }
        }
    }
    Ok(inv)
}

/// Serialized `FPAR` parity chunk protecting a contiguous stripe of `AFRM` chunks.
#[derive(Debug, Clone)]
pub struct FecStripe {
    pub stripe_id: u32,
    pub first_frame_idx: u64,
    pub data_shards: u16,
    pub parity_shards: u16,
    pub shard_len: u32,
    /// Original unpadded byte lengths of each `AFRM` chunk in this stripe.
    pub orig_lens: Vec<u32>,
    /// Exact BLAKE3-128 hashes of each original `AFRM` chunk payload (catches header rot too!).
    pub shard_hashes: Vec<[u8; 16]>,
    /// `parity_shards` vectors, each of length `shard_len`.
    pub parities: Vec<Vec<u8>>,
    /// Integrity digest over the `FPAR` metadata + parity bytes.
    pub fpar_hash: [u8; 16],
}

impl FecStripe {
    /// Compute systematic Cauchy Reed-Solomon parity shards for `shards` (`K <= 200`, `1 <= P <= 16`).
    pub fn build(
        stripe_id: u32,
        first_frame_idx: u64,
        shards: &[Vec<u8>],
        parity_count: usize,
    ) -> Result<Self, String> {
        let k = shards.len();
        validate_parity_params(k, parity_count)?;
        let mut total_bytes = 0u64;
        for s in shards {
            total_bytes = total_bytes
                .checked_add(s.len() as u64)
                .ok_or("FEC stripe byte count overflow")?;
            if total_bytes > MAX_STRIPE_BYTES {
                return Err("FEC stripe exceeds bounded memory limit".into());
            }
        }

        let shard_len = shards.iter().map(Vec::len).max().unwrap_or(0);
        let orig_lens: Vec<u32> = shards.iter().map(|s| s.len() as u32).collect();
        let shard_hashes: Vec<[u8; 16]> = shards.iter().map(|s| blake3::hash_128(s)).collect();

        let mut parities = vec![vec![0u8; shard_len]; parity_count];
        for (r, prow) in parities.iter_mut().enumerate() {
            for (c, shard) in shards.iter().enumerate() {
                let coeff = cauchy_entry(parity_count, r, c);
                for (dst, &src) in prow.iter_mut().zip(shard.iter()) {
                    *dst ^= gf_mul(coeff, src);
                }
            }
        }

        let mut s = Self {
            stripe_id,
            first_frame_idx,
            data_shards: k as u16,
            parity_shards: parity_count as u16,
            shard_len: shard_len as u32,
            orig_lens,
            shard_hashes,
            parities,
            fpar_hash: [0u8; 16],
        };
        s.fpar_hash = blake3::hash_128(&s.body_bytes());
        Ok(s)
    }

    fn body_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.stripe_id.to_le_bytes());
        out.extend_from_slice(&self.first_frame_idx.to_le_bytes());
        out.extend_from_slice(&self.data_shards.to_le_bytes());
        out.extend_from_slice(&self.parity_shards.to_le_bytes());
        out.extend_from_slice(&self.shard_len.to_le_bytes());
        for &l in &self.orig_lens {
            write_varint(&mut out, l as u64);
        }
        for h in &self.shard_hashes {
            out.extend_from_slice(h);
        }
        for p in &self.parities {
            out.extend_from_slice(p);
        }
        out
    }

    pub fn encode(&self) -> Vec<u8> {
        let body = self.body_bytes();
        let hash = blake3::hash_128(&body);
        let mut out = Vec::with_capacity(16 + body.len());
        out.extend_from_slice(&hash);
        out.extend_from_slice(&body);
        out
    }

    pub fn decode(data: &[u8]) -> Result<Self, &'static str> {
        if data.len() < 16 {
            return Err("truncated FPAR header");
        }
        let mut stored_hash = [0u8; 16];
        stored_hash.copy_from_slice(&data[..16]);
        let body = &data[16..];
        if blake3::hash_128(body) != stored_hash {
            return Err("FPAR parity chunk itself failed BLAKE3-128 integrity check");
        }
        let mut pos = 0usize;
        let stripe_id = read_u32_le(body, &mut pos)?;
        let first_frame_idx = read_u64_le(body, &mut pos)?;
        let data_shards = crate::bits::read_u16_le(body, &mut pos)?;
        let parity_shards = crate::bits::read_u16_le(body, &mut pos)?;
        let shard_len = read_u32_le(body, &mut pos)?;
        let k = data_shards as usize;
        let p = parity_shards as usize;
        let slen = shard_len as usize;
        if validate_parity_params(k, p).is_err() {
            return Err("invalid FPAR shard counts");
        }
        let stripe_bytes = (k as u64)
            .checked_mul(slen as u64)
            .ok_or("FPAR stripe size overflow")?;
        if stripe_bytes > MAX_STRIPE_BYTES {
            return Err("FPAR stripe exceeds resource limit");
        }

        let mut orig_lens = Vec::with_capacity(k);
        for _ in 0..k {
            let l_u64 = read_varint(body, &mut pos)?;
            let l = u32::try_from(l_u64).map_err(|_| "FPAR orig_len overflow")?;
            if l as usize > slen {
                return Err("FPAR orig_len exceeds shard_len");
            }
            orig_lens.push(l);
        }
        let mut shard_hashes = Vec::with_capacity(k);
        for _ in 0..k {
            let end = pos.checked_add(16).ok_or("FPAR hash offset overflow")?;
            if end > body.len() {
                return Err("truncated FPAR shard hashes");
            }
            let mut h = [0u8; 16];
            h.copy_from_slice(&body[pos..end]);
            pos = end;
            shard_hashes.push(h);
        }
        let mut parities = Vec::with_capacity(p);
        for _ in 0..p {
            let end = pos.checked_add(slen).ok_or("FPAR parity offset overflow")?;
            if end > body.len() {
                return Err("truncated FPAR parity data");
            }
            parities.push(body[pos..end].to_vec());
            pos = end;
        }
        if pos != body.len() {
            return Err("trailing bytes in FPAR payload");
        }
        Ok(Self {
            stripe_id,
            first_frame_idx,
            data_shards,
            parity_shards,
            shard_len,
            orig_lens,
            shard_hashes,
            parities,
            fpar_hash: stored_hash,
        })
    }

    /// Attempt to repair corrupted/missing data shards in place.
    /// Returns the number of frames successfully reconstructed and hash-verified.
    pub fn repair(&self, data_shards: &mut [Option<Vec<u8>>]) -> Result<usize, String> {
        let k = self.data_shards as usize;
        let p = self.parity_shards as usize;
        let slen = self.shard_len as usize;
        validate_parity_params(k, p)?;
        let stripe_bytes = (k as u64)
            .checked_mul(slen as u64)
            .ok_or("FPAR stripe size overflow")?;
        if stripe_bytes > MAX_STRIPE_BYTES {
            return Err("FPAR stripe exceeds resource limit".into());
        }
        if data_shards.len() != k {
            return Err("stripe length mismatch".into());
        }
        if self.orig_lens.len() != k || self.shard_hashes.len() != k || self.parities.len() != p {
            return Err("FPAR stripe metadata length mismatch".into());
        }

        // Verify surviving shards against FPAR's exact BLAKE3-128 digests.
        let mut missing = Vec::new();
        let mut good_data = Vec::new();
        for (i, slot) in data_shards.iter_mut().enumerate() {
            let valid = match slot {
                Some(bytes) => {
                    bytes.len() == self.orig_lens[i] as usize
                        && blake3::hash_128(bytes) == self.shard_hashes[i]
                }
                None => false,
            };
            if valid {
                good_data.push(i);
            } else {
                *slot = None;
                missing.push(i);
            }
        }
        if missing.is_empty() {
            return Ok(0);
        }
        if missing.len() > p {
            return Err(format!(
                "stripe {} has {} damaged frames, exceeding {} parity shards",
                self.stripe_id,
                missing.len(),
                p
            ));
        }

        // Build k x k system from surviving data rows + first needed parity rows.
        let mut mat = Vec::with_capacity(k);
        let mut rhs_shards: Vec<Vec<u8>> = Vec::with_capacity(k);

        for &idx in &good_data {
            let mut row = vec![0u8; k];
            row[idx] = 1;
            mat.push(row);
            let mut padded = data_shards[idx].as_ref().unwrap().clone();
            padded.resize(slen, 0);
            rhs_shards.push(padded);
        }
        for (r, parity) in self.parities.iter().enumerate().take(missing.len()) {
            let row: Vec<u8> = (0..k).map(|c| cauchy_entry(p, r, c)).collect();
            mat.push(row);
            rhs_shards.push(parity.clone());
        }

        let inv = gf_invert_matrix(mat).map_err(|e| e.to_string())?;

        // Reconstruct only the missing rows for speed.
        for &m_idx in &missing {
            let mut recovered = vec![0u8; slen];
            for (j, src) in rhs_shards.iter().enumerate() {
                let coeff = inv[m_idx][j];
                if coeff == 0 {
                    continue;
                }
                for (dst, &b) in recovered.iter_mut().zip(src.iter()) {
                    *dst ^= gf_mul(coeff, b);
                }
            }
            recovered.truncate(self.orig_lens[m_idx] as usize);
            if blake3::hash_128(&recovered) != self.shard_hashes[m_idx] {
                return Err(format!(
                    "RS recovery hash mismatch on stripe {} frame {}",
                    self.stripe_id, m_idx
                ));
            }
            data_shards[m_idx] = Some(recovered);
        }

        Ok(missing.len())
    }
}

/// Maximum parity shards supported in a single RS stripe.
pub const MAX_PARITY_SHARDS: usize = 16;
/// Maximum total raw payload bytes held across one RS stripe (`64 MiB` WASM, `256 MiB` native).
pub const MAX_STRIPE_BYTES: u64 = if cfg!(target_arch = "wasm32") {
    64 * 1024 * 1024
} else {
    256 * 1024 * 1024
};

/// Overflow-safe validation for Reed-Solomon `(K, P)` parameters in `GF(2^8)`.
pub fn validate_parity_params(k: usize, p: usize) -> Result<(), String> {
    if k == 0 || p == 0 || p > MAX_PARITY_SHARDS || k > 255 - p {
        return Err("parity requires 1 <= K, 1 <= P <= 16, K + P <= 255".into());
    }
    Ok(())
}

/// Parse `--parity K:P` (e.g. `16:2` = 2 parity frames per 16 audio frames).
pub fn parse_parity_spec(s: &str) -> Result<(usize, usize), String> {
    let (ks, ps) = s
        .split_once(':')
        .ok_or("invalid --parity spec (expected K:P, e.g. 16:2)")?;
    let k: usize = ks.parse().map_err(|_| "invalid K in --parity")?;
    let p: usize = ps.parse().map_err(|_| "invalid P in --parity")?;
    validate_parity_params(k, p)?;
    Ok((k, p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rs_recovers_multiple_wiped_variable_length_frames() {
        let shards: Vec<Vec<u8>> = (0..10)
            .map(|i| {
                let len = 100 + i * 37;
                (0..len).map(|j| ((i * 53 + j * 17) & 0xFF) as u8).collect()
            })
            .collect();
        let stripe = FecStripe::build(0, 0, &shards, 3).unwrap();
        let enc = stripe.encode();
        let dec = FecStripe::decode(&enc).unwrap();

        // Destroy 3 arbitrary frames (including shortest and longest!)
        let mut damaged: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
        damaged[0] = None;
        damaged[4] = Some(vec![0xFF; 50]); // corrupted with wrong length
        damaged[9].as_mut().unwrap()[12] ^= 0x01; // single-bit flip!

        let repaired = dec.repair(&mut damaged).unwrap();
        assert_eq!(repaired, 3);
        for (i, orig) in shards.iter().enumerate() {
            assert_eq!(damaged[i].as_ref().unwrap(), orig);
        }
    }

    #[test]
    fn rs_fails_cleanly_above_parity_limit() {
        let shards = vec![vec![1u8; 64]; 6];
        let stripe = FecStripe::build(1, 0, &shards, 2).unwrap();
        let mut damaged: Vec<Option<Vec<u8>>> = shards.into_iter().map(Some).collect();
        damaged[0] = None;
        damaged[2] = None;
        damaged[5] = None; // 3 > 2 parity
        assert!(stripe.repair(&mut damaged).is_err());
    }
}
