"use strict";

const WASM_URL = chrome.runtime.getURL("lib/aura_decoder.wasm");

const state = {
  settings: {
    autoConvertRenamed: true,
    autoSignOnConvert: true,
    addFecParity: true,
    compressionLevel: 1,
    signerName: "Local AURA Creator"
  },
  auraBytes: null,
  info: null,
  sigReport: null,
  fileName: "track.aura",
  artUrl: null,
  audioBuf: null,
  srcNode: null,
  playing: false,
  startedAtCtx: 0,
  pauseOffsetSec: 0,
  rafId: 0,
  verBytes: null,
  verInfo: null,
  verSigReport: null,
  verFileName: "file.aura",
  loadGen: 0,
  decodeGen: 0,
  artGen: 0,
  verGen: 0,
  fpTimer: 0
};

function setStatus(el, msg, tone = "") {
  el.textContent = msg;
  el.className = "status-bar" + (tone ? " " + tone : "");
}

function switchTab(tabName) {
  document.querySelectorAll(".tab-btn").forEach((b) => {
    const active = b.dataset.tab === tabName;
    b.classList.toggle("active", active);
    b.setAttribute("aria-selected", active ? "true" : "false");
  });
  ["play", "convert", "verify"].forEach((name) => {
    document.getElementById("tab-" + name).classList.toggle("hidden", name !== tabName);
  });
}

function bindDropzone(el, onFiles) {
  el.addEventListener("dragover", (e) => {
    e.preventDefault();
    el.classList.add("dragover");
  });
  el.addEventListener("dragleave", (e) => {
    if (!e.relatedTarget || !el.contains(e.relatedTarget)) {
      el.classList.remove("dragover");
    }
  });
  el.addEventListener("drop", (e) => {
    e.preventDefault();
    el.classList.remove("dragover");
    if (e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files.length) {
      onFiles(Array.from(e.dataTransfer.files));
    }
  });
}

function makeBadge(text, tone = "") {
  const span = document.createElement("span");
  span.className = "badge" + (tone ? " " + tone : "");
  span.textContent = text;
  return span;
}

function stopPlayback(resetOffset = true) {
  if (state.srcNode) {
    try { state.srcNode.onended = null; state.srcNode.stop(); } catch {}
    try { state.srcNode.disconnect(); } catch {}
    state.srcNode = null;
  }
  state.playing = false;
  if (resetOffset) state.pauseOffsetSec = 0;
  if (state.rafId) {
    cancelAnimationFrame(state.rafId);
    state.rafId = 0;
  }
  document.getElementById("btnPlayPause").textContent = "▶ Play";
  drawWaveform();
}

function currentPosSec() {
  if (!state.audioBuf) return 0;
  if (!state.playing) return Math.max(0, Math.min(state.audioBuf.duration, Number.isFinite(state.pauseOffsetSec) ? state.pauseOffsetSec : 0));
  const ctx = AuraEngine.getAudioContext();
  const elapsed = ctx.currentTime - state.startedAtCtx;
  const pos = state.pauseOffsetSec + (Number.isFinite(elapsed) ? elapsed : 0);
  return Math.max(0, Math.min(state.audioBuf.duration, Number.isFinite(pos) ? pos : 0));
}

function drawWaveform() {
  const canvas = document.getElementById("waveCanvas");
  const ctx = canvas.getContext("2d");
  const w = canvas.width;
  const h = canvas.height;
  ctx.clearRect(0, 0, w, h);
  ctx.fillStyle = "#0d0f15";
  ctx.fillRect(0, 0, w, h);

  const peaks = state.info && Array.isArray(state.info.peaks) ? state.info.peaks : [];
  const rawDur = state.audioBuf ? state.audioBuf.duration : (state.info ? state.info.duration : 0);
  const dur = Number.isFinite(rawDur) && rawDur > 0 ? rawDur : 0;
  const pos = currentPosSec();
  const posFrac = dur > 0 ? Math.max(0, Math.min(1, pos / dur)) : 0;

  if (peaks.length > 0) {
    const bw = w / peaks.length;
    for (let i = 0; i < peaks.length; i++) {
      const pk = peaks[i];
      if (!Array.isArray(pk) || pk.length < 2) continue;
      const mn = Number.isFinite(pk[0]) ? pk[0] : 0;
      const mx = Number.isFinite(pk[1]) ? pk[1] : 0;
      const amp = Math.min(1, Math.max(Math.abs(mn), Math.abs(mx), 0.04));
      const bh = amp * (h - 14);
      ctx.fillStyle = (i / peaks.length) <= posFrac ? "#3df5a8" : "#3a4052";
      ctx.fillRect(i * bw, (h - bh) * 0.5, Math.max(1.5, bw - 1), bh);
    }
  } else {
    ctx.strokeStyle = "#3a4052";
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(0, h * 0.5);
    ctx.lineTo(w, h * 0.5);
    ctx.stroke();
  }
  if (dur > 0) {
    ctx.fillStyle = "#ffde59";
    ctx.fillRect(posFrac * w - 1, 0, 2, h);
  }
  document.getElementById("timeCur").textContent = AuraEngine.formatTime(pos);
  document.getElementById("timeTot").textContent = AuraEngine.formatTime(dur);
}

function tickWave() {
  if (!state.playing) return;
  drawWaveform();
  state.rafId = requestAnimationFrame(tickWave);
}

async function startPlaybackFrom(offsetSec) {
  if (!state.audioBuf) return;
  const ctx = AuraEngine.getAudioContext();
  const targetBuf = state.audioBuf;
  if (ctx.state === "suspended") {
    try { await ctx.resume(); } catch {}
  }
  if (state.audioBuf !== targetBuf || !state.audioBuf) return;
  stopPlayback(false);
  const maxStart = Math.max(0, state.audioBuf.duration - 0.01);
  const clamped = Math.max(0, Math.min(maxStart, Number.isFinite(offsetSec) ? offsetSec : 0));
  const src = ctx.createBufferSource();
  src.buffer = state.audioBuf;
  src.connect(ctx.destination);
  src.onended = () => {
    if (state.srcNode === src) {
      state.playing = false;
      state.pauseOffsetSec = 0;
      state.srcNode = null;
      document.getElementById("btnPlayPause").textContent = "▶ Play";
      drawWaveform();
    }
  };
  state.srcNode = src;
  state.pauseOffsetSec = clamped;
  state.startedAtCtx = ctx.currentTime;
  state.playing = true;
  src.start(0, clamped);
  document.getElementById("btnPlayPause").textContent = "⏸ Pause";
  tickWave();
}

function worstTone(...tones) {
  if (tones.includes("err")) return "err";
  if (tones.includes("warn")) return "warn";
  return "";
}

async function decodeCurrentAudio(autoPlay = false) {
  if (!state.auraBytes || !state.info || state.info.isDsd) return false;
  const statusEl = document.getElementById("playStatus");
  const mode = document.getElementById("playMode").value;
  const drcCode = Number(document.getElementById("drcMode").value);
  const yaw = Number(document.getElementById("yawRange").value);
  const pitch = Number(document.getElementById("pitchRange").value);
  const roll = Number(document.getElementById("rollRange").value);
  const wasPlaying = state.playing;
  const keepPos = currentPosSec();
  const myDecodeGen = ++state.decodeGen;
  const targetBytes = state.auraBytes;
  const targetInfo = state.info;
  const targetSig = state.sigReport;

  if (autoPlay || wasPlaying) {
    try {
      const ctx = AuraEngine.getAudioContext();
      if (ctx.state === "suspended") ctx.resume().catch(() => {});
    } catch {}
  }

  try {
    setStatus(statusEl, mode === "spatial" ? "Rendering 3D spatial FFT-HRIR in Rust WASM..." : "Decoding full-quality direct stream in Rust WASM...");
    const buf = await AuraEngine.decodeToAudioBuffer(targetBytes, {
      wasmUrl: WASM_URL,
      mode,
      drcCode,
      useFftHrtf: true,
      yaw,
      pitch,
      roll,
      normalizePeak: mode === "spatial"
    });
    if (myDecodeGen !== state.decodeGen || state.auraBytes !== targetBytes) return false;
    state.audioBuf = buf;
    document.getElementById("btnPlayPause").disabled = false;
    document.getElementById("btnStop").disabled = false;
    document.getElementById("btnApplyHead").disabled = mode !== "spatial";
    drawWaveform();
    const baseTone = worstTone(
      targetInfo.verified ? "" : "err",
      targetInfo.sourceLossless ? "" : "warn",
      targetInfo.rawMetadataTruncated ? "warn" : "",
      targetSig && (targetSig.tone === "err" || targetSig.tone === "warn") ? targetSig.tone : ""
    );
    setStatus(
      statusEl,
      `Ready: ${targetInfo.format} · ${buf.sampleRate} Hz · ${mode === "spatial" ? `3D Binaural FFT-HRIR (yaw ${yaw}° pitch ${pitch}° roll ${roll}°)` : "Full-Quality Direct (untouched)"}`,
      baseTone
    );
    if (autoPlay || wasPlaying) {
      await startPlaybackFrom(wasPlaying ? keepPos : 0);
    }
    return true;
  } catch (err) {
    if (myDecodeGen !== state.decodeGen) return false;
    state.audioBuf = null;
    document.getElementById("btnPlayPause").disabled = true;
    document.getElementById("btnStop").disabled = true;
    setStatus(statusEl, "Decode failed: " + (err && err.message ? err.message : err), "err");
    return false;
  }
}

function clearLoadedTrackUI() {
  state.loadGen++;
  state.decodeGen++;
  state.artGen++;
  state.auraBytes = null;
  state.info = null;
  state.sigReport = null;
  state.audioBuf = null;
  if (state.artUrl) {
    URL.revokeObjectURL(state.artUrl);
    state.artUrl = null;
  }
  document.getElementById("trackTitle").textContent = "No track loaded";
  document.getElementById("trackArtist").textContent = "Drop or pick an audio file above";
  document.getElementById("stFmt").textContent = "—";
  document.getElementById("stSrc").textContent = "—";
  document.getElementById("stSize").textContent = "—";
  document.getElementById("stHash").textContent = "—";
  document.getElementById("trackBadges").replaceChildren();
  document.getElementById("artBox").textContent = "AU";
  document.getElementById("btnDownloadCurrent").disabled = true;
  document.getElementById("btnSignCurrent").disabled = true;
  document.getElementById("btnPlayPause").disabled = true;
  document.getElementById("btnStop").disabled = true;
  document.getElementById("btnApplyHead").disabled = true;
  document.getElementById("metaInspectorBox").classList.add("hidden");
  drawWaveform();
}

function renderMetadataInspector(info, auraBytes, fileName) {
  const box = document.getElementById("metaInspectorBox");
  const summaryEl = document.getElementById("metaSummaryText");
  const tagsEl = document.getElementById("metaTagsTable");
  const provBox = document.getElementById("provBox");
  const provEl = document.getElementById("provTagsTable");
  const xmetEl = document.getElementById("xmetBlocksList");
  const clBox = document.getElementById("chaptersLyricsBox");
  const lyrcLbl = document.getElementById("lyricsLabel");
  const chapEl = document.getElementById("chaptersList");
  const lyrcEl = document.getElementById("lyricsList");

  tagsEl.replaceChildren();
  if (provEl) provEl.replaceChildren();
  xmetEl.replaceChildren();
  chapEl.replaceChildren();
  lyrcEl.replaceChildren();

  const entries = info.tags ? Object.entries(info.tags) : [];
  const provEntries = info.provenance ? Object.entries(info.provenance) : [];
  const rawBlocks = Array.isArray(info.rawMetadata) ? info.rawMetadata : [];
  const chapters = Array.isArray(info.chapters) ? info.chapters : [];
  const lyrics = Array.isArray(info.lyrics) ? info.lyrics : [];
  const unsyncedLyrics = AuraEngine.getUnsyncedLyricTags(info);

  if (!entries.length && !provEntries.length && !rawBlocks.length && !chapters.length && !lyrics.length && !unsyncedLyrics.length && !info.hasArtwork) {
    box.classList.add("hidden");
    return;
  }
  box.classList.remove("hidden");
  summaryEl.textContent =
    entries.length || rawBlocks.length || chapters.length || lyrics.length || unsyncedLyrics.length || info.hasArtwork
      ? "Preserved untouched: " + AuraEngine.metadataSummary(info)
      : "No embedded metadata in original file (nothing added to META).";

  for (const [k, v] of entries) {
    const card = document.createElement("div");
    card.className = "stat";
    const lbl = document.createElement("span");
    lbl.textContent = k;
    const val = document.createElement("strong");
    val.style.wordBreak = "break-word";
    val.style.whiteSpace = "pre-wrap";
    val.style.fontSize = "0.78rem";
    val.textContent = String(v);
    card.appendChild(lbl);
    card.appendChild(val);
    tagsEl.appendChild(card);
  }

  if (provBox && provEl) {
    if (provEntries.length > 0) {
      provBox.classList.remove("hidden");
      for (const [k, v] of provEntries) {
        const card = document.createElement("div");
        card.className = "stat";
        const lbl = document.createElement("span");
        lbl.textContent = k;
        const val = document.createElement("strong");
        val.style.wordBreak = "break-word";
        val.style.fontSize = "0.76rem";
        val.textContent = String(v);
        card.appendChild(lbl);
        card.appendChild(val);
        provEl.appendChild(card);
      }
    } else {
      provBox.classList.add("hidden");
    }
  }

  rawBlocks.forEach((blk, idx) => {
    const row = document.createElement("div");
    row.className = "queue-item";
    const left = document.createElement("div");
    const strong = document.createElement("strong");
    strong.textContent = blk.kind;
    const sz = document.createElement("div");
    sz.style.fontSize = "0.72rem";
    sz.style.color = "#a6abb8";
    sz.textContent = `Verbatim raw metadata block · ${AuraEngine.formatBytes(blk.size)}`;
    left.appendChild(strong);
    left.appendChild(sz);

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "btn btn-surface";
    btn.textContent = "Download Raw";
    btn.addEventListener("click", async () => {
      try {
        const out = await AuraEngine.extractRawMetaBlock(auraBytes, idx, WASM_URL);
        if (out) {
          const safeKind = out.kind.replace(/[^a-z0-9_.-]+/gi, "_");
          AuraEngine.triggerDownload(
            out.bytes,
            `${AuraEngine.stripAudioExt(fileName)}.${safeKind}.bin`,
            "application/octet-stream"
          );
        }
      } catch (err) {
        setStatus(document.getElementById("playStatus"), "Raw metadata extract failed: " + (err && err.message ? err.message : err), "err");
      }
    });
    row.appendChild(left);
    row.appendChild(btn);
    xmetEl.appendChild(row);
  });

  if (chapters.length || lyrics.length || unsyncedLyrics.length) {
    clBox.classList.remove("hidden");
    chapEl.textContent = chapters.length
      ? chapters.map((c) => `${AuraEngine.formatTime(c.t)} — ${c.title}`).join("\n")
      : "None";
    chapEl.style.whiteSpace = "pre-wrap";
    if (lyrics.length && unsyncedLyrics.length) {
      if (lyrcLbl) lyrcLbl.textContent = "Synced Lyrics (LYRC) & Original Tag Lyrics";
      const syncedText = lyrics.map((l) => `[${AuraEngine.formatTime(l.start)}] ${l.text}`).join("\n");
      const rawText = unsyncedLyrics.map((l) => `[${l.key}]\n${l.text}`).join("\n\n");
      lyrcEl.textContent = syncedText + "\n\n--- Original Tag Lyrics ---\n" + rawText;
    } else if (lyrics.length) {
      if (lyrcLbl) lyrcLbl.textContent = "Synced Lyrics (LYRC)";
      lyrcEl.textContent = lyrics.map((l) => `[${AuraEngine.formatTime(l.start)}] ${l.text}`).join("\n");
    } else if (unsyncedLyrics.length) {
      if (lyrcLbl) lyrcLbl.textContent = "Original Lyrics (Untouched Tag Text)";
      lyrcEl.textContent = unsyncedLyrics
        .map((l) => (unsyncedLyrics.length > 1 ? `[${l.key}]\n${l.text}` : l.text))
        .join("\n\n");
    } else {
      if (lyrcLbl) lyrcLbl.textContent = "Lyrics";
      lyrcEl.textContent = "None";
    }
    lyrcEl.style.whiteSpace = "pre-wrap";
  } else {
    clBox.classList.add("hidden");
  }
}

async function renderLoadedTrackUI() {
  const info = state.info;
  const sig = state.sigReport;
  const myBytes = state.auraBytes;
  const myArtGen = ++state.artGen;
  const displayTitle = (info.tags && info.tags.title) || info.title || state.fileName;
  document.getElementById("trackTitle").textContent = displayTitle;
  document.getElementById("trackArtist").textContent = (info.tags && info.tags.artist) || info.artist || "";
  document.getElementById("stFmt").textContent = `${info.format} · ${info.sampleRate} Hz`;
  document.getElementById("stSrc").textContent = info.sourceLossless ? `${info.sourceFormat} (Lossless)` : `${info.sourceFormat} (Lossy src)`;
  document.getElementById("stSize").textContent = AuraEngine.formatBytes(info.fileSize || myBytes.length);
  document.getElementById("stHash").textContent = String(info.blake3 || "").slice(0, 16) + "...";

  const badges = document.getElementById("trackBadges");
  badges.replaceChildren();
  badges.appendChild(makeBadge(info.verified ? "BLAKE3 VERIFIED" : "CORRUPTED", info.verified ? "ok" : "err"));
  badges.appendChild(makeBadge(info.sourceLossless ? "LOSSLESS SOURCE" : `LOSSY SRC (${info.sourceFormat})`, info.sourceLossless ? "mint" : "warn"));
  if (info.hasSpatial) badges.appendChild(makeBadge(`${info.objects.length} 3D OBJECTS`, "cyan"));
  if (info.fecStripes > 0) badges.appendChild(makeBadge(`FPAR ×${info.fecStripes}`, "cyan"));
  if (Array.isArray(info.rawMetadata) && info.rawMetadata.length > 0) {
    badges.appendChild(makeBadge(`XMET ×${info.rawMetadata.length}`, "mint"));
  }
  if (info.rawMetadataTruncated) {
    badges.appendChild(makeBadge("XMET TRUNCATED", "warn"));
  }
  if (sig) badges.appendChild(makeBadge(sig.badge, sig.tone));

  const artBox = document.getElementById("artBox");
  if (state.artUrl) {
    URL.revokeObjectURL(state.artUrl);
    state.artUrl = null;
  }
  artBox.replaceChildren();
  if (info.hasArtwork) {
    try {
      const blob = await AuraEngine.extractArtworkBlob(myBytes, WASM_URL);
      if (myArtGen !== state.artGen || state.info !== info) return;
      if (blob) {
        state.artUrl = URL.createObjectURL(blob);
        const img = document.createElement("img");
        img.src = state.artUrl;
        img.alt = "Cover artwork";
        artBox.appendChild(img);
      } else {
        artBox.textContent = "AU";
      }
    } catch {
      if (myArtGen === state.artGen && state.info === info) artBox.textContent = "AU";
    }
  } else {
    artBox.textContent = "AU";
  }

  renderMetadataInspector(info, myBytes, state.fileName);

  document.getElementById("btnDownloadCurrent").disabled = false;
  document.getElementById("btnSignCurrent").disabled = !info.verified;
}

async function handlePlayBytes(rawBytes, fileName, autoPlay = true) {
  const statusEl = document.getElementById("playStatus");
  const myLoadGen = ++state.loadGen;
  ++state.decodeGen;
  ++state.artGen;
  state.audioBuf = null;
  document.getElementById("btnPlayPause").disabled = true;
  document.getElementById("btnStop").disabled = true;
  document.getElementById("btnApplyHead").disabled = true;
  stopPlayback(true);
  if (autoPlay) {
    try {
      const ctx = AuraEngine.getAudioContext();
      if (ctx.state === "suspended") ctx.resume().catch(() => {});
    } catch {}
  }

  try {
    setStatus(statusEl, `Inspecting "${fileName}" by magic bytes...`);
    const sniffed = await AuraEngine.sniff(rawBytes, WASM_URL);
    if (myLoadGen !== state.loadGen) return;
    let outBytes = rawBytes;
    let outName = fileName;
    let convertedMsg = "";

    if (!sniffed.isAura) {
      if (!state.settings.autoConvertRenamed) {
        clearLoadedTrackUI();
        setStatus(
          statusEl,
          `Detected renamed ${sniffed.format} file (not genuine AURA). Enable auto-convert or use the Convert tab.`,
          "warn"
        );
        return;
      }
      setStatus(statusEl, `Detected ${sniffed.format} bytes — auto-converting into real signed .aura container (leaving original metadata untouched)...`, "warn");
      const conv = await AuraEngine.convertToAura(rawBytes, {
        wasmUrl: WASM_URL,
        fileName,
        levelCode: state.settings.compressionLevel ?? 1,
        withFec: state.settings.addFecParity !== false,
        sign: state.settings.autoSignOnConvert !== false,
        signerName: state.settings.signerName,
        origin: "auto-converted-rename"
      });
      if (myLoadGen !== state.loadGen) return;
      outBytes = conv.auraBytes;
      outName = AuraEngine.stripAudioExt(fileName) + ".aura";
      convertedMsg = `Converted ${conv.sourceFormat} -> genuine AURA (${AuraEngine.formatBytes(outBytes.length)}, ${AuraEngine.metadataSummary(conv.info)}). `;
      try {
        await chrome.runtime.sendMessage({
          type: "NOTIFY",
          title: "Converted to Genuine .aura",
          message: `${outName} (${conv.sourceLossless ? "bit-exact lossless" : "wrapped lossy source"})`
        });
      } catch {}
    }

    const info = await AuraEngine.inspect(outBytes, WASM_URL);
    if (myLoadGen !== state.loadGen) return;
    const sigReport = await AuraCrypto.verifySignature(info);
    if (myLoadGen !== state.loadGen) return;
    state.fileName = outName;
    state.auraBytes = outBytes;
    state.info = info;
    state.sigReport = sigReport;
    await renderLoadedTrackUI();
    if (myLoadGen !== state.loadGen) return;

    const noteTone = worstTone(
      info.verified ? "" : "err",
      info.sourceLossless ? "" : "warn",
      info.rawMetadataTruncated ? "warn" : "",
      sigReport && (sigReport.tone === "err" || sigReport.tone === "warn") ? sigReport.tone : ""
    );

    if (info.isDsd) {
      document.getElementById("btnPlayPause").disabled = true;
      document.getElementById("btnStop").disabled = true;
      document.getElementById("btnApplyHead").disabled = true;
      setStatus(
        statusEl,
        `${convertedMsg}Loaded verified DSD1 container (${info.format}). Browser Web Audio cannot play raw 1-bit PDM directly; file is saved/verified with metadata intact.`,
        worstTone("warn", noteTone)
      );
      return;
    }
    const ok = await decodeCurrentAudio(autoPlay);
    if (myLoadGen !== state.loadGen || !ok) return;
    if (convertedMsg) {
      setStatus(statusEl, convertedMsg + statusEl.textContent, noteTone);
    }
  } catch (err) {
    if (myLoadGen !== state.loadGen) return;
    clearLoadedTrackUI();
    setStatus(statusEl, "Error: " + (err && err.message ? err.message : err), "err");
  }
}

async function handleConvertFiles(files) {
  const statusEl = document.getElementById("convStatus");
  const listEl = document.getElementById("convResults");
  const levelCode = Number(document.getElementById("convLevel").value);
  const withFec = document.getElementById("convFec").checked;
  const sign = document.getElementById("convSign").checked;

  for (let i = 0; i < files.length; i++) {
    const f = files[i];
    setStatus(statusEl, `[${i + 1}/${files.length}] Converting "${f.name}" (leaving all original metadata untouched)...`);
    try {
      const bytes = new Uint8Array(await f.arrayBuffer());
      const res = await AuraEngine.convertToAura(bytes, {
        wasmUrl: WASM_URL,
        fileName: f.name,
        levelCode,
        withFec,
        sign,
        signerName: state.settings.signerName,
        origin: "direct-encode"
      });
      const outName = res.alreadyAura ? f.name : (AuraEngine.stripAudioExt(f.name) + ".aura");
      const row = document.createElement("div");
      row.className = "queue-item";
      const left = document.createElement("div");
      const strong = document.createElement("strong");
      strong.textContent = outName;
      const meta = document.createElement("div");
      meta.style.fontSize = "0.74rem";
      meta.style.color = "#a6abb8";
      const statusLabel = res.alreadyAura
        ? "already genuine AURA (left untouched)"
        : `${res.sourceFormat} (${res.sourceLossless ? "bit-exact lossless" : "lossy src"})`;
      meta.textContent = `${statusLabel} · ${AuraEngine.formatBytes(res.auraBytes.length)} · ${AuraEngine.metadataSummary(res.info)} · ${res.sigReport ? res.sigReport.badge : ""}`;
      left.appendChild(strong);
      left.appendChild(meta);

      const btns = document.createElement("div");
      btns.className = "row";
      const dlBtn = document.createElement("button");
      dlBtn.type = "button";
      dlBtn.className = "btn btn-mint";
      dlBtn.textContent = "Download";
      dlBtn.addEventListener("click", () => AuraEngine.triggerDownload(res.auraBytes, outName));

      const playBtn = document.createElement("button");
      playBtn.type = "button";
      playBtn.className = "btn btn-yellow";
      playBtn.textContent = "Play";
      playBtn.addEventListener("click", async () => {
        switchTab("play");
        await handlePlayBytes(res.auraBytes, outName, true);
      });
      btns.appendChild(dlBtn);
      btns.appendChild(playBtn);
      row.appendChild(left);
      row.appendChild(btns);
      listEl.prepend(row);
      setStatus(
        statusEl,
        res.alreadyAura
          ? `"${outName}" is already a genuine AURA file (${AuraEngine.formatBytes(res.auraBytes.length)}, ${AuraEngine.metadataSummary(res.info)}) — left untouched.`
          : `Converted "${outName}" (${AuraEngine.formatBytes(res.auraBytes.length)}, ${AuraEngine.metadataSummary(res.info)}) — ${res.sourceLossless ? "100% bit-exact lossless" : "honestly tagged lossy source"}.`,
        res.info.rawMetadataTruncated || !res.sourceLossless ? "warn" : ""
      );
    } catch (err) {
      setStatus(statusEl, `Failed "${f.name}": ${err && err.message ? err.message : err}`, "err");
    }
  }
}

function readU64LEAsSafeNumber(u8, offset) {
  const dv = new DataView(u8.buffer, u8.byteOffset + offset, 8);
  const lo = dv.getUint32(0, true);
  const hi = dv.getUint32(4, true);
  if (hi > 0x001fffff) return -1;
  return hi * 4294967296 + lo;
}

function hasFparChunk(u8) {
  let pos = 8;
  while (pos + 12 <= u8.length) {
    const id = String.fromCharCode(u8[pos], u8[pos + 1], u8[pos + 2], u8[pos + 3]);
    const plen = readU64LEAsSafeNumber(u8, pos + 4);
    if (plen < 0 || plen > u8.length - pos - 12) break;
    if (id === "FPAR") return true;
    pos += 12 + plen;
  }
  return false;
}

function isPinnableSignature(sig) {
  return Boolean(
    sig &&
    sig.signerFingerprint &&
    sig.publicKeySpkiB64 &&
    typeof sig.status === "string" &&
    (sig.status.startsWith("verified-") || sig.status === "untrusted-mismatch")
  );
}

function renderVerifyResult(info, sigReport, prefix = "") {
  const statusEl = document.getElementById("verStatus");
  const badgesEl = document.getElementById("verBadges");
  badgesEl.replaceChildren();
  document.getElementById("vContainer").textContent = `Genuine AURA v${info.version} (${info.verified ? "BLAKE3 OK" : "FAIL"})`;
  document.getElementById("vSource").textContent = info.sourceLossless ? `${info.sourceFormat} (Lossless)` : `${info.sourceFormat} (Lossy origin)`;
  document.getElementById("vSigner").textContent = sigReport.signerName || "Unsigned";
  document.getElementById("vFp").textContent = sigReport.signerFingerprintDisplay || "—";
  document.getElementById("vMaster").textContent = info.blake3 || "—";
  document.getElementById("vPayload").textContent = info.payloadBlake3 || "—";

  badgesEl.appendChild(makeBadge(sigReport.badge, sigReport.tone));
  badgesEl.appendChild(makeBadge(info.sourceLossless ? "LOSSLESS PROVENANCE" : "LOSSY ORIGIN", info.sourceLossless ? "mint" : "warn"));
  if (info.fecStripes > 0) badgesEl.appendChild(makeBadge(`FPAR ×${info.fecStripes}`, "cyan"));
  if (Array.isArray(info.rawMetadata) && info.rawMetadata.length > 0) {
    badgesEl.appendChild(makeBadge(`XMET ×${info.rawMetadata.length}`, "mint"));
  }
  if (info.rawMetadataTruncated) {
    badgesEl.appendChild(makeBadge("XMET TRUNCATED", "warn"));
  }
  document.getElementById("btnPinCurrent").disabled = !isPinnableSignature(sigReport);
  const tone = worstTone(
    info.verified ? "" : "err",
    sigReport.tone === "err" || sigReport.tone === "warn" ? sigReport.tone : "",
    info.rawMetadataTruncated ? "warn" : ""
  );
  setStatus(statusEl, `${prefix}${sigReport.detail} · ${AuraEngine.metadataSummary(info)}`, tone);
}

async function reverifyCurrentExpectedFp() {
  if (!state.verInfo) return;
  const myVerGen = ++state.verGen;
  const targetInfo = state.verInfo;
  try {
    const expectedFp = document.getElementById("expectedFp").value.trim();
    const sigReport = await AuraCrypto.verifySignature(targetInfo, expectedFp);
    if (myVerGen !== state.verGen || state.verInfo !== targetInfo) return;
    state.verSigReport = sigReport;
    renderVerifyResult(targetInfo, sigReport);
  } catch (err) {
    if (myVerGen !== state.verGen) return;
    setStatus(document.getElementById("verStatus"), "Verification error: " + (err && err.message ? err.message : err), "err");
  }
}

async function handleVerifyBytes(rawBytes, fileName, prefix = "") {
  const statusEl = document.getElementById("verStatus");
  const badgesEl = document.getElementById("verBadges");
  const myVerGen = ++state.verGen;
  badgesEl.replaceChildren();
  state.verBytes = rawBytes;
  state.verFileName = fileName;
  state.verInfo = null;
  state.verSigReport = null;
  document.getElementById("btnRepairVer").disabled = true;
  document.getElementById("btnPinCurrent").disabled = true;
  ["vContainer", "vSource", "vSigner", "vFp", "vMaster", "vPayload"].forEach((id) => {
    document.getElementById(id).textContent = "—";
  });

  try {
    const sniffed = await AuraEngine.sniff(rawBytes, WASM_URL);
    if (myVerGen !== state.verGen) return;
    if (!sniffed.isAura) {
      document.getElementById("vContainer").textContent = `NOT AURA (${sniffed.format})`;
      document.getElementById("vSource").textContent = "Renamed non-AURA file";
      document.getElementById("vSigner").textContent = "None";
      badgesEl.appendChild(makeBadge(`IMPOSTOR · REALLY ${sniffed.format}`, "err"));
      setStatus(statusEl, `"${fileName}" is NOT a genuine .aura container — its magic bytes are ${sniffed.format}. Drop it in Play or Convert to convert it for real.`, "err");
      return;
    }

    let info;
    try {
      info = await AuraEngine.inspect(rawBytes, WASM_URL);
    } catch (inspectErr) {
      if (myVerGen !== state.verGen) return;
      const canRepair = hasFparChunk(rawBytes);
      document.getElementById("vContainer").textContent = "CORRUPTED / BIT-ROT";
      document.getElementById("btnRepairVer").disabled = !canRepair;
      badgesEl.appendChild(makeBadge("INTEGRITY FAILED", "err"));
      setStatus(
        statusEl,
        `Container failed verification: ${inspectErr.message}.${canRepair ? " Click Self-Heal to recover via FPAR RS parity." : " No FPAR parity chunks found in this file."}`,
        "err"
      );
      return;
    }
    if (myVerGen !== state.verGen) return;

    const expectedFp = document.getElementById("expectedFp").value.trim();
    const sigReport = await AuraCrypto.verifySignature(info, expectedFp);
    if (myVerGen !== state.verGen) return;
    state.verInfo = info;
    state.verSigReport = sigReport;
    renderVerifyResult(info, sigReport, prefix);
  } catch (err) {
    if (myVerGen !== state.verGen) return;
    setStatus(statusEl, "Verification error: " + (err && err.message ? err.message : err), "err");
  }
}

async function refreshKeyUI() {
  const key = await AuraCrypto.getOrCreateSignerKey();
  document.getElementById("signerNameInput").value = key.label || "Local AURA Creator";
  document.getElementById("myKeyFp").textContent = AuraCrypto.formatFingerprint(key.fingerprint);
  const pinned = await AuraCrypto.getPinnedSigners();
  const listEl = document.getElementById("pinnedList");
  listEl.replaceChildren();
  if (!pinned.length) {
    const empty = document.createElement("p");
    empty.className = "popup-tip";
    empty.textContent = "No pinned signers yet. Verify a signed .aura file and click Trust / Pin Signer.";
    listEl.appendChild(empty);
    return;
  }
  for (const item of pinned) {
    const row = document.createElement("div");
    row.className = "queue-item";
    const info = document.createElement("div");
    const strong = document.createElement("strong");
    strong.textContent = item.label;
    const code = document.createElement("div");
    code.style.fontSize = "0.72rem";
    code.style.color = "#ffde59";
    code.textContent = AuraCrypto.formatFingerprint(item.fingerprint);
    info.appendChild(strong);
    info.appendChild(code);

    const rm = document.createElement("button");
    rm.type = "button";
    rm.className = "btn btn-surface";
    rm.textContent = "Remove";
    rm.addEventListener("click", async () => {
      try {
        await AuraCrypto.unpinSigner(item.fingerprint);
        await refreshKeyUI();
        if (state.verInfo) await reverifyCurrentExpectedFp();
      } catch (err) {
        setStatus(document.getElementById("verStatus"), "Failed to remove pinned signer: " + (err && err.message ? err.message : err), "err");
      }
    });
    row.appendChild(info);
    row.appendChild(rm);
    listEl.appendChild(row);
  }
}

async function readFileBytes(file, statusEl) {
  try {
    return new Uint8Array(await file.arrayBuffer());
  } catch (err) {
    setStatus(statusEl, `Could not read "${file.name}": ${err && err.message ? err.message : err}`, "err");
    return null;
  }
}

function isAllowedSrcUrl(urlStr) {
  try {
    const u = new URL(urlStr);
    return u.protocol === "file:" || u.protocol === "http:" || u.protocol === "https:";
  } catch {
    return false;
  }
}

async function init() {
  try {
    const sRes = await chrome.runtime.sendMessage({ type: "GET_SETTINGS" });
    if (sRes && sRes.settings) state.settings = { ...state.settings, ...sRes.settings };
  } catch (err) {
    console.error("AURA GET_SETTINGS failed:", err);
  }
  document.getElementById("convFec").checked = state.settings.addFecParity !== false;
  document.getElementById("convSign").checked = state.settings.autoSignOnConvert !== false;
  document.getElementById("convLevel").value = String(state.settings.compressionLevel ?? 1);

  document.querySelectorAll(".tab-btn").forEach((b) => {
    b.addEventListener("click", () => switchTab(b.dataset.tab));
  });

  bindDropzone(document.getElementById("playDrop"), async (files) => {
    const bytes = await readFileBytes(files[0], document.getElementById("playStatus"));
    if (bytes) await handlePlayBytes(bytes, files[0].name, true);
  });
  document.getElementById("playFileInput").addEventListener("change", async (e) => {
    const f = e.target.files[0];
    e.target.value = "";
    if (!f) return;
    const bytes = await readFileBytes(f, document.getElementById("playStatus"));
    if (bytes) await handlePlayBytes(bytes, f.name, true);
  });

  document.getElementById("btnPlayPause").addEventListener("click", async () => {
    if (!state.audioBuf) return;
    if (state.playing) {
      state.pauseOffsetSec = currentPosSec();
      stopPlayback(false);
    } else {
      await startPlaybackFrom(state.pauseOffsetSec);
    }
  });
  document.getElementById("btnStop").addEventListener("click", () => stopPlayback(true));
  document.getElementById("waveCanvas").addEventListener("click", async (e) => {
    if (!state.audioBuf) return;
    const rect = e.target.getBoundingClientRect();
    if (rect.width <= 0) return;
    const frac = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
    await startPlaybackFrom(frac * state.audioBuf.duration);
  });
  document.getElementById("playMode").addEventListener("change", () => decodeCurrentAudio(false));
  document.getElementById("drcMode").addEventListener("change", () => decodeCurrentAudio(false));

  for (const [id, outId] of [["yawRange", "yawVal"], ["pitchRange", "pitchVal"], ["rollRange", "rollVal"]]) {
    const el = document.getElementById(id);
    el.addEventListener("input", () => { document.getElementById(outId).textContent = el.value + "°"; });
  }
  document.getElementById("btnApplyHead").addEventListener("click", () => decodeCurrentAudio(false));
  document.getElementById("btnResetHead").addEventListener("click", () => {
    document.getElementById("yawRange").value = "0";
    document.getElementById("pitchRange").value = "0";
    document.getElementById("rollRange").value = "0";
    document.getElementById("yawVal").textContent = "0°";
    document.getElementById("pitchVal").textContent = "0°";
    document.getElementById("rollVal").textContent = "0°";
    if (state.auraBytes && state.info && state.info.verified && !state.info.isDsd && document.getElementById("playMode").value === "spatial") {
      decodeCurrentAudio(false);
    }
  });

  document.getElementById("btnDownloadCurrent").addEventListener("click", () => {
    if (state.auraBytes) AuraEngine.triggerDownload(state.auraBytes, state.fileName);
  });
  document.getElementById("btnSignCurrent").addEventListener("click", async () => {
    if (!state.auraBytes || !state.info || !state.info.verified) return;
    const btn = document.getElementById("btnSignCurrent");
    const targetBytes = state.auraBytes;
    const myLoadGen = state.loadGen;
    btn.disabled = true;
    try {
      const signed = await AuraEngine.signAuraBytes(targetBytes, {
        wasmUrl: WASM_URL,
        signerName: state.settings.signerName
      });
      if (myLoadGen !== state.loadGen || state.auraBytes !== targetBytes) return;
      state.auraBytes = signed.auraBytes;
      state.info = signed.info;
      state.sigReport = signed.sigReport;
      await renderLoadedTrackUI();
      setStatus(document.getElementById("playStatus"), "Signed current .aura file with your ECDSA P-256 key.");
    } catch (err) {
      if (myLoadGen === state.loadGen) {
        setStatus(document.getElementById("playStatus"), "Sign failed: " + (err && err.message ? err.message : err), "err");
      }
    } finally {
      btn.disabled = !(state.info && state.info.verified);
    }
  });

  // Convert tab
  bindDropzone(document.getElementById("convDrop"), handleConvertFiles);
  document.getElementById("convFileInput").addEventListener("change", async (e) => {
    const files = Array.from(e.target.files || []);
    e.target.value = "";
    if (files.length) await handleConvertFiles(files);
  });
  const clearConvBtn = document.getElementById("btnClearConv");
  if (clearConvBtn) {
    clearConvBtn.addEventListener("click", () => {
      document.getElementById("convResults").replaceChildren();
      setStatus(document.getElementById("convStatus"), "List cleared.");
    });
  }
  document.getElementById("btnWatchFolder").addEventListener("click", async () => {
    const statusEl = document.getElementById("convStatus");
    if (typeof window.showDirectoryPicker !== "function") {
      setStatus(statusEl, "Folder auto-convert requires a desktop Chromium browser (Chrome/Edge) with File System Access API.", "warn");
      return;
    }
    try {
      const dir = await window.showDirectoryPicker({ mode: "readwrite" });
      const stats = await AuraEngine.scanAndConvertDirectory(
        dir,
        {
          wasmUrl: WASM_URL,
          levelCode: Number(document.getElementById("convLevel").value),
          withFec: document.getElementById("convFec").checked,
          sign: document.getElementById("convSign").checked,
          keepBackup: document.getElementById("convBackup").checked,
          signerName: state.settings.signerName
        },
        (evt) => {
          if (evt.phase === "checking") setStatus(statusEl, `Scanning ${evt.path}...`);
          if (evt.phase === "converting") setStatus(statusEl, `Auto-converting renamed ${evt.format} -> genuine .aura: ${evt.path}`, "warn");
          if (evt.phase === "converted") setStatus(statusEl, `Converted ${evt.path} (${AuraEngine.formatBytes(evt.result.auraBytes.length)})`);
          if (evt.phase === "error") setStatus(statusEl, `Failed ${evt.path}: ${evt.error}`, "err");
        }
      );
      setStatus(
        statusEl,
        `Folder scan done: ${stats.scanned} .aura files checked, ${stats.converted} converted to real signed .aura, ${stats.alreadyGenuine} already genuine, ${stats.failed} failed.`,
        stats.failed > 0 ? "warn" : ""
      );
    } catch (err) {
      if (err && err.name === "AbortError") return;
      setStatus(statusEl, "Folder scan error: " + (err && err.message ? err.message : err), "err");
    }
  });

  // Verify tab
  bindDropzone(document.getElementById("verDrop"), async (files) => {
    const bytes = await readFileBytes(files[0], document.getElementById("verStatus"));
    if (bytes) await handleVerifyBytes(bytes, files[0].name);
  });
  document.getElementById("verFileInput").addEventListener("change", async (e) => {
    const f = e.target.files[0];
    e.target.value = "";
    if (!f) return;
    const bytes = await readFileBytes(f, document.getElementById("verStatus"));
    if (bytes) await handleVerifyBytes(bytes, f.name);
  });
  document.getElementById("expectedFp").addEventListener("input", () => {
    if (state.fpTimer) clearTimeout(state.fpTimer);
    state.fpTimer = setTimeout(() => {
      state.fpTimer = 0;
      if (state.verInfo) reverifyCurrentExpectedFp();
    }, 200);
  });
  document.getElementById("btnRepairVer").addEventListener("click", async () => {
    if (!state.verBytes) return;
    try {
      const healed = await AuraEngine.repair(state.verBytes, WASM_URL);
      AuraEngine.triggerDownload(healed, state.verFileName.replace(/\.aura$/i, "") + ".repaired.aura");
      await handleVerifyBytes(healed, state.verFileName, "Self-healed with RS FPAR parity & downloaded · ");
    } catch (err) {
      setStatus(document.getElementById("verStatus"), "Repair failed: " + (err && err.message ? err.message : err), "err");
    }
  });
  document.getElementById("btnPinCurrent").addEventListener("click", async () => {
    if (!isPinnableSignature(state.verSigReport)) return;
    try {
      await AuraCrypto.pinSigner(
        state.verSigReport.signerFingerprint,
        state.verSigReport.signerName || "Trusted Signer",
        state.verSigReport.publicKeySpkiB64
      );
      await refreshKeyUI();
      if (state.verInfo) await reverifyCurrentExpectedFp();
    } catch (err) {
      setStatus(document.getElementById("verStatus"), "Pin signer failed: " + (err && err.message ? err.message : err), "err");
    }
  });

  document.getElementById("btnSaveSignerName").addEventListener("click", async () => {
    try {
      const name = document.getElementById("signerNameInput").value.trim() || "Local AURA Creator";
      await AuraCrypto.setSignerLabel(name);
      state.settings.signerName = name;
      await chrome.runtime.sendMessage({ type: "SET_SETTINGS", patch: { signerName: name } });
      await refreshKeyUI();
    } catch (err) {
      setStatus(document.getElementById("verStatus"), "Failed to save signer name: " + (err && err.message ? err.message : err), "err");
    }
  });
  document.getElementById("btnExportKey").addEventListener("click", async () => {
    try {
      const card = await AuraCrypto.exportPublicTrustCard();
      const bytes = new TextEncoder().encode(JSON.stringify(card, null, 2));
      AuraEngine.triggerDownload(bytes, "aura-public-key.aurakey.json", "application/json");
    } catch (err) {
      setStatus(document.getElementById("verStatus"), "Export key failed: " + (err && err.message ? err.message : err), "err");
    }
  });
  document.getElementById("btnRotateKey").addEventListener("click", async () => {
    if (!confirm("Generate a new ECDSA P-256 signing key? Previously signed files remain valid with the old public key embedded in them.")) return;
    try {
      await AuraCrypto.rotateSignerKey(document.getElementById("signerNameInput").value.trim());
      await refreshKeyUI();
    } catch (err) {
      setStatus(document.getElementById("verStatus"), "Rotate key failed: " + (err && err.message ? err.message : err), "err");
    }
  });

  try {
    await refreshKeyUI();
  } catch (err) {
    console.error("AURA refreshKeyUI failed:", err);
  }

  // Handle URL query (?tab=verify&src=file:///...)
  const params = new URLSearchParams(location.search);
  const startTab = params.get("tab");
  if (startTab && ["play", "convert", "verify"].includes(startTab)) {
    switchTab(startTab);
  }

  const srcUrl = params.get("src");
  if (srcUrl) {
    const destTab = startTab === "verify" ? "verify" : "play";
    switchTab(destTab);
    if (!isAllowedSrcUrl(srcUrl)) {
      setStatus(
        document.getElementById(destTab === "verify" ? "verStatus" : "playStatus"),
        "Blocked unsupported URL scheme (only file://, http://, and https:// are allowed).",
        "err"
      );
      return;
    }
    let name = "file.aura";
    try {
      const cleanPath = srcUrl.split("#")[0].split("?")[0];
      const tail = cleanPath.split("/").pop() || "file.aura";
      name = decodeURIComponent(tail);
    } catch {
      name = srcUrl.split("#")[0].split("?")[0].split("/").pop() || "file.aura";
    }
    try {
      const resp = await fetch(srcUrl);
      if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
      const bytes = new Uint8Array(await resp.arrayBuffer());
      if (destTab === "verify") {
        await handleVerifyBytes(bytes, name);
      } else {
        await handlePlayBytes(bytes, name, true);
      }
    } catch (err) {
      const msg = /^file:\/\//i.test(srcUrl)
        ? `Could not read ${name}. Enable "Allow access to file URLs" for AURA in chrome://extensions, or drag the file onto the dropzone above.`
        : `Could not fetch ${srcUrl}: ${err && err.message ? err.message : err}`;
      setStatus(document.getElementById(destTab === "verify" ? "verStatus" : "playStatus"), msg, "err");
    }
  }
}

init();
