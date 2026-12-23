use aura::codec::CompressionLevel;
use aura::container::{
    decode_aura, decode_dsd_aura, encode_aura, encode_aura_with_options, encode_dsd_aura,
    encode_wav_to_aura_stream, read_seek_slice, repair_aura_bytes, verify_aura_stream,
    write_aura_file, AuraDocument, EncodeOptions, Metadata,
};
use aura::demo::{
    generate_float32_hot_master, generate_immersive_demo_scene, generate_music_stereo,
    generate_spaced_mic_stereo,
};
use aura::dsd::{generate_demo_dsd64, read_dsf, write_dsf};
use aura::format::{AudioBuffer, ChannelLayout, SampleFormat};
use aura::spatial::{render_document, RenderOptions, RenderTarget};
use aura::wav::write_wav;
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
fn lossless_multichannel_714_tree_roundtrip() {
    // Correlated 12-channel bed exercises the adaptive spanning decorrelation tree!
    let frames = 2500;
    let base: Vec<i64> = (0..frames)
        .map(|i| ((i as f64 / 48_000.0 * 220.0 * std::f64::consts::TAU).sin() * 2_000_000.0) as i64)
        .collect();
    let mut chs = Vec::new();
    for c in 0..12 {
        let scale = 1.0 - (c as f64) * 0.05;
        let data: Vec<i64> = base
            .iter()
            .enumerate()
            .map(|(i, &s)| (s as f64 * scale) as i64 + ((i * (c + 3)) % 19) as i64)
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
fn transient_subblock_split_roundtrip() {
    // Quiet silence followed by sudden loud burst triggers EXT_SPLIT detection!
    let mut l = vec![0i64; 4096];
    let mut r = vec![0i64; 4096];
    for i in 2200..4096 {
        let t = (i - 2200) as f64 / 48_000.0;
        let s = ((t * 880.0 * std::f64::consts::TAU).sin() * 6_000_000.0) as i64;
        l[i] = s;
        r[i] = (s as f64 * 0.7) as i64;
    }
    let buf = AudioBuffer::new(
        48_000,
        SampleFormat::Int24,
        ChannelLayout::Stereo,
        vec![l, r],
    );
    let mut doc = AuraDocument::from_single_buffer(buf.clone(), 4096);
    let enc = encode_aura(&mut doc, CompressionLevel::Default).unwrap();
    let (dec, _) = decode_aura(&enc).unwrap();
    assert_eq!(dec.tracks_audio.get(&0).unwrap(), &buf);
}

#[test]
fn single_bit_flip_detected_by_blake3() {
    let buf = generate_music_stereo(44_100, 0.2, SampleFormat::Int16, 55);
    let mut doc = AuraDocument::from_single_buffer(buf, 1024);
    let mut enc = encode_aura(&mut doc, CompressionLevel::Default).unwrap();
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
fn fpar_reed_solomon_self_heals_corrupted_frames() {
    let buf = generate_music_stereo(48_000, 0.5, SampleFormat::Int24, 77);
    let mut doc = AuraDocument::from_single_buffer(buf.clone(), 2048);
    let mut enc = encode_aura_with_options(
        &mut doc,
        &EncodeOptions {
            level: CompressionLevel::Default,
            parity: Some((6, 2)),
            threads: 2,
        },
    )
    .unwrap();

    // Locate first two AFRM chunk payloads and corrupt bytes inside BOTH frames (2 <= P=2!).
    let mut pos = 8usize;
    let mut corrupted = 0usize;
    while pos + 12 <= enc.len() && corrupted < 2 {
        let len = u64::from_le_bytes(enc[pos + 4..pos + 12].try_into().unwrap()) as usize;
        if &enc[pos..pos + 4] == b"AFRM" {
            let target = pos + 12 + (len / 2);
            enc[target] ^= 0xFF;
            corrupted += 1;
        }
        pos += 12 + len;
    }
    assert_eq!(corrupted, 2);
    // Normal strict decode MUST reject corrupted file
    assert!(decode_aura(&enc).is_err());

    // Self-healing repair MUST mathematically restore 100% bit-exact original audio!
    let (healed, report) = repair_aura_bytes(&enc).expect("repair failed");
    assert_eq!(report.frames_repaired, 2);
    assert!(report.master_blake3_valid);
    let (dec, idx) = decode_aura(&healed).expect("healed decode failed");
    assert!(idx.file_digest_valid);
    assert_eq!(dec.tracks_audio.get(&0).unwrap(), &buf);
}

#[test]
fn streaming_wav_encode_and_constant_ram_verify() {
    let wav_tmp = PathBuf::from("/tmp/aura_stream_in.wav");
    let aura_tmp = PathBuf::from("/tmp/aura_stream_out.aura");
    let buf = generate_music_stereo(48_000, 0.4, SampleFormat::Int24, 303);
    write_wav(&wav_tmp, &buf).unwrap();

    encode_wav_to_aura_stream(
        &wav_tmp,
        &aura_tmp,
        &EncodeOptions {
            level: CompressionLevel::Default,
            parity: Some((4, 1)),
            threads: 0,
        },
        4096,
    )
    .unwrap();

    let (_, afrm_cnt, fpar_cnt, _) = verify_aura_stream(&aura_tmp).unwrap();
    assert!(afrm_cnt >= 4);
    assert!(fpar_cnt >= 1);
    let (dec, idx) = aura::container::read_aura_file(&aura_tmp).unwrap();
    assert!(idx.file_digest_valid);
    assert_eq!(dec.tracks_audio.get(&0).unwrap(), &buf);

    let _ = fs::remove_file(&wav_tmp);
    let _ = fs::remove_file(&aura_tmp);
}

#[test]
fn dsd64_dsf_and_aura_container_roundtrip() {
    let dsf_tmp = PathBuf::from("/tmp/aura_test_dsd64.dsf");
    let dsd = generate_demo_dsd64(0.05);
    write_dsf(&dsf_tmp, &dsd).unwrap();
    let read_back = read_dsf(&dsf_tmp).unwrap();
    assert_eq!(read_back, dsd);

    let mut meta = Metadata::default();
    meta.set("title", "DSD64 Test");
    let aura_bytes = encode_dsd_aura(&read_back, &meta);
    let (restored, got_meta) = decode_dsd_aura(&aura_bytes).unwrap();
    assert_eq!(restored, dsd);
    assert_eq!(got_meta.get("title"), Some("DSD64 Test"));
    let _ = fs::remove_file(&dsf_tmp);
}

#[test]
fn seek_table_random_access_is_bit_exact() {
    let tmp = PathBuf::from("/tmp/aura_seek_test.aura");
    let buf = generate_music_stereo(48_000, 0.5, SampleFormat::Int24, 99);
    let mut doc = AuraDocument::from_single_buffer(buf.clone(), 1024);
    write_aura_file(&tmp, &mut doc, CompressionLevel::Default).unwrap();

    let sliced = read_seek_slice(&tmp, 0, 900, 1850).unwrap();
    assert_eq!(
        sliced.to_canonical_le_bytes(),
        buf.canonical_slice_bytes(900, 2750)
    );
    let _ = fs::remove_file(&tmp);
}

#[test]
fn immersive_spatial_scene_fft_hrtf_and_head_tracking() {
    let mut doc = generate_immersive_demo_scene(48_000, 0.5);
    let enc = encode_aura(&mut doc, CompressionLevel::Default).unwrap();
    let (dec, idx) = decode_aura(&enc).unwrap();

    assert!(idx.file_digest_valid);
    assert_eq!(dec.header.track_count, 5);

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
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(out.num_channels(), target.channels());
        assert_eq!(out.num_frames(), dec.header.total_frames as usize);
    }

    // FFT HRIR convolution path + listener head rotation produces distinct spatialized output!
    let fft_front = render_document(
        &dec,
        &RenderOptions {
            target: RenderTarget::Binaural,
            use_fft_hrtf: true,
            listener_yaw_deg: 0.0,
            ..Default::default()
        },
    )
    .unwrap();
    let fft_turned = render_document(
        &dec,
        &RenderOptions {
            target: RenderTarget::Binaural,
            use_fft_hrtf: true,
            listener_yaw_deg: 90.0,
            ..Default::default()
        },
    )
    .unwrap();
    assert_ne!(
        fft_front.to_canonical_le_bytes(),
        fft_turned.to_canonical_le_bytes()
    );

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
    assert!(rms(&night_out) > rms(&ref_out) * 1.2);
}
