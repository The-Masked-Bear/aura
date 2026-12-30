//! Bitstream I/O, varints, and overflow-safe zigzag encoding.

/// LSB-first or MSB-first bit writer (MSB-first for clean Rice & raw bypass coding).
#[derive(Default)]
pub struct BitWriter {
    buf: Vec<u8>,
    acc: u64,
    bits_in_acc: u32,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            buf: Vec::with_capacity(bytes),
            acc: 0,
            bits_in_acc: 0,
        }
    }

    #[inline]
    pub fn write_bits(&mut self, value: u64, mut count: u32) {
        if count == 0 {
            return;
        }
        debug_assert!(count <= 64);
        while count > 0 {
            let space = 64 - self.bits_in_acc;
            let take = count.min(space);
            let shift = count - take;
            let mask = if take == 64 {
                u64::MAX
            } else {
                (1u64 << take) - 1
            };
            let chunk = (value >> shift) & mask;
            self.acc = if take == 64 {
                chunk
            } else {
                (self.acc << take) | chunk
            };
            self.bits_in_acc += take;
            count -= take;
            while self.bits_in_acc >= 8 {
                self.bits_in_acc -= 8;
                self.buf.push((self.acc >> self.bits_in_acc) as u8);
            }
            if self.bits_in_acc == 0 {
                self.acc = 0;
            } else {
                self.acc &= (1u64 << self.bits_in_acc) - 1;
            }
        }
    }

    #[inline]
    pub fn write_bit(&mut self, bit: bool) {
        self.write_bits(bit as u64, 1);
    }

    #[inline]
    pub fn write_unary_zeros(&mut self, mut zeros: u64) {
        while zeros >= 32 {
            self.write_bits(0, 32);
            zeros -= 32;
        }
        if zeros > 0 {
            self.write_bits(0, zeros as u32);
        }
        self.write_bit(true);
    }

    pub fn finish(mut self) -> Vec<u8> {
        if self.bits_in_acc > 0 {
            let pad = 8 - self.bits_in_acc;
            self.buf.push((self.acc << pad) as u8);
        }
        self.buf
    }

    pub fn bit_len(&self) -> usize {
        self.buf.len() * 8 + self.bits_in_acc as usize
    }
}

/// MSB-first bit reader matching `BitWriter`.
pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u64,
    bits_in_acc: u32,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            acc: 0,
            bits_in_acc: 0,
        }
    }

    #[inline]
    fn refill(&mut self) {
        while self.bits_in_acc <= 56 && self.pos < self.data.len() {
            self.acc = (self.acc << 8) | self.data[self.pos] as u64;
            self.pos += 1;
            self.bits_in_acc += 8;
        }
    }

    #[inline]
    pub fn read_bits(&mut self, mut count: u32) -> Result<u64, &'static str> {
        if count == 0 {
            return Ok(0);
        }
        if count > 64 {
            return Err("invalid bit read width > 64");
        }
        let mut out = 0u64;
        while count > 0 {
            self.refill();
            if self.bits_in_acc == 0 {
                return Err("unexpected end of bitstream");
            }
            let take = count.min(self.bits_in_acc);
            let shift = self.bits_in_acc - take;
            let mask = if take == 64 {
                u64::MAX
            } else {
                (1u64 << take) - 1
            };
            let chunk = (self.acc >> shift) & mask;
            out = if take == 64 {
                chunk
            } else {
                (out << take) | chunk
            };
            self.bits_in_acc -= take;
            if self.bits_in_acc == 0 {
                self.acc = 0;
            } else {
                self.acc &= (1u64 << self.bits_in_acc) - 1;
            }
            count -= take;
        }
        Ok(out)
    }

    #[inline]
    pub fn read_unary_zeros(&mut self) -> Result<u64, &'static str> {
        let mut count = 0u64;
        loop {
            let b = self.read_bits(1)?;
            if b == 1 {
                return Ok(count);
            }
            count = count.checked_add(1).ok_or("unary overflow")?;
        }
    }
}

/// Overflow-safe zigzag encoding for `i64` -> `u64`.
/// `0 -> 0, -1 -> 1, 1 -> 2, -2 -> 3, 2 -> 4, ...`
#[inline]
pub fn zigzag_encode(v: i64) -> u64 {
    ((v as u64) << 1) ^ ((v >> 63) as u64)
}

#[inline]
pub fn zigzag_decode(u: u64) -> i64 {
    ((u >> 1) ^ (!((u & 1).wrapping_sub(1)))) as i64
}

/// Unsigned LEB128 varint writer.
pub fn write_varint(out: &mut Vec<u8>, mut val: u64) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

/// Unsigned LEB128 varint reader.
pub fn read_varint(data: &[u8], pos: &mut usize) -> Result<u64, &'static str> {
    let mut val = 0u64;
    let mut shift = 0u32;
    loop {
        if *pos >= data.len() {
            return Err("truncated varint");
        }
        let byte = data[*pos];
        *pos += 1;
        if shift >= 64 || (shift == 63 && (byte & 0x7E) != 0) {
            return Err("varint overflow");
        }
        val |= ((byte & 0x7F) as u64) << shift;
        if (byte & 0x80) == 0 {
            return Ok(val);
        }
        shift += 7;
    }
}

/// Safely slice `len` bytes from `data` starting at `*pos`, using checked arithmetic.
#[inline]
pub fn read_bytes<'a>(
    data: &'a [u8],
    pos: &mut usize,
    len: usize,
) -> Result<&'a [u8], &'static str> {
    let end = pos.checked_add(len).ok_or("buffer offset overflow")?;
    if end > data.len() {
        return Err("truncated bytes");
    }
    let slice = &data[*pos..end];
    *pos = end;
    Ok(slice)
}

pub fn read_u16_le(data: &[u8], pos: &mut usize) -> Result<u16, &'static str> {
    let b = read_bytes(data, pos, 2).map_err(|_| "truncated u16")?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

pub fn read_u32_le(data: &[u8], pos: &mut usize) -> Result<u32, &'static str> {
    let b = read_bytes(data, pos, 4).map_err(|_| "truncated u32")?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub fn read_i16_le(data: &[u8], pos: &mut usize) -> Result<i16, &'static str> {
    Ok(read_u16_le(data, pos)? as i16)
}

pub fn read_i32_le(data: &[u8], pos: &mut usize) -> Result<i32, &'static str> {
    Ok(read_u32_le(data, pos)? as i32)
}

pub fn read_u64_le(data: &[u8], pos: &mut usize) -> Result<u64, &'static str> {
    let b = read_bytes(data, pos, 8).map_err(|_| "truncated u64")?;
    let mut arr = [0u8; 8];
    arr.copy_from_slice(b);
    Ok(u64::from_le_bytes(arr))
}

pub fn read_i64_le(data: &[u8], pos: &mut usize) -> Result<i64, &'static str> {
    Ok(read_u64_le(data, pos)? as i64)
}

pub fn read_f32_le(data: &[u8], pos: &mut usize) -> Result<f32, &'static str> {
    Ok(f32::from_bits(read_u32_le(data, pos)?))
}

/// Maximum UTF-8 string size accepted from untrusted container metadata (4 MiB).
pub const MAX_STRING_BYTES: usize = 4 * 1024 * 1024;

pub fn read_string(data: &[u8], pos: &mut usize) -> Result<String, &'static str> {
    let raw_len = read_varint(data, pos)?;
    let len = usize::try_from(raw_len).map_err(|_| "string length overflow")?;
    if len > MAX_STRING_BYTES {
        return Err("string length exceeds resource limit");
    }
    let slice = read_bytes(data, pos, len).map_err(|_| "truncated string")?;
    std::str::from_utf8(slice)
        .map(str::to_string)
        .map_err(|_| "invalid utf-8 string")
}

pub fn write_string(out: &mut Vec<u8>, s: &str) {
    write_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zigzag_roundtrip_extremes() {
        for v in [
            0i64,
            -1,
            1,
            -2,
            2,
            -1234567,
            1234567,
            i32::MIN as i64,
            i32::MAX as i64,
            i64::MIN,
            i64::MAX,
        ] {
            assert_eq!(zigzag_decode(zigzag_encode(v)), v);
        }
    }

    #[test]
    fn bit_writer_reader_roundtrip() {
        let mut bw = BitWriter::new();
        bw.write_bits(0b101, 3);
        bw.write_bits(0xDEAD_BEEF_CAFE_BABE, 64);
        bw.write_bits(0, 1);
        bw.write_bits(7, 5);
        bw.write_unary_zeros(40);
        let bytes = bw.finish();
        let mut br = BitReader::new(&bytes);
        assert_eq!(br.read_bits(3).unwrap(), 0b101);
        assert_eq!(br.read_bits(64).unwrap(), 0xDEAD_BEEF_CAFE_BABE);
        assert_eq!(br.read_bits(1).unwrap(), 0);
        assert_eq!(br.read_bits(5).unwrap(), 7);
        assert_eq!(br.read_unary_zeros().unwrap(), 40);
    }
}
