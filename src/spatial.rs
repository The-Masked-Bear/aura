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
    let obj = dir_vec(pose.azimuth_deg, pose.elevation_deg);
    let sharpness = lerp(6.5, 1.2, pose.spread.clamp(0.0, 1.0));
    let dist_atten = 1.0 / (0.6 + 0.4 * pose.distance_m.max(0.5));
    let total_gain = pose.gain * dist_atten;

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
    /// Master headroom normalization (prevents clipping in integer output formats).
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
    let yr = -yaw * PI / 180.0;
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

/// Apply non-destructive DRC profile (envelope-following soft-knee compressor + makeup).
fn apply_drc_profile(channels: &mut [Vec<f64>], sample_rate: u32, profile: &DrcProfile) {
    if profile.ratio <= 1.001 && profile.makeup_db.abs() < 0.01 {
        return; // Bit-transparent Reference profile!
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

    let mut env = 0.0f64;
    for i in 0..frames {
        let mut peak = 0.0f64;
        for ch in channels.iter().take(chs) {
            let a = ch[i].abs();
            if a > peak {
                peak = a;
            }
        }
        let coeff = if peak > env { attack } else { release };
        env = coeff * env + (1.0 - coeff) * peak;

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
        for ch in channels.iter_mut().take(chs) {
            ch[i] *= gain;
        }
    }
}

/// Render an `AuraDocument` into a target speaker or binaural headphone `AudioBuffer`.
pub fn render_document(doc: &AuraDocument, opts: &RenderOptions) -> Result<AudioBuffer, String> {
    let sr = doc.header.sample_rate;
    let frames = doc.header.total_frames as usize;
    let out_ch = opts.target.channels();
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
            // Downmix surround bed gracefully using ITU weights
            let src_dirs = speaker_directions(match src_ch {
                6 => RenderTarget::Surround51,
                12 => RenderTarget::Atmos714,
                _ => RenderTarget::Stereo,
            });
            for (c, &(az, el)) in src_dirs.iter().enumerate().take(src_ch) {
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
            let v = match opts.output_format {
                SampleFormat::Int16 => (s * 32767.0).round().clamp(-32768.0, 32767.0) as i64,
                SampleFormat::Int24 => {
                    (s * 8_388_607.0).round().clamp(-8_388_608.0, 8_388_607.0) as i64
                }
                SampleFormat::Int32 => (s * 2_147_483_647.0)
                    .round()
                    .clamp(i32::MIN as f64, i32::MAX as f64)
                    as i64,
                SampleFormat::Float32 => (s as f32).to_bits() as u64 as i64,
                SampleFormat::Float64 => s.to_bits() as i64,
            };
            out_planar[c].push(v);
        }
    }

    Ok(AudioBuffer::new(
        sr,
        opts.output_format,
        opts.target.layout(),
        out_planar,
    ))
}
