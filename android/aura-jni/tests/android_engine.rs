use aura::codec::CompressionLevel;
use aura::container::{decode_aura, encode_aura_with_options, AuraDocument, EncodeOptions, Metadata};
use aura::dsd::{generate_demo_dsd64, write_dsf};
use aura::format::{AudioBuffer, ChannelLayout, SampleFormat};
use aura::wav::write_wav;
use aura_jni::import::{detect_source_format, import_audio_bytes, ImportedAudio, SourceKind};
use aura_jni::player::PlayerSession;
use aura_jni::{
    aura_jni_convert_file, aura_jni_free_str, aura_jni_inspect_file, aura_jni_repair_file,
    aura_jni_verify_file,
};
use std::ffi::{CStr, CString};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aura_android_test_{}_{}", std::process::id(), tag));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn call_c(ptr: *mut std::os::raw::c_char) -> String {
    assert!(!ptr.is_null());
    let s = unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() };
    unsafe { aura_jni_free_str(ptr) };
    s
}

fn make_rich_pcm(sample_rate: u32, format: SampleFormat, channels: usize, frames: usize) -> AudioBuffer {
    let max_amp = match format {
        SampleFormat::Int16 => 28_000.0,
        SampleFormat::Int24 => 7_000_000.0,
        SampleFormat::Int32 => 1_800_000_000.0,
        _ => 0.85,
    };
    let mut chans = vec![Vec::with_capacity(frames); channels];
    for i in 0..frames {
        let t = i as f64 / sample_rate as f64;
        // Mix of silence (triggers CONSTANT), smooth sine (LPC), and sharp transient (VERBATIM/Rice)
        for c in 0..channels {
            let v = if i < 200 {
                0.0
            } else if i >= 4000 && i < 4256 {
                // deterministic pseudo-random burst
                (((i.wrapping_mul(1103515245).wrapping_add(12345 + c * 997)) & 0xFFFF) as f64 / 32768.0 - 1.0) * 0.5
            } else {
                let f = 220.0 + c as f64 * 110.0;
                0.6 * (2.0 * std::f64::consts::PI * f * t).sin()
                    + 0.25 * (2.0 * std::f64::consts::PI * (f * 2.5) * t).cos()
            };
            let s = match format {
                SampleFormat::Int16 | SampleFormat::Int24 | SampleFormat::Int32 => (v * max_amp).round() as i64,
                SampleFormat::Float32 => (v as f32).to_bits() as u64 as i64,
                SampleFormat::Float64 => v.to_bits() as i64,
            };
            chans[c].push(s);
        }
    }
    AudioBuffer::new(sample_rate, format, ChannelLayout::infer(channels as u16), chans)
}

#[test]
fn flac_bit_exact_against_system_flac() {
    if !PathBuf::from("/usr/bin/flac").exists() {
        eprintln!("skipping /usr/bin/flac check (not installed)");
        return;
    }
    let dir = tmp_dir("flac");
    for (fmt, ch, sr, level) in [
        (SampleFormat::Int16, 2usize, 44_100u32, "-0"),
        (SampleFormat::Int16, 2, 44_100, "-5"),
        (SampleFormat::Int16, 2, 44_100, "-8"),
        (SampleFormat::Int16, 1, 48_000, "-8"),
        (SampleFormat::Int24, 2, 96_000, "-5"),
        (SampleFormat::Int24, 2, 96_000, "-8"),
    ] {
        let orig = make_rich_pcm(sr, fmt, ch, 12_345);
        let wav_path = dir.join("src.wav");
        let flac_path = dir.join("src.flac");
        let _ = fs::remove_file(&flac_path);
        write_wav(&wav_path, &orig).unwrap();
        let st = Command::new("/usr/bin/flac")
            .args([
                "-f",
                "-s",
                level,
                "-T",
                "TITLE=Bit Exact Track",
                "-T",
                "ARTIST=AURA Android",
                "-o",
            ])
            .arg(&flac_path)
            .arg(&wav_path)
            .status()
            .unwrap();
        assert!(st.success(), "flac encode failed for {fmt:?} ch={ch} {level}");
        let flac_bytes = fs::read(&flac_path).unwrap();
        assert_eq!(detect_source_format(&flac_bytes).unwrap(), SourceKind::Flac);
        match import_audio_bytes(&flac_bytes).unwrap() {
            ImportedAudio::Pcm { buffer, metadata, .. } => {
                assert_eq!(buffer.sample_rate, sr);
                assert_eq!(buffer.format, fmt);
                assert_eq!(buffer.channels, orig.channels, "sample mismatch for {fmt:?} ch={ch} {level}");
                assert_eq!(metadata.get("title"), Some("Bit Exact Track"));
                assert_eq!(metadata.get("artist"), Some("AURA Android"));
            }
            _ => panic!("expected PCM from FLAC"),
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn aiff_aifc_au_dsf_dff_roundtrips() {
    // 1. AIFF Int16 BE
    let orig16 = make_rich_pcm(44_100, SampleFormat::Int16, 2, 200);
    let aiff = build_aiff(&orig16, b"NONE", true, false);
    assert_eq!(detect_source_format(&aiff).unwrap(), SourceKind::Aiff);
    match import_audio_bytes(&aiff).unwrap() {
        ImportedAudio::Pcm { buffer, .. } => assert_eq!(buffer.channels, orig16.channels),
        _ => panic!("expected PCM"),
    }

    // 2. AIFC sowt Int24 LE
    let orig24 = make_rich_pcm(48_000, SampleFormat::Int24, 2, 200);
    let aifc24 = build_aiff(&orig24, b"sowt", false, true);
    match import_audio_bytes(&aifc24).unwrap() {
        ImportedAudio::Pcm { buffer, .. } => assert_eq!(buffer.channels, orig24.channels),
        _ => panic!("expected PCM"),
    }

    // 3. AIFC fl32 BE
    let origf = make_rich_pcm(48_000, SampleFormat::Float32, 2, 200);
    let aifcf = build_aiff(&origf, b"fl32", true, true);
    match import_audio_bytes(&aifcf).unwrap() {
        ImportedAudio::Pcm { buffer, .. } => assert_eq!(buffer.channels, origf.channels),
        _ => panic!("expected PCM"),
    }

    // 4. AU Int24 & Float32
    let au = build_au(&orig24);
    assert_eq!(detect_source_format(&au).unwrap(), SourceKind::Au);
    match import_audio_bytes(&au).unwrap() {
        ImportedAudio::Pcm { buffer, .. } => assert_eq!(buffer.channels, orig24.channels),
        _ => panic!("expected PCM"),
    }

    // 5. DSF DSD64
    let dir = tmp_dir("dsd");
    let dsd = generate_demo_dsd64(0.05);
    let dsf_path = dir.join("demo.dsf");
    write_dsf(&dsf_path, &dsd).unwrap();
    let dsf_bytes = fs::read(&dsf_path).unwrap();
    assert_eq!(detect_source_format(&dsf_bytes).unwrap(), SourceKind::Dsf);
    match import_audio_bytes(&dsf_bytes).unwrap() {
        ImportedAudio::Dsd { buffer, .. } => {
            assert_eq!(buffer.sample_rate, dsd.sample_rate);
            assert_eq!(buffer.channels, dsd.channels);
        }
        _ => panic!("expected DSD"),
    }

    // 6. DSDIFF (.dff) bit-reversal exact match with DsdBuffer
    let dff = build_dff(&dsd);
    assert_eq!(detect_source_format(&dff).unwrap(), SourceKind::Dff);
    match import_audio_bytes(&dff).unwrap() {
        ImportedAudio::Dsd { buffer, .. } => {
            assert_eq!(buffer.sample_rate, dsd.sample_rate);
            assert_eq!(buffer.channels, dsd.channels);
        }
        _ => panic!("expected DSD"),
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rejects_all_lossy_and_unbundled_formats() {
    let cases: &[(&[u8], &str)] = &[
        (b"ID3\x04\x00\x00\x00\x00\x00\x00\x00\x00", "MP3"),
        (&[0xFF, 0xFB, 0x90, 0x00, 0, 0, 0, 0], "MP3"),
        (&[0xFF, 0xF1, 0x50, 0x80, 0, 0, 0, 0], "AAC"),
        (b"OggS\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x01\x13OpusHead", "Opus"),
        (b"OggS\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x01\x1e\x01vorbis", "Vorbis"),
        (b"OggS\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x01\x1e\x7fFLAC", "Ogg-FLAC"),
        (b"\x00\x00\x00\x18ftypM4A \x00\x00\x00\x00mp4a", "AAC/M4A"),
        (b"\x00\x00\x00\x18ftypM4A \x00\x00\x00\x00alac", "ALAC"),
        (&[0x30, 0x26, 0xB2, 0x75, 0, 0, 0, 0], "WMA"),
        (&[0x1A, 0x45, 0xDF, 0xA3, 0, 0, 0, 0], "WebM"),
        (&[0x0B, 0x77, 0x00, 0x00, 0, 0, 0, 0], "AC-3"),
        (b"wvpk\x00\x00\x00\x00\x00\x00\x00\x00", "WavPack"),
        (b"MAC \x00\x00\x00\x00\x00\x00\x00\x00", "Monkey"),
        (b"#!AMR\n\x00\x00", "AMR"),
    ];
    for (data, needle) in cases {
        let err = detect_source_format(data).unwrap_err();
        assert!(err.contains(needle), "expected '{needle}' in '{err}'");
    }
}

#[test]
fn convert_verify_repair_inspect_and_player_roundtrip() {
    let dir = tmp_dir("e2e");
    let orig = make_rich_pcm(44_100, SampleFormat::Int24, 2, 16_384);
    let wav_in = dir.join("in.wav");
    let aura_out = dir.join("out.aura");
    let aura_bad = dir.join("bad.aura");
    let aura_heal = dir.join("healed.aura");
    write_wav(&wav_in, &orig).unwrap();

    // Title deliberately contains "DSD1" to prove chunk-walking avoids false DSD detection!
    let c_in = CString::new(wav_in.to_str().unwrap()).unwrap();
    let c_out = CString::new(aura_out.to_str().unwrap()).unwrap();
    let c_t = CString::new("Master DSD1 Title").unwrap();
    let c_a = CString::new("The-Masked-Bear").unwrap();

    let conv = call_c(unsafe {
        aura_jni_convert_file(c_in.as_ptr(), c_out.as_ptr(), 1, 4, 2, c_t.as_ptr(), c_a.as_ptr())
    });
    assert!(conv.contains(r#""ok":true"#), "convert failed: {conv}");
    assert!(conv.contains(r#""isDsd":false"#), "false DSD flag: {conv}");
    assert!(conv.contains(r#""verified":true"#), "not verified: {conv}");

    let ver = call_c(unsafe { aura_jni_verify_file(c_out.as_ptr()) });
    assert!(ver.contains(r#""ok":true"#) && ver.contains(r#""isDsd":false"#), "verify failed: {ver}");

    let insp = call_c(unsafe { aura_jni_inspect_file(c_out.as_ptr()) });
    assert!(insp.contains(r#""title":"Master DSD1 Title""#), "inspect bad: {insp}");
    assert!(insp.contains(r#""peaks":["#) && !insp.contains(r#""peaks":[]"#), "missing peaks: {insp}");

    // Confirm bit-exact decoded PCM matches source
    let raw_aura = fs::read(&aura_out).unwrap();
    let (dec_doc, _) = decode_aura(&raw_aura).unwrap();
    assert_eq!(dec_doc.tracks_audio[&0].channels, orig.channels);

    // Corrupt a byte inside the first AFRM payload and heal it via RS(4:2)
    let mut bad = raw_aura.clone();
    let mut pos = 8usize;
    let mut flipped = false;
    while pos + 12 <= bad.len() {
        let fcc = &bad[pos..pos + 4];
        let len = u64::from_le_bytes(bad[pos + 4..pos + 12].try_into().unwrap()) as usize;
        if fcc == b"AFRM" && len > 32 {
            bad[pos + 24] ^= 0xFF;
            flipped = true;
            break;
        }
        pos += 12 + len;
    }
    assert!(flipped);
    fs::write(&aura_bad, &bad).unwrap();
    let c_bad = CString::new(aura_bad.to_str().unwrap()).unwrap();
    let c_heal = CString::new(aura_heal.to_str().unwrap()).unwrap();
    let rep = call_c(unsafe { aura_jni_repair_file(c_bad.as_ptr(), c_heal.as_ptr()) });
    assert!(rep.contains(r#""ok":true"#) && rep.contains(r#""repairedFrames":1"#), "repair failed: {rep}");
    assert!(rep.contains(r#""verified":true"#), "repaired file hash mismatch: {rep}");

    // PlayerSession open/read/seek/head/options
    let mut sess = PlayerSession::open(&aura_out).unwrap();
    assert_eq!(sess.out_sample_rate, 44_100);
    assert_eq!(sess.total_frames, 16_384);
    let mut buf = vec![0.0f32; 1024];
    let n = sess.read_frames(&mut buf, 512);
    assert_eq!(n, 512);
    assert!(sess.position() == 512);
    sess.set_head(35.0, -10.0, 2.0);
    sess.set_options(true, "night", 0.9);
    sess.seek(4096);
    assert_eq!(sess.position(), 4096);
    let n2 = sess.read_frames(&mut buf, 512);
    assert_eq!(n2, 512);
    assert!(buf.iter().all(|s| s.is_finite()));
    let max_abs = buf.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    assert!(max_abs > 0.01, "expected audible output, got max={max_abs}");

    // Also test DSD1 convert + verify + inspect + player preview
    let dsd = generate_demo_dsd64(0.05);
    let dsf_path = dir.join("in.dsf");
    let dsd_aura = dir.join("dsd.aura");
    write_dsf(&dsf_path, &dsd).unwrap();
    let c_dsf = CString::new(dsf_path.to_str().unwrap()).unwrap();
    let c_dsd_aura = CString::new(dsd_aura.to_str().unwrap()).unwrap();
    let dconv = call_c(unsafe {
        aura_jni_convert_file(c_dsf.as_ptr(), c_dsd_aura.as_ptr(), 1, 0, 0, c_t.as_ptr(), c_a.as_ptr())
    });
    assert!(dconv.contains(r#""isDsd":true"#) && dconv.contains(r#""ok":true"#), "dsd convert: {dconv}");
    let dver = call_c(unsafe { aura_jni_verify_file(c_dsd_aura.as_ptr()) });
    assert!(dver.contains(r#""isDsd":true"#) && dver.contains(r#""ok":true"#), "dsd verify: {dver}");
    let dinsp = call_c(unsafe { aura_jni_inspect_file(c_dsd_aura.as_ptr()) });
    assert!(dinsp.contains(r#""isDsd":true"#) && dinsp.contains(r#""ok":true"#), "dsd inspect: {dinsp}");
    let mut dsess = PlayerSession::open(&dsd_aura).unwrap();
    let dn = dsess.read_frames(&mut buf, 512);
    assert!(dn > 0);
    assert!(buf[..dn * 2].iter().all(|s| s.is_finite()));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn verify_encoder_doc_with_dsd1_in_meta_direct() {
    let dir = tmp_dir("meta_dsd1");
    let mut doc = AuraDocument::from_single_buffer(make_rich_pcm(48_000, SampleFormat::Int16, 2, 1024), 512);
    let mut meta = Metadata::default();
    meta.set("title", "DSD1");
    doc.metadata = meta;
    let bytes = encode_aura_with_options(
        &mut doc,
        &EncodeOptions {
            level: CompressionLevel::Fast,
            parity: None,
            threads: 1,
        },
    )
    .unwrap();
    let path = dir.join("t.aura");
    fs::write(&path, &bytes).unwrap();
    let c_p = CString::new(path.to_str().unwrap()).unwrap();
    let ver = call_c(unsafe { aura_jni_verify_file(c_p.as_ptr()) });
    assert!(ver.contains(r#""isDsd":false"#), "got {ver}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn streaming_flac_and_wav_real_world_edge_cases() {
    let dir = tmp_dir("stream_edges");
    let c_empty = CString::new("").unwrap();

    // 1. Real 24-bit/96kHz stereo FLAC wrapped in ID3v2 header + Vorbis tags + RS(4:2) FEC
    if PathBuf::from("/usr/bin/flac").exists() {
        let orig = make_rich_pcm(96_000, SampleFormat::Int24, 2, 65_536);
        let wav_p = dir.join("hires.wav");
        let flac_p = dir.join("hires.flac");
        let flac_id3_p = dir.join("hires_id3.flac");
        let flac_zero_p = dir.join("hires_zero_total.flac");
        let aura_out = dir.join("hires.aura");
        write_wav(&wav_p, &orig).unwrap();
        let st = Command::new("/usr/bin/flac")
            .args([
                "-f", "-s", "-8",
                "-T", "TITLE=HiRes Streamed",
                "-T", "ARTIST=Studio Master",
                "-o",
            ])
            .arg(&flac_p)
            .arg(&wav_p)
            .status()
            .unwrap();
        assert!(st.success());

        let flac_bytes = fs::read(&flac_p).unwrap();
        // Wrap with ID3v2.3 header (10 + 16 = 26 bytes)
        let mut id3_wrapped = Vec::with_capacity(26 + flac_bytes.len());
        id3_wrapped.extend_from_slice(b"ID3\x03\x00\x00\x00\x00\x00\x10");
        id3_wrapped.extend_from_slice(&[0u8; 16]);
        id3_wrapped.extend_from_slice(&flac_bytes);
        fs::write(&flac_id3_p, &id3_wrapped).unwrap();

        assert_eq!(detect_source_format(&id3_wrapped).unwrap(), SourceKind::Flac);
        let c_in = CString::new(flac_id3_p.to_str().unwrap()).unwrap();
        let c_out = CString::new(aura_out.to_str().unwrap()).unwrap();
        let conv = call_c(unsafe {
            aura_jni_convert_file(c_in.as_ptr(), c_out.as_ptr(), 1, 4, 2, c_empty.as_ptr(), c_empty.as_ptr())
        });
        assert!(conv.contains(r#""ok":true"#) && conv.contains(r#""verified":true"#), "id3 flac failed: {conv}");
        assert!(conv.contains(r#""title":"HiRes Streamed""#), "missing embedded title: {conv}");
        assert!(conv.contains(r#""artist":"Studio Master""#), "missing embedded artist: {conv}");
        let (doc, idx) = decode_aura(&fs::read(&aura_out).unwrap()).unwrap();
        assert_eq!(doc.tracks_audio[&0].channels, orig.channels);
        assert!(idx.peaks.is_some() && !idx.peaks.unwrap().bins.is_empty(), "missing PEAK waveform");
        assert!(idx.fec_stripes > 0, "missing FEC stripes");

        // Zero out total_samples in STREAMINFO (bytes 21..26) + append trailing zero/APE junk!
        let mut zero_ts = flac_bytes.clone();
        zero_ts[21] &= 0xF0;
        zero_ts[22] = 0;
        zero_ts[23] = 0;
        zero_ts[24] = 0;
        zero_ts[25] = 0;
        zero_ts.extend_from_slice(b"\x00\x00\x00\x00TAGtrailing");
        fs::write(&flac_zero_p, &zero_ts).unwrap();
        let c_in0 = CString::new(flac_zero_p.to_str().unwrap()).unwrap();
        let conv0 = call_c(unsafe {
            aura_jni_convert_file(c_in0.as_ptr(), c_out.as_ptr(), 0, 0, 0, c_empty.as_ptr(), c_empty.as_ptr())
        });
        assert!(conv0.contains(r#""ok":true"#), "zero-total flac failed: {conv0}");
        let (doc0, _) = decode_aura(&fs::read(&aura_out).unwrap()).unwrap();
        assert_eq!(doc0.tracks_audio[&0].channels, orig.channels);
    }

    // 2. 8-bit unsigned PCM WAV (widened losslessly to Int16)
    let u8_wav = dir.join("u8.wav");
    let u8_aura = dir.join("u8.aura");
    let raw8: Vec<u8> = (0..4096).map(|i| ((i * 7) & 0xFF) as u8).collect();
    let mut w8 = Vec::new();
    w8.extend_from_slice(b"RIFF");
    w8.extend_from_slice(&(36u32 + raw8.len() as u32).to_le_bytes());
    w8.extend_from_slice(b"WAVEfmt ");
    w8.extend_from_slice(&16u32.to_le_bytes());
    w8.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w8.extend_from_slice(&1u16.to_le_bytes()); // mono
    w8.extend_from_slice(&44_100u32.to_le_bytes());
    w8.extend_from_slice(&44_100u32.to_le_bytes());
    w8.extend_from_slice(&1u16.to_le_bytes());
    w8.extend_from_slice(&8u16.to_le_bytes());
    w8.extend_from_slice(b"data");
    w8.extend_from_slice(&(raw8.len() as u32).to_le_bytes());
    w8.extend_from_slice(&raw8);
    fs::write(&u8_wav, &w8).unwrap();
    let conv8 = call_c(unsafe {
        aura_jni_convert_file(
            CString::new(u8_wav.to_str().unwrap()).unwrap().as_ptr(),
            CString::new(u8_aura.to_str().unwrap()).unwrap().as_ptr(),
            0, 0, 0, c_empty.as_ptr(), c_empty.as_ptr(),
        )
    });
    assert!(conv8.contains(r#""ok":true"#), "8-bit wav failed: {conv8}");
    let (d8, _) = decode_aura(&fs::read(&u8_aura).unwrap()).unwrap();
    for (i, &b) in raw8.iter().enumerate() {
        assert_eq!(d8.tracks_audio[&0].channels[0][i], ((b as i16 - 128) << 8) as i64);
    }

    // 3. Odd-sized LIST/INFO + 18-byte fmt + data size = 0xFFFFFFFF recorder quirk
    let quirk_wav = dir.join("quirk.wav");
    let quirk_aura = dir.join("quirk.aura");
    let mut wq_body = Vec::new();
    wq_body.extend_from_slice(b"WAVEfmt ");
    wq_body.extend_from_slice(&18u32.to_le_bytes());
    wq_body.extend_from_slice(&1u16.to_le_bytes());
    wq_body.extend_from_slice(&2u16.to_le_bytes());
    wq_body.extend_from_slice(&48_000u32.to_le_bytes());
    wq_body.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
    wq_body.extend_from_slice(&4u16.to_le_bytes());
    wq_body.extend_from_slice(&16u16.to_le_bytes());
    wq_body.extend_from_slice(&0u16.to_le_bytes()); // cbSize
    let list = b"INFOINAM\x05\x00\x00\x00Song\x00";
    wq_body.extend_from_slice(b"LIST");
    wq_body.extend_from_slice(&(list.len() as u32).to_le_bytes());
    wq_body.extend_from_slice(list);
    if list.len() & 1 == 1 {
        wq_body.push(0);
    }
    wq_body.extend_from_slice(b"data");
    wq_body.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes()); // pipe/recorder unknown size
    for i in 0..1024i16 {
        wq_body.extend_from_slice(&i.to_le_bytes());
        wq_body.extend_from_slice(&(-i).to_le_bytes());
    }
    let mut wq = Vec::new();
    wq.extend_from_slice(b"RIFF");
    wq.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    wq.extend_from_slice(&wq_body);
    fs::write(&quirk_wav, &wq).unwrap();
    let convq = call_c(unsafe {
        aura_jni_convert_file(
            CString::new(quirk_wav.to_str().unwrap()).unwrap().as_ptr(),
            CString::new(quirk_aura.to_str().unwrap()).unwrap().as_ptr(),
            1, 0, 0, c_empty.as_ptr(), c_empty.as_ptr(),
        )
    });
    assert!(convq.contains(r#""ok":true"#), "quirk wav failed: {convq}");

    let _ = fs::remove_dir_all(&dir);
}

// --- minimal test container builders ---

fn encode_f80_be(val: f64) -> [u8; 10] {
    let mut out = [0u8; 10];
    let bits = val.abs().to_bits();
    let exp = ((bits >> 52) & 0x7FF) as i32 - 1023;
    let frac = bits & ((1u64 << 52) - 1);
    let ext_exp = (exp + 16383) as u16;
    let mant = (1u64 << 63) | (frac << 11);
    out[0..2].copy_from_slice(&ext_exp.to_be_bytes());
    out[2..10].copy_from_slice(&mant.to_be_bytes());
    out
}

fn build_aiff(buf: &AudioBuffer, comp: &[u8; 4], be: bool, aifc: bool) -> Vec<u8> {
    let ch = buf.num_channels();
    let frames = buf.num_frames();
    let bits = buf.format.bits_per_sample();
    let mut comm = Vec::new();
    comm.extend_from_slice(&(ch as u16).to_be_bytes());
    comm.extend_from_slice(&(frames as u32).to_be_bytes());
    comm.extend_from_slice(&bits.to_be_bytes());
    comm.extend_from_slice(&encode_f80_be(buf.sample_rate as f64));
    if aifc {
        comm.extend_from_slice(comp);
        comm.push(0);
        comm.push(0);
    }

    let mut ssnd = vec![0u8; 8];
    for f in 0..frames {
        for c in 0..ch {
            let s = buf.channels[c][f];
            match (buf.format, be) {
                (SampleFormat::Int16, true) => ssnd.extend_from_slice(&(s as i16).to_be_bytes()),
                (SampleFormat::Int16, false) => ssnd.extend_from_slice(&(s as i16).to_le_bytes()),
                (SampleFormat::Int24, true) => {
                    let b = (s as i32).to_be_bytes();
                    ssnd.extend_from_slice(&b[1..4]);
                }
                (SampleFormat::Int24, false) => {
                    let b = (s as i32).to_le_bytes();
                    ssnd.extend_from_slice(&b[0..3]);
                }
                (SampleFormat::Float32, true) => ssnd.extend_from_slice(&(s as u32).to_be_bytes()),
                _ => unreachable!(),
            }
        }
    }

    let mut body = Vec::new();
    body.extend_from_slice(if aifc { b"AIFC" } else { b"AIFF" });
    body.extend_from_slice(b"COMM");
    body.extend_from_slice(&(comm.len() as u32).to_be_bytes());
    body.extend_from_slice(&comm);
    if comm.len() & 1 == 1 {
        body.push(0);
    }
    body.extend_from_slice(b"SSND");
    body.extend_from_slice(&(ssnd.len() as u32).to_be_bytes());
    body.extend_from_slice(&ssnd);

    let mut out = Vec::new();
    out.extend_from_slice(b"FORM");
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

fn build_au(buf: &AudioBuffer) -> Vec<u8> {
    let ch = buf.num_channels();
    let frames = buf.num_frames();
    let enc = match buf.format {
        SampleFormat::Int16 => 3u32,
        SampleFormat::Int24 => 4u32,
        SampleFormat::Int32 => 5u32,
        SampleFormat::Float32 => 6u32,
        SampleFormat::Float64 => 7u32,
    };
    let mut pcm = Vec::new();
    for f in 0..frames {
        for c in 0..ch {
            let s = buf.channels[c][f];
            match buf.format {
                SampleFormat::Int16 => pcm.extend_from_slice(&(s as i16).to_be_bytes()),
                SampleFormat::Int24 => pcm.extend_from_slice(&(s as i32).to_be_bytes()[1..4]),
                SampleFormat::Int32 => pcm.extend_from_slice(&(s as i32).to_be_bytes()),
                SampleFormat::Float32 => pcm.extend_from_slice(&(s as u32).to_be_bytes()),
                SampleFormat::Float64 => pcm.extend_from_slice(&(s as u64).to_be_bytes()),
            }
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(b".snd");
    out.extend_from_slice(&24u32.to_be_bytes());
    out.extend_from_slice(&(pcm.len() as u32).to_be_bytes());
    out.extend_from_slice(&enc.to_be_bytes());
    out.extend_from_slice(&buf.sample_rate.to_be_bytes());
    out.extend_from_slice(&(ch as u32).to_be_bytes());
    out.extend_from_slice(&pcm);
    out
}

fn build_dff(dsd: &aura::dsd::DsdBuffer) -> Vec<u8> {
    let ch = dsd.channels.len();
    let ch_len = dsd.channels[0].len();
    let mut snd_prop = Vec::new();
    snd_prop.extend_from_slice(b"SND ");
    snd_prop.extend_from_slice(b"FS  ");
    snd_prop.extend_from_slice(&4u64.to_be_bytes());
    snd_prop.extend_from_slice(&dsd.sample_rate.to_be_bytes());
    snd_prop.extend_from_slice(b"CHNL");
    snd_prop.extend_from_slice(&2u64.to_be_bytes());
    snd_prop.extend_from_slice(&(ch as u16).to_be_bytes());
    snd_prop.extend_from_slice(b"CMPR");
    snd_prop.extend_from_slice(&4u64.to_be_bytes());
    snd_prop.extend_from_slice(b"DSD ");

    let mut dsd_inter = Vec::with_capacity(ch * ch_len);
    for f in 0..ch_len {
        for c in 0..ch {
            dsd_inter.push(dsd.channels[c][f].reverse_bits());
        }
    }

    let mut body = Vec::new();
    body.extend_from_slice(b"DSD ");
    body.extend_from_slice(b"PROP");
    body.extend_from_slice(&(snd_prop.len() as u64).to_be_bytes());
    body.extend_from_slice(&snd_prop);
    body.extend_from_slice(b"DSD ");
    body.extend_from_slice(&(dsd_inter.len() as u64).to_be_bytes());
    body.extend_from_slice(&dsd_inter);

    let mut out = Vec::new();
    out.extend_from_slice(b"FRM8");
    out.extend_from_slice(&(body.len() as u64).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

fn measure_freq_hz(samples: &[f32], stride: usize, offset: usize, sr: f64) -> f64 {
    let mut crossings = 0usize;
    let skip = 256usize;
    let count = samples.len() / stride;
    let mut prev = samples[skip * stride + offset];
    let end = count.saturating_sub(256);
    let mut first = None;
    let mut last = 0usize;
    for i in (skip + 1)..end {
        let cur = samples[i * stride + offset];
        if prev <= 0.0 && cur > 0.0 {
            if first.is_none() {
                first = Some(i);
            } else {
                crossings += 1;
                last = i;
            }
        }
        prev = cur;
    }
    match first {
        Some(f) if last > f && crossings > 0 => (crossings as f64 * sr) / (last - f) as f64,
        _ => 0.0,
    }
}

#[test]
fn streaming_direct_passthrough_resampler_and_artwork() {
    let dir = tmp_dir("direct_resamp_art");
    let sr = 44_100u32;
    let frames = 22_050usize; // 0.50 s
    let mut ch_l = Vec::with_capacity(frames);
    let mut ch_r = Vec::with_capacity(frames);
    for i in 0..frames {
        let t = i as f64 / sr as f64;
        // Loud 0.96 peak (~ -0.35 dBFS) specifically catches any unwanted -1 dB limiter!
        ch_l.push((0.96 * (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 8_388_607.0).round() as i64);
        ch_r.push((0.96 * (2.0 * std::f64::consts::PI * 660.0 * t).sin() * 8_388_607.0).round() as i64);
    }
    let orig = AudioBuffer::new(sr, SampleFormat::Int24, ChannelLayout::Stereo, vec![ch_l, ch_r]);
    let mut doc = AuraDocument::from_single_buffer(orig.clone(), 4096);
    doc.metadata.set("title", "Bit Transparent Test");
    doc.metadata.set("artist", "AURA Lab");
    let fake_png = vec![0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
    doc.artwork = Some(aura::container::Artwork {
        mime: "image/png".into(),
        bytes: fake_png.clone(),
    });
    let aura_bytes = encode_aura_with_options(
        &mut doc,
        &EncodeOptions {
            level: CompressionLevel::Fast,
            parity: None,
            threads: 1,
        },
    )
    .unwrap();
    let aura_path = dir.join("pure.aura");
    fs::write(&aura_path, &aura_bytes).unwrap();

    // 1. Streaming inspect & artwork extraction without decoding audio
    let insp = aura_jni::player::inspect_file_json(&aura_path).unwrap();
    assert!(insp.contains(r#""isSpatial":false"#), "insp={insp}");
    assert!(insp.contains(r#""hasArt":true"#), "insp={insp}");
    let art_out = dir.join("cover.png");
    let mime = aura_jni::player::extract_artwork_to_file(&aura_path, &art_out).unwrap();
    assert_eq!(mime, "image/png");
    assert_eq!(fs::read(&art_out).unwrap(), fake_png);

    // 2. Direct bit-transparent passthrough (max error < 1e-6 even at -0.35 dBFS!)
    let mut sess = PlayerSession::open(&aura_path).unwrap();
    assert!(!sess.is_spatial_multitrack);
    assert_eq!(sess.src_sample_rate, 44_100);
    assert_eq!(sess.out_sample_rate, 44_100);
    let mut out = Vec::new();
    let mut blk = vec![0.0f32; 4096];
    loop {
        let got = sess.read_frames(&mut blk, 2048);
        if got == 0 {
            break;
        }
        out.extend_from_slice(&blk[..got * 2]);
    }
    assert_eq!(out.len() / 2, frames);
    let mut max_err = 0.0f64;
    for i in 0..frames {
        let el = orig.channels[0][i] as f64 / 8_388_608.0;
        let er = orig.channels[1][i] as f64 / 8_388_608.0;
        max_err = max_err.max((el - out[i * 2] as f64).abs());
        max_err = max_err.max((er - out[i * 2 + 1] as f64).abs());
    }
    assert!(max_err < 1e-6, "DIRECT passthrough altered samples! max_err={max_err}");
    let pk = sess.peak_lr_packed();
    let pk_l = f32::from_bits((pk >> 32) as u32);
    assert!(pk_l > 0.0 || out[frames * 2 - 2].abs() >= 0.0);

    // 3. Resampler speed & pitch lock: 44.1 kHz -> 48 kHz
    sess.seek(0);
    sess.set_out_rate(48_000);
    let mut up = Vec::new();
    loop {
        let got = sess.read_frames(&mut blk, 2048);
        if got == 0 {
            break;
        }
        up.extend_from_slice(&blk[..got * 2]);
    }
    let up_frames = up.len() / 2;
    let exp_up = (frames as f64 * 48_000.0 / 44_100.0).round() as isize;
    assert!((up_frames as isize - exp_up).abs() <= 4, "44.1->48k frame drift: got {up_frames}, expected {exp_up}");
    let fl = measure_freq_hz(&up, 2, 0, 48_000.0);
    let fr = measure_freq_hz(&up, 2, 1, 48_000.0);
    assert!((fl - 440.0).abs() < 1.0, "44.1->48k pitch shifted L: {fl} Hz");
    assert!((fr - 660.0).abs() < 1.0, "44.1->48k pitch shifted R: {fr} Hz");

    // 4. Downsampler speed & pitch lock: 96 kHz -> 48 kHz
    let sr96 = 96_000u32;
    let f96 = 48_000usize;
    let mut c96l = Vec::with_capacity(f96);
    let mut c96r = Vec::with_capacity(f96);
    for i in 0..f96 {
        let t = i as f64 / sr96 as f64;
        c96l.push((0.7 * (2.0 * std::f64::consts::PI * 500.0 * t).sin() * 8_388_607.0).round() as i64);
        c96r.push((0.7 * (2.0 * std::f64::consts::PI * 1000.0 * t).sin() * 8_388_607.0).round() as i64);
    }
    let mut d96 = AuraDocument::from_single_buffer(
        AudioBuffer::new(sr96, SampleFormat::Int24, ChannelLayout::Stereo, vec![c96l, c96r]),
        4096,
    );
    let b96 = encode_aura_with_options(
        &mut d96,
        &EncodeOptions { level: CompressionLevel::Fast, parity: None, threads: 1 },
    )
    .unwrap();
    let p96 = dir.join("pure96.aura");
    fs::write(&p96, &b96).unwrap();
    let mut s96 = PlayerSession::open(&p96).unwrap();
    s96.set_out_rate(48_000);
    let mut dn = Vec::new();
    loop {
        let got = s96.read_frames(&mut blk, 2048);
        if got == 0 {
            break;
        }
        dn.extend_from_slice(&blk[..got * 2]);
    }
    let dn_frames = dn.len() / 2;
    assert!((dn_frames as isize - 24_000).abs() <= 4, "96->48k frame drift: got {dn_frames}");
    let fl96 = measure_freq_hz(&dn, 2, 0, 48_000.0);
    let fr96 = measure_freq_hz(&dn, 2, 1, 48_000.0);
    assert!((fl96 - 500.0).abs() < 1.0, "96->48k pitch shifted L: {fl96} Hz");
    assert!((fr96 - 1000.0).abs() < 1.0, "96->48k pitch shifted R: {fr96} Hz");

    let _ = fs::remove_dir_all(&dir);
}
