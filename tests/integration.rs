use aura::codec::CompressionLevel;
use aura::container::{decode_aura, encode_aura, read_seek_slice, write_aura_file, AuraDocument};
use aura::demo::{
    generate_float32_hot_master, generate_immersive_demo_scene, generate_music_stereo,
    generate_spaced_mic_stereo,
};
use aura::format::{AudioBuffer, ChannelLayout, SampleFormat};
use aura::spatial::{render_document, RenderOptions, RenderTarget};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[test]
fn bit_exact_roundtrip_all_formats_and_presets() {
    let cases = vec![
        generate_music_stereo(44_100, 0.4, SampleFormat::Int16, 1),
        generate_music_stereo(96_000, 0.3, SampleFormat::Int24, 2),
        generate_music_stereo(48_000, 0.3, SampleFormat::Int32, 3),
        generate_float32_hot_master(48_000, 0.3),
        generate_music_stereo(48_000, 0.25, SampleFormat::Float64, 4),
        generate_spaced_mic_stereo(48_000, 0.35, SampleFormat::Int24),
    ];

    for buf in cases {
        for level in [
            CompressionLevel::Fast,
            CompressionLevel::Default,
            CompressionLevel::Max,
        ] {
            let mut doc = AuraDocument::from_single_buffer(buf.clone(), 1024);
            let encoded = encode_aura(&mut doc, level).expect("encode failed");
            let (decoded, idx) = decode_aura(&encoded).expect("decode failed");
            assert!(idx.file_digest_valid);
            assert_eq!(decoded.tracks_audio.get(&0).unwrap(), &buf);
        }
    }
}

#[test]
fn bit_exact_float32_and_float64_pathological_values() {
    // IEEE-754 edge cases: +0.0, -0.0, subnormals, huge headroom, +Inf, -Inf, custom NaN payloads.
    let f32_vals: Vec<i64> = [
        0.0f32.to_bits(),
        (-0.0f32).to_bits(),
        1e-41f32.to_bits(),
        42.5f32.to_bits(),
        (-0.99999f32).to_bits(),
        f32::INFINITY.to_bits(),
        f32::NEG_INFINITY.to_bits(),
        0x7FC0_ABCDu32,
    ]
    .iter()
    .cycle()
    .take(512)
    .map(|&b| b as u64 as i64)
    .collect();
    let buf32 = AudioBuffer::new(
        48_000,
        SampleFormat::Float32,
        ChannelLayout::Stereo,
        vec![f32_vals.clone(), f32_vals.iter().copied().rev().collect()],
    );
    let mut doc32 = AuraDocument::from_single_buffer(buf32.clone(), 256);
    let enc32 = encode_aura(&mut doc32, CompressionLevel::Max).unwrap();
    let (dec32, _) = decode_aura(&enc32).unwrap();
    assert_eq!(dec32.tracks_audio.get(&0).unwrap(), &buf32);

    let f64_vals: Vec<i64> = [
        0.0f64.to_bits(),
        (-0.0f64).to_bits(),
        f64::MIN_POSITIVE.to_bits() >> 8,
        123.456789012345f64.to_bits(),
        f64::NEG_INFINITY.to_bits(),
        0x7FF8_0000_1234_5678u64,
    ]
    .iter()
    .cycle()
    .take(300)
    .map(|&b| b as i64)
    .collect();
    let buf64 = AudioBuffer::new(
        96_000,
        SampleFormat::Float64,
        ChannelLayout::Stereo,
        vec![f64_vals.clone(), f64_vals],
    );
    let mut doc64 = AuraDocument::from_single_buffer(buf64.clone(), 128);
    let enc64 = encode_aura(&mut doc64, CompressionLevel::Default).unwrap();
    let (dec64, _) = decode_aura(&enc64).unwrap();
    assert_eq!(dec64.tracks_audio.get(&0).unwrap(), &buf64);
}

#[test]
fn lossless_multichannel_714_roundtrip() {
    let frames = 2500;
    let mut chs = Vec::new();
    for c in 0..12 {
        let freq = 110.0 + c as f64 * 45.0;
        let data: Vec<i64> = (0..frames)
            .map(|i| {
                (((i as f64 / 48_000.0 * freq * std::f64::consts::TAU).sin()) * 2_000_000.0) as i64
            })
            .collect();
        chs.push(data);
    }
    let buf = AudioBuffer::new(48_000, SampleFormat::Int24, ChannelLayout::Atmos714, chs);
    let mut doc = AuraDocument::from_single_buffer(buf.clone(), 1024);
    let enc = encode_aura(&mut doc, CompressionLevel::Default).unwrap();
    let (dec, _) = decode_aura(&enc).unwrap();
    assert_eq!(dec.tracks_audio.get(&0).unwrap(), &buf);
}

#[test]
fn single_bit_flip_detected_by_blake3() {
    let buf = generate_music_stereo(44_100, 0.2, SampleFormat::Int16, 55);
    let mut doc = AuraDocument::from_single_buffer(buf, 1024);
    let mut enc = encode_aura(&mut doc, CompressionLevel::Default).unwrap();
    // Flip a single bit inside the audio frame payload
    let mid = enc.len() / 2;
    enc[mid] ^= 0x01;
    let err = decode_aura(&enc).unwrap_err();
    assert!(
        err.contains("BIT-ROT")
            || err.contains("INTEGRITY")
            || err.contains("decode error")
            || err.contains("mismatch"),
        "expected integrity rejection, got: {err}"
    );
}

#[test]
fn seek_table_random_access_is_bit_exact() {
    let tmp = PathBuf::from("/tmp/aura_seek_test.aura");
    let buf = generate_music_stereo(48_000, 0.5, SampleFormat::Int24, 99);
    let mut doc = AuraDocument::from_single_buffer(buf.clone(), 1024);
    write_aura_file(&tmp, &mut doc, CompressionLevel::Default).unwrap();

    // Slice straddling multiple frame boundaries: [900 .. 2750)
    let sliced = read_seek_slice(&tmp, 0, 900, 1850).unwrap();
    assert_eq!(
        sliced.to_canonical_le_bytes(),
        buf.canonical_slice_bytes(900, 2750)
    );
    let _ = fs::remove_file(&tmp);
}

#[test]
fn immersive_spatial_scene_roundtrip_and_render_targets() {
    let mut doc = generate_immersive_demo_scene(48_000, 0.5);
    let enc = encode_aura(&mut doc, CompressionLevel::Default).unwrap();
    let (dec, idx) = decode_aura(&enc).unwrap();

    assert!(idx.file_digest_valid);
    assert_eq!(dec.header.track_count, 5);
    assert_eq!(dec.stems.len(), 3);
    assert_eq!(dec.objects.len(), 2);
    assert!(!dec.keyframes.is_empty());
    assert_eq!(dec.drc_profiles.len(), 3);
    assert_eq!(dec.chapters.len(), 4);
    assert_eq!(dec.lyrics.len(), 4);

    for target in [
        RenderTarget::Binaural,
        RenderTarget::Stereo,
        RenderTarget::Surround51,
        RenderTarget::Atmos714,
    ] {
        let out = render_document(
            &dec,
            &RenderOptions {
                target,
                output_format: SampleFormat::Float32,
                stem_gains: HashMap::new(),
                solo_stems: Vec::new(),
                profile_name: "reference".into(),
                normalize_peak_db: Some(-1.0),
            },
        )
        .unwrap();
        assert_eq!(out.num_channels(), target.channels());
        assert_eq!(out.num_frames(), dec.header.total_frames as usize);
    }

    // Verify Night DRC boosts quiet RMS relative to Reference without altering master
    let ref_out = render_document(
        &dec,
        &RenderOptions {
            profile_name: "reference".into(),
            normalize_peak_db: None,
            ..Default::default()
        },
    )
    .unwrap();
    let night_out = render_document(
        &dec,
        &RenderOptions {
            profile_name: "night".into(),
            normalize_peak_db: None,
            ..Default::default()
        },
    )
    .unwrap();
    let rms = |b: &AudioBuffer| -> f64 {
        let sum: f64 = (0..b.num_frames())
            .map(|i| b.sample_as_f64(0, i).powi(2))
            .sum();
        (sum / b.num_frames() as f64).sqrt()
    };
    assert!(
        rms(&night_out) > rms(&ref_out) * 1.2,
        "Night DRC should lift average level"
    );
}
