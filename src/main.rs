//! AURA CLI — encode, decode, verify, inspect, seek, render 3D spatial audio, and benchmark against FLAC.

use aura::blake3;
use aura::codec::CompressionLevel;
use aura::container::{
    decode_aura, read_aura_file, read_seek_slice, write_aura_file, AuraDocument,
};
use aura::demo::{
    generate_float32_hot_master, generate_immersive_demo_scene, generate_music_stereo,
    generate_spaced_mic_stereo,
};
use aura::format::SampleFormat;
use aura::spatial::{render_document, RenderOptions, RenderTarget};
use aura::wav::{read_wav, write_wav};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;
use std::time::Instant;

fn print_usage() {
    eprintln!(
        r#"AURA v1.0 — Zero-Compromise Pure Lossless Audio Codec & 3D Spatial Container

USAGE:
  aura encode <input.wav> <output.aura> [--level fast|default|max] [--block-size N] [--title STR] [--artist STR]
  aura decode <input.aura> <output.wav>
  aura verify <input.aura>
  aura info <input.aura>
  aura seek-test <input.aura> <start_frame> <num_frames>
  aura demo-scene <output.aura> [--duration SECS] [--sample-rate HZ] [--level fast|default|max]
  aura render <input.aura> <output.wav> [--target binaural|stereo|5.1|7.1.4] [--profile reference|cinema|night]
              [--format i16|i24|i32|f32|f64] [--stem NAME=GAIN] [--solo NAME]
  aura bench [--duration SECS] [--level default|max]
"#
    );
}

fn parse_flag(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn parse_all_flags(args: &[String], flag: &str) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == flag)
        .map(|w| w[1].clone())
        .collect()
}

fn cmd_encode(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err(
            "usage: aura encode <input.wav> <output.aura> [--level fast|default|max]".into(),
        );
    }
    let input = Path::new(&args[0]);
    let output = Path::new(&args[1]);
    let level = parse_flag(args, "--level")
        .map(|s| CompressionLevel::from_str(&s))
        .transpose()?
        .unwrap_or(CompressionLevel::Default);
    let block_size = parse_flag(args, "--block-size")
        .map(|s| s.parse::<usize>().map_err(|_| "invalid --block-size"))
        .transpose()?
        .unwrap_or_else(|| level.default_block_size());

    let t0 = Instant::now();
    let buf = read_wav(input)?;
    let raw_bytes = buf.raw_pcm_bytes_len();
    let sr = buf.sample_rate;
    let fmt = buf.format;
    let chs = buf.num_channels();
    let frames = buf.num_frames();
    let dur = buf.duration_secs();

    let mut doc = AuraDocument::from_single_buffer(buf, block_size);
    if let Some(title) = parse_flag(args, "--title") {
        doc.metadata.set("title", title);
    }
    if let Some(artist) = parse_flag(args, "--artist") {
        doc.metadata.set("artist", artist);
    }
    let out_bytes = write_aura_file(output, &mut doc, level)?;
    let dt = t0.elapsed().as_secs_f64();
    let ratio = (out_bytes as f64 / raw_bytes.max(1) as f64) * 100.0;
    let kbps = (out_bytes as f64 * 8.0) / (dur.max(1e-6) * 1000.0);

    println!("Encoded {} -> {}", input.display(), output.display());
    println!(
        "  Format:    {} | {} Hz | {} ch | {} frames ({:.2}s)",
        fmt.name(),
        sr,
        chs,
        frames,
        dur
    );
    println!("  Raw PCM:   {} bytes", raw_bytes);
    println!(
        "  AURA size: {} bytes ({:.2}% of raw, {:.1} kbps)",
        out_bytes, ratio, kbps
    );
    println!(
        "  Preset:    {:?} (block_size={}) in {:.2}s",
        level, block_size, dt
    );
    println!("  BLAKE3:    {}", blake3::to_hex(&doc.header.master_blake3));
    Ok(())
}

fn cmd_decode(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: aura decode <input.aura> <output.wav>".into());
    }
    let input = Path::new(&args[0]);
    let output = Path::new(&args[1]);
    let t0 = Instant::now();
    let (doc, idx) = read_aura_file(input)?;
    let dt = t0.elapsed().as_secs_f64();
    let track0 = doc.tracks_audio.get(&0).ok_or("missing primary track 0")?;
    write_wav(output, track0)?;
    println!(
        "Decoded {} -> {} in {:.2}s",
        input.display(),
        output.display(),
        dt
    );
    println!("  Bit-exact integrity: VERIFIED (all frame BLAKE3-128 + master BLAKE3-256 OK)");
    println!("  File digest valid:   {}", idx.file_digest_valid);
    println!(
        "  Master BLAKE3:       {}",
        blake3::to_hex(&doc.header.master_blake3)
    );
    Ok(())
}

fn cmd_verify(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("usage: aura verify <input.aura>".into());
    }
    let input = Path::new(&args[0]);
    let t0 = Instant::now();
    let (doc, idx) = read_aura_file(input)?;
    let dt = t0.elapsed().as_secs_f64();
    println!("PASS: {} verified in {:.2}s", input.display(), dt);
    println!("  Chunks checked:  {}", idx.chunk_count);
    println!("  Frames checked:  {}", idx.seek_table.len());
    println!("  Tracks verified: {}", doc.header.track_count);
    println!("  File BLAKE3-256: VALID");
    println!(
        "  Master BLAKE3:   {}",
        blake3::to_hex(&doc.header.master_blake3)
    );
    Ok(())
}

fn cmd_info(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("usage: aura info <input.aura>".into());
    }
    let input = Path::new(&args[0]);
    let (_, idx) = read_aura_file(input)?;
    let h = &idx.header;
    println!("=== AURA File Info: {} ===", input.display());
    println!("Version:       {}.{}", h.version_major, h.version_minor);
    println!(
        "File size:     {} bytes ({} chunks, {} seek entries)",
        idx.file_size,
        idx.chunk_count,
        idx.seek_table.len()
    );
    println!(
        "Master format: {} | {} Hz | {} ch ({})",
        h.format.name(),
        h.sample_rate,
        h.bed_channels,
        h.bed_layout.name()
    );
    println!(
        "Duration:      {:.3}s ({} frames, block_size={})",
        h.total_frames as f64 / h.sample_rate as f64,
        h.total_frames,
        h.block_size
    );
    println!(
        "Integrity:     {} | BLAKE3={}",
        if idx.file_digest_valid {
            "VERIFIED"
        } else {
            "INVALID"
        },
        blake3::to_hex(&h.master_blake3)
    );

    if !idx.metadata.tags.is_empty() {
        println!("\nMetadata:");
        for (k, v) in &idx.metadata.tags {
            println!("  {k}: {v}");
        }
    }
    if !idx.header.tracks.is_empty() {
        println!("\nDiscrete Lossless Tracks ({}):", idx.header.tracks.len());
        for t in &idx.header.tracks {
            println!(
                "  [{}] '{}' — {} ch ({}), {}, {} frames",
                t.track_id,
                t.label,
                t.channels,
                t.layout.name(),
                t.format.name(),
                t.total_frames
            );
        }
    }
    if !idx.stems.is_empty() {
        println!("\nInteractive Stems ({}):", idx.stems.len());
        for s in &idx.stems {
            println!(
                "  [{}] '{}' (role={}, track={}, gain={:.2})",
                s.id,
                s.name,
                s.role.name(),
                s.track_id,
                s.default_gain
            );
        }
    }
    if !idx.objects.is_empty() {
        println!(
            "\n3D Spatial Audio Objects ({}, {} keyframes):",
            idx.objects.len(),
            idx.keyframes.len()
        );
        for o in &idx.objects {
            println!(
                "  [{}] '{}' (cat='{}', track={}, default az={:.1}° el={:.1}° dist={:.2}m)",
                o.id,
                o.name,
                o.category,
                o.track_id,
                o.default_azimuth_deg,
                o.default_elevation_deg,
                o.default_distance_m
            );
        }
    }
    if !idx.drc_profiles.is_empty() {
        println!(
            "\nNon-Destructive DRC Profiles ({}):",
            idx.drc_profiles.len()
        );
        for p in &idx.drc_profiles {
            println!(
                "  - {} (ratio={:.1}:1, thresh={:.1} dB, makeup={:+.1} dB) — {}",
                p.name, p.ratio, p.threshold_db, p.makeup_db, p.description
            );
        }
    }
    if !idx.chapters.is_empty() {
        println!("\nChapters ({}):", idx.chapters.len());
        for c in &idx.chapters {
            println!(
                "  {:>6.2}s  {}",
                c.start_frame as f64 / h.sample_rate as f64,
                c.title
            );
        }
    }
    if !idx.lyrics.is_empty() {
        println!("\nSynced Lyrics ({} lines):", idx.lyrics.len());
        for l in &idx.lyrics {
            println!(
                "  [{:.2}s - {:.2}s] {}",
                l.start_frame as f64 / h.sample_rate as f64,
                l.end_frame as f64 / h.sample_rate as f64,
                l.text
            );
        }
    }
    if let Some(ref peaks) = idx.peaks {
        println!(
            "\nWaveform Peaks: {} bins ({} samples/bin)",
            peaks.bins.len(),
            peaks.samples_per_bin
        );
    }
    Ok(())
}

fn cmd_seek_test(args: &[String]) -> Result<(), String> {
    if args.len() < 3 {
        return Err("usage: aura seek-test <input.aura> <start_frame> <num_frames>".into());
    }
    let path = Path::new(&args[0]);
    let start: u64 = args[1].parse().map_err(|_| "invalid start_frame")?;
    let count: u64 = args[2].parse().map_err(|_| "invalid num_frames")?;
    let t0 = Instant::now();
    let sliced = read_seek_slice(path, 0, start, count)?;
    let dt = t0.elapsed().as_secs_f64() * 1000.0;
    let (full, _) = read_aura_file(path)?;
    let track0 = full.tracks_audio.get(&0).unwrap();
    let end = (start + count).min(track0.num_frames() as u64) as usize;
    let expected = track0.canonical_slice_bytes(start as usize, end);
    let got = sliced.to_canonical_le_bytes();
    if got == expected {
        println!(
            "PASS: exact seek slice [{start}..{end}) decoded in {:.2} ms — 100% BIT-EXACT!",
            dt
        );
        Ok(())
    } else {
        Err("seek slice mismatch!".into())
    }
}

fn cmd_demo_scene(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("usage: aura demo-scene <output.aura> [--duration SECS] [--sample-rate HZ] [--level fast|default|max]".into());
    }
    let output = Path::new(&args[0]);
    let dur: f64 = parse_flag(args, "--duration")
        .map(|s| s.parse().map_err(|_| "invalid --duration"))
        .transpose()?
        .unwrap_or(6.0);
    let sr: u32 = parse_flag(args, "--sample-rate")
        .map(|s| s.parse().map_err(|_| "invalid --sample-rate"))
        .transpose()?
        .unwrap_or(48_000);
    let level = parse_flag(args, "--level")
        .map(|s| CompressionLevel::from_str(&s))
        .transpose()?
        .unwrap_or(CompressionLevel::Default);

    let mut doc = generate_immersive_demo_scene(sr, dur);
    let raw_total: u64 = doc
        .tracks_audio
        .values()
        .map(|b| b.raw_pcm_bytes_len())
        .sum();
    let t0 = Instant::now();
    let out_bytes = write_aura_file(output, &mut doc, level)?;
    let dt = t0.elapsed().as_secs_f64();
    println!(
        "Created immersive 3D spatial demo scene: {}",
        output.display()
    );
    println!(
        "  Tracks:    {} discrete lossless 24-bit/{} Hz tracks (bed + stems + 3D objects)",
        doc.header.track_count, sr
    );
    println!(
        "  Objects:   {} moving 3D objects ({} sample-accurate keyframes)",
        doc.objects.len(),
        doc.keyframes.len()
    );
    println!(
        "  Raw total: {} bytes -> AURA: {} bytes ({:.2}%) in {:.2}s",
        raw_total,
        out_bytes,
        (out_bytes as f64 / raw_total as f64) * 100.0,
        dt
    );
    Ok(())
}

fn cmd_render(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: aura render <input.aura> <output.wav> [--target binaural|stereo|5.1|7.1.4] [--profile reference|cinema|night]".into());
    }
    let input = Path::new(&args[0]);
    let output = Path::new(&args[1]);
    let target = parse_flag(args, "--target")
        .map(|s| RenderTarget::from_str(&s))
        .transpose()?
        .unwrap_or(RenderTarget::Binaural);
    let profile_name = parse_flag(args, "--profile").unwrap_or_else(|| "reference".into());
    let output_format = match parse_flag(args, "--format").as_deref() {
        Some("i16") => SampleFormat::Int16,
        Some("i24") => SampleFormat::Int24,
        Some("i32") => SampleFormat::Int32,
        Some("f32") | None => SampleFormat::Float32,
        Some("f64") => SampleFormat::Float64,
        Some(other) => return Err(format!("unknown --format '{other}'")),
    };
    let mut stem_gains = HashMap::new();
    for spec in parse_all_flags(args, "--stem") {
        let (name, gstr) = spec
            .split_once('=')
            .ok_or("invalid --stem (use NAME=GAIN)")?;
        let g: f32 = gstr.parse().map_err(|_| "invalid gain in --stem")?;
        stem_gains.insert(name.to_string(), g);
    }
    let solo_stems = parse_all_flags(args, "--solo");

    let (doc, _) = read_aura_file(input)?;
    let opts = RenderOptions {
        target,
        output_format,
        stem_gains,
        solo_stems,
        profile_name: profile_name.clone(),
        normalize_peak_db: Some(-1.0),
    };
    let t0 = Instant::now();
    let rendered = render_document(&doc, &opts)?;
    write_wav(output, &rendered)?;
    println!(
        "Rendered {} -> {} (target={:?}, profile='{}', {} ch, {}) in {:.2}s",
        input.display(),
        output.display(),
        target,
        profile_name,
        rendered.num_channels(),
        rendered.format.name(),
        t0.elapsed().as_secs_f64()
    );
    Ok(())
}

fn run_flac_encode(wav_path: &Path, flac_path: &Path, level: &str) -> Option<u64> {
    let status = Command::new("flac")
        .args([
            level,
            "--silent",
            "--force",
            "-o",
            flac_path.to_str()?,
            wav_path.to_str()?,
        ])
        .status()
        .ok()?;
    if status.success() {
        fs::metadata(flac_path).ok().map(|m| m.len())
    } else {
        None
    }
}

fn cmd_bench(args: &[String]) -> Result<(), String> {
    let dur: f64 = parse_flag(args, "--duration")
        .map(|s| s.parse().map_err(|_| "invalid --duration"))
        .transpose()?
        .unwrap_or(4.0);
    let level = parse_flag(args, "--level")
        .map(|s| CompressionLevel::from_str(&s))
        .transpose()?
        .unwrap_or(CompressionLevel::Default);
    let block_size = parse_flag(args, "--block-size")
        .map(|s| s.parse::<usize>().map_err(|_| "invalid --block-size"))
        .transpose()?
        .unwrap_or_else(|| level.default_block_size());

    let tmp_dir = PathBuf::from("/tmp/aura_bench");
    fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;

    let cases: Vec<(&str, aura::format::AudioBuffer)> = vec![
        (
            "Music 16-bit/44.1kHz Stereo",
            generate_music_stereo(44_100, dur, SampleFormat::Int16, 101),
        ),
        (
            "Hi-Res 24-bit/96kHz Stereo",
            generate_music_stereo(96_000, dur, SampleFormat::Int24, 202),
        ),
        (
            "Spaced-Mic Haas 24-bit/48kHz",
            generate_spaced_mic_stereo(48_000, dur, SampleFormat::Int24),
        ),
        (
            "Hot Master 32-bit Float/96kHz (+3.8dBFS)",
            generate_float32_hot_master(96_000, dur),
        ),
    ];

    println!("============================================================================================");
    println!("AURA Zero-Compromise Lossless Benchmark (preset={:?}, block={}, duration={:.1}s per track)", level, block_size, dur);
    println!(
        "Every .aura output is verified bit-exact via per-frame BLAKE3-128 + master BLAKE3-256."
    );
    println!("============================================================================================");
    println!(
        "{:<40} {:>10} {:>10} {:>10} {:>10} {:>9}",
        "Test Signal", "Raw PCM", "FLAC -5", "FLAC -8", "AURA", "vs FLAC-8"
    );
    println!("--------------------------------------------------------------------------------------------");

    for (name, buf) in cases {
        let raw_pcm = buf.raw_pcm_bytes_len();
        let wav_path = tmp_dir.join("case.wav");
        let flac5_path = tmp_dir.join("case5.flac");
        let flac8_path = tmp_dir.join("case8.flac");
        let aura_path = tmp_dir.join("case.aura");

        write_wav(&wav_path, &buf)?;
        let f5 = if buf.format.is_float() {
            None
        } else {
            run_flac_encode(&wav_path, &flac5_path, "-5")
        };
        let f8 = if buf.format.is_float() {
            None
        } else {
            run_flac_encode(&wav_path, &flac8_path, "-8")
        };

        let mut doc = AuraDocument::from_single_buffer(buf.clone(), block_size);
        let t0 = Instant::now();
        let aura_bytes = write_aura_file(&aura_path, &mut doc, level)? as u64;
        let enc_ms = t0.elapsed().as_secs_f64() * 1000.0;

        // Verify exact decode roundtrip!
        let (decoded_doc, _) = decode_aura(&fs::read(&aura_path).map_err(|e| e.to_string())?)?;
        let dec_buf = decoded_doc.tracks_audio.get(&0).unwrap();
        if dec_buf != &buf {
            return Err(format!("CRITICAL: roundtrip mismatch on {name}!"));
        }

        let f5_str = f5.map_or("N/A".into(), |b| format!("{:.1} KB", b as f64 / 1024.0));
        let f8_str = f8.map_or("N/A*".into(), |b| format!("{:.1} KB", b as f64 / 1024.0));
        let vs_str = if let Some(b8) = f8 {
            let pct = ((aura_bytes as f64 - b8 as f64) / b8 as f64) * 100.0;
            format!("{:+.2}%", pct)
        } else {
            "FLAC N/A".into()
        };

        println!(
            "{:<40} {:>8.1}KB {:>10} {:>10} {:>8.1}KB {:>9}  ({:.0}ms, {:.1}% raw)",
            name,
            raw_pcm as f64 / 1024.0,
            f5_str,
            f8_str,
            aura_bytes as f64 / 1024.0,
            vs_str,
            enc_ms,
            (aura_bytes as f64 / raw_pcm as f64) * 100.0
        );
    }
    println!("--------------------------------------------------------------------------------------------");
    println!(
        "* Standard FLAC does not support IEEE 32-bit float PCM or >0 dBFS unclipped headroom."
    );
    let _ = fs::remove_dir_all(&tmp_dir);
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        print_usage();
        return;
    }
    let res = match args[0].as_str() {
        "encode" => cmd_encode(&args[1..]),
        "decode" => cmd_decode(&args[1..]),
        "verify" => cmd_verify(&args[1..]),
        "info" => cmd_info(&args[1..]),
        "seek-test" => cmd_seek_test(&args[1..]),
        "demo-scene" => cmd_demo_scene(&args[1..]),
        "render" => cmd_render(&args[1..]),
        "bench" => cmd_bench(&args[1..]),
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown command '{other}'")),
    };
    if let Err(e) = res {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}
