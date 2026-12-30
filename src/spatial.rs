//! Non-destructive 3D Spatial Object Renderer, Stem Mixer, and DRC Profile Processor.
//!
//! Renders an `AuraDocument` containing lossless channel beds, stems, and discrete 3D objects
//! into:
//! - **Binaural Headphones** (analytical spherical-head ITD + ILD head-shadow filter +
//!   elevation/front-back pinna cues + distance inverse-law attenuation + early reflections)
//! - **Stereo (2.0)** equal-power panning
//! - **Surround 5.1** VBAP / spherical panning
//! - **Immersive 7.1.4** (Atmos-style bed + height speakers!)
//!
//! CRITICAL: All rendering is strictly playback-side and non-destructive.
//! The `.aura` master file always preserves 100% bit-exact source tracks and exact coordinates.

use crate::container::{AuraDocument, DrcProfile, InterpMode, ObjectKeyframe};
use crate::format::{AudioBuffer, ChannelLayout, SampleFormat};
use crate::hrtf::{convolve_block_fft_add, HrirBank};
use std::collections::HashMap;
use std::f64::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderTarget {
    Binaural,
    Stereo,
    Surround51,
    Atmos714,
}

impl RenderTarget {
    pub fn layout(self) -> ChannelLayout {
        match self {
            Self::Binaural | Self::Stereo => ChannelLayout::Stereo,
            Self::Surround51 => ChannelLayout::Surround51,
            Self::Atmos714 => ChannelLayout::Atmos714,
        }
    }

    pub fn channels(self) -> usize {
        match self {
            Self::Binaural | Self::Stereo => 2,
            Self::Surround51 => 6,
            Self::Atmos714 => 12,
        }
    }
}

impl std::str::FromStr for RenderTarget {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "binaural" | "headphones" | "hrtf" => Ok(Self::Binaural),
            "stereo" | "2.0" => Ok(Self::Stereo),
            "5.1" | "surround51" => Ok(Self::Surround51),
            "7.1.4" | "atmos" | "atmos714" => Ok(Self::Atmos714),
            _ => Err(format!(
                "unknown render target '{s}' (use binaural, stereo, 5.1, or 7.1.4)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ObjectPose {
    pub azimuth_deg: f64,
    pub elevation_deg: f64,
    pub distance_m: f64,
    pub spread: f64,
    pub gain: f64,
    pub room_send: f64,
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[inline]
fn lerp_angle_deg(a: f64, b: f64, t: f64) -> f64 {
    let mut diff = (b - a) % 360.0;
    if diff > 180.0 {
        diff -= 360.0;
    } else if diff < -180.0 {
        diff += 360.0;
    }
    a + diff * t
}

#[inline]
fn smoothstep(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

/// Evaluate exact interpolated 3D object pose at `frame`.
pub fn evaluate_object_pose(
    default: ObjectPose,
    kfs: &[&ObjectKeyframe],
    frame: u64,
) -> ObjectPose {
    if kfs.is_empty() {
        return default;
    }
    if frame <= kfs[0].frame {
        let k = kfs[0];
        return ObjectPose {
            azimuth_deg: k.azimuth_deg as f64,
            elevation_deg: k.elevation_deg as f64,
            distance_m: k.distance_m as f64,
            spread: k.spread as f64,
            gain: k.gain as f64,
            room_send: k.room_send as f64,
        };
    }
    if frame >= kfs[kfs.len() - 1].frame {
        let k = kfs[kfs.len() - 1];
        return ObjectPose {
            azimuth_deg: k.azimuth_deg as f64,
            elevation_deg: k.elevation_deg as f64,
            distance_m: k.distance_m as f64,
            spread: k.spread as f64,
            gain: k.gain as f64,
            room_send: k.room_send as f64,
        };
    }
    let idx = kfs.partition_point(|k| k.frame <= frame).saturating_sub(1);
    let a = kfs[idx];
    let b = kfs[idx + 1];
    let span = (b.frame - a.frame).max(1) as f64;
    let raw_t = ((frame - a.frame) as f64 / span).clamp(0.0, 1.0);
    let t = match a.interp {
        InterpMode::Step => 0.0,
        InterpMode::Linear => raw_t,
        InterpMode::Cubic => smoothstep(raw_t),
    };
    ObjectPose {
        azimuth_deg: lerp_angle_deg(a.azimuth_deg as f64, b.azimuth_deg as f64, t),
        elevation_deg: lerp(a.elevation_deg as f64, b.elevation_deg as f64, t),
        distance_m: lerp(a.distance_m as f64, b.distance_m as f64, t),
        spread: lerp(a.spread as f64, b.spread as f64, t),
        gain: lerp(a.gain as f64, b.gain as f64, t),
        room_send: lerp(a.room_send as f64, b.room_send as f64, t),
    }
}

/// Speaker positions `(azimuth_deg, elevation_deg)` for Surround 5.1 & Immersive 7.1.4.
/// Channel ordering follows standard ITU / WAVE_FORMAT_EXTENSIBLE conventions.
fn speaker_directions(target: RenderTarget) -> &'static [(f64, f64)] {
    match target {
        RenderTarget::Stereo | RenderTarget::Binaural => &[(-30.0, 0.0), (30.0, 0.0)],
        RenderTarget::Surround51 => &[
            (-30.0, 0.0),  // L
            (30.0, 0.0),   // R
            (0.0, 0.0),    // C
            (0.0, 0.0),    // LFE (special bass path, skipped in panning)
            (-110.0, 0.0), // Ls
            (110.0, 0.0),  // Rs
        ],
        RenderTarget::Atmos714 => &[
            (-30.0, 0.0),   // L
            (30.0, 0.0),    // R
            (0.0, 0.0),     // C
            (0.0, 0.0),     // LFE
            (-90.0, 0.0),   // Ls
            (90.0, 0.0),    // Rs
            (-135.0, 0.0),  // Lrs
            (135.0, 0.0),   // Rrs
            (-45.0, 45.0),  // Ltf
            (45.0, 45.0),   // Rtf
            (-135.0, 45.0), // Ltr
            (135.0, 45.0),  // Rtr
        ],
    }
}

fn dir_vec(az_deg: f64, el_deg: f64) -> [f64; 3] {
    let az = az_deg * PI / 180.0;
    let el = el_deg * PI / 180.0;
    let ce = el.cos();
    [ce * az.sin(), ce * az.cos(), el.sin()]
}

/// Smooth 3D spherical energy-preserving speaker panning (MDAP/VBAP-inspired with spread control).
fn compute_speaker_gains(target: RenderTarget, pose: ObjectPose) -> Vec<f64> {
    let dirs = speaker_directions(target);
    let mut gains = vec![0.0f64; dirs.len()];
    let obj = if target == RenderTarget::Stereo {
        let raw = dir_vec(pose.azimuth_deg, pose.elevation_deg);
        if raw[1] < 0.0 {
            [raw[0], -raw[1], raw[2]]
        } else {
            raw
        }
    } else {
        dir_vec(pose.azimuth_deg, pose.elevation_deg)
    };
    let rear_atten = if target == RenderTarget::Stereo {
        let raw = dir_vec(pose.azimuth_deg, pose.elevation_deg);
        if raw[1] < 0.0 {
            lerp(1.0, 0.78, (-raw[1]).clamp(0.0, 1.0))
        } else {
            1.0
        }
    } else {
        1.0
    };
    let sharpness = lerp(6.5, 1.2, pose.spread.clamp(0.0, 1.0));
    let dist_atten = 1.0 / (0.6 + 0.4 * pose.distance_m.max(0.5));
    let total_gain = pose.gain * dist_atten * rear_atten;

    let mut energy = 0.0f64;
    for (i, &(saz, sel)) in dirs.iter().enumerate() {
        // Skip LFE slot (index 3) for 5.1 and 7.1.4 direct panning
        if matches!(target, RenderTarget::Surround51 | RenderTarget::Atmos714) && i == 3 {
            continue;
        }
        let spk = dir_vec(saz, sel);
        let dot = (obj[0] * spk[0] + obj[1] * spk[1] + obj[2] * spk[2]).max(0.0);
        let w = dot.powf(sharpness);
        gains[i] = w;
        energy += w * w;
    }
    if energy <= 1e-12 {
        // Diffuse fallback for nadir (-90 deg elevation) on horizontal/height speaker rigs.
        for (i, g) in gains.iter_mut().enumerate() {
            if matches!(target, RenderTarget::Surround51 | RenderTarget::Atmos714) && i == 3 {
                continue;
            }
            *g = 1.0;
            energy += 1.0;
        }
    }
    if energy > 1e-12 {
        let norm = total_gain / energy.sqrt();
        for g in gains.iter_mut() {
            *g *= norm;
        }
    }
    gains
}

/// Fractional delay line for smooth Doppler-free Woodworth ITD binaural spatialization.
struct DelayLine {
    buf: Vec<f64>,
    write_pos: usize,
}

impl DelayLine {
    fn new(max_samples: usize) -> Self {
        Self {
            buf: vec![0.0; max_samples.max(8)],
            write_pos: 0,
        }
    }

    #[inline]
    fn push_and_read(&mut self, sample: f64, delay_samples: f64) -> f64 {
        let len = self.buf.len();
        self.buf[self.write_pos] = sample;
        let d = delay_samples.clamp(0.0, (len - 2) as f64);
        let di = d.floor() as usize;
        let frac = d - di as f64;
        let idx0 = (self.write_pos + len - di) % len;
        let idx1 = (self.write_pos + len - di - 1) % len;
        let out = self.buf[idx0] * (1.0 - frac) + self.buf[idx1] * frac;
        self.write_pos = (self.write_pos + 1) % len;
        out
    }
}

/// One-pole low-pass filter used for head-shadow ILD and air absorption.
struct OnePole {
    y: f64,
}

impl OnePole {
    fn new() -> Self {
        Self { y: 0.0 }
    }

    #[inline]
    fn process(&mut self, x: f64, alpha: f64) -> f64 {
        self.y += alpha * (x - self.y);
        self.y
    }
}

/// Render options (non-destructive playback controls).
#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub target: RenderTarget,
    pub output_format: SampleFormat,
    /// Optional per-stem gain override (name -> gain multiplier; 0.0 = mute).
    pub stem_gains: HashMap<String, f32>,
    /// If non-empty, only render these stems (plus objects).
    pub solo_stems: Vec<String>,
    /// Selected DRC profile name (`reference`, `cinema`, `night`, or custom chunk name).
    pub profile_name: String,
    /// Master headroom ceiling in dBFS (static render normalizes whole-file peak; live render applies a linked peak limiter so samples never exceed the ceiling).
    pub normalize_peak_db: Option<f64>,
    /// Use overlap-add FFT HRIR convolution for binaural rendering (otherwise analytical ITD/ILD).
    pub use_fft_hrtf: bool,
    /// Optional externally loaded measured HRIR bank (`.ahri`); defaults to built-in parametric pinna bank.
    pub hrtf_bank: Option<HrirBank>,
    /// Listener head-tracking rotation in degrees (`yaw`: +right, `pitch`: +up, `roll`: +tilt right).
    pub listener_yaw_deg: f64,
    pub listener_pitch_deg: f64,
    pub listener_roll_deg: f64,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            target: RenderTarget::Binaural,
            output_format: SampleFormat::Float32,
            stem_gains: HashMap::new(),
            solo_stems: Vec::new(),
            profile_name: "reference".into(),
            normalize_peak_db: Some(-1.0),
            use_fft_hrtf: false,
            hrtf_bank: None,
            listener_yaw_deg: 0.0,
            listener_pitch_deg: 0.0,
            listener_roll_deg: 0.0,
        }
    }
}

/// Rotate an object pose into the listener's head-centered frame given head yaw/pitch/roll.
fn rotate_pose_for_listener(mut pose: ObjectPose, yaw: f64, pitch: f64, roll: f64) -> ObjectPose {
    if yaw == 0.0 && pitch == 0.0 && roll == 0.0 {
        return pose;
    }
    let az = pose.azimuth_deg * PI / 180.0;
    let el = pose.elevation_deg * PI / 180.0;
    let (mut x, mut y, mut z) = (el.cos() * az.sin(), el.cos() * az.cos(), el.sin());

    // Inverse yaw around Z (head turns right => objects shift left)
    let yr = yaw * PI / 180.0;
    let (cy, sy) = (yr.cos(), yr.sin());
    let nx = x * cy - y * sy;
    let ny = x * sy + y * cy;
    x = nx;
    y = ny;

    // Inverse pitch around X (head tilts up => objects drop)
    let pr = -pitch * PI / 180.0;
    let (cp, sp) = (pr.cos(), pr.sin());
    let ny2 = y * cp - z * sp;
    let nz2 = y * sp + z * cp;
    y = ny2;
    z = nz2;

    // Inverse roll around Y (head tilts right => objects roll counter-clockwise)
    let rr = -roll * PI / 180.0;
    let (cr, sr) = (rr.cos(), rr.sin());
    let nx3 = x * cr + z * sr;
    let nz3 = -x * sr + z * cr;
    x = nx3;
    z = nz3;

    pose.azimuth_deg = x.atan2(y).to_degrees();
    pose.elevation_deg = z.clamp(-1.0, 1.0).asin().to_degrees();
    pose
}

/// Exact AmbiX (ACN ordering, SN3D normalization) real spherical-harmonic basis for
/// HOA order 1 (`4` ch), order 2 (`9` ch), or order 3 (`16` ch).
/// Convention: `+X` front (`az = 0°`), `+Y` left (`az = -90°`), `+Z` up (`el = +90°`).
fn ambix_sn3d_gains(az_deg: f64, el_deg: f64, ch_count: usize) -> Vec<f64> {
    let az = az_deg * PI / 180.0;
    let el = el_deg * PI / 180.0;
    let ce = el.cos();
    let x = ce * az.cos();
    let y = -ce * az.sin();
    let z = el.sin();

    let sqrt3 = 3.0f64.sqrt();
    let sqrt15 = 15.0f64.sqrt();
    let sqrt_3_8 = (3.0f64 / 8.0).sqrt();
    let sqrt_5_8 = (5.0f64 / 8.0).sqrt();

    let all = [
        // Order 0
        1.0,
        // Order 1 (ACN 1..3)
        y,
        z,
        x,
        // Order 2 (ACN 4..8)
        sqrt3 * x * y,
        sqrt3 * y * z,
        0.5 * (3.0 * z * z - 1.0),
        sqrt3 * x * z,
        0.5 * sqrt3 * (x * x - y * y),
        // Order 3 (ACN 9..15)
        sqrt_5_8 * y * (3.0 * x * x - y * y),
        sqrt15 * x * y * z,
        sqrt_3_8 * y * (5.0 * z * z - 1.0),
        0.5 * z * (5.0 * z * z - 3.0),
        sqrt_3_8 * x * (5.0 * z * z - 1.0),
        0.5 * sqrt15 * z * (x * x - y * y),
        sqrt_5_8 * x * (x * x - 3.0 * y * y),
    ];
    all[..ch_count.min(16)].to_vec()
}

/// Apply non-destructive DRC profile (envelope-following soft-knee compressor + makeup),
/// keeping `env` state continuous across streaming blocks.
fn apply_drc_profile_stateful(
    channels: &mut [Vec<f64>],
    sample_rate: u32,
    profile: &DrcProfile,
    env: &mut f64,
) {
    if channels.is_empty() || channels[0].is_empty() {
        return;
    }
    if profile.ratio <= 1.001 && profile.makeup_db.abs() < 0.01 {
        return; // Bit-transparent Reference profile!
    }
    if !env.is_finite() || *env < 0.0 {
        *env = 0.0;
    }
    let frames = channels[0].len();
    let chs = channels.len();
    let sr = sample_rate as f64;
    let attack = (-1.0 / (sr * (profile.attack_ms.max(0.1) as f64 * 0.001))).exp();
    let release = (-1.0 / (sr * (profile.release_ms.max(1.0) as f64 * 0.001))).exp();
    let thresh = profile.threshold_db as f64;
    let ratio = profile.ratio.max(1.0) as f64;
    let knee = profile.knee_db.max(0.0) as f64;
    let makeup = 10.0f64.powf(profile.makeup_db as f64 / 20.0);

    for i in 0..frames {
        let mut peak = 0.0f64;
        for ch in channels.iter().take(chs) {
            let s = ch[i];
            if s.is_finite() {
                let a = s.abs();
                if a > peak {
                    peak = a;
                }
            }
        }
        let coeff = if peak > *env { attack } else { release };
        let next_env = coeff * *env + (1.0 - coeff) * peak;
        *env = if next_env.is_finite() { next_env } else { 0.0 };

        let db = 20.0 * (env.max(1e-9)).log10();
        let gr_db = if knee > 0.0 && (db - thresh) > -knee * 0.5 && (db - thresh) < knee * 0.5 {
            let x = db - thresh + knee * 0.5;
            (1.0 / ratio - 1.0) * (x * x) / (2.0 * knee)
        } else if db > thresh {
            (thresh + (db - thresh) / ratio) - db
        } else {
            0.0
        };
        let gain = 10.0f64.powf(gr_db / 20.0) * makeup;
        let safe_gain = if gain.is_finite() { gain } else { 1.0 };
        for ch in channels.iter_mut().take(chs) {
            if !ch[i].is_finite() {
                ch[i] = 0.0;
            } else {
                ch[i] *= safe_gain;
            }
        }
    }
}

fn apply_drc_profile(channels: &mut [Vec<f64>], sample_rate: u32, profile: &DrcProfile) {
    let mut env = 0.0f64;
    apply_drc_profile_stateful(channels, sample_rate, profile, &mut env);
}

fn quantize_sample(s: f64, fmt: SampleFormat) -> i64 {
    let s = if s.is_finite() { s } else { 0.0 };
    match fmt {
        SampleFormat::Int16 => (s * 32767.0).round().clamp(-32768.0, 32767.0) as i64,
        SampleFormat::Int24 => (s * 8_388_607.0).round().clamp(-8_388_608.0, 8_388_607.0) as i64,
        SampleFormat::Int32 => (s * 2_147_483_647.0)
            .round()
            .clamp(i32::MIN as f64, i32::MAX as f64) as i64,
        SampleFormat::Float32 => (s as f32).to_bits() as u64 as i64,
        SampleFormat::Float64 => s.to_bits() as i64,
    }
}

const HOA_VIRTUAL_DOME: [(f64, f64); 14] = [
    (0.0, 0.0),
    (45.0, 0.0),
    (90.0, 0.0),
    (135.0, 0.0),
    (180.0, 0.0),
    (-135.0, 0.0),
    (-90.0, 0.0),
    (-45.0, 0.0),
    (45.0, 40.0),
    (135.0, 40.0),
    (-135.0, 40.0),
    (-45.0, 40.0),
    (0.0, 75.0),
    (0.0, -45.0),
];

const MAX_RENDER_SAMPLE_RATE: u32 = 1_536_000;
const MAX_RENDER_MIX_BYTES: u64 = if cfg!(target_arch = "wasm32") {
    128 * 1024 * 1024
} else {
    1024 * 1024 * 1024
};

fn validate_render_inputs(doc: &AuraDocument, opts: &RenderOptions) -> Result<(), String> {
    let sr = doc.header.sample_rate;
    if sr == 0 || sr > MAX_RENDER_SAMPLE_RATE {
        return Err(format!(
            "cannot render document with sample_rate {sr} (must be 1..={MAX_RENDER_SAMPLE_RATE} Hz)"
        ));
    }
    if opts.target == RenderTarget::Binaural && opts.use_fft_hrtf {
        if let Some(ref b) = opts.hrtf_bank {
            if b.sample_rate != sr {
                return Err(format!(
                    "HRIR bank sample rate ({} Hz) does not match program sample rate ({sr} Hz)",
                    b.sample_rate
                ));
            }
            if b.pairs.is_empty() || b.ir_len == 0 {
                return Err("HRIR bank is empty".into());
            }
        }
    }
    Ok(())
}

/// Render an `AuraDocument` into a target speaker or binaural headphone `AudioBuffer`.
pub fn render_document(doc: &AuraDocument, opts: &RenderOptions) -> Result<AudioBuffer, String> {
    validate_render_inputs(doc, opts)?;
    let sr = doc.header.sample_rate;
    let out_ch = opts.target.channels();
    let mix_bytes = doc
        .header
        .total_frames
        .checked_mul(out_ch as u64)
        .and_then(|v| v.checked_mul(8))
        .ok_or("render mix buffer size overflow")?;
    if mix_bytes > MAX_RENDER_MIX_BYTES {
        return Err("render mix buffer exceeds resource limit".into());
    }
    let frames = usize::try_from(doc.header.total_frames)
        .map_err(|_| "render frame count overflows usize")?;
    let mut mix = vec![vec![0.0f64; frames]; out_ch];

    // Map track_id -> stem metadata
    let object_tracks: std::collections::HashSet<u32> =
        doc.objects.iter().map(|o| o.track_id).collect();
    let solo_active = !opts.solo_stems.is_empty();

    let stem_gain_for_track = |tid: u32| -> f64 {
        if let Some(stem) = doc.stems.iter().find(|s| s.track_id == tid) {
            if solo_active
                && !opts
                    .solo_stems
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(&stem.name))
            {
                return 0.0;
            }
            if let Some(&ov) = opts
                .stem_gains
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&stem.name))
                .map(|(_, v)| v)
            {
                return ov as f64;
            }
            if stem.muted_by_default && !solo_active {
                0.0
            } else {
                stem.default_gain as f64
            }
        } else if solo_active {
            0.0
        } else {
            1.0
        }
    };

    // 1. Mix channel bed & non-object stem tracks
    for (&tid, buf) in &doc.tracks_audio {
        if object_tracks.contains(&tid) {
            continue;
        }
        let g = stem_gain_for_track(tid);
        if g == 0.0 {
            continue;
        }
        let n = buf.num_frames().min(frames);
        let src_ch = buf.num_channels();
        if src_ch == 0 {
            continue;
        }
        if src_ch == out_ch {
            for (c, out_vec) in mix.iter_mut().enumerate().take(out_ch) {
                for (i, sample) in out_vec.iter_mut().enumerate().take(n) {
                    *sample += buf.sample_as_f64(c, i) * g;
                }
            }
        } else if src_ch == 1 {
            // Mono stem into center / stereo phantom center
            if out_ch == 2 {
                let lg = g * std::f64::consts::FRAC_1_SQRT_2;
                for i in 0..n {
                    let s = buf.sample_as_f64(0, i) * lg;
                    mix[0][i] += s;
                    mix[1][i] += s;
                }
            } else {
                for (i, sample) in mix[2].iter_mut().enumerate().take(n) {
                    *sample += buf.sample_as_f64(0, i) * g; // C channel
                }
            }
        } else if src_ch == 2 {
            // Stereo stem routed cleanly into L/R of any target bed
            for i in 0..n {
                mix[0][i] += buf.sample_as_f64(0, i) * g;
                mix[1][i] += buf.sample_as_f64(1, i) * g;
            }
        } else {
            match (buf.layout, src_ch) {
                (ChannelLayout::HoaOrder1, 4)
                | (ChannelLayout::HoaOrder2, 9)
                | (ChannelLayout::HoaOrder3, 16) => {
                    // Explicit AmbiX (ACN / SN3D) spherical-harmonic decode over a 14-direction
                    // elevated virtual dome so horizontal, vertical, and higher-order channels all
                    // contribute non-zero spatialized energy (zero silent channel loss).
                    let norm = 1.0 / HOA_VIRTUAL_DOME.len() as f64;
                    let mut vgains = Vec::with_capacity(HOA_VIRTUAL_DOME.len());
                    for &(vaz, vel) in &HOA_VIRTUAL_DOME {
                        let rpose = rotate_pose_for_listener(
                            ObjectPose {
                                azimuth_deg: vaz,
                                elevation_deg: vel,
                                distance_m: 1.0,
                                spread: 0.2,
                                gain: g * norm,
                                room_send: 0.0,
                            },
                            opts.listener_yaw_deg,
                            opts.listener_pitch_deg,
                            opts.listener_roll_deg,
                        );
                        let sh = ambix_sn3d_gains(vaz, vel, src_ch);
                        let spk_g = compute_speaker_gains(opts.target, rpose);
                        vgains.push((sh, spk_g));
                    }
                    for i in 0..n {
                        for (sh, spk_g) in &vgains {
                            let mut v_sig = 0.0f64;
                            for (c, &coeff) in sh.iter().enumerate() {
                                v_sig += buf.sample_as_f64(c, i) * coeff;
                            }
                            for (oc, out_vec) in mix.iter_mut().enumerate().take(out_ch) {
                                out_vec[i] += v_sig * spk_g[oc];
                            }
                        }
                    }
                }
                (ChannelLayout::Surround51, 6) | (ChannelLayout::Atmos714, 12) => {
                    let src_dirs = speaker_directions(if src_ch == 6 {
                        RenderTarget::Surround51
                    } else {
                        RenderTarget::Atmos714
                    });
                    for (c, &(az, el)) in src_dirs.iter().enumerate().take(src_ch) {
                        if c == 3 {
                            if matches!(
                                opts.target,
                                RenderTarget::Surround51 | RenderTarget::Atmos714
                            ) {
                                for (i, sample) in mix[3].iter_mut().enumerate().take(n) {
                                    *sample += buf.sample_as_f64(3, i) * g;
                                }
                            }
                            continue;
                        }
                        let pgains = compute_speaker_gains(
                            opts.target,
                            ObjectPose {
                                azimuth_deg: az,
                                elevation_deg: el,
                                distance_m: 1.0,
                                spread: 0.0,
                                gain: g,
                                room_send: 0.0,
                            },
                        );
                        for i in 0..n {
                            let s = buf.sample_as_f64(c, i);
                            for (oc, out_vec) in mix.iter_mut().enumerate().take(out_ch) {
                                out_vec[i] += s * pgains[oc];
                            }
                        }
                    }
                }
                (layout, ch) => {
                    return Err(format!(
                        "unsupported layout {:?} ({ch} ch) for downmix to {:?}; use matching channel count or HoaOrder1/2/3 (4/9/16 ch), Surround51 (6 ch), or Atmos714 (12 ch)",
                        layout, opts.target
                    ));
                }
            }
        }
    }

    // 2. Render discrete lossless 3D audio objects with sample-accurate keyframes!
    let head_radius_m = 0.0875;
    let speed_of_sound = 343.0;
    let max_itd_samples = (sr as f64 * (head_radius_m / speed_of_sound) * 3.0).ceil() as usize + 8;

    for obj in &doc.objects {
        let Some(buf) = doc.tracks_audio.get(&obj.track_id) else {
            continue;
        };
        let mut obj_kfs: Vec<&ObjectKeyframe> = doc
            .keyframes
            .iter()
            .filter(|k| k.object_id == obj.id)
            .collect();
        obj_kfs.sort_by_key(|k| k.frame);

        let default_pose = ObjectPose {
            azimuth_deg: obj.default_azimuth_deg as f64,
            elevation_deg: obj.default_elevation_deg as f64,
            distance_m: obj.default_distance_m as f64,
            spread: obj.default_spread as f64,
            gain: obj.default_gain as f64,
            room_send: obj.default_room_send as f64,
        };

        let n = buf.num_frames().min(frames);
        let src_ch = buf.num_channels();
        let obj_stem_mult = if solo_active {
            if opts
                .solo_stems
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&obj.name))
            {
                1.0
            } else {
                0.0
            }
        } else {
            opts.stem_gains
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&obj.name))
                .map(|(_, v)| *v as f64)
                .unwrap_or(1.0)
        };
        if obj_stem_mult == 0.0 {
            continue;
        }

        if opts.target == RenderTarget::Binaural && opts.use_fft_hrtf {
            let owned_bank;
            let bank = if let Some(ref b) = opts.hrtf_bank {
                b
            } else {
                owned_bank = HrirBank::parametric(sr, 64);
                &owned_bank
            };
            let blk = 512usize;
            let mut mono_blk = Vec::with_capacity(blk);
            let (mut out_l, mut out_r) = (vec![0.0f64; frames], vec![0.0f64; frames]);
            let mut pos = 0usize;
            while pos < n {
                let end = (pos + blk).min(n);
                mono_blk.clear();
                for i in pos..end {
                    let mut m = 0.0f64;
                    for c in 0..src_ch {
                        m += buf.sample_as_f64(c, i);
                    }
                    mono_blk.push(m / src_ch.max(1) as f64);
                }
                let mid = (pos + end) / 2;
                let pose = rotate_pose_for_listener(
                    evaluate_object_pose(default_pose, &obj_kfs, mid as u64),
                    opts.listener_yaw_deg,
                    opts.listener_pitch_deg,
                    opts.listener_roll_deg,
                );
                let dist_gain = 1.0 / (0.65 + 0.35 * pose.distance_m.max(0.4));
                let g = pose.gain * obj_stem_mult * dist_gain;
                let ir = bank.nearest(pose.azimuth_deg, pose.elevation_deg);
                convolve_block_fft_add(&mono_blk, ir, g, &mut out_l, &mut out_r, pos);
                pos = end;
            }
            for i in 0..frames {
                mix[0][i] += out_l[i];
                mix[1][i] += out_r[i];
            }
        } else if opts.target == RenderTarget::Binaural {
            let mut delay_l = DelayLine::new(max_itd_samples);
            let mut delay_r = DelayLine::new(max_itd_samples);
            let mut shadow_l = OnePole::new();
            let mut shadow_r = OnePole::new();
            let mut air_lp = OnePole::new();
            // Subtle room early reflections (2 taps per ear simulating natural listening room)
            let mut er_l = DelayLine::new((sr as f64 * 0.045) as usize);
            let mut er_r = DelayLine::new((sr as f64 * 0.055) as usize);
            let er_d_l = sr as f64 * 0.017;
            let er_d_r = sr as f64 * 0.023;

            for i in 0..n {
                let mut mono = 0.0f64;
                for c in 0..src_ch {
                    mono += buf.sample_as_f64(c, i);
                }
                mono /= src_ch.max(1) as f64;

                let pose = rotate_pose_for_listener(
                    evaluate_object_pose(default_pose, &obj_kfs, i as u64),
                    opts.listener_yaw_deg,
                    opts.listener_pitch_deg,
                    opts.listener_roll_deg,
                );
                let az = pose.azimuth_deg * PI / 180.0;
                let el = pose.elevation_deg * PI / 180.0;

                // Woodworth spherical-head ITD formula
                let sin_az = az.sin();
                let cos_el = el.cos();
                let eff_sin = (sin_az * cos_el).clamp(-1.0, 1.0);
                let itd_sec = (head_radius_m / speed_of_sound) * (eff_sin + eff_sin.asin());
                let itd_samp = itd_sec * sr as f64;
                let (d_l, d_r) = if itd_samp >= 0.0 {
                    (itd_samp, 0.0) // source on right -> left ear delayed
                } else {
                    (0.0, -itd_samp)
                };

                // Distance inverse-law + subtle air absorption low-pass
                let dist = pose.distance_m.max(0.4);
                let dist_gain = 1.0 / (0.65 + 0.35 * dist);
                let air_alpha = (1.0 / (1.0 + 0.08 * dist)).clamp(0.18, 1.0);
                let air_s = air_lp.process(mono, air_alpha);

                // ILD level panning + head-shadow cutoff on contralateral ear
                let pan = 0.5 * (eff_sin + 1.0); // 0 = hard left, 1 = hard right
                let gl = ((1.0 - pan).max(0.0).sqrt()) * 0.92 + 0.08;
                let gr = (pan.max(0.0).sqrt()) * 0.92 + 0.08;
                let rear_damp = if az.cos() < 0.0 {
                    1.0 + 0.22 * az.cos() // gentle rear pinna attenuation
                } else {
                    1.0
                };
                // Elevation slight brightness cue (overhead sounds crisper)
                let el_gain = 1.0 + 0.06 * el.sin();

                let raw_l = delay_l.push_and_read(air_s, d_l);
                let raw_r = delay_r.push_and_read(air_s, d_r);

                // Contralateral head-shadow filter (lower alpha = darker)
                let alpha_l = (1.0
                    - 0.72 * eff_sin.max(0.0)
                    - if az.cos() < 0.0 {
                        0.18 * (-az.cos())
                    } else {
                        0.0
                    })
                .clamp(0.12, 1.0);
                let alpha_r = (1.0
                    - 0.72 * (-eff_sin).max(0.0)
                    - if az.cos() < 0.0 {
                        0.18 * (-az.cos())
                    } else {
                        0.0
                    })
                .clamp(0.12, 1.0);

                let dry_l = shadow_l.process(raw_l, alpha_l) * gl;
                let dry_r = shadow_r.process(raw_r, alpha_r) * gr;

                let room = pose.room_send.clamp(0.0, 1.0) * 0.26;
                let wet_l = er_l.push_and_read(dry_r * 0.65 + dry_l * 0.35, er_d_l) * room;
                let wet_r = er_r.push_and_read(dry_l * 0.65 + dry_r * 0.35, er_d_r) * room;

                let total_g = pose.gain * obj_stem_mult * dist_gain * rear_damp * el_gain;
                mix[0][i] += (dry_l + wet_l) * total_g;
                mix[1][i] += (dry_r + wet_r) * total_g;
            }
        } else {
            // Speaker panning (Stereo / 5.1 / 7.1.4)
            for i in 0..n {
                let mut mono = 0.0f64;
                for c in 0..src_ch {
                    mono += buf.sample_as_f64(c, i);
                }
                mono /= src_ch.max(1) as f64;
                let pose = evaluate_object_pose(default_pose, &obj_kfs, i as u64);
                let gains = compute_speaker_gains(opts.target, pose);
                let g = mono * obj_stem_mult;
                for (oc, out_vec) in mix.iter_mut().enumerate().take(out_ch) {
                    out_vec[i] += g * gains[oc];
                }
            }
        }
    }

    // 3. Apply non-destructive DRC listening profile (Reference is strictly bypassed!)
    if let Some(profile) = doc
        .drc_profiles
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(&opts.profile_name))
    {
        apply_drc_profile(&mut mix, sr, profile);
    }

    // 4. Optional peak headroom normalization (for safe integer rendering)
    if let Some(target_db) = opts.normalize_peak_db {
        let mut peak = 0.0f64;
        for ch in &mix {
            for &s in ch {
                if s.abs() > peak {
                    peak = s.abs();
                }
            }
        }
        let target_lin = 10.0f64.powf(target_db / 20.0);
        if peak > target_lin && peak > 1e-12 {
            let scale = target_lin / peak;
            for ch in mix.iter_mut() {
                for s in ch.iter_mut() {
                    *s *= scale;
                }
            }
        }
    }

    // 5. Quantize rendered output buffer cleanly into requested output format
    let mut out_planar = vec![Vec::with_capacity(frames); out_ch];
    for c in 0..out_ch {
        for &s in &mix[c] {
            out_planar[c].push(quantize_sample(s, opts.output_format));
        }
    }

    Ok(AudioBuffer::new(
        sr,
        opts.output_format,
        opts.target.layout(),
        out_planar,
    ))
}

/// Real-time streaming spatial renderer with continuous DSP state across block boundaries.
///
/// Calls `pose_fn(frame_offset)` before every `block_size`-frame block to read live head-tracking
/// `(yaw_deg, pitch_deg, roll_deg)` (e.g. from `OscTracker::current()`), smoothly interpolates
/// listener orientation across each block via shortest-arc `lerp_angle_deg`, preserves per-object
/// delay/filter/early-reflection and FFT overlap-add tails plus DRC envelope state across blocks,
/// and invokes `on_block(&block_mix)` immediately for low-latency audio output.
pub fn render_document_live<F, W>(
    doc: &AuraDocument,
    opts: &RenderOptions,
    block_size: usize,
    mut pose_fn: F,
    mut on_block: W,
) -> Result<u64, String>
where
    F: FnMut(u64) -> (f64, f64, f64),
    W: FnMut(&[Vec<f64>]) -> Result<(), String>,
{
    validate_render_inputs(doc, opts)?;
    let sr = doc.header.sample_rate;
    let total_frames = doc.header.total_frames as usize;
    let out_ch = opts.target.channels();
    let blk_cap = block_size.clamp(64, 16_384);

    let object_tracks: std::collections::HashSet<u32> =
        doc.objects.iter().map(|o| o.track_id).collect();
    let solo_active = !opts.solo_stems.is_empty();

    let stem_gain_for_track = |tid: u32| -> f64 {
        if let Some(stem) = doc.stems.iter().find(|s| s.track_id == tid) {
            if solo_active
                && !opts
                    .solo_stems
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(&stem.name))
            {
                return 0.0;
            }
            if let Some(&ov) = opts
                .stem_gains
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&stem.name))
                .map(|(_, v)| v)
            {
                return ov as f64;
            }
            if stem.muted_by_default && !solo_active {
                0.0
            } else {
                stem.default_gain as f64
            }
        } else if solo_active {
            0.0
        } else {
            1.0
        }
    };

    // Validate any unsupported bed layout up front before streaming begins.
    for (&tid, buf) in &doc.tracks_audio {
        if object_tracks.contains(&tid) || stem_gain_for_track(tid) == 0.0 {
            continue;
        }
        let src_ch = buf.num_channels();
        if src_ch == 0 || src_ch == out_ch || src_ch == 1 || src_ch == 2 {
            continue;
        }
        if !matches!(
            (buf.layout, src_ch),
            (ChannelLayout::HoaOrder1, 4)
                | (ChannelLayout::HoaOrder2, 9)
                | (ChannelLayout::HoaOrder3, 16)
                | (ChannelLayout::Surround51, 6)
                | (ChannelLayout::Atmos714, 12)
        ) {
            return Err(format!(
                "unsupported layout {:?} ({src_ch} ch) for downmix to {:?}; use matching channel count or HoaOrder1/2/3 (4/9/16 ch), Surround51 (6 ch), or Atmos714 (12 ch)",
                buf.layout, opts.target
            ));
        }
    }

    let head_radius_m = 0.0875;
    let speed_of_sound = 343.0;
    let max_itd_samples = (sr as f64 * (head_radius_m / speed_of_sound) * 3.0).ceil() as usize + 8;

    let owned_bank =
        if opts.target == RenderTarget::Binaural && opts.use_fft_hrtf && opts.hrtf_bank.is_none() {
            Some(HrirBank::parametric(sr, 64))
        } else {
            None
        };
    let hrtf_bank = if opts.target == RenderTarget::Binaural && opts.use_fft_hrtf {
        opts.hrtf_bank.as_ref().or(owned_bank.as_ref())
    } else {
        None
    };

    struct LiveObjectState<'a> {
        track_id: u32,
        default_pose: ObjectPose,
        kfs: Vec<&'a ObjectKeyframe>,
        obj_stem_mult: f64,
        delay_l: DelayLine,
        delay_r: DelayLine,
        shadow_l: OnePole,
        shadow_r: OnePole,
        air_lp: OnePole,
        er_l: DelayLine,
        er_r: DelayLine,
        tail_l: Vec<f64>,
        tail_r: Vec<f64>,
    }

    let mut obj_states: Vec<LiveObjectState<'_>> = Vec::new();
    for obj in &doc.objects {
        if !doc.tracks_audio.contains_key(&obj.track_id) {
            continue;
        }
        let obj_stem_mult = if solo_active {
            if opts
                .solo_stems
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&obj.name))
            {
                1.0
            } else {
                0.0
            }
        } else {
            opts.stem_gains
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&obj.name))
                .map(|(_, v)| *v as f64)
                .unwrap_or(1.0)
        };
        if obj_stem_mult == 0.0 {
            continue;
        }
        let mut kfs: Vec<&ObjectKeyframe> = doc
            .keyframes
            .iter()
            .filter(|k| k.object_id == obj.id)
            .collect();
        kfs.sort_by_key(|k| k.frame);
        let tail_len = hrtf_bank.map(|b| b.ir_len).unwrap_or(0);
        obj_states.push(LiveObjectState {
            track_id: obj.track_id,
            default_pose: ObjectPose {
                azimuth_deg: obj.default_azimuth_deg as f64,
                elevation_deg: obj.default_elevation_deg as f64,
                distance_m: obj.default_distance_m as f64,
                spread: obj.default_spread as f64,
                gain: obj.default_gain as f64,
                room_send: obj.default_room_send as f64,
            },
            kfs,
            obj_stem_mult,
            delay_l: DelayLine::new(max_itd_samples),
            delay_r: DelayLine::new(max_itd_samples),
            shadow_l: OnePole::new(),
            shadow_r: OnePole::new(),
            air_lp: OnePole::new(),
            er_l: DelayLine::new((sr as f64 * 0.045) as usize),
            er_r: DelayLine::new((sr as f64 * 0.055) as usize),
            tail_l: vec![0.0; tail_len],
            tail_r: vec![0.0; tail_len],
        });
    }

    let drc_profile = doc
        .drc_profiles
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(&opts.profile_name));
    let mut drc_env = 0.0f64;
    let lim_ceiling = opts
        .normalize_peak_db
        .filter(|db| db.is_finite())
        .map(|db| 10.0f64.powf(db / 20.0));
    let lim_rel_coeff = (-1.0f64 / (0.080 * sr as f64)).exp();
    let mut lim_gain = 1.0f64;

    let (mut prev_yaw, mut prev_pitch, mut prev_roll) = pose_fn(0);
    if !prev_yaw.is_finite() {
        prev_yaw = opts.listener_yaw_deg;
    }
    if !prev_pitch.is_finite() {
        prev_pitch = opts.listener_pitch_deg;
    }
    if !prev_roll.is_finite() {
        prev_roll = opts.listener_roll_deg;
    }

    let er_d_l = sr as f64 * 0.017;
    let er_d_r = sr as f64 * 0.023;
    let mut pos = 0usize;
    let mut emitted = 0u64;

    while pos < total_frames {
        let len = (total_frames - pos).min(blk_cap);
        let (raw_y, raw_p, raw_r) = pose_fn(pos as u64);
        let cur_yaw = if raw_y.is_finite() { raw_y } else { prev_yaw };
        let cur_pitch = if raw_p.is_finite() { raw_p } else { prev_pitch };
        let cur_roll = if raw_r.is_finite() { raw_r } else { prev_roll };

        let mut block = vec![vec![0.0f64; len]; out_ch];

        // 1. Beds & non-object stems
        for (&tid, buf) in &doc.tracks_audio {
            if object_tracks.contains(&tid) {
                continue;
            }
            let g = stem_gain_for_track(tid);
            if g == 0.0 {
                continue;
            }
            let src_ch = buf.num_channels();
            if src_ch == 0 || pos >= buf.num_frames() {
                continue;
            }
            let n = (buf.num_frames() - pos).min(len);
            if src_ch == out_ch {
                for (c, out_vec) in block.iter_mut().enumerate().take(out_ch) {
                    for (i, sample) in out_vec.iter_mut().enumerate().take(n) {
                        *sample += buf.sample_as_f64(c, pos + i) * g;
                    }
                }
            } else if src_ch == 1 {
                if out_ch == 2 {
                    let lg = g * std::f64::consts::FRAC_1_SQRT_2;
                    for i in 0..n {
                        let s = buf.sample_as_f64(0, pos + i) * lg;
                        block[0][i] += s;
                        block[1][i] += s;
                    }
                } else {
                    for (i, sample) in block[2].iter_mut().enumerate().take(n) {
                        *sample += buf.sample_as_f64(0, pos + i) * g;
                    }
                }
            } else if src_ch == 2 {
                for i in 0..n {
                    block[0][i] += buf.sample_as_f64(0, pos + i) * g;
                    block[1][i] += buf.sample_as_f64(1, pos + i) * g;
                }
            } else {
                match (buf.layout, src_ch) {
                    (ChannelLayout::HoaOrder1, 4)
                    | (ChannelLayout::HoaOrder2, 9)
                    | (ChannelLayout::HoaOrder3, 16) => {
                        let norm = 1.0 / HOA_VIRTUAL_DOME.len() as f64;
                        let mut vgains = Vec::with_capacity(HOA_VIRTUAL_DOME.len());
                        for &(vaz, vel) in &HOA_VIRTUAL_DOME {
                            let rpose = rotate_pose_for_listener(
                                ObjectPose {
                                    azimuth_deg: vaz,
                                    elevation_deg: vel,
                                    distance_m: 1.0,
                                    spread: 0.2,
                                    gain: g * norm,
                                    room_send: 0.0,
                                },
                                cur_yaw,
                                cur_pitch,
                                cur_roll,
                            );
                            let sh = ambix_sn3d_gains(vaz, vel, src_ch);
                            let spk_g = compute_speaker_gains(opts.target, rpose);
                            vgains.push((sh, spk_g));
                        }
                        for i in 0..n {
                            for (sh, spk_g) in &vgains {
                                let mut v_sig = 0.0f64;
                                for (c, &coeff) in sh.iter().enumerate() {
                                    v_sig += buf.sample_as_f64(c, pos + i) * coeff;
                                }
                                for (oc, out_vec) in block.iter_mut().enumerate().take(out_ch) {
                                    out_vec[i] += v_sig * spk_g[oc];
                                }
                            }
                        }
                    }
                    (ChannelLayout::Surround51, 6) | (ChannelLayout::Atmos714, 12) => {
                        let src_dirs = speaker_directions(if src_ch == 6 {
                            RenderTarget::Surround51
                        } else {
                            RenderTarget::Atmos714
                        });
                        for (c, &(az, el)) in src_dirs.iter().enumerate().take(src_ch) {
                            if c == 3 {
                                if matches!(
                                    opts.target,
                                    RenderTarget::Surround51 | RenderTarget::Atmos714
                                ) {
                                    for (i, sample) in block[3].iter_mut().enumerate().take(n) {
                                        *sample += buf.sample_as_f64(3, pos + i) * g;
                                    }
                                }
                                continue;
                            }
                            let pgains = compute_speaker_gains(
                                opts.target,
                                ObjectPose {
                                    azimuth_deg: az,
                                    elevation_deg: el,
                                    distance_m: 1.0,
                                    spread: 0.0,
                                    gain: g,
                                    room_send: 0.0,
                                },
                            );
                            for i in 0..n {
                                let s = buf.sample_as_f64(c, pos + i);
                                for (oc, out_vec) in block.iter_mut().enumerate().take(out_ch) {
                                    out_vec[i] += s * pgains[oc];
                                }
                            }
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }

        // 2. Discrete 3D objects with continuous state & interpolated live listener pose
        for st in &mut obj_states {
            let Some(buf) = doc.tracks_audio.get(&st.track_id) else {
                continue;
            };
            let src_ch = buf.num_channels();
            if src_ch == 0 {
                continue;
            }
            let avail = buf.num_frames().saturating_sub(pos).min(len);

            if let Some(bank) = hrtf_bank {
                let mut mono_blk = Vec::with_capacity(avail);
                for i in 0..avail {
                    let mut m = 0.0f64;
                    for c in 0..src_ch {
                        m += buf.sample_as_f64(c, pos + i);
                    }
                    mono_blk.push(m / src_ch as f64);
                }
                let mid_frame = (pos + avail / 2) as u64;
                let y = lerp_angle_deg(prev_yaw, cur_yaw, 0.5);
                let p = lerp(prev_pitch, cur_pitch, 0.5);
                let r = lerp_angle_deg(prev_roll, cur_roll, 0.5);
                let pose = rotate_pose_for_listener(
                    evaluate_object_pose(st.default_pose, &st.kfs, mid_frame),
                    y,
                    p,
                    r,
                );
                let dist_gain = 1.0 / (0.65 + 0.35 * pose.distance_m.max(0.4));
                let g = pose.gain * st.obj_stem_mult * dist_gain;
                let ir = bank.nearest(pose.azimuth_deg, pose.elevation_deg);
                let full_len = len + st.tail_l.len();
                let mut tmp_l = vec![0.0f64; full_len];
                let mut tmp_r = vec![0.0f64; full_len];
                let prev_copy = st.tail_l.len().min(full_len);
                tmp_l[..prev_copy].copy_from_slice(&st.tail_l[..prev_copy]);
                tmp_r[..prev_copy].copy_from_slice(&st.tail_r[..prev_copy]);
                convolve_block_fft_add(&mono_blk, ir, g, &mut tmp_l, &mut tmp_r, 0);
                for i in 0..len {
                    block[0][i] += tmp_l[i];
                    block[1][i] += tmp_r[i];
                }
                let tlen = st.tail_l.len();
                for i in 0..tlen {
                    st.tail_l[i] = *tmp_l.get(len + i).unwrap_or(&0.0);
                    st.tail_r[i] = *tmp_r.get(len + i).unwrap_or(&0.0);
                }
            } else if opts.target == RenderTarget::Binaural {
                let denom = len.max(1) as f64;
                for i in 0..avail {
                    let t = (i + 1) as f64 / denom;
                    let y = lerp_angle_deg(prev_yaw, cur_yaw, t);
                    let p = lerp(prev_pitch, cur_pitch, t);
                    let r = lerp_angle_deg(prev_roll, cur_roll, t);
                    let mut mono = 0.0f64;
                    for c in 0..src_ch {
                        mono += buf.sample_as_f64(c, pos + i);
                    }
                    mono /= src_ch as f64;
                    let pose = rotate_pose_for_listener(
                        evaluate_object_pose(st.default_pose, &st.kfs, (pos + i) as u64),
                        y,
                        p,
                        r,
                    );
                    let az = pose.azimuth_deg * PI / 180.0;
                    let el = pose.elevation_deg * PI / 180.0;
                    let sin_az = az.sin();
                    let cos_el = el.cos();
                    let eff_sin = (sin_az * cos_el).clamp(-1.0, 1.0);
                    let itd_sec = (head_radius_m / speed_of_sound) * (eff_sin + eff_sin.asin());
                    let itd_samp = itd_sec * sr as f64;
                    let (d_l, d_r) = if itd_samp >= 0.0 {
                        (itd_samp, 0.0)
                    } else {
                        (0.0, -itd_samp)
                    };
                    let dist = pose.distance_m.max(0.4);
                    let dist_gain = 1.0 / (0.65 + 0.35 * dist);
                    let air_alpha = (1.0 / (1.0 + 0.08 * dist)).clamp(0.18, 1.0);
                    let air_s = st.air_lp.process(mono, air_alpha);
                    let pan = 0.5 * (eff_sin + 1.0);
                    let gl = ((1.0 - pan).max(0.0).sqrt()) * 0.92 + 0.08;
                    let gr = (pan.max(0.0).sqrt()) * 0.92 + 0.08;
                    let rear_damp = if az.cos() < 0.0 {
                        1.0 + 0.22 * az.cos()
                    } else {
                        1.0
                    };
                    let el_gain = 1.0 + 0.06 * el.sin();
                    let raw_l = st.delay_l.push_and_read(air_s, d_l);
                    let raw_r = st.delay_r.push_and_read(air_s, d_r);
                    let alpha_l = (1.0
                        - 0.72 * eff_sin.max(0.0)
                        - if az.cos() < 0.0 {
                            0.18 * (-az.cos())
                        } else {
                            0.0
                        })
                    .clamp(0.12, 1.0);
                    let alpha_r = (1.0
                        - 0.72 * (-eff_sin).max(0.0)
                        - if az.cos() < 0.0 {
                            0.18 * (-az.cos())
                        } else {
                            0.0
                        })
                    .clamp(0.12, 1.0);
                    let dry_l = st.shadow_l.process(raw_l, alpha_l) * gl;
                    let dry_r = st.shadow_r.process(raw_r, alpha_r) * gr;
                    let room = pose.room_send.clamp(0.0, 1.0) * 0.26;
                    let wet_l = st.er_l.push_and_read(dry_r * 0.65 + dry_l * 0.35, er_d_l) * room;
                    let wet_r = st.er_r.push_and_read(dry_l * 0.65 + dry_r * 0.35, er_d_r) * room;
                    let total_g = pose.gain * st.obj_stem_mult * dist_gain * rear_damp * el_gain;
                    block[0][i] += (dry_l + wet_l) * total_g;
                    block[1][i] += (dry_r + wet_r) * total_g;
                }
            } else {
                for i in 0..avail {
                    let mut mono = 0.0f64;
                    for c in 0..src_ch {
                        mono += buf.sample_as_f64(c, pos + i);
                    }
                    mono /= src_ch as f64;
                    let pose = evaluate_object_pose(st.default_pose, &st.kfs, (pos + i) as u64);
                    let gains = compute_speaker_gains(opts.target, pose);
                    let g = mono * st.obj_stem_mult;
                    for (oc, out_vec) in block.iter_mut().enumerate().take(out_ch) {
                        out_vec[i] += g * gains[oc];
                    }
                }
            }
        }

        if let Some(profile) = drc_profile {
            apply_drc_profile_stateful(&mut block, sr, profile, &mut drc_env);
        }

        if let Some(ceiling) = lim_ceiling {
            let n = block.first().map_or(0, Vec::len);
            for i in 0..n {
                let mut frame_peak = 0.0f64;
                for ch in block.iter_mut().take(out_ch) {
                    if !ch[i].is_finite() {
                        ch[i] = 0.0;
                    }
                    let a = ch[i].abs();
                    if a > frame_peak {
                        frame_peak = a;
                    }
                }
                let next_gain = 1.0 - (1.0 - lim_gain) * lim_rel_coeff;
                lim_gain = if frame_peak > 1e-12 {
                    next_gain.min(ceiling / frame_peak)
                } else {
                    next_gain
                };
                for ch in block.iter_mut().take(out_ch) {
                    ch[i] *= lim_gain;
                }
            }
        }

        on_block(&block)?;
        prev_yaw = cur_yaw;
        prev_pitch = cur_pitch;
        prev_roll = cur_roll;
        pos += len;
        emitted += len as u64;
    }

    Ok(emitted)
}
