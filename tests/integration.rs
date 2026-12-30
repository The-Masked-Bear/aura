use aura::blake3;
use aura::codec::CompressionLevel;
use aura::container::{
    decode_aura, decode_dsd_aura, encode_aura, encode_aura_with_options, encode_dsd_aura,
    encode_wav_to_aura_stream, encode_wav_to_aura_stream_with_meta, read_aura_file,
    read_seek_slice, repair_aura_bytes, verify_aura_stream, write_aura_file, AuraDocument,
    DrcProfile, EncodeOptions, InterpMode, Metadata, ObjectKeyframe, SpatialObject, StemDef,
    StemRole, MAX_BLOCK_SIZE,
};
use aura::demo::{
    generate_float32_hot_master, generate_immersive_demo_scene, generate_music_stereo,
    generate_spaced_mic_stereo,
};
use aura::dsd::{decode_dsd_chunk, generate_demo_dsd64, read_dsf, write_dsf};
use aura::fec::{parse_parity_spec, FecStripe};
use aura::format::{AudioBuffer, ChannelLayout, SampleFormat};
use aura::hrtf::HrirBank;
use aura::osc::OscTracker;
use aura::spatial::{render_document, render_document_live, RenderOptions, RenderTarget};
use aura::wav::{encode_wav_header, parse_wav, write_wav};
use std::collections::HashMap;
use std::fs;
use std::net::UdpSocket;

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
    let wav_tmp = std::env::temp_dir().join("aura_stream_in.wav");
    let aura_tmp = std::env::temp_dir().join("aura_stream_out.aura");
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
    let dsf_tmp = std::env::temp_dir().join("aura_test_dsd64.dsf");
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
    let tmp = std::env::temp_dir().join("aura_seek_test.aura");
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

// =========================================================================
// Audit Regression Tests (AUR-01 through AUR-12)
// =========================================================================

fn resign_end_footer(file: &mut [u8]) {
    // Locate END! chunk at the tail (12-byte chunk header + 48-byte payload).
    let end_start = file.len() - 60;
    assert_eq!(&file[end_start..end_start + 4], b"END!");
    let mut pos = 8usize;
    let mut chunk_count = 0u64;
    let mut seek_offset = 0u64;
    while pos + 12 <= end_start {
        let fcc = &file[pos..pos + 4];
        let len = u64::from_le_bytes(file[pos + 4..pos + 12].try_into().unwrap()) as usize;
        if fcc == b"SEEK" {
            seek_offset = pos as u64;
        }
        chunk_count += 1;
        let Some(next) = pos.checked_add(12).and_then(|n| n.checked_add(len)) else {
            break;
        };
        if next > end_start {
            break;
        }
        pos = next;
    }
    let digest = blake3::hash(&file[..end_start]);
    file[end_start + 12..end_start + 12 + 8].copy_from_slice(&chunk_count.to_le_bytes());
    file[end_start + 12 + 8..end_start + 12 + 16].copy_from_slice(&seek_offset.to_le_bytes());
    file[end_start + 12 + 16..end_start + 12 + 48].copy_from_slice(&digest);
}

fn find_chunk(file: &[u8], fourcc: &[u8; 4]) -> Option<(usize, usize)> {
    let mut pos = 8usize;
    while pos + 12 <= file.len() {
        let len = u64::from_le_bytes(file[pos + 4..pos + 12].try_into().unwrap()) as usize;
        if &file[pos..pos + 4] == fourcc {
            return Some((pos, len));
        }
        pos = pos.checked_add(12)?.checked_add(len)?;
    }
    None
}

#[test]
fn aur01_streaming_encode_rejects_invalid_block_size() {
    let wav_tmp = std::env::temp_dir().join("aura_aur01_in.wav");
    let aura_tmp = std::env::temp_dir().join("aura_aur01_out.aura");
    let buf = generate_music_stereo(48_000, 0.05, SampleFormat::Int16, 11);
    write_wav(&wav_tmp, &buf).unwrap();
    let opts = EncodeOptions::default();

    for bad in [0usize, 15, MAX_BLOCK_SIZE + 1] {
        let res = encode_wav_to_aura_stream(&wav_tmp, &aura_tmp, &opts, bad);
        assert!(res.is_err(), "expected error for block_size={bad}");
    }
    let _ = fs::remove_file(&wav_tmp);
    let _ = fs::remove_file(&aura_tmp);
}

#[test]
fn aur02_hostile_truncated_and_overflow_containers_rejected() {
    let buf = generate_music_stereo(48_000, 0.1, SampleFormat::Int16, 21);
    let mut doc = AuraDocument::from_single_buffer(buf, 1024);
    let valid = encode_aura(&mut doc, CompressionLevel::Fast).unwrap();

    // 1. Truncated headers
    for n in [0usize, 4, 8, 12, 20, valid.len() - 1] {
        assert!(decode_aura(&valid[..n]).is_err(), "len={n} should fail");
    }

    // 2. u64::MAX chunk length
    let mut bad_len = b"AURA\x01\x01\x00\x00".to_vec();
    bad_len.extend_from_slice(b"AHDR");
    bad_len.extend_from_slice(&u64::MAX.to_le_bytes());
    assert!(decode_aura(&bad_len).is_err());

    // 3. Duplicate AHDR chunk
    let (ahdr_pos, ahdr_len) = find_chunk(&valid, b"AHDR").unwrap();
    let mut dup = Vec::new();
    dup.extend_from_slice(&valid[..ahdr_pos + 12 + ahdr_len]);
    dup.extend_from_slice(&valid[ahdr_pos..ahdr_pos + 12 + ahdr_len]);
    dup.extend_from_slice(&valid[ahdr_pos + 12 + ahdr_len..]);
    resign_end_footer(&mut dup);
    assert!(decode_aura(&dup).is_err());

    // 4. Huge META string length varint
    let mut bad_meta = Vec::new();
    bad_meta.extend_from_slice(&valid[..8]);
    bad_meta.extend_from_slice(&valid[ahdr_pos..ahdr_pos + 12 + ahdr_len]);
    let mut meta_payload = vec![0x01u8]; // 1 tag
    meta_payload.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, 0x0F]); // huge u32 varint
    bad_meta.extend_from_slice(b"META");
    bad_meta.extend_from_slice(&(meta_payload.len() as u64).to_le_bytes());
    bad_meta.extend_from_slice(&meta_payload);
    bad_meta.extend_from_slice(&valid[ahdr_pos + 12 + ahdr_len..]);
    resign_end_footer(&mut bad_meta);
    assert!(decode_aura(&bad_meta).is_err());

    // 5. Huge PEAK bin count
    let mut bad_peak = Vec::new();
    bad_peak.extend_from_slice(&valid[..ahdr_pos + 12 + ahdr_len]);
    let mut peak_payload = vec![];
    peak_payload.extend_from_slice(&256u32.to_le_bytes());
    peak_payload.extend_from_slice(&u32::MAX.to_le_bytes());
    bad_peak.extend_from_slice(b"PEAK");
    bad_peak.extend_from_slice(&(peak_payload.len() as u64).to_le_bytes());
    bad_peak.extend_from_slice(&peak_payload);
    bad_peak.extend_from_slice(&valid[ahdr_pos + 12 + ahdr_len..]);
    resign_end_footer(&mut bad_peak);
    assert!(decode_aura(&bad_peak).is_err());

    // 6. Malformed ARTW varint / truncated payload
    let mut bad_artw = Vec::new();
    bad_artw.extend_from_slice(&valid[..ahdr_pos + 12 + ahdr_len]);
    let artw_payload = vec![0xFFu8; 4]; // truncated varint / missing fields
    bad_artw.extend_from_slice(b"ARTW");
    bad_artw.extend_from_slice(&(artw_payload.len() as u64).to_le_bytes());
    bad_artw.extend_from_slice(&artw_payload);
    bad_artw.extend_from_slice(&valid[ahdr_pos + 12 + ahdr_len..]);
    resign_end_footer(&mut bad_artw);
    assert!(decode_aura(&bad_artw).is_err());

    // 7. Out-of-order AFRM chunk offset
    let first_afrm = find_chunk(&valid, b"AFRM").unwrap();
    let second_start = first_afrm.0 + 12 + first_afrm.1;
    let second_len = u64::from_le_bytes(
        valid[second_start + 4..second_start + 12]
            .try_into()
            .unwrap(),
    ) as usize;
    if &valid[second_start..second_start + 4] == b"AFRM" {
        let mut swapped = Vec::new();
        swapped.extend_from_slice(&valid[..first_afrm.0]);
        swapped.extend_from_slice(&valid[second_start..second_start + 12 + second_len]);
        swapped.extend_from_slice(&valid[first_afrm.0..first_afrm.0 + 12 + first_afrm.1]);
        swapped.extend_from_slice(&valid[second_start + 12 + second_len..]);
        resign_end_footer(&mut swapped);
        assert!(decode_aura(&swapped).is_err());
    }
}

#[test]
fn aur03_verify_stream_rejects_tampered_master_and_track_hashes() {
    let mut doc = generate_immersive_demo_scene(48_000, 0.2);
    let orig = encode_aura(&mut doc, CompressionLevel::Fast).unwrap();
    let (ahdr_pos, ahdr_len) = find_chunk(&orig, b"AHDR").unwrap();

    // Flip a byte inside hdr.master_blake3 (located at end of fixed AHDR header before track descriptors)
    // Better: find exact bytes of doc.header.master_blake3 inside AHDR!
    let master_pos = orig[ahdr_pos + 12..ahdr_pos + 12 + ahdr_len]
        .windows(32)
        .position(|w| w == doc.header.master_blake3)
        .expect("master_blake3 bytes not found in AHDR");
    let mut tampered_master = orig.clone();
    tampered_master[ahdr_pos + 12 + master_pos] ^= 0xFF;
    resign_end_footer(&mut tampered_master);
    let p1 = std::env::temp_dir().join("aura_aur03_master.aura");
    fs::write(&p1, &tampered_master).unwrap();
    assert!(
        verify_aura_stream(&p1).is_err(),
        "verify_aura_stream must reject tampered hdr.master_blake3 even with re-signed END!"
    );
    let _ = fs::remove_file(&p1);

    // Flip a byte inside secondary track's master_blake3!
    let t1_hash = doc.header.tracks[1].master_blake3;
    let t1_pos = orig[ahdr_pos + 12..ahdr_pos + 12 + ahdr_len]
        .windows(32)
        .position(|w| w == t1_hash)
        .expect("track 1 master_blake3 not found in AHDR");
    let mut tampered_track = orig.clone();
    tampered_track[ahdr_pos + 12 + t1_pos] ^= 0x55;
    resign_end_footer(&mut tampered_track);
    let p2 = std::env::temp_dir().join("aura_aur03_track.aura");
    fs::write(&p2, &tampered_track).unwrap();
    assert!(
        verify_aura_stream(&p2).is_err(),
        "verify_aura_stream must reject tampered secondary track master_blake3!"
    );
    let _ = fs::remove_file(&p2);
}

#[test]
fn aur04_hoa_all_channels_non_zero_and_custom_layout_rejected() {
    let frames = 256usize;
    let sr = 48_000u32;
    for (layout, ch_count) in [
        (ChannelLayout::HoaOrder1, 4usize),
        (ChannelLayout::HoaOrder2, 9usize),
        (ChannelLayout::HoaOrder3, 16usize),
    ] {
        for active_ch in 0..ch_count {
            let mut planar = vec![vec![0i64; frames]; ch_count];
            for (i, slot) in planar[active_ch].iter_mut().enumerate() {
                *slot = ((i as f64 / sr as f64 * 440.0 * std::f64::consts::TAU).sin() * 12_000.0)
                    as i64;
            }
            let buf = AudioBuffer::new(sr, SampleFormat::Int16, layout, planar);
            let doc = AuraDocument::from_single_buffer(buf, 256);
            for target in [RenderTarget::Stereo, RenderTarget::Atmos714] {
                let out = render_document(
                    &doc,
                    &RenderOptions {
                        target,
                        normalize_peak_db: None,
                        ..Default::default()
                    },
                )
                .unwrap();
                let mut energy = 0.0f64;
                for c in 0..out.num_channels() {
                    for i in 0..out.num_frames() {
                        let s = out.sample_as_f64(c, i);
                        energy += s * s;
                    }
                }
                assert!(
                    energy > 1e-6,
                    "silent HOA channel drop! layout={layout:?} active_ch={active_ch} target={target:?} energy={energy}"
                );
            }
        }
    }

    // Custom unsupported layouts (5 ch, 7 ch) MUST return explicit Err!
    for custom_ch in [5usize, 7usize] {
        let planar = vec![vec![1000i64; frames]; custom_ch];
        let buf = AudioBuffer::new(sr, SampleFormat::Int16, ChannelLayout::Custom, planar);
        let doc = AuraDocument::from_single_buffer(buf, 256);
        let opts = RenderOptions {
            target: RenderTarget::Stereo,
            ..Default::default()
        };
        assert!(render_document(&doc, &opts).is_err());
        assert!(render_document_live(&doc, &opts, 128, |_| (0.0, 0.0, 0.0), |_| Ok(())).is_err());
    }
}

#[test]
fn aur05_live_osc_head_tracking_updates_subsequent_blocks() {
    let doc = generate_immersive_demo_scene(48_000, 0.2);
    let tracker = OscTracker::spawn("127.0.0.1:0").expect("spawn osc");
    let addr = tracker.local_addr().expect("osc local addr");
    let sender = UdpSocket::bind("127.0.0.1:0").expect("bind sender");

    let mut pkt = Vec::new();
    pkt.extend_from_slice(b"/head/pose\0\0"); // 12 bytes
    pkt.extend_from_slice(b",fff\0\0\0\0"); // 8 bytes
    pkt.extend_from_slice(&95.0f32.to_be_bytes());
    pkt.extend_from_slice(&12.0f32.to_be_bytes());
    pkt.extend_from_slice(&0.0f32.to_be_bytes());

    let opts = RenderOptions {
        target: RenderTarget::Binaural,
        use_fft_hrtf: false,
        ..Default::default()
    };

    // Baseline static render at (0, 0, 0)
    let mut static_samples = Vec::new();
    render_document_live(
        &doc,
        &opts,
        512,
        |_| (0.0, 0.0, 0.0),
        |blk| {
            static_samples.push((blk[0].clone(), blk[1].clone()));
            Ok(())
        },
    )
    .unwrap();

    // Live render: inject UDP head rotation midway at block 3
    let mut live_samples = Vec::new();
    let mut blk_idx = 0usize;
    render_document_live(
        &doc,
        &opts,
        512,
        |_| {
            let hp = tracker.current();
            (hp.yaw_deg, hp.pitch_deg, hp.roll_deg)
        },
        |blk| {
            live_samples.push((blk[0].clone(), blk[1].clone()));
            if blk_idx == 2 {
                sender.send_to(&pkt, addr).unwrap();
                // Allow background UDP thread to observe packet deterministically.
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(400);
                while tracker.current().yaw_deg.abs() < 1.0 && std::time::Instant::now() < deadline
                {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            blk_idx += 1;
            Ok(())
        },
    )
    .unwrap();

    assert_eq!(live_samples.len(), static_samples.len());
    // Early block (before UDP packet) matches baseline exactly
    assert_eq!(live_samples[0], static_samples[0]);
    // Later block (after UDP packet) MUST differ materially from static 0° render
    let last = live_samples.len() - 1;
    let diff: f64 = live_samples[last]
        .0
        .iter()
        .zip(static_samples[last].0.iter())
        .map(|(a, b)| (a - b).abs())
        .sum();
    assert!(
        diff > 1e-3,
        "expected OSC UDP packet to alter live rendered audio blocks, got diff={diff}"
    );
}

#[test]
fn aur06_strict_wav_and_dsf_validation() {
    let make_wav = |tag: u16,
                    ch: u16,
                    sr: u32,
                    block_align: u16,
                    bits: u16,
                    ext_guid: Option<[u8; 16]>,
                    data: &[u8]|
     -> Vec<u8> {
        let fmt_len: u32 = if ext_guid.is_some() { 40 } else { 16 };
        let riff_size = 4 + 8 + fmt_len + 8 + data.len() as u32;
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&riff_size.to_le_bytes());
        w.extend_from_slice(b"WAVE");
        w.extend_from_slice(b"fmt ");
        w.extend_from_slice(&fmt_len.to_le_bytes());
        w.extend_from_slice(&tag.to_le_bytes());
        w.extend_from_slice(&ch.to_le_bytes());
        w.extend_from_slice(&sr.to_le_bytes());
        w.extend_from_slice(&(sr * block_align as u32).to_le_bytes());
        w.extend_from_slice(&block_align.to_le_bytes());
        w.extend_from_slice(&bits.to_le_bytes());
        if let Some(guid) = ext_guid {
            w.extend_from_slice(&22u16.to_le_bytes());
            w.extend_from_slice(&bits.to_le_bytes());
            w.extend_from_slice(&0x3u32.to_le_bytes());
            w.extend_from_slice(&guid);
        }
        w.extend_from_slice(b"data");
        w.extend_from_slice(&(data.len() as u32).to_le_bytes());
        w.extend_from_slice(data);
        w
    };

    let bad_mp3 = make_wav(0x0055, 2, 48_000, 4, 16, None, &[0u8; 16]);
    let bad_guid = make_wav(0xFFFE, 2, 48_000, 4, 16, Some([0x99u8; 16]), &[0u8; 16]);
    let bad_align = make_wav(1, 2, 48_000, 6, 16, None, &[0u8; 24]);
    let partial_frame = make_wav(1, 2, 48_000, 4, 16, None, &[0u8; 18]);

    for (label, bytes) in [
        ("mp3_tag", bad_mp3),
        ("bad_guid", bad_guid),
        ("bad_align", bad_align),
        ("partial_frame", partial_frame),
    ] {
        assert!(
            parse_wav(&bytes).is_err(),
            "parse_wav should reject {label}"
        );
        let wp = std::env::temp_dir().join(format!("aura_aur06_{label}.wav"));
        let ap = std::env::temp_dir().join(format!("aura_aur06_{label}.aura"));
        fs::write(&wp, &bytes).unwrap();
        assert!(
            encode_wav_to_aura_stream(&wp, &ap, &EncodeOptions::default(), 1024).is_err(),
            "streaming WAV encoder should reject {label}"
        );
        let _ = fs::remove_file(&wp);
        let _ = fs::remove_file(&ap);
    }

    // DSF validation: truncated header, bad fmt_version, bad block_size
    let dsd = generate_demo_dsd64(0.01);
    let dp = std::env::temp_dir().join("aura_aur06.dsf");
    write_dsf(&dp, &dsd).unwrap();
    let valid_dsf = fs::read(&dp).unwrap();

    fs::write(&dp, &valid_dsf[..valid_dsf.len() - 4]).unwrap();
    assert!(read_dsf(&dp).is_err(), "truncated DSF should fail");

    let mut bad_ver = valid_dsf.clone();
    bad_ver[40..44].copy_from_slice(&2u32.to_le_bytes()); // fmt_version = 2
    fs::write(&dp, &bad_ver).unwrap();
    assert!(read_dsf(&dp).is_err(), "bad DSF fmt_version should fail");

    let mut bad_blk = valid_dsf;
    bad_blk[72..76].copy_from_slice(&0u32.to_le_bytes()); // block_size = 0
    fs::write(&dp, &bad_blk).unwrap();
    assert!(read_dsf(&dp).is_err(), "bad DSF block_size should fail");
    let _ = fs::remove_file(&dp);
}

#[test]
fn aur07_seek_slice_rejects_tampered_seek_table() {
    let p = std::env::temp_dir().join("aura_aur07.aura");
    let buf = generate_music_stereo(48_000, 0.25, SampleFormat::Int24, 707);
    let mut doc = AuraDocument::from_single_buffer(buf, 1024);
    write_aura_file(&p, &mut doc, CompressionLevel::Fast).unwrap();
    let orig = fs::read(&p).unwrap();
    let (seek_pos, _seek_len) = find_chunk(&orig, b"SEEK").unwrap();

    // Tamper 1: chunk_total_len = u64::MAX
    let mut t1 = orig.clone();
    let entry_off = seek_pos + 12 + 4; // skip u32 entry count
    t1[entry_off + 24..entry_off + 32].copy_from_slice(&u64::MAX.to_le_bytes());
    resign_end_footer(&mut t1);
    fs::write(&p, &t1).unwrap();
    assert!(read_seek_slice(&p, 0, 0, 512).is_err());

    // Tamper 2: chunk_offset points to AHDR instead of AFRM
    let (ahdr_pos, ahdr_len) = find_chunk(&orig, b"AHDR").unwrap();
    let mut t2 = orig.clone();
    t2[entry_off + 16..entry_off + 24].copy_from_slice(&(ahdr_pos as u64).to_le_bytes());
    t2[entry_off + 24..entry_off + 32].copy_from_slice(&((12 + ahdr_len) as u64).to_le_bytes());
    resign_end_footer(&mut t2);
    fs::write(&p, &t2).unwrap();
    assert!(read_seek_slice(&p, 0, 0, 512).is_err());

    // Tamper 3: mismatched track_id in SEEK entry
    let mut t3 = orig;
    t3[entry_off..entry_off + 4].copy_from_slice(&99u32.to_le_bytes());
    resign_end_footer(&mut t3);
    fs::write(&p, &t3).unwrap();
    assert!(read_seek_slice(&p, 0, 0, 512).is_err());
    let _ = fs::remove_file(&p);
}

#[test]
fn aur08_hrir_ahri_validation_and_sr_mismatch_rejected() {
    let p = std::env::temp_dir().join("aura_aur08.ahri");
    let cases: [(&str, u32, u32, u32, f32); 4] = [
        ("zero_sr", 0, 16, 1, 0.0),
        ("zero_ir", 48_000, 0, 1, 0.0),
        ("zero_cnt", 48_000, 16, 0, 0.0),
        ("nan_tap", 48_000, 4, 1, f32::NAN),
    ];
    for (name, sr, ir_len, cnt, val) in cases {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"AHRI");
        bytes.extend_from_slice(&sr.to_le_bytes());
        bytes.extend_from_slice(&ir_len.to_le_bytes());
        bytes.extend_from_slice(&cnt.to_le_bytes());
        if cnt > 0 && ir_len > 0 {
            bytes.extend_from_slice(&0.0f32.to_le_bytes());
            bytes.extend_from_slice(&0.0f32.to_le_bytes());
            for _ in 0..(ir_len * 2) {
                bytes.extend_from_slice(&val.to_le_bytes());
            }
        }
        fs::write(&p, &bytes).unwrap();
        assert!(
            HrirBank::load_ahri(&p).is_err(),
            "expected {name} rejection"
        );
    }
    let _ = fs::remove_file(&p);

    let doc = generate_immersive_demo_scene(48_000, 0.1);
    let wrong_bank = HrirBank::parametric(44_100, 64);
    let opts = RenderOptions {
        target: RenderTarget::Binaural,
        use_fft_hrtf: true,
        hrtf_bank: Some(wrong_bank),
        ..Default::default()
    };
    assert!(render_document(&doc, &opts).is_err());
    assert!(render_document_live(&doc, &opts, 256, |_| (0.0, 0.0, 0.0), |_| Ok(())).is_err());
}

#[test]
fn aur09_aur10_stream_meta_preserved_and_no_spool_left_behind() {
    let wav_tmp = std::env::temp_dir().join("aura_aur10_in.wav");
    let aura_tmp = std::env::temp_dir().join("aura_aur10_out.aura");
    let spool_tmp = std::env::temp_dir().join("aura_aur10_out.aura.seek.tmp");
    let buf = generate_music_stereo(48_000, 0.15, SampleFormat::Int24, 1010);
    write_wav(&wav_tmp, &buf).unwrap();

    let mut meta = Metadata::default();
    meta.set("title", "Streamed Master");
    meta.set("artist", "AURA Audit");
    encode_wav_to_aura_stream_with_meta(
        &wav_tmp,
        &aura_tmp,
        &EncodeOptions::default(),
        4096,
        Some(&meta),
    )
    .unwrap();
    assert!(
        !spool_tmp.exists(),
        "SEEK spool temp file must be cleaned up"
    );

    let (_, idx) = read_aura_file(&aura_tmp).unwrap();
    assert_eq!(idx.metadata.get("title"), Some("Streamed Master"));
    assert_eq!(idx.metadata.get("artist"), Some("AURA Audit"));

    // Verify stream-hashing skips a large unknown metadata chunk cleanly
    let file = fs::read(&aura_tmp).unwrap();
    let (ahdr_pos, ahdr_len) = find_chunk(&file, b"AHDR").unwrap();
    let mut big_unknown = Vec::new();
    big_unknown.extend_from_slice(&file[..ahdr_pos + 12 + ahdr_len]);
    let pad = vec![0x42u8; 1024 * 1024]; // 1 MiB unknown chunk
    big_unknown.extend_from_slice(b"JUNK");
    big_unknown.extend_from_slice(&(pad.len() as u64).to_le_bytes());
    big_unknown.extend_from_slice(&pad);
    // Keep original END! offset note: verify_aura_stream doesn't require SEEK offsets unless seeking
    big_unknown.extend_from_slice(&file[ahdr_pos + 12 + ahdr_len..]);
    resign_end_footer(&mut big_unknown);
    fs::write(&aura_tmp, &big_unknown).unwrap();
    assert!(verify_aura_stream(&aura_tmp).is_ok());

    let _ = fs::remove_file(&wav_tmp);
    let _ = fs::remove_file(&aura_tmp);
}

#[test]
fn aur12_rf64_header_emitted_above_4gib() {
    let total_frames = 600_000_000u64; // 600M * 4 ch * 4 bytes = 9.6 GB > u32::MAX
    let expected_data = total_frames * 16;
    let hdr = encode_wav_header(
        48_000,
        4,
        SampleFormat::Float32,
        ChannelLayout::Custom,
        total_frames,
    )
    .unwrap();
    assert_eq!(&hdr[0..4], b"RF64");
    assert_eq!(
        u32::from_le_bytes(hdr[4..8].try_into().unwrap()),
        0xFFFF_FFFF
    );
    assert_eq!(&hdr[8..12], b"WAVE");
    assert_eq!(&hdr[12..16], b"ds64");
    let ds64_len = u32::from_le_bytes(hdr[16..20].try_into().unwrap());
    assert_eq!(ds64_len, 28);
    let got_data = u64::from_le_bytes(hdr[28..36].try_into().unwrap());
    let got_frames = u64::from_le_bytes(hdr[36..44].try_into().unwrap());
    assert_eq!(got_data, expected_data);
    assert_eq!(got_frames, total_frames);
    let data_marker = hdr.len() - 8;
    assert_eq!(&hdr[data_marker..data_marker + 4], b"data");
    assert_eq!(
        u32::from_le_bytes(hdr[data_marker + 4..data_marker + 8].try_into().unwrap()),
        0xFFFF_FFFF
    );
}

#[test]
fn r01_dsd1_rejects_huge_ch_len_inconsistent_and_overflow() {
    // Helper to build minimal raw DSD1 payload header
    let build_dsd1 = |sr: u32, ch: u16, total_bits: u64, ch_len: u64, mode: u8, body: &[u8]| {
        let mut p = Vec::new();
        p.extend_from_slice(&sr.to_le_bytes());
        p.extend_from_slice(&ch.to_le_bytes());
        p.extend_from_slice(&total_bits.to_le_bytes());
        p.extend_from_slice(&ch_len.to_le_bytes());
        p.extend_from_slice(&[0u8; 32]); // digest
        p.push(mode);
        p.extend_from_slice(body);
        p
    };

    // Huge ch_len matching huge total_bits (exceeds MAX_DSD_OUTPUT_BYTES)
    let huge_bits = 8u64 * 1024 * 1024 * 1024;
    let p_huge = build_dsd1(2_822_400, 2, huge_bits, 1024 * 1024 * 1024, 1, &[]);
    assert!(decode_dsd_chunk(&p_huge).is_err());

    // Mismatched ch_len vs ceil(total_bits / 8)
    let p_mismatch = build_dsd1(2_822_400, 2, 16, 1024, 0, &[0u8; 4]);
    assert!(decode_dsd_chunk(&p_mismatch).is_err());

    // Overflowing ch_count * ch_len
    let p_ovf = build_dsd1(2_822_400, 64, u64::MAX, u64::MAX.div_ceil(8), 0, &[]);
    assert!(decode_dsd_chunk(&p_ovf).is_err());

    // Invalid channel counts (0 and 65)
    let p_ch0 = build_dsd1(2_822_400, 0, 8, 1, 0, &[]);
    assert!(decode_dsd_chunk(&p_ch0).is_err());
    let p_ch65 = build_dsd1(2_822_400, 65, 8, 1, 0, &[0u8; 65]);
    assert!(decode_dsd_chunk(&p_ch65).is_err());

    // Trailing payload bytes rejected
    let dsd = generate_demo_dsd64(0.01);
    let mut aura = encode_dsd_aura(&dsd, &Metadata::default());
    let (dsd_pos, dsd_len) = find_chunk(&aura, b"DSD1").unwrap();
    let mut bad_payload = aura[dsd_pos + 12..dsd_pos + 12 + dsd_len].to_vec();
    bad_payload.push(0x99);
    assert!(decode_dsd_chunk(&bad_payload).is_err());
    let _ = &mut aura;
}

#[test]
fn r02_fec_parity_usize_max_overflow_rejected() {
    let spec = format!("{}:1", usize::MAX);
    assert!(parse_parity_spec(&spec).is_err());
    assert!(parse_parity_spec("1:17").is_err());
    assert!(parse_parity_spec("255:1").is_err());
    assert!(FecStripe::build(0, 0, &[vec![1u8; 4]], 17).is_err());

    let buf = generate_music_stereo(48_000, 0.05, SampleFormat::Int16, 202);
    let mut doc = AuraDocument::from_single_buffer(buf, 512);
    let bad_opts = EncodeOptions {
        level: CompressionLevel::Fast,
        parity: Some((usize::MAX, 1)),
        threads: 1,
    };
    assert!(encode_aura_with_options(&mut doc, &bad_opts).is_err());

    // Streaming encoder must fail before even opening a missing WAV file
    let res = encode_wav_to_aura_stream_with_meta(
        &std::env::temp_dir().join("does_not_exist_r02.wav"),
        &std::env::temp_dir().join("does_not_exist_r02.aura"),
        &bad_opts,
        512,
        None,
    );
    assert!(res.is_err());
    let bad_p_opts = EncodeOptions {
        level: CompressionLevel::Fast,
        parity: Some((1, 17)),
        threads: 1,
    };
    assert!(encode_wav_to_aura_stream_with_meta(
        &std::env::temp_dir().join("does_not_exist_r02.wav"),
        &std::env::temp_dir().join("does_not_exist_r02.aura"),
        &bad_p_opts,
        512,
        None,
    )
    .is_err());
}

#[test]
fn r03_full_decode_and_stream_reject_incomplete_track_and_header_mismatch() {
    let buf = generate_music_stereo(48_000, 0.1, SampleFormat::Int16, 303);
    let mut doc = AuraDocument::from_single_buffer(buf, 1024);
    let encoded = encode_aura(&mut doc, CompressionLevel::Default).unwrap();

    // Drop the last AFRM chunk and re-sign END! so file hash passes while track coverage is short
    let mut last_afrm = None;
    let mut pos = 8usize;
    while pos + 12 <= encoded.len() {
        let fcc = &encoded[pos..pos + 4];
        let len = u64::from_le_bytes(encoded[pos + 4..pos + 12].try_into().unwrap()) as usize;
        if fcc == b"AFRM" {
            last_afrm = Some((pos, 12 + len));
        }
        pos += 12 + len;
    }
    let (drop_pos, drop_len) = last_afrm.expect("need AFRM");
    let mut shortened = Vec::with_capacity(encoded.len() - drop_len);
    shortened.extend_from_slice(&encoded[..drop_pos]);
    shortened.extend_from_slice(&encoded[drop_pos + drop_len..]);
    resign_end_footer(&mut shortened);

    assert!(
        decode_aura(&shortened).is_err(),
        "decode_aura must reject incomplete AFRM coverage"
    );
    let p_short = std::env::temp_dir().join("aura_r03_short.aura");
    fs::write(&p_short, &shortened).unwrap();
    assert!(
        verify_aura_stream(&p_short).is_err(),
        "verify_aura_stream must reject incomplete AFRM coverage"
    );
    let _ = fs::remove_file(&p_short);

    // Tamper AHDR track 0 sample_rate to disagree with master sample_rate, re-sign END!
    let mut mismatch = encoded.clone();
    let (ahdr_pos, ahdr_len) = find_chunk(&mismatch, b"AHDR").unwrap();
    let sr_bytes = 48_000u32.to_le_bytes();
    let mut sr_hits = Vec::new();
    for i in (ahdr_pos + 12)..(ahdr_pos + 12 + ahdr_len - 3) {
        if mismatch[i..i + 4] == sr_bytes {
            sr_hits.push(i);
        }
    }
    assert!(
        sr_hits.len() >= 2,
        "expected master and track 0 sample_rate"
    );
    let t0_sr_off = sr_hits[1];
    mismatch[t0_sr_off..t0_sr_off + 4].copy_from_slice(&96_000u32.to_le_bytes());
    resign_end_footer(&mut mismatch);
    assert!(decode_aura(&mismatch).is_err());
    let p_mis = std::env::temp_dir().join("aura_r03_mis.aura");
    fs::write(&p_mis, &mismatch).unwrap();
    assert!(verify_aura_stream(&p_mis).is_err());
    let _ = fs::remove_file(&p_mis);
}

#[test]
fn r04_all_verifiers_reject_bytes_after_end() {
    let buf = generate_music_stereo(48_000, 0.05, SampleFormat::Int16, 404);
    let mut doc = AuraDocument::from_single_buffer(buf, 512);
    let mut pcm_bytes = encode_aura_with_options(
        &mut doc,
        &EncodeOptions {
            level: CompressionLevel::Default,
            parity: Some((4, 1)),
            threads: 1,
        },
    )
    .unwrap();
    pcm_bytes.extend_from_slice(b"JUNK");

    assert!(decode_aura(&pcm_bytes).is_err());
    assert!(repair_aura_bytes(&pcm_bytes).is_err());
    let p_pcm = std::env::temp_dir().join("aura_r04_trailing.aura");
    fs::write(&p_pcm, &pcm_bytes).unwrap();
    assert!(verify_aura_stream(&p_pcm).is_err());
    assert!(read_seek_slice(&p_pcm, 0, 0, 512).is_err());
    let _ = fs::remove_file(&p_pcm);

    let dsd = generate_demo_dsd64(0.01);
    let mut dsd_bytes = encode_dsd_aura(&dsd, &Metadata::default());
    dsd_bytes.push(0x42);
    assert!(decode_dsd_aura(&dsd_bytes).is_err());
}

#[test]
fn r05_streaming_encode_preserves_preexisting_seek_tmp_file() {
    let wav_tmp = std::env::temp_dir().join("aura_r05_in.wav");
    let aura_tmp = std::env::temp_dir().join("aura_r05_out.aura");
    let legacy_spool = aura_tmp.with_extension("aura.seek.tmp");
    let sentinel = b"DO NOT OVERWRITE OR DELETE USER FILE";
    fs::write(&legacy_spool, sentinel).unwrap();

    let buf = generate_music_stereo(48_000, 0.1, SampleFormat::Int16, 505);
    write_wav(&wav_tmp, &buf).unwrap();

    // Success path must not touch legacy spool path
    encode_wav_to_aura_stream(&wav_tmp, &aura_tmp, &EncodeOptions::default(), 1024).unwrap();
    assert_eq!(fs::read(&legacy_spool).unwrap(), sentinel);

    // Failure path must also leave legacy spool path untouched
    let fail = encode_wav_to_aura_stream(
        &std::env::temp_dir().join("aura_r05_missing.wav"),
        &aura_tmp,
        &EncodeOptions::default(),
        1024,
    );
    assert!(fail.is_err());
    assert_eq!(fs::read(&legacy_spool).unwrap(), sentinel);

    let _ = fs::remove_file(&wav_tmp);
    let _ = fs::remove_file(&aura_tmp);
    let _ = fs::remove_file(&legacy_spool);
}

#[test]
fn r06_public_encoder_enforces_block_size_bounds() {
    let buf = generate_music_stereo(48_000, 0.05, SampleFormat::Int16, 606);
    for bad in [0usize, 1, 15, MAX_BLOCK_SIZE + 1] {
        let mut doc = AuraDocument::from_single_buffer(buf.clone(), bad);
        assert!(
            encode_aura_with_options(&mut doc, &EncodeOptions::default()).is_err(),
            "expected error for block_size={bad}"
        );
    }
    for ok in [16usize, MAX_BLOCK_SIZE] {
        let mut doc = AuraDocument::from_single_buffer(buf.clone(), ok);
        let bytes = encode_aura_with_options(&mut doc, &EncodeOptions::default()).unwrap();
        assert!(decode_aura(&bytes).is_ok());
    }
}

#[test]
fn r07_rf64_rejects_missing_undersized_and_inconsistent_ds64_in_both_parsers() {
    let mk_fmt = || {
        let mut c = Vec::new();
        c.extend_from_slice(b"fmt ");
        c.extend_from_slice(&16u32.to_le_bytes());
        c.extend_from_slice(&1u16.to_le_bytes()); // PCM
        c.extend_from_slice(&2u16.to_le_bytes()); // stereo
        c.extend_from_slice(&48_000u32.to_le_bytes());
        c.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        c.extend_from_slice(&4u16.to_le_bytes()); // block align
        c.extend_from_slice(&16u16.to_le_bytes());
        c
    };
    let check_both = |name: &str, bytes: Vec<u8>| {
        assert!(parse_wav(&bytes).is_err(), "{name}: parse_wav must fail");
        let wp = std::env::temp_dir().join(format!("aura_r07_{name}.wav"));
        let ap = std::env::temp_dir().join(format!("aura_r07_{name}.aura"));
        fs::write(&wp, &bytes).unwrap();
        assert!(
            encode_wav_to_aura_stream(&wp, &ap, &EncodeOptions::default(), 512).is_err(),
            "{name}: streaming encoder must fail"
        );
        let _ = fs::remove_file(&wp);
        let _ = fs::remove_file(&ap);
    };

    let data_bytes = vec![0u8; 64];

    // 1. Missing ds64 entirely
    let mut no_ds64 = Vec::new();
    no_ds64.extend_from_slice(b"RF64");
    no_ds64.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    no_ds64.extend_from_slice(b"WAVE");
    no_ds64.extend_from_slice(&mk_fmt());
    no_ds64.extend_from_slice(b"data");
    no_ds64.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    no_ds64.extend_from_slice(&data_bytes);
    check_both("no_ds64", no_ds64);

    // 2. Undersized 16-byte ds64
    let mut short_ds64 = Vec::new();
    short_ds64.extend_from_slice(b"RF64");
    short_ds64.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    short_ds64.extend_from_slice(b"WAVE");
    short_ds64.extend_from_slice(b"ds64");
    short_ds64.extend_from_slice(&16u32.to_le_bytes());
    short_ds64.extend_from_slice(&120u64.to_le_bytes());
    short_ds64.extend_from_slice(&(data_bytes.len() as u64).to_le_bytes());
    short_ds64.extend_from_slice(&mk_fmt());
    short_ds64.extend_from_slice(b"data");
    short_ds64.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    short_ds64.extend_from_slice(&data_bytes);
    check_both("short_ds64", short_ds64);

    // 3. Mismatched sampleCount
    let mut bad_sc = Vec::new();
    bad_sc.extend_from_slice(b"RF64");
    bad_sc.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    bad_sc.extend_from_slice(b"WAVE");
    bad_sc.extend_from_slice(b"ds64");
    bad_sc.extend_from_slice(&28u32.to_le_bytes());
    bad_sc.extend_from_slice(&(4 + 36 + 24 + 8 + data_bytes.len() as u64).to_le_bytes());
    bad_sc.extend_from_slice(&(data_bytes.len() as u64).to_le_bytes());
    bad_sc.extend_from_slice(&999u64.to_le_bytes()); // wrong frame count (actual is 16)
    bad_sc.extend_from_slice(&0u32.to_le_bytes());
    bad_sc.extend_from_slice(&mk_fmt());
    bad_sc.extend_from_slice(b"data");
    bad_sc.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    bad_sc.extend_from_slice(&data_bytes);
    check_both("bad_sample_count", bad_sc);
}

#[test]
fn r08_live_render_enforces_normalize_peak_db_headroom() {
    let n = 4096usize;
    let ch: Vec<i64> = (0..n)
        .map(|i| {
            let s = (2.0f32 * (i as f32 * 0.05).sin()).to_bits();
            s as u64 as i64
        })
        .collect();
    let hot = AudioBuffer::new(
        48_000,
        SampleFormat::Float32,
        ChannelLayout::Stereo,
        vec![ch.clone(), ch],
    );
    let mut doc = AuraDocument::from_single_buffer(hot, 1024);
    doc.stems.push(StemDef {
        id: 1,
        track_id: 0,
        name: "Hot".into(),
        role: StemRole::Custom,
        default_gain: 2.0,
        muted_by_default: false,
    });
    let opts = RenderOptions {
        target: RenderTarget::Stereo,
        output_format: SampleFormat::Int16,
        normalize_peak_db: Some(-1.0),
        ..RenderOptions::default()
    };
    let ceiling = 10.0f64.powf(-1.0 / 20.0);
    let mut max_abs = 0.0f64;
    render_document_live(
        &doc,
        &opts,
        256,
        |_| (0.0, 0.0, 0.0),
        |blk| {
            for ch_v in blk {
                for &s in ch_v {
                    max_abs = max_abs.max(s.abs());
                }
            }
            Ok(())
        },
    )
    .unwrap();
    assert!(
        max_abs <= ceiling + 1e-6,
        "live output exceeded -1 dBFS ceiling: max_abs={max_abs}, ceiling={ceiling}"
    );
}

#[test]
fn r09_metadata_rejects_nan_inf_and_out_of_range_values() {
    let buf = generate_music_stereo(48_000, 0.05, SampleFormat::Int16, 909);

    // 1. NaN stem gain
    let mut d1 = AuraDocument::from_single_buffer(buf.clone(), 512);
    d1.stems.push(StemDef {
        id: 1,
        track_id: 0,
        name: "Bad".into(),
        role: StemRole::Custom,
        default_gain: f32::NAN,
        muted_by_default: false,
    });
    let b1 = encode_aura(&mut d1, CompressionLevel::Fast).unwrap();
    assert!(decode_aura(&b1).is_err());

    // 2. Infinite object distance
    let mut d2 = AuraDocument::from_single_buffer(buf.clone(), 512);
    d2.objects.push(SpatialObject {
        id: 1,
        track_id: 0,
        name: "Obj".into(),
        category: "fx".into(),
        default_azimuth_deg: 0.0,
        default_elevation_deg: 0.0,
        default_distance_m: f32::INFINITY,
        default_spread: 0.1,
        default_gain: 1.0,
        default_room_send: 0.1,
    });
    let b2 = encode_aura(&mut d2, CompressionLevel::Fast).unwrap();
    assert!(decode_aura(&b2).is_err());

    // 3. NaN keyframe azimuth and out-of-range frame
    let mut d3 = AuraDocument::from_single_buffer(buf.clone(), 512);
    d3.keyframes.push(ObjectKeyframe {
        object_id: 1,
        frame: 0,
        azimuth_deg: f32::NAN,
        elevation_deg: 0.0,
        distance_m: 1.0,
        spread: 0.0,
        gain: 1.0,
        room_send: 0.0,
        interp: InterpMode::Linear,
    });
    let b3 = encode_aura(&mut d3, CompressionLevel::Fast).unwrap();
    assert!(decode_aura(&b3).is_err());

    let mut d3b = AuraDocument::from_single_buffer(buf.clone(), 512);
    d3b.keyframes.push(ObjectKeyframe {
        object_id: 1,
        frame: 999_999,
        azimuth_deg: 0.0,
        elevation_deg: 0.0,
        distance_m: 1.0,
        spread: 0.0,
        gain: 1.0,
        room_send: 0.0,
        interp: InterpMode::Linear,
    });
    let b3b = encode_aura(&mut d3b, CompressionLevel::Fast).unwrap();
    assert!(decode_aura(&b3b).is_err());

    // 4. Out-of-range DRC ratio
    let mut d4 = AuraDocument::from_single_buffer(buf, 512);
    d4.drc_profiles.push(DrcProfile {
        name: "bad".into(),
        description: "bad".into(),
        threshold_db: -12.0,
        ratio: 0.0,
        knee_db: 3.0,
        attack_ms: 5.0,
        release_ms: 50.0,
        makeup_db: 0.0,
        target_lufs: -14.0,
    });
    let b4 = encode_aura(&mut d4, CompressionLevel::Fast).unwrap();
    assert!(decode_aura(&b4).is_err());
}

#[test]
fn v03_xmet_pcm_fpar_repair_and_stream_verify_roundtrip() {
    use aura::container::{Artwork, Chapter, LyricLine, RawMetaBlock};

    let buf = generate_music_stereo(48_000, 0.15, SampleFormat::Int24, 909);
    let mut doc = AuraDocument::from_single_buffer(buf.clone(), 1024);
    doc.metadata.set("title", "Zero Loss Symphony");
    doc.metadata.set("artist", "AURA Lab");
    doc.metadata.set("custom_tag", "preserved-100%");
    doc.metadata.set("replaygain_track_gain", "-6.4 dB");
    doc.chapters.push(Chapter {
        start_frame: 0,
        title: "Movement I".into(),
    });
    doc.lyrics.push(LyricLine {
        start_frame: 0,
        end_frame: 2400,
        text: "Bit-exact metadata line".into(),
    });
    doc.artwork = Some(Artwork {
        mime: "image/png".into(),
        bytes: vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4],
    });
    let raw_id3 = b"ID3\x03\x00\x00\x00\x00\x00\x0A0123456789".to_vec();
    let raw_ixml = b"<BWFXML><TAKE>7</TAKE></BWFXML>".to_vec();
    doc.raw_metadata = vec![
        RawMetaBlock {
            kind: "ID3v2".into(),
            bytes: raw_id3.clone(),
        },
        RawMetaBlock {
            kind: "WAV:iXML".into(),
            bytes: raw_ixml.clone(),
        },
    ];

    let mut encoded = encode_aura_with_options(
        &mut doc,
        &EncodeOptions {
            level: CompressionLevel::Default,
            parity: Some((4, 2)),
            threads: 1,
        },
    )
    .unwrap();

    // Full decode preserves META, CHAP, LYRC, ARTW, and verbatim XMET blocks.
    let (dec_doc, idx) = decode_aura(&encoded).unwrap();
    assert_eq!(idx.metadata.get("custom_tag"), Some("preserved-100%"));
    assert_eq!(idx.chapters.len(), 1);
    assert_eq!(idx.lyrics.len(), 1);
    assert_eq!(idx.artwork, doc.artwork);
    assert_eq!(idx.raw_metadata.len(), 2);
    assert_eq!(idx.raw_metadata[0].kind, "ID3v2");
    assert_eq!(idx.raw_metadata[0].bytes, raw_id3);
    assert_eq!(idx.raw_metadata[1].kind, "WAV:iXML");
    assert_eq!(idx.raw_metadata[1].bytes, raw_ixml);
    assert_eq!(
        dec_doc
            .tracks_audio
            .get(&0)
            .unwrap()
            .to_canonical_le_bytes(),
        buf.to_canonical_le_bytes()
    );

    // verify_aura_stream accepts XMET chunks seamlessly.
    let p_stream = std::env::temp_dir().join("aura_v03_xmet_stream.aura");
    fs::write(&p_stream, &encoded).unwrap();
    let (_chunks, _frames, stripes, hash) = verify_aura_stream(&p_stream).unwrap();
    assert!(stripes > 0);
    assert_eq!(hash, idx.header.master_blake3);
    let _ = fs::remove_file(&p_stream);

    // Corrupt 1 AFRM frame, self-heal with FPAR, confirm XMET + ARTW + PCM survive verbatim.
    let (afrm_pos, afrm_len) = find_chunk(&encoded, b"AFRM").unwrap();
    assert!(afrm_len > 36);
    encoded[afrm_pos + 12 + 34] ^= 0xFF;
    assert!(decode_aura(&encoded).is_err());

    let (healed, report) = repair_aura_bytes(&encoded).unwrap();
    assert_eq!(report.frames_repaired, 1);
    assert!(report.master_blake3_valid);
    let (_, healed_idx) = decode_aura(&healed).unwrap();
    assert_eq!(healed_idx.raw_metadata, doc.raw_metadata);
    assert_eq!(healed_idx.artwork, doc.artwork);
    assert_eq!(
        healed_idx.metadata.get("custom_tag"),
        Some("preserved-100%")
    );
}

#[test]
fn v03_dsd1_full_metadata_artwork_chapters_lyrics_and_xmet_roundtrip() {
    use aura::container::{
        decode_dsd_aura_full, encode_dsd_aura_full, Artwork, Chapter, DsdExtras, LyricLine,
        RawMetaBlock,
    };

    let dsd = generate_demo_dsd64(0.01);
    let mut extras = DsdExtras::default();
    extras.metadata.set("title", "DSD64 Complete");
    extras.metadata.set("artist", "Master Tape");
    extras.metadata.set("album", "Reference Vol. 3");
    extras.chapters.push(Chapter {
        start_frame: 0,
        title: "Side A".into(),
    });
    extras.lyrics.push(LyricLine {
        start_frame: 0,
        end_frame: 28_224,
        text: "One-bit sigma-delta".into(),
    });
    extras.artwork = Some(Artwork {
        mime: "image/jpeg".into(),
        bytes: vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F', 0],
    });
    extras.raw_metadata.push(RawMetaBlock {
        kind: "DSF:ID3v2".into(),
        bytes: b"ID3\x04\x00\x00\x00\x00\x00\x04ABCD".to_vec(),
    });

    let enc = encode_dsd_aura_full(&dsd, &extras);
    let (dec_dsd, dec_extras) = decode_dsd_aura_full(&enc).unwrap();
    assert_eq!(dec_dsd, dsd);
    assert_eq!(dec_extras.metadata.get("title"), Some("DSD64 Complete"));
    assert_eq!(dec_extras.chapters.len(), 1);
    assert_eq!(dec_extras.lyrics.len(), 1);
    assert_eq!(dec_extras.artwork, extras.artwork);
    assert_eq!(dec_extras.raw_metadata, extras.raw_metadata);
}

#[test]
fn v03_hardening_rejects_malformed_rans_float_lift_and_fec_inputs() {
    // rANS raw length mismatch / overflow
    assert!(aura::rans::decode_residuals(&[1, 0, 0, 0], 10).is_err());
    // rANS hybrid truncated frequency table
    assert!(aura::rans::decode_residuals(&[2, 5, 0xFF, 0xFF], 4).is_err());
    // float_lift truncated / invalid spec_count
    assert!(aura::float_lift::unlift_f32(&[], &[0xFF, 0xFF, 0xFF, 0xFF]).is_err());
    assert!(aura::float_lift::unlift_f64(&[], &[0xFF, 0xFF, 0xFF, 0xFF]).is_err());
    // FecStripe trailing garbage rejected
    let mut stripe = FecStripe::build(0, 0, &[vec![1u8, 2, 3, 4], vec![5, 6, 7, 8]], 1)
        .unwrap()
        .encode();
    stripe.push(0xAA);
    assert!(FecStripe::decode(&stripe).is_err());
}

#[test]
fn v03_metadata_bundle_roundtrip_handles_wav_with_info_and_ixml() {
    use aura::metadata::{extract_metadata_with_sr, MetadataBundle};

    let mut info = Vec::from(&b"INFO"[..]);
    info.extend_from_slice(b"INAM");
    info.extend_from_slice(&12u32.to_le_bytes());
    info.extend_from_slice(b"Master Cut\0\0");
    info.extend_from_slice(b"IART");
    info.extend_from_slice(&10u32.to_le_bytes());
    info.extend_from_slice(b"Studio X\0\0");
    info.extend_from_slice(b"CUSTOM"); // non-standard fourcc (truncated to 4 bytes below)
    info.truncate(info.len() - 6);
    info.extend_from_slice(b"IENG");
    info.extend_from_slice(&8u32.to_le_bytes());
    info.extend_from_slice(b"Alex E\0\0");

    let mut wav = Vec::from(&b"RIFF\x00\x00\x00\x00WAVE"[..]);
    wav.extend_from_slice(b"LIST");
    wav.extend_from_slice(&(info.len() as u32).to_le_bytes());
    wav.extend_from_slice(&info);
    let ixml = b"<BWFXML><SCENE>12</SCENE></BWFXML>";
    wav.extend_from_slice(b"iXML");
    wav.extend_from_slice(&(ixml.len() as u32).to_le_bytes());
    wav.extend_from_slice(ixml);
    let sz = (wav.len() - 8) as u32;
    wav[4..8].copy_from_slice(&sz.to_le_bytes());

    let bundle = extract_metadata_with_sr(&wav, 48_000);
    assert_eq!(bundle.metadata.get("title"), Some("Master Cut"));
    assert_eq!(bundle.metadata.get("artist"), Some("Studio X"));
    assert_eq!(bundle.metadata.get("engineer"), Some("Alex E"));
    assert!(bundle
        .raw_metadata
        .iter()
        .any(|b| b.kind == "WAV:LIST:INFO"));
    assert!(bundle.raw_metadata.iter().any(|b| b.kind == "WAV:iXML"));

    let enc = bundle.encode();
    let dec = MetadataBundle::decode(&enc).unwrap();
    assert_eq!(dec.metadata.tags, bundle.metadata.tags);
    assert_eq!(dec.raw_metadata, bundle.raw_metadata);
}

#[test]
fn v031_prov_chunk_separate_from_meta_for_pcm_and_dsd1() {
    use aura::container::{decode_dsd_aura_full, encode_dsd_aura_full, DsdExtras};

    let buf = generate_music_stereo(48_000, 0.05, SampleFormat::Int24, 3101);
    let mut doc = AuraDocument::from_single_buffer(buf, 1024);
    doc.metadata.set("title", "  Untouched Title  ");
    doc.metadata.set("lyrics", "Line 1\n  Line 2\n");
    doc.provenance.set("aura_source_format", "FLAC");
    doc.provenance.set("aura_source_lossless", "true");
    doc.provenance.set("aura_encoder", "AURA WASM v0.3.1");

    let encoded = encode_aura(&mut doc, CompressionLevel::Default).unwrap();
    assert!(find_chunk(&encoded, b"PROV").is_some());
    let (_, idx) = decode_aura(&encoded).unwrap();
    assert_eq!(idx.metadata.tags.len(), 2);
    assert_eq!(idx.metadata.get("title"), Some("  Untouched Title  "));
    assert_eq!(idx.metadata.get("lyrics"), Some("Line 1\n  Line 2\n"));
    assert!(idx.metadata.get("aura_source_format").is_none());
    assert!(idx.metadata.get("aura_encoder").is_none());
    assert_eq!(idx.provenance.get("aura_source_format"), Some("FLAC"));
    assert_eq!(idx.provenance.get("aura_source_lossless"), Some("true"));

    let dsd = generate_demo_dsd64(0.01);
    let mut extras = DsdExtras::default();
    extras.metadata.set("title", "Original DSD");
    extras.provenance.set("aura_source_format", "DSF");
    extras.provenance.set("aura_source_lossless", "true");
    let dsd_enc = encode_dsd_aura_full(&dsd, &extras);
    assert!(find_chunk(&dsd_enc, b"PROV").is_some());
    let (_, dec_extras) = decode_dsd_aura_full(&dsd_enc).unwrap();
    assert_eq!(dec_extras.metadata.tags.len(), 1);
    assert_eq!(dec_extras.metadata.get("title"), Some("Original DSD"));
    assert!(dec_extras.metadata.get("aura_source_format").is_none());
    assert_eq!(dec_extras.provenance.get("aura_source_format"), Some("DSF"));
}

#[test]
fn v032_bit_rw_64bit_aligned_roundtrip() {
    use aura::bits::{BitReader, BitWriter};

    let vals = [
        0u64,
        0xDEAD_BEEF_CAFE_BABEu64,
        u64::MAX,
        0x0123_4567_89AB_CDEFu64,
    ];
    let mut bw = BitWriter::new();
    for &v in &vals {
        bw.write_bits(v, 64);
    }
    let bytes = bw.finish();
    let mut br = BitReader::new(&bytes);
    for &expected in &vals {
        assert_eq!(br.read_bits(64).unwrap(), expected);
    }
}

#[test]
fn v032_fec_decode_and_repair_reject_invalid_stripes_and_truncation() {
    // Huge shard_len * k exceeds MAX_STRIPE_BYTES
    let mut bad_fpar = Vec::new();
    bad_fpar.extend_from_slice(&0u32.to_le_bytes()); // stripe_id
    bad_fpar.extend_from_slice(&0u32.to_le_bytes()); // first_frame
    bad_fpar.push(2); // k
    bad_fpar.push(1); // p
    bad_fpar.extend_from_slice(&0x4000_0000u32.to_le_bytes()); // shard_len = 1 GiB
    assert!(FecStripe::decode(&bad_fpar).is_err());

    // Truncated trailing chunk must be refused by repair_aura_bytes
    let buf = generate_music_stereo(48_000, 0.08, SampleFormat::Int16, 3201);
    let mut doc = AuraDocument::from_single_buffer(buf, 512);
    let encoded = encode_aura_with_options(
        &mut doc,
        &EncodeOptions {
            level: CompressionLevel::Default,
            parity: Some((4, 1)),
            threads: 1,
        },
    )
    .unwrap();
    let mut truncated = encoded.clone();
    truncated.truncate(encoded.len() - 10);
    assert!(repair_aura_bytes(&truncated).is_err());

    // Corrupting a non-AFRM chunk (END! prefix still invalid) must be refused cleanly
    let (meta_pos, _) = find_chunk(&encoded, b"AHDR").unwrap();
    let mut bad_ahdr = encoded.clone();
    bad_ahdr[meta_pos + 12] ^= 0xFF;
    assert!(repair_aura_bytes(&bad_ahdr).is_err());
}

#[test]
fn v032_container_rejects_duplicate_singletons_and_post_asig_chunks() {
    use aura::container::{decode_dsd_aura_full, encode_dsd_aura_full, DsdExtras};

    let buf = generate_music_stereo(48_000, 0.05, SampleFormat::Int16, 3202);
    let mut doc = AuraDocument::from_single_buffer(buf, 1024);
    doc.metadata.set("title", "Clean");
    doc.provenance.set("aura_source_format", "WAV");
    let encoded = encode_aura(&mut doc, CompressionLevel::Fast).unwrap();

    let (end_pos, _) = find_chunk(&encoded, b"END!").unwrap();
    // 1. Insert duplicate PROV chunk before END!
    let (prov_pos, prov_len) = find_chunk(&encoded, b"PROV").unwrap();
    let prov_chunk = encoded[prov_pos..prov_pos + 12 + prov_len].to_vec();
    let mut dup_prov = Vec::new();
    dup_prov.extend_from_slice(&encoded[..end_pos]);
    dup_prov.extend_from_slice(&prov_chunk);
    dup_prov.extend_from_slice(&encoded[end_pos..]);
    resign_end_footer(&mut dup_prov);
    assert!(decode_aura(&dup_prov).is_err());

    // 2. Insert ASIG followed by extra PROV before END!
    let sig_payload = br#"{"alg":"ECDSA-P256"}"#;
    let mut post_asig = Vec::new();
    post_asig.extend_from_slice(&encoded[..end_pos]);
    post_asig.extend_from_slice(b"ASIG");
    post_asig.extend_from_slice(&(sig_payload.len() as u64).to_le_bytes());
    post_asig.extend_from_slice(sig_payload);
    post_asig.extend_from_slice(&prov_chunk);
    post_asig.extend_from_slice(&encoded[end_pos..]);
    resign_end_footer(&mut post_asig);
    assert!(decode_aura(&post_asig).is_err());
    let p = std::env::temp_dir().join("aura_v032_post_asig.aura");
    fs::write(&p, &post_asig).unwrap();
    assert!(verify_aura_stream(&p).is_err());
    let _ = fs::remove_file(&p);

    // 3. Same post-ASIG check for DSD1
    let dsd = generate_demo_dsd64(0.01);
    let mut extras = DsdExtras::default();
    extras.metadata.set("title", "DSD");
    let dsd_enc = encode_dsd_aura_full(&dsd, &extras);
    let (dend_pos, _) = find_chunk(&dsd_enc, b"END!").unwrap();
    let (dmeta_pos, dmeta_len) = find_chunk(&dsd_enc, b"META").unwrap();
    let dmeta_chunk = dsd_enc[dmeta_pos..dmeta_pos + 12 + dmeta_len].to_vec();
    let mut dsd_dup = Vec::new();
    dsd_dup.extend_from_slice(&dsd_enc[..dend_pos]);
    dsd_dup.extend_from_slice(b"ASIG");
    dsd_dup.extend_from_slice(&(sig_payload.len() as u64).to_le_bytes());
    dsd_dup.extend_from_slice(sig_payload);
    dsd_dup.extend_from_slice(&dmeta_chunk);
    dsd_dup.extend_from_slice(&dsd_enc[dend_pos..]);
    resign_end_footer(&mut dsd_dup);
    assert!(decode_dsd_aura_full(&dsd_dup).is_err());
}

#[test]
fn v032_dsd_o10_rejects_truncation_bomb_and_wav_rejects_duplicates() {
    // DSD1 O10 claiming 64 KiB output from 4 bytes of arithmetic input
    let mut p = Vec::new();
    p.extend_from_slice(&2_822_400u32.to_le_bytes());
    p.extend_from_slice(&1u16.to_le_bytes());
    p.extend_from_slice(&(65_536u64 * 8).to_le_bytes());
    p.extend_from_slice(&65_536u64.to_le_bytes());
    p.extend_from_slice(&[0u8; 32]);
    p.push(1); // O10 arithmetic mode
    p.extend_from_slice(&4u32.to_le_bytes());
    p.extend_from_slice(&[0u8; 4]);
    assert!(decode_dsd_chunk(&p).is_err());

    // WAV with duplicate fmt chunk
    let mut wav = Vec::from(&b"RIFF\x00\x00\x00\x00WAVE"[..]);
    for _ in 0..2 {
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
    }
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&4u32.to_le_bytes());
    wav.extend_from_slice(&[0u8; 4]);
    let sz = (wav.len() - 8) as u32;
    wav[4..8].copy_from_slice(&sz.to_le_bytes());
    assert!(parse_wav(&wav).is_err());
}

#[test]
fn v032_peaks_nan_and_drc_inf_do_not_corrupt_or_latch_silence() {
    use aura::container::WaveformPeaks;

    let mut samples = vec![f32::NAN.to_bits() as u64 as i64; 128];
    samples.extend(vec![0.5f32.to_bits() as u64 as i64; 128]);
    let buf = AudioBuffer::new(
        48_000,
        SampleFormat::Float32,
        ChannelLayout::Stereo,
        vec![samples.clone(), samples],
    );
    let peaks = WaveformPeaks::compute(&buf, 8);
    assert!(!peaks.bins.is_empty());
    for &(mn, mx) in &peaks.bins {
        assert!(mn <= mx, "inverted peak bin: min={mn}, max={mx}");
    }

    // One Inf sample followed by steady sine through DRC must recover to finite non-zero output.
    let mut sig: Vec<i64> = (0..4096)
        .map(|i| (0.4f32 * (i as f32 * 0.05).sin()).to_bits() as u64 as i64)
        .collect();
    sig[10] = f32::INFINITY.to_bits() as u64 as i64;
    let inf_buf = AudioBuffer::new(
        48_000,
        SampleFormat::Float32,
        ChannelLayout::Stereo,
        vec![sig.clone(), sig],
    );
    let mut doc = AuraDocument::from_single_buffer(inf_buf, 1024);
    doc.drc_profiles.push(DrcProfile {
        name: "night".into(),
        description: "test".into(),
        threshold_db: -18.0,
        ratio: 4.0,
        knee_db: 6.0,
        attack_ms: 5.0,
        release_ms: 50.0,
        makeup_db: 0.0,
        target_lufs: -16.0,
    });
    let rendered = render_document(
        &doc,
        &RenderOptions {
            target: RenderTarget::Stereo,
            output_format: SampleFormat::Float32,
            profile_name: "night".into(),
            normalize_peak_db: None,
            ..RenderOptions::default()
        },
    )
    .unwrap();
    let tail_energy: f64 = rendered.channels[0][2048..]
        .iter()
        .map(|&bits| {
            let v = f32::from_bits(bits as u32) as f64;
            assert!(v.is_finite());
            v * v
        })
        .sum();
    assert!(
        tail_energy > 1.0,
        "DRC latched silence after Inf: tail_energy={tail_energy}"
    );
}

#[test]
fn v032_decode_header_accepts_empty_track_label_and_stream_rejects_aliased_paths() {
    let buf = generate_music_stereo(48_000, 0.02, SampleFormat::Int16, 3203);
    let mut doc = AuraDocument::from_single_buffer(buf, 512);
    let encoded = encode_aura(&mut doc, CompressionLevel::Fast).unwrap();
    let (ahdr_pos, ahdr_len) = find_chunk(&encoded, b"AHDR").unwrap();
    let ahdr_end = ahdr_pos + 12 + ahdr_len;
    let needle = b"\x0aMaster Bed";
    let rel = encoded[ahdr_pos + 12..ahdr_end]
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("expected default Master Bed track label in AHDR");
    let cut = ahdr_pos + 12 + rel;
    let mut patched = Vec::with_capacity(encoded.len() - 10);
    patched.extend_from_slice(&encoded[..cut]);
    patched.push(0u8); // empty track label (53-byte minimum TrackDesc)
    patched.extend_from_slice(&encoded[cut + needle.len()..]);
    let new_ahdr_len = (ahdr_len - 10) as u64;
    patched[ahdr_pos + 4..ahdr_pos + 12].copy_from_slice(&new_ahdr_len.to_le_bytes());
    resign_end_footer(&mut patched);
    let (_, idx) = decode_aura(&patched).unwrap();
    assert_eq!(idx.header.tracks[0].label, "");

    let p = std::env::temp_dir().join("aura_v032_alias.wav");
    fs::write(&p, b"RIFF\x00\x00\x00\x00WAVE").unwrap();
    assert!(encode_wav_to_aura_stream(&p, &p, &EncodeOptions::default(), 512).is_err());
    let _ = fs::remove_file(&p);
}
