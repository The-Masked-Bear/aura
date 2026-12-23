use aura::blake3;
use aura::codec::CompressionLevel;
use aura::container::{
    decode_aura, decode_dsd_aura, encode_aura, encode_aura_with_options, encode_dsd_aura,
    encode_wav_to_aura_stream, encode_wav_to_aura_stream_with_meta, read_aura_file,
    read_seek_slice, repair_aura_bytes, verify_aura_stream, write_aura_file, AuraDocument,
    EncodeOptions, Metadata, MAX_BLOCK_SIZE,
};
use aura::demo::{
    generate_float32_hot_master, generate_immersive_demo_scene, generate_music_stereo,
    generate_spaced_mic_stereo,
};
use aura::dsd::{generate_demo_dsd64, read_dsf, write_dsf};
use aura::format::{AudioBuffer, ChannelLayout, SampleFormat};
use aura::hrtf::HrirBank;
use aura::osc::OscTracker;
use aura::spatial::{render_document, render_document_live, RenderOptions, RenderTarget};
use aura::wav::{encode_wav_header, parse_wav, write_wav};
use std::collections::HashMap;
use std::fs;
use std::net::UdpSocket;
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

// =========================================================================
// Audit Regression Tests (AUR-01 through AUR-12)
// =========================================================================

fn resign_end_footer(file: &mut [u8]) {
    // Locate END! chunk at the tail (12-byte chunk header + 48-byte payload).
    let end_start = file.len() - 60;
    assert_eq!(&file[end_start..end_start + 4], b"END!");
    let digest = blake3::hash(&file[..end_start]);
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
    let wav_tmp = PathBuf::from("/tmp/aura_aur01_in.wav");
    let aura_tmp = PathBuf::from("/tmp/aura_aur01_out.aura");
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
    let p1 = PathBuf::from("/tmp/aura_aur03_master.aura");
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
    let p2 = PathBuf::from("/tmp/aura_aur03_track.aura");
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
        let wp = PathBuf::from(format!("/tmp/aura_aur06_{label}.wav"));
        let ap = PathBuf::from(format!("/tmp/aura_aur06_{label}.aura"));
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
    let dp = PathBuf::from("/tmp/aura_aur06.dsf");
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
    let p = PathBuf::from("/tmp/aura_aur07.aura");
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
    let p = PathBuf::from("/tmp/aura_aur08.ahri");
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
    let wav_tmp = PathBuf::from("/tmp/aura_aur10_in.wav");
    let aura_tmp = PathBuf::from("/tmp/aura_aur10_out.aura");
    let spool_tmp = PathBuf::from("/tmp/aura_aur10_out.aura.seek.tmp");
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
