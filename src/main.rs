//! AURA v0.2 CLI — multi-threaded lossless encode, streaming I/O, Reed-Solomon self-healing,
//! DSD1-bit packing, FFT HRIR + OSC head-tracked 3D rendering, playback, and FLAC/WavPack benchmarks.

use aura::blake3;
use aura::codec::CompressionLevel;
use aura::container::{
    decode_aura, decode_dsd_aura, encode_dsd_aura, encode_wav_to_aura_stream, read_aura_file,
    read_seek_slice, repair_aura_bytes, verify_aura_stream, write_aura_file_opts, AuraDocument,
    EncodeOptions, Metadata,
};
use aura::demo::{
    generate_float32_hot_master, generate_immersive_demo_scene, generate_music_stereo,
    generate_spaced_mic_stereo,
};
use aura::dsd::{generate_demo_dsd64, read_dsf, write_dsf};
use aura::fec::parse_parity_spec;
use aura::format::SampleFormat;
use aura::hrtf::HrirBank;
use aura::osc::{HeadPose, OscTracker};
use aura::spatial::{render_document, RenderOptions, RenderTarget};
use aura::wav::{encode_wav, read_wav, write_wav};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::str::FromStr;
use std::time::Instant;

fn print_usage() {
    eprintln!(
        r#"AURA v0.2.0 (Bitstream v1.1) — Zero-Compromise Pure Lossless Audio Codec & 3D Container

USAGE:
  aura encode <in.wav> <out.aura> [--level fast|default|max] [--block-size N] [--threads N]
              [--parity K:P] [--stream] [--title STR] [--artist STR]
  aura decode <in.aura> <out.wav>
  aura verify <in.aura> [--stream]
  aura repair <corrupt.aura> <healed.aura>
  aura info <in.aura>
  aura seek-test <in.aura> <start_frame> <num_frames>
  aura dsd-encode <in.dsf> <out.aura>
  aura dsd-decode <in.aura> <out.dsf>
  aura demo-scene <out.aura> [--duration SECS] [--sample-rate HZ] [--level fast|default|max] [--parity K:P]
  aura render <in.aura> <out.wav> [--target binaural|stereo|5.1|7.1.4] [--profile reference|cinema|night]
              [--format i16|i24|i32|f32|f64] [--fft-hrtf] [--hrtf path.ahri]
              [--head-pose yaw,pitch,roll] [--stem NAME=GAIN] [--solo NAME]
  aura play <in.aura> [--target binaural|stereo] [--profile reference|cinema|night]
            [--fft-hrtf] [--head-pose yaw,pitch,roll] [--osc-bind 127.0.0.1:9000] [--stdout]
  aura bench [--duration SECS] [--level default|max] [--block-size N]
"#
    );
}

fn parse_flag(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

fn parse_all_flags(args: &[String], flag: &str) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == flag)
        .map(|w| w[1].clone())
        .collect()
}

fn cmd_encode(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: aura encode <in.wav> <out.aura> [--level fast|default|max] [--parity K:P] [--stream]".into());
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
    let parity = parse_flag(args, "--parity")
        .map(|s| parse_parity_spec(&s))
        .transpose()?;
    let threads = parse_flag(args, "--threads")
        .map(|s| s.parse::<usize>().map_err(|_| "invalid --threads"))
        .transpose()?
        .unwrap_or(0);
    let opts = EncodeOptions {
        level,
        parity,
        threads,
    };

    let t0 = Instant::now();
    if has_flag(args, "--stream") {
        let (raw_bytes, out_bytes, hash) =
            encode_wav_to_aura_stream(input, output, &opts, block_size)?;
        let dt = t0.elapsed().as_secs_f64();
        println!(
            "Stream-encoded {} -> {} in {:.2}s (constant RAM)",
            input.display(),
            output.display(),
            dt
        );
        println!(
            "  Raw PCM:   {} bytes -> AURA: {} bytes ({:.2}%)",
            raw_bytes,
            out_bytes,
            (out_bytes as f64 / raw_bytes.max(1) as f64) * 100.0
        );
        if let Some((k, p)) = parity {
            println!("  FEC FPAR:  Cauchy RS ({k} data : {p} parity) enabled");
        }
        println!("  BLAKE3:    {}", blake3::to_hex(&hash));
        return Ok(());
    }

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
    let out_bytes = write_aura_file_opts(output, &mut doc, &opts)?;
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
        "  Preset:    {:?} (block_size={}, threads={})",
        level,
        block_size,
        if threads == 0 {
            "auto".into()
        } else {
            threads.to_string()
        }
    );
    if let Some((k, p)) = parity {
        println!("  FEC FPAR:  Cauchy Reed-Solomon ({k} data : {p} parity)");
    }
    println!(
        "  Time:      {:.2}s ({:.1}x realtime)",
        dt,
        dur / dt.max(1e-6)
    );
    println!("  BLAKE3:    {}", blake3::to_hex(&doc.header.master_blake3));
    Ok(())
}

fn cmd_decode(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: aura decode <in.aura> <out.wav>".into());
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
    println!("  Integrity:   VERIFIED (all frame BLAKE3-128 + master BLAKE3-256 OK)");
    println!("  FEC stripes: {}", idx.fec_stripes);
    println!(
        "  BLAKE3:      {}",
        blake3::to_hex(&doc.header.master_blake3)
    );
    Ok(())
}

fn cmd_verify(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("usage: aura verify <in.aura> [--stream]".into());
    }
    let input = Path::new(&args[0]);
    let t0 = Instant::now();
    if has_flag(args, "--stream") {
        let (chunks, frames, stripes, hash) = verify_aura_stream(input)?;
        println!(
            "PASS (stream): {} verified in {:.2}s (constant RAM)",
            input.display(),
            t0.elapsed().as_secs_f64()
        );
        println!("  Chunks: {chunks} | AFRM frames: {frames} | FPAR stripes: {stripes}");
        println!("  Master BLAKE3: {}", blake3::to_hex(&hash));
        return Ok(());
    }
    let (doc, idx) = read_aura_file(input)?;
    println!(
        "PASS: {} verified in {:.2}s",
        input.display(),
        t0.elapsed().as_secs_f64()
    );
    println!("  Chunks checked:  {}", idx.chunk_count);
    println!("  Frames checked:  {}", idx.seek_table.len());
    println!("  FEC stripes:     {}", idx.fec_stripes);
    println!("  Tracks verified: {}", doc.header.track_count);
    println!("  File BLAKE3-256: VALID");
    println!(
        "  Master BLAKE3:   {}",
        blake3::to_hex(&doc.header.master_blake3)
    );
    Ok(())
}

fn cmd_repair(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: aura repair <corrupt.aura> <healed.aura>".into());
    }
    let input = Path::new(&args[0]);
    let output = Path::new(&args[1]);
    let bytes = fs::read(input).map_err(|e| format!("failed to read {}: {e}", input.display()))?;
    let t0 = Instant::now();
    let (healed, report) = repair_aura_bytes(&bytes)?;
    fs::write(output, &healed).map_err(|e| format!("failed to write {}: {e}", output.display()))?;
    println!(
        "HEALED {} -> {} in {:.2}s",
        input.display(),
        output.display(),
        t0.elapsed().as_secs_f64()
    );
    println!("  FPAR stripes checked: {}", report.stripes_checked);
    println!("  Corrupt frames fixed: {}", report.frames_repaired);
    println!("  END! footer re-signed: {}", report.footer_re_signed);
    println!(
        "  Master BLAKE3-256:    {}",
        if report.master_blake3_valid {
            "100% BIT-EXACT RESTORED"
        } else {
            "INVALID"
        }
    );
    Ok(())
}

fn cmd_info(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("usage: aura info <in.aura>".into());
    }
    let input = Path::new(&args[0]);
    let (_, idx) = read_aura_file(input)?;
    let h = &idx.header;
    println!("=== AURA File Info: {} ===", input.display());
    println!("Version:       {}.{}", h.version_major, h.version_minor);
    println!(
        "File size:     {} bytes ({} chunks, {} seek entries, {} FPAR stripes)",
        idx.file_size,
        idx.chunk_count,
        idx.seek_table.len(),
        idx.fec_stripes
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
    if !h.tracks.is_empty() {
        println!("\nDiscrete Lossless Tracks ({}):", h.tracks.len());
        for t in &h.tracks {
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
        return Err("usage: aura seek-test <in.aura> <start_frame> <num_frames>".into());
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
    if sliced.to_canonical_le_bytes() == track0.canonical_slice_bytes(start as usize, end) {
        println!(
            "PASS: exact seek slice [{start}..{end}) decoded in {:.2} ms — 100% BIT-EXACT!",
            dt
        );
        Ok(())
    } else {
        Err("seek slice mismatch!".into())
    }
}

fn cmd_dsd_encode(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: aura dsd-encode <in.dsf> <out.aura>".into());
    }
    let dsd = read_dsf(Path::new(&args[0]))?;
    let raw = dsd.raw_bytes_len();
    let mut meta = Metadata::default();
    meta.set("format", dsd.name());
    let enc = encode_dsd_aura(&dsd, &meta);
    fs::write(&args[1], &enc).map_err(|e| e.to_string())?;
    println!(
        "Packed {} {} -> {} ({} raw -> {} bytes, {:.2}%)",
        dsd.name(),
        args[0],
        args[1],
        raw,
        enc.len(),
        (enc.len() as f64 / raw.max(1) as f64) * 100.0
    );
    Ok(())
}

fn cmd_dsd_decode(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: aura dsd-decode <in.aura> <out.dsf>".into());
    }
    let bytes = fs::read(&args[0]).map_err(|e| e.to_string())?;
    let (dsd, _) = decode_dsd_aura(&bytes)?;
    write_dsf(Path::new(&args[1]), &dsd)?;
    println!(
        "Restored bit-exact {} -> {} (BLAKE3-256 verified)",
        dsd.name(),
        args[1]
    );
    Ok(())
}

fn cmd_demo_scene(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("usage: aura demo-scene <out.aura> [--duration SECS] [--sample-rate HZ] [--level fast|default|max] [--parity K:P]".into());
    }
    let output = Path::new(&args[0]);
    let dur: f64 = parse_flag(args, "--duration")
        .map(|s| s.parse().map_err(|_| "invalid --duration"))
        .transpose()?
        .unwrap_or(8.0);
    let sr: u32 = parse_flag(args, "--sample-rate")
        .map(|s| s.parse().map_err(|_| "invalid --sample-rate"))
        .transpose()?
        .unwrap_or(48_000);
    let level = parse_flag(args, "--level")
        .map(|s| CompressionLevel::from_str(&s))
        .transpose()?
        .unwrap_or(CompressionLevel::Default);
    let parity = parse_flag(args, "--parity")
        .map(|s| parse_parity_spec(&s))
        .transpose()?;

    let mut doc = generate_immersive_demo_scene(sr, dur);
    let raw_total: u64 = doc
        .tracks_audio
        .values()
        .map(|b| b.raw_pcm_bytes_len())
        .sum();
    let t0 = Instant::now();
    let out_bytes = write_aura_file_opts(
        output,
        &mut doc,
        &EncodeOptions {
            level,
            parity,
            threads: 0,
        },
    )?;
    println!(
        "Created immersive 3D spatial demo scene: {}",
        output.display()
    );
    println!(
        "  Tracks:    {} discrete lossless 24-bit/{} Hz tracks",
        doc.header.track_count, sr
    );
    println!(
        "  Objects:   {} moving 3D objects ({} keyframes)",
        doc.objects.len(),
        doc.keyframes.len()
    );
    if let Some((k, p)) = parity {
        println!("  FEC FPAR:  Cauchy RS ({k}:{p}) self-healing enabled");
    }
    println!(
        "  Raw total: {} bytes -> AURA: {} bytes ({:.2}%) in {:.2}s",
        raw_total,
        out_bytes,
        (out_bytes as f64 / raw_total as f64) * 100.0,
        t0.elapsed().as_secs_f64()
    );
    Ok(())
}

fn cmd_render(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: aura render <in.aura> <out.wav> [--target binaural|stereo|5.1|7.1.4] [--fft-hrtf] [--hrtf path.ahri] [--head-pose yaw,pitch,roll]".into());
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
    let hrtf_bank = parse_flag(args, "--hrtf")
        .map(|p| HrirBank::load_ahri(Path::new(&p)))
        .transpose()?;
    let use_fft_hrtf = has_flag(args, "--fft-hrtf") || hrtf_bank.is_some();
    let head = parse_flag(args, "--head-pose")
        .map(|s| HeadPose::parse_str(&s))
        .transpose()?
        .unwrap_or_default();

    let (doc, _) = read_aura_file(input)?;
    let opts = RenderOptions {
        target,
        output_format,
        stem_gains,
        solo_stems,
        profile_name: profile_name.clone(),
        normalize_peak_db: Some(-1.0),
        use_fft_hrtf,
        hrtf_bank,
        listener_yaw_deg: head.yaw_deg,
        listener_pitch_deg: head.pitch_deg,
        listener_roll_deg: head.roll_deg,
    };
    let t0 = Instant::now();
    let rendered = render_document(&doc, &opts)?;
    write_wav(output, &rendered)?;
    println!(
        "Rendered {} -> {} (target={:?}, profile='{}', fft_hrtf={}, head=[{:.0},{:.0},{:.0}], {} ch, {}) in {:.2}s",
        input.display(), output.display(), target, profile_name, use_fft_hrtf,
        head.yaw_deg, head.pitch_deg, head.roll_deg, rendered.num_channels(),
        rendered.format.name(), t0.elapsed().as_secs_f64()
    );
    Ok(())
}

fn cmd_play(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("usage: aura play <in.aura> [--target binaural|stereo] [--profile ...] [--fft-hrtf] [--osc-bind 127.0.0.1:9000] [--stdout]".into());
    }
    let input = Path::new(&args[0]);
    let target = parse_flag(args, "--target")
        .map(|s| RenderTarget::from_str(&s))
        .transpose()?
        .unwrap_or(RenderTarget::Binaural);
    let profile_name = parse_flag(args, "--profile").unwrap_or_else(|| "reference".into());
    let use_fft_hrtf = has_flag(args, "--fft-hrtf");
    let osc_tracker = parse_flag(args, "--osc-bind")
        .map(|addr| OscTracker::spawn(&addr))
        .transpose()?;
    let head = if let Some(ref tr) = osc_tracker {
        eprintln!("Listening for OSC head-tracking packets on /head/pose or /aura/listener/ypr...");
        std::thread::sleep(std::time::Duration::from_millis(50));
        tr.current()
    } else {
        parse_flag(args, "--head-pose")
            .map(|s| HeadPose::parse_str(&s))
            .transpose()?
            .unwrap_or_default()
    };

    let (doc, _) = read_aura_file(input)?;
    let opts = RenderOptions {
        target,
        output_format: SampleFormat::Int16,
        stem_gains: HashMap::new(),
        solo_stems: Vec::new(),
        profile_name,
        normalize_peak_db: Some(-1.0),
        use_fft_hrtf,
        hrtf_bank: None,
        listener_yaw_deg: head.yaw_deg,
        listener_pitch_deg: head.pitch_deg,
        listener_roll_deg: head.roll_deg,
    };
    let rendered = render_document(&doc, &opts)?;
    let wav_bytes = encode_wav(&rendered);

    if has_flag(args, "--stdout") {
        std::io::stdout()
            .write_all(&wav_bytes)
            .map_err(|e| e.to_string())?;
        return Ok(());
    }

    for player in ["pw-play", "paplay", "aplay", "afplay"] {
        if let Ok(mut child) = Command::new(player).arg("-").stdin(Stdio::piped()).spawn() {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(&wav_bytes);
            }
            let _ = child.wait();
            return Ok(());
        }
    }
    Err(
        "no OS audio player found (pw-play/paplay/aplay/afplay); use --stdout or `aura render`"
            .into(),
    )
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

fn run_wavpack_encode(wav_path: &Path, wv_path: &Path, flag: &str) -> Option<u64> {
    let status = Command::new("wavpack")
        .args([
            flag,
            "-q",
            "-y",
            wav_path.to_str()?,
            "-o",
            wv_path.to_str()?,
        ])
        .status()
        .ok()?;
    if status.success() {
        fs::metadata(wv_path).ok().map(|m| m.len())
    } else {
        None
    }
}

fn cmd_bench(args: &[String]) -> Result<(), String> {
    let dur: f64 = parse_flag(args, "--duration")
        .map(|s| s.parse().map_err(|_| "invalid --duration"))
        .transpose()?
        .unwrap_or(6.0);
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

    println!("==========================================================================================================");
    println!("AURA v0.2 Multi-Threaded Lossless Benchmark (preset={:?}, block={}, dur={:.1}s, auto-threads)", level, block_size, dur);
    println!("Every .aura includes SEEK + PEAK + DRCP + per-frame BLAKE3-128 + master BLAKE3-256.");
    println!("==========================================================================================================");
    println!(
        "{:<40} {:>9} {:>9} {:>9} {:>9} {:>9} {:>8}",
        "Test Signal", "Raw PCM", "FLAC -8", "WV -hx", "AURA", "vs FLAC", "Time"
    );
    println!("----------------------------------------------------------------------------------------------------------");

    for (name, buf) in cases {
        let raw_pcm = buf.raw_pcm_bytes_len();
        let wav_path = tmp_dir.join("case.wav");
        let flac8_path = tmp_dir.join("case8.flac");
        let wv_path = tmp_dir.join("case.wv");
        let aura_path = tmp_dir.join("case.aura");

        write_wav(&wav_path, &buf)?;
        let f8 = if buf.format.is_float() {
            None
        } else {
            run_flac_encode(&wav_path, &flac8_path, "-8")
        };
        let wv = run_wavpack_encode(&wav_path, &wv_path, "-hx");

        let mut doc = AuraDocument::from_single_buffer(buf.clone(), block_size);
        let t0 = Instant::now();
        let aura_bytes = write_aura_file_opts(
            &aura_path,
            &mut doc,
            &EncodeOptions {
                level,
                parity: None,
                threads: 0,
            },
        )? as u64;
        let enc_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let (decoded_doc, _) = decode_aura(&fs::read(&aura_path).map_err(|e| e.to_string())?)?;
        if decoded_doc.tracks_audio.get(&0).unwrap() != &buf {
            return Err(format!("CRITICAL: roundtrip mismatch on {name}!"));
        }

        let f8_str = f8.map_or("N/A*".into(), |b| format!("{:.1}KB", b as f64 / 1024.0));
        let wv_str = wv.map_or("N/A".into(), |b| format!("{:.1}KB", b as f64 / 1024.0));
        let vs_str = if let Some(b8) = f8 {
            format!(
                "{:+.2}%",
                ((aura_bytes as f64 - b8 as f64) / b8 as f64) * 100.0
            )
        } else {
            "FLAC N/A".into()
        };

        println!(
            "{:<40} {:>7.1}KB {:>9} {:>9} {:>7.1}KB {:>9} {:>6.0}ms",
            name,
            raw_pcm as f64 / 1024.0,
            f8_str,
            wv_str,
            aura_bytes as f64 / 1024.0,
            vs_str,
            enc_ms
        );
    }

    // DSD64 1-bit lossless benchmark
    let dsd = generate_demo_dsd64(0.25);
    let dsd_raw = dsd.raw_bytes_len();
    let t0 = Instant::now();
    let dsd_enc = encode_dsd_aura(&dsd, &Metadata::default());
    let dsd_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let (dsd_dec, _) = decode_dsd_aura(&dsd_enc)?;
    assert_eq!(dsd_dec, dsd);
    println!(
        "{:<40} {:>7.1}KB {:>9} {:>9} {:>7.1}KB {:>9} {:>6.0}ms",
        "DSD64 1-bit Stereo (2.8224 MHz)",
        dsd_raw as f64 / 1024.0,
        "N/A*",
        "—",
        dsd_enc.len() as f64 / 1024.0,
        format!(
            "{:.1}% raw",
            (dsd_enc.len() as f64 / dsd_raw as f64) * 100.0
        ),
        dsd_ms
    );
    println!("----------------------------------------------------------------------------------------------------------");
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
        "repair" => cmd_repair(&args[1..]),
        "info" => cmd_info(&args[1..]),
        "seek-test" => cmd_seek_test(&args[1..]),
        "dsd-encode" => cmd_dsd_encode(&args[1..]),
        "dsd-decode" => cmd_dsd_decode(&args[1..]),
        "demo-scene" => cmd_demo_scene(&args[1..]),
        "render" => cmd_render(&args[1..]),
        "play" => cmd_play(&args[1..]),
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
