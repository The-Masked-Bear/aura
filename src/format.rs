//! Core sample format, channel layout, and bit-exact audio buffer definitions.

/// Supported master sample formats — strictly lossless, zero conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SampleFormat {
    Int16 = 1,
    Int24 = 2,
    Int32 = 3,
    Float32 = 4,
    Float64 = 5,
}

impl SampleFormat {
    pub fn from_u8(v: u8) -> Result<Self, &'static str> {
        match v {
            1 => Ok(Self::Int16),
            2 => Ok(Self::Int24),
            3 => Ok(Self::Int32),
            4 => Ok(Self::Float32),
            5 => Ok(Self::Float64),
            _ => Err("unknown sample format"),
        }
    }

    pub fn bits_per_sample(self) -> u16 {
        match self {
            Self::Int16 => 16,
            Self::Int24 => 24,
            Self::Int32 => 32,
            Self::Float32 => 32,
            Self::Float64 => 64,
        }
    }

    pub fn bytes_per_sample(self) -> usize {
        (self.bits_per_sample() / 8) as usize
    }

    pub fn is_float(self) -> bool {
        matches!(self, Self::Float32 | Self::Float64)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Int16 => "16-bit integer PCM",
            Self::Int24 => "24-bit integer PCM",
            Self::Int32 => "32-bit integer PCM",
            Self::Float32 => "32-bit IEEE float PCM",
            Self::Float64 => "64-bit IEEE float PCM",
        }
    }
}

/// Standard speaker bed layouts (objects can augment any bed layout).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ChannelLayout {
    Mono = 0,
    Stereo = 1,
    Surround51 = 2,
    Atmos714 = 3,
    HoaOrder1 = 4,
    HoaOrder2 = 5,
    HoaOrder3 = 6,
    Custom = 255,
}

impl ChannelLayout {
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Mono,
            1 => Self::Stereo,
            2 => Self::Surround51,
            3 => Self::Atmos714,
            4 => Self::HoaOrder1,
            5 => Self::HoaOrder2,
            6 => Self::HoaOrder3,
            _ => Self::Custom,
        }
    }

    pub fn infer(channels: u16) -> Self {
        match channels {
            1 => Self::Mono,
            2 => Self::Stereo,
            6 => Self::Surround51,
            12 => Self::Atmos714,
            _ => Self::Custom,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Mono => "Mono (1.0)",
            Self::Stereo => "Stereo (2.0)",
            Self::Surround51 => "Surround 5.1",
            Self::Atmos714 => "Immersive 7.1.4",
            Self::HoaOrder1 => "FOA Ambisonics (4ch)",
            Self::HoaOrder2 => "HOA Order 2 (9ch)",
            Self::HoaOrder3 => "HOA Order 3 (16ch)",
            Self::Custom => "Custom Discrete",
        }
    }

    /// Standard stereo pairs `(ch_a, ch_b)` suitable for joint decorrelation.
    pub fn stereo_pairs(self, channels: usize) -> Vec<(usize, usize)> {
        match self {
            Self::Stereo if channels == 2 => vec![(0, 1)],
            Self::Surround51 if channels == 6 => vec![(0, 1), (4, 5)],
            Self::Atmos714 if channels == 12 => vec![(0, 1), (4, 5), (6, 7), (8, 9), (10, 11)],
            _ => {
                // Default pairing for even channel counts beyond mono.
                let mut pairs = Vec::new();
                if channels == 2 {
                    pairs.push((0, 1));
                }
                pairs
            }
        }
    }
}

/// Exact raw planar sample storage.
/// For integer formats (`Int16`, `Int24`, `Int32`), samples are sign-extended exact values in `i64`.
/// For float formats (`Float32`, `Float64`), samples are **exact IEEE-754 bit patterns** stored in `i64`
/// (`f32::to_bits() as u64 as i64` / `f64::to_bits() as i64`), guaranteeing preservation of `-0.0`,
/// subnormals, `Inf`, and `NaN` payloads down to the last bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioBuffer {
    pub sample_rate: u32,
    pub format: SampleFormat,
    pub layout: ChannelLayout,
    /// Planar channels: `channels[ch][frame]`.
    pub channels: Vec<Vec<i64>>,
}

impl AudioBuffer {
    pub fn new(
        sample_rate: u32,
        format: SampleFormat,
        layout: ChannelLayout,
        channels: Vec<Vec<i64>>,
    ) -> Self {
        Self {
            sample_rate,
            format,
            layout,
            channels,
        }
    }

    pub fn num_channels(&self) -> usize {
        self.channels.len()
    }

    pub fn num_frames(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }

    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.num_frames() as f64 / self.sample_rate as f64
        }
    }

    pub fn raw_pcm_bytes_len(&self) -> u64 {
        self.num_frames() as u64
            * self.num_channels() as u64
            * self.format.bytes_per_sample() as u64
    }

    /// Produce canonical interleaved little-endian PCM bytes for exact BLAKE3 hashing & verification.
    pub fn to_canonical_le_bytes(&self) -> Vec<u8> {
        let frames = self.num_frames();
        let chs = self.num_channels();
        let bps = self.format.bytes_per_sample();
        let mut out = Vec::with_capacity(frames * chs * bps);
        for f in 0..frames {
            for c in 0..chs {
                let s = self.channels[c][f];
                match self.format {
                    SampleFormat::Int16 => out.extend_from_slice(&(s as i16).to_le_bytes()),
                    SampleFormat::Int24 => {
                        let b = (s as i32).to_le_bytes();
                        out.extend_from_slice(&b[..3]);
                    }
                    SampleFormat::Int32 => out.extend_from_slice(&(s as i32).to_le_bytes()),
                    SampleFormat::Float32 => out.extend_from_slice(&(s as u32).to_le_bytes()),
                    SampleFormat::Float64 => out.extend_from_slice(&(s as u64).to_le_bytes()),
                }
            }
        }
        out
    }

    /// Hash canonical bytes for a single slice `[start..end)`.
    pub fn canonical_slice_bytes(&self, start: usize, end: usize) -> Vec<u8> {
        let chs = self.num_channels();
        let bps = self.format.bytes_per_sample();
        let mut out = Vec::with_capacity((end - start) * chs * bps);
        for f in start..end {
            for c in 0..chs {
                let s = self.channels[c][f];
                match self.format {
                    SampleFormat::Int16 => out.extend_from_slice(&(s as i16).to_le_bytes()),
                    SampleFormat::Int24 => {
                        let b = (s as i32).to_le_bytes();
                        out.extend_from_slice(&b[..3]);
                    }
                    SampleFormat::Int32 => out.extend_from_slice(&(s as i32).to_le_bytes()),
                    SampleFormat::Float32 => out.extend_from_slice(&(s as u32).to_le_bytes()),
                    SampleFormat::Float64 => out.extend_from_slice(&(s as u64).to_le_bytes()),
                }
            }
        }
        out
    }

    /// Read sample as normalized `f64` strictly for *analysis/rendering* (never alters stored master!).
    #[inline]
    pub fn sample_as_f64(&self, ch: usize, frame: usize) -> f64 {
        let s = self.channels[ch][frame];
        match self.format {
            SampleFormat::Int16 => s as f64 / 32768.0,
            SampleFormat::Int24 => s as f64 / 8_388_608.0,
            SampleFormat::Int32 => s as f64 / 2_147_483_648.0,
            SampleFormat::Float32 => f32::from_bits(s as u32) as f64,
            SampleFormat::Float64 => f64::from_bits(s as u64),
        }
    }
}
