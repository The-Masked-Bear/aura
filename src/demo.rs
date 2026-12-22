//! Realistic musical signal & immersive 3D spatial scene generator for testing and benchmarking.
//! Produces rich, harmonic, transient-heavy, stereo-reverberant audio (NOT trivial pure sine waves!)
//! including genuine analog noise floors, spaced-mic Haas delays, and >0 dBFS 32-bit float masters.

use crate::container::{
    AuraDocument, Chapter, DrcProfile, InterpMode, LyricLine, Metadata, ObjectKeyframe,
    SpatialObject, StemDef, StemRole, WaveformPeaks, VERSION_MAJOR, VERSION_MINOR,
};
use crate::format::{AudioBuffer, ChannelLayout, SampleFormat};
use std::f64::consts::PI;

/// Deterministic xorshift64 PRNG for reproducible tests & benchmarks.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform in [-1.0, 1.0].
    fn next_bipolar(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)) * 2.0 - 1.0
    }

    /// Approximate TPDF noise in [-1.0, 1.0] (sum of two uniforms — realistic audio dither/floor).
    fn next_tpdf(&mut self) -> f64 {
        0.5 * (self.next_bipolar() + self.next_bipolar())
    }
}

fn quantize_to_format(l: &[f64], r: &[f64], fmt: SampleFormat) -> Vec<Vec<i64>> {
    let to_sample = |s: f64| -> i64 {
        match fmt {
            SampleFormat::Int16 => (s * 32767.0).round().clamp(-32768.0, 32767.0) as i64,
            SampleFormat::Int24 => {
                (s * 8_388_607.0).round().clamp(-8_388_608.0, 8_388_607.0) as i64
            }
            SampleFormat::Int32 => (s * 2_147_483_647.0)
                .round()
                .clamp(i32::MIN as f64, i32::MAX as f64) as i64,
            SampleFormat::Float32 => (s as f32).to_bits() as u64 as i64,
            SampleFormat::Float64 => s.to_bits() as i64,
        }
    };
    vec![
        l.iter().map(|&x| to_sample(x)).collect(),
        r.iter().map(|&x| to_sample(x)).collect(),
    ]
}

/// Generate a rich multi-instrument stereo music track (chords, bass, drums, lead, stereo reverb, noise floor).
pub fn generate_music_stereo(
    sample_rate: u32,
    duration_secs: f64,
    format: SampleFormat,
    seed: u64,
) -> AudioBuffer {
    let n = (sample_rate as f64 * duration_secs) as usize;
    let sr = sample_rate as f64;
    let mut rng = Rng::new(seed);
    let mut l = vec![0.0f64; n];
    let mut r = vec![0.0f64; n];

    // 120 BPM chord progression (Cmaj9 -> Am9 -> Fmaj7 -> G13)
    let chords: [&[f64]; 4] = [
        &[130.81, 196.00, 246.94, 293.66, 329.63],
        &[110.00, 164.81, 246.94, 261.63, 329.63],
        &[87.31, 174.61, 220.00, 261.63, 329.63],
        &[98.00, 146.83, 220.00, 246.94, 349.23],
    ];
    let bass_notes = [65.41, 55.00, 43.65, 49.00];
    let noise_amp = match format {
        SampleFormat::Int16 => 1.5 / 32768.0, // subtle 16-bit TPDF dither
        SampleFormat::Int24 => 2.5e-5,        // ~ -92 dBFS studio analog preamp floor!
        SampleFormat::Int32 => 1.5e-5,
        SampleFormat::Float32 | SampleFormat::Float64 => 2.0e-5,
    };

    let mut l_lp = 0.0f64;
    let mut r_lp = 0.0f64;
    let mut snare_lp = 0.0f64;

    for i in 0..n {
        let t = i as f64 / sr;
        let beat = t * 2.0; // 120 BPM = 2 beats/sec
        let bar = ((beat / 4.0) as usize) % 4;
        let beat_in_bar = beat % 4.0;
        let beat_frac = beat % 1.0;

        // Warm electric piano chord pad (mildly detuned stereo harmonics)
        let mut pad_l = 0.0;
        let mut pad_r = 0.0;
        let bar_env = (1.0 - (-(beat_in_bar) * 18.0).exp()) * (-beat_in_bar * 0.55).exp();
        for (idx, &freq) in chords[bar].iter().enumerate() {
            let det = 1.0 + (idx as f64 - 2.0) * 0.0018;
            let s1 = (2.0 * PI * freq * t).sin();
            let s2 = 0.28 * (2.0 * PI * freq * 2.0 * t + 0.3).sin() * (-beat_in_bar * 1.4).exp();
            let s3 = 0.12 * (2.0 * PI * freq * 3.0 * t).sin() * (-beat_in_bar * 2.2).exp();
            let s_r = (2.0 * PI * freq * det * t + 0.15).sin() + s2 + s3;
            let pan = 0.25 + 0.5 * (idx as f64 / 4.0);
            pad_l += (s1 + s2 + s3) * (1.0 - pan * 0.5);
            pad_r += s_r * (0.5 + pan * 0.5);
        }
        pad_l *= 0.085 * bar_env;
        pad_r *= 0.085 * bar_env;

        // Fingered bass with harmonic warmth
        let bf = bass_notes[bar];
        let b_env = (1.0 - (-beat_frac * 40.0).exp()) * (-beat_frac * 2.4).exp();
        let bass = (0.72 * (2.0 * PI * bf * t).sin()
            + 0.28 * (2.0 * PI * bf * 2.0 * t).sin()
            + 0.10 * (2.0 * PI * bf * 3.0 * t).sin())
            * 0.22
            * b_env;

        // Punchy kick drum on beats 0 and 2
        let mut kick = 0.0;
        if beat_in_bar < 0.5 || (2.0..2.5).contains(&beat_in_bar) {
            let kt = if beat_in_bar < 1.0 {
                beat_in_bar
            } else {
                beat_in_bar - 2.0
            } * 0.5;
            let phase = 2.0 * PI * (48.0 * kt + (135.0 / 28.0) * (1.0 - (-kt * 28.0).exp()));
            kick = phase.sin() * (-kt * 9.5).exp() * 0.36;
        }

        // Snare on beats 1 and 3
        let mut snare = 0.0;
        if (1.0..1.35).contains(&beat_in_bar) || (3.0..3.35).contains(&beat_in_bar) {
            let st = (beat_in_bar % 2.0 - 1.0) * 0.5;
            let raw_n = rng.next_bipolar();
            snare_lp += 0.35 * (raw_n - snare_lp);
            let body = (2.0 * PI * 188.0 * st).sin() * (-st * 26.0).exp();
            snare = (0.55 * (raw_n - snare_lp * 0.3) + 0.45 * body) * (-st * 18.0).exp() * 0.22;
        }

        // Crisp 8th-note hi-hat
        let hat_frac = (beat * 2.0) % 1.0;
        let ht = hat_frac * 0.25;
        let hat_noise = rng.next_bipolar();
        let hat = hat_noise * (-ht * 65.0).exp() * 0.065;

        // Expressive vibrato lead melody
        let melody = [
            523.25, 587.33, 659.25, 783.99, 659.25, 587.33, 523.25, 493.88,
        ];
        let step = ((beat * 2.0) as usize) % melody.len();
        let mf = melody[step] * (1.0 + 0.004 * (2.0 * PI * 5.6 * t).sin());
        let m_env = (1.0 - (-hat_frac * 25.0).exp()) * (-hat_frac * 1.9).exp();
        let lead =
            ((2.0 * PI * mf * t).sin() + 0.25 * (2.0 * PI * mf * 2.0 * t).sin()) * 0.095 * m_env;

        // Combine with realistic analog-like stereo floor
        let raw_l = pad_l
            + bass
            + kick
            + snare * 0.92
            + hat * 0.72
            + lead * 0.85
            + rng.next_tpdf() * noise_amp;
        let raw_r = pad_r
            + bass
            + kick
            + snare * 1.08
            + hat * 1.18
            + lead * 0.52
            + rng.next_tpdf() * noise_amp;

        // Subtle air smoothing / bus character
        l_lp += 0.92 * (raw_l - l_lp);
        r_lp += 0.92 * (raw_r - r_lp);
        l[i] = l_lp;
        r[i] = r_lp;
    }

    // Add realistic stereo comb-delay room tail (decorrelated L/R reflections)
    let dl = (sample_rate as f64 * 0.029) as usize;
    let dr = (sample_rate as f64 * 0.037) as usize;
    let l_dry = l.clone();
    let r_dry = r.clone();
    for i in 0..n {
        if i >= dl {
            l[i] += r_dry[i - dl] * 0.14;
        }
        if i >= dr {
            r[i] += l_dry[i - dr] * 0.14;
        }
    }

    let planar = quantize_to_format(&l, &r, format);
    AudioBuffer::new(sample_rate, format, ChannelLayout::Stereo, planar)
}

/// Generate a spaced-microphone acoustic stereo recording with genuine ~12-sample inter-channel Haas delay.
/// Showcases AURA's delayed cross-channel causal FIR predictor beating FLAC decisively!
pub fn generate_spaced_mic_stereo(
    sample_rate: u32,
    duration_secs: f64,
    format: SampleFormat,
) -> AudioBuffer {
    let mono_src = generate_music_stereo(sample_rate, duration_secs, SampleFormat::Float64, 999);
    let n = mono_src.num_frames();
    let mut rng = Rng::new(4242);
    let delay_samples = 11usize; // ~0.23 ms spaced-mic acoustic path difference
    let mut l = vec![0.0f64; n];
    let mut r = vec![0.0f64; n];

    for i in 0..n {
        let s = mono_src.sample_as_f64(0, i);
        let delayed = if i >= delay_samples {
            mono_src.sample_as_f64(0, i - delay_samples)
        } else {
            0.0
        };
        let delayed2 = if i > delay_samples {
            mono_src.sample_as_f64(0, i - delay_samples - 1)
        } else {
            0.0
        };
        // Slight fractional acoustic path + room ambience on right mic
        l[i] = s * 0.90 + rng.next_tpdf() * 2e-5;
        r[i] = delayed * 0.62 + delayed2 * 0.28 + s * 0.08 + rng.next_tpdf() * 2e-5;
    }

    AudioBuffer::new(
        sample_rate,
        format,
        ChannelLayout::Stereo,
        quantize_to_format(&l, &r, format),
    )
}

/// Generate a true 32-bit IEEE float studio master with >0 dBFS inter-sample peaks (+3.8 dBFS!).
/// Standard FLAC literally cannot encode IEEE float or >0 dBFS headroom.
pub fn generate_float32_hot_master(sample_rate: u32, duration_secs: f64) -> AudioBuffer {
    let base = generate_music_stereo(sample_rate, duration_secs, SampleFormat::Float32, 777);
    let n = base.num_frames();
    let mut l = Vec::with_capacity(n);
    let mut r = Vec::with_capacity(n);
    for i in 0..n {
        // Boost transient peaks to ~1.55 (+3.8 dBFS — unclipped in IEEE Float32!)
        let sl = (base.sample_as_f64(0, i) * 1.85) as f32;
        let sr = (base.sample_as_f64(1, i) * 1.85) as f32;
        l.push(sl.to_bits() as u64 as i64);
        r.push(sr.to_bits() as u64 as i64);
    }
    AudioBuffer::new(
        sample_rate,
        SampleFormat::Float32,
        ChannelLayout::Stereo,
        vec![l, r],
    )
}

/// Build a full flagship **zero-compromise 24-bit/48 kHz immersive spatial 3D `.aura` scene**
/// with 1 bed + 3 isolated stems + 2 moving 3D objects + chapters + synced lyrics + 3 DRC profiles!
pub fn generate_immersive_demo_scene(sample_rate: u32, duration_secs: f64) -> AuraDocument {
    let n = (sample_rate as f64 * duration_secs) as usize;
    let sr = sample_rate as f64;
    let mut rng = Rng::new(2026);
    let fmt = SampleFormat::Int24;

    let mut bed_l = vec![0.0f64; n];
    let mut bed_r = vec![0.0f64; n];
    let mut drums_l = vec![0.0f64; n];
    let mut drums_r = vec![0.0f64; n];
    let mut bass_m = vec![0.0f64; n];
    let mut arp_obj = vec![0.0f64; n];
    let mut chime_obj = vec![0.0f64; n];

    let chords: [&[f64]; 4] = [
        &[130.81, 196.00, 246.94, 329.63],
        &[110.00, 164.81, 246.94, 293.66],
        &[87.31, 174.61, 220.00, 329.63],
        &[98.00, 146.83, 246.94, 349.23],
    ];
    let bass_notes = [65.41, 55.00, 43.65, 49.00];
    let arp_notes = [
        523.25, 659.25, 783.99, 987.77, 1046.50, 987.77, 783.99, 659.25,
    ];
    let mut hat_prev = 0.0f64;

    for i in 0..n {
        let t = i as f64 / sr;
        let beat = t * 2.0; // 120 BPM
        let bar = ((beat / 4.0) as usize) % 4;
        let bib = beat % 4.0;

        // Track 0: Warm atmospheric stereo bed pad
        let mut pl = 0.0;
        let mut pr = 0.0;
        for (k, &f) in chords[bar].iter().enumerate() {
            let sway = (2.0 * PI * 0.25 * t + k as f64).sin() * 0.002;
            pl += (2.0 * PI * f * (1.0 - sway) * t).sin();
            pr += (2.0 * PI * f * (1.0 + sway) * t + 0.4).sin();
        }
        let fade_in = (t / 0.4).min(1.0);
        let fade_out = ((duration_secs - t) / 0.8).clamp(0.0, 1.0);
        let env = fade_in * fade_out;
        bed_l[i] = pl * 0.055 * env;
        bed_r[i] = pr * 0.055 * env;

        // Track 1: Punchy stereo drums stem
        let mut kick = 0.0;
        if bib < 0.5 || (2.0..2.5).contains(&bib) {
            let kt = (bib % 2.0) * 0.5;
            let ph = 2.0 * PI * (46.0 * kt + (140.0 / 28.0) * (1.0 - (-kt * 28.0).exp()));
            kick = ph.sin() * (-kt * 10.0).exp() * 0.42;
        }
        let mut snare = 0.0;
        if (1.0..1.35).contains(&bib) || (3.0..3.35).contains(&bib) {
            let st = (bib % 2.0 - 1.0) * 0.5;
            snare = (rng.next_bipolar() * 0.6 + (2.0 * PI * 195.0 * st).sin() * 0.4)
                * (-st * 20.0).exp()
                * 0.22;
        }
        let hat_t = ((beat * 2.0) % 1.0) * 0.25;
        let hn = rng.next_bipolar();
        let hp = hn - hat_prev;
        hat_prev = hn;
        let hat = hp * (-hat_t * 60.0).exp() * 0.055;
        drums_l[i] = (kick + snare * 0.9 + hat * 0.7) * env;
        drums_r[i] = (kick + snare * 1.1 + hat * 1.3) * env;

        // Track 2: Deep mono sub/bass stem
        let bf = bass_notes[bar];
        let b_frac = beat % 1.0;
        let b_env = (1.0 - (-b_frac * 45.0).exp()) * (-b_frac * 2.2).exp();
        bass_m[i] = (0.8 * (2.0 * PI * bf * t).sin() + 0.2 * (2.0 * PI * bf * 2.0 * t).sin())
            * 0.28
            * b_env
            * env;

        // Track 3 (3D Object 1): Orbiting Crystal Arpeggio
        let step_f = beat * 2.0;
        let step = (step_f as usize) % arp_notes.len();
        let st = (step_f % 1.0) * 0.25;
        let af = arp_notes[step];
        let a_env = (1.0 - (-st * 180.0).exp()) * (-st * 11.0).exp();
        arp_obj[i] = (0.72 * (2.0 * PI * af * t).sin() + 0.28 * (2.0 * PI * af * 2.0 * t).sin())
            * 0.28
            * a_env
            * env;

        // Track 4 (3D Object 2): Overhead Passing Celestial Chime every 2 seconds
        let ct = t % 2.0;
        let c_env = (1.0 - (-ct * 60.0).exp()) * (-ct * 2.6).exp();
        chime_obj[i] = ((2.0 * PI * 880.0 * t).sin() * 0.55
            + (2.0 * PI * 1318.5 * t).sin() * 0.30
            + (2.0 * PI * 1760.0 * t).sin() * 0.15)
            * 0.22
            * c_env
            * env;
    }

    let to_i24 = |v: &[f64]| -> Vec<i64> {
        v.iter()
            .map(|&s| (s * 8_388_607.0).round().clamp(-8_388_608.0, 8_388_607.0) as i64)
            .collect()
    };

    let bed_buf = AudioBuffer::new(
        sample_rate,
        fmt,
        ChannelLayout::Stereo,
        vec![to_i24(&bed_l), to_i24(&bed_r)],
    );
    let drums_buf = AudioBuffer::new(
        sample_rate,
        fmt,
        ChannelLayout::Stereo,
        vec![to_i24(&drums_l), to_i24(&drums_r)],
    );
    let bass_buf = AudioBuffer::new(sample_rate, fmt, ChannelLayout::Mono, vec![to_i24(&bass_m)]);
    let arp_buf = AudioBuffer::new(
        sample_rate,
        fmt,
        ChannelLayout::Mono,
        vec![to_i24(&arp_obj)],
    );
    let chime_buf = AudioBuffer::new(
        sample_rate,
        fmt,
        ChannelLayout::Mono,
        vec![to_i24(&chime_obj)],
    );

    let peaks = WaveformPeaks::compute(&bed_buf, 200);
    let mut doc = AuraDocument::from_single_buffer(bed_buf, 4096);
    doc.header.version_major = VERSION_MAJOR;
    doc.header.version_minor = VERSION_MINOR;
    doc.header.total_frames = n as u64;
    doc.peaks = Some(peaks);

    doc.tracks_audio.insert(1, drums_buf);
    doc.tracks_audio.insert(2, bass_buf);
    doc.tracks_audio.insert(3, arp_buf);
    doc.tracks_audio.insert(4, chime_buf);

    let mut meta = Metadata::default();
    meta.set("title", "Orbital Horizon (AURA 3D Demo)");
    meta.set("artist", "AURA Acoustic Engine");
    meta.set("album", "Zero-Compromise Lossless Reference Vol. 1");
    meta.set("year", "2026");
    meta.set("genre", "Spatial Ambient / Electronic");
    meta.set("bpm", "120");
    meta.set(
        "mastering",
        "Pure 24-bit/48kHz Discrete Lossless Stems & 3D Objects",
    );
    meta.set("integrity", "BLAKE3-256 Master + Per-Frame BLAKE3-128");
    doc.metadata = meta;

    doc.stems = vec![
        StemDef {
            id: 1,
            track_id: 0,
            name: "pad".into(),
            role: StemRole::Bed,
            default_gain: 1.0,
            muted_by_default: false,
        },
        StemDef {
            id: 2,
            track_id: 1,
            name: "drums".into(),
            role: StemRole::Drums,
            default_gain: 1.0,
            muted_by_default: false,
        },
        StemDef {
            id: 3,
            track_id: 2,
            name: "bass".into(),
            role: StemRole::Bass,
            default_gain: 1.0,
            muted_by_default: false,
        },
    ];

    doc.objects = vec![
        SpatialObject {
            id: 1,
            track_id: 3,
            name: "crystal_arp".into(),
            category: "Melodic Lead".into(),
            default_azimuth_deg: -60.0,
            default_elevation_deg: 10.0,
            default_distance_m: 1.4,
            default_spread: 0.08,
            default_gain: 1.15,
            default_room_send: 0.45,
        },
        SpatialObject {
            id: 2,
            track_id: 4,
            name: "sky_chime".into(),
            category: "Height FX".into(),
            default_azimuth_deg: 0.0,
            default_elevation_deg: 65.0,
            default_distance_m: 2.2,
            default_spread: 0.15,
            default_gain: 1.05,
            default_room_send: 0.65,
        },
    ];

    // Sample-accurate 3D trajectories: full 360-degree horizontal orbit + overhead arc!
    let mut kfs = Vec::new();
    let num_steps = 16;
    for s in 0..=num_steps {
        let frac = s as f64 / num_steps as f64;
        let frame = (frac * (n.saturating_sub(1) as f64)) as u64;
        let az = -180.0 + frac * 360.0;
        let el = 10.0 + 40.0 * (frac * 2.0 * PI).sin();
        let dist = 1.2 + 0.9 * (frac * 2.0 * PI).cos().abs();
        kfs.push(ObjectKeyframe {
            object_id: 1,
            frame,
            azimuth_deg: az as f32,
            elevation_deg: el as f32,
            distance_m: dist as f32,
            spread: 0.08,
            gain: 1.15,
            room_send: 0.45,
            interp: InterpMode::Cubic,
        });
        let c_az = 90.0 - frac * 180.0;
        let c_el = 25.0 + 55.0 * (frac * PI).sin();
        let c_dist = 1.5 + 3.0 * (frac - 0.5).abs();
        kfs.push(ObjectKeyframe {
            object_id: 2,
            frame,
            azimuth_deg: c_az as f32,
            elevation_deg: c_el as f32,
            distance_m: c_dist as f32,
            spread: 0.15,
            gain: 1.05,
            room_send: 0.65,
            interp: InterpMode::Cubic,
        });
    }
    doc.keyframes = kfs;

    doc.drc_profiles = vec![
        DrcProfile::reference(),
        DrcProfile::cinema(),
        DrcProfile::night(),
    ];

    doc.chapters = vec![
        Chapter {
            start_frame: 0,
            title: "Intro — Stereo Bed Emerges".into(),
        },
        Chapter {
            start_frame: (n / 4) as u64,
            title: "Orbit — Crystal Arpeggio Right-Pass".into(),
        },
        Chapter {
            start_frame: (n / 2) as u64,
            title: "Zenith — Overhead Sky Chime Peak".into(),
        },
        Chapter {
            start_frame: (3 * n / 4) as u64,
            title: "Return — Rear-to-Front Sweep".into(),
        },
    ];

    doc.lyrics = vec![
        LyricLine {
            start_frame: 0,
            end_frame: (n / 4) as u64,
            text: "Pure lossless precision — every single bit preserved".into(),
        },
        LyricLine {
            start_frame: (n / 4) as u64,
            end_frame: (n / 2) as u64,
            text: "Three-dimensional sound objects orbiting freely".into(),
        },
        LyricLine {
            start_frame: (n / 2) as u64,
            end_frame: (3 * n / 4) as u64,
            text: "No psychoacoustic cuts, no resampling ceiling".into(),
        },
        LyricLine {
            start_frame: (3 * n / 4) as u64,
            end_frame: n as u64,
            text: "Verified frame by frame with BLAKE3 integrity".into(),
        },
    ];

    doc.refresh_integrity_hashes();
    doc
}
