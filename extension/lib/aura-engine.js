/**
 * AURA Shared Browser & Extension Engine.
 *
 * Wraps the zero-dependency Rust `aura_decoder.wasm` module and provides:
 * - Magic-byte sniffing (distinguishes genuine AURA containers from renamed files)
 * - Bit-exact lossless conversion (WAV/RF64, FLAC, AIFF/AIFC, AU, DSF, DFF) inside WASM
 * - Web Audio fallback conversion (MP3, M4A/AAC, OGG/Opus, WebM, WMA) tagged honestly as lossy-source
 * - Automatic ECDSA-P256 authenticity signing via AuraCrypto
 * - Full-quality Direct Stereo & 3D Spatial Binaural (252-dir FFT HRIR + head tracking) decoding
 * - Desktop File System Access API folder auto-converter for renamed `.aura` files
 */
(function (root) {
  "use strict";

  let wasmInstance = null;
  let wasmReadyPromise = null;
  let sharedAudioCtx = null;

  const enc = new TextEncoder();
  const dec = new TextDecoder();

  function getAudioContext() {
    if (!sharedAudioCtx || sharedAudioCtx.state === "closed") {
      const AC = root.AudioContext || root.webkitAudioContext;
      if (!AC) throw new Error("Web Audio API is not supported in this browser.");
      sharedAudioCtx = new AC();
    }
    return sharedAudioCtx;
  }

  function ensureWasm(wasmUrl) {
    if (wasmInstance) return Promise.resolve(wasmInstance);
    if (wasmReadyPromise) return wasmReadyPromise;
    const url = wasmUrl || "./aura_decoder.wasm";
    wasmReadyPromise = (async () => {
      const resp = await fetch(url);
      if (!resp.ok) throw new Error(`Failed to fetch WASM (${resp.status}): ${url}`);
      const bytes = await resp.arrayBuffer();
      const { instance } = await WebAssembly.instantiate(bytes, {});
      wasmInstance = instance;
      return instance;
    })().catch((err) => {
      wasmReadyPromise = null;
      throw err;
    });
    return wasmReadyPromise;
  }

  function unpackBytes(ex, packed) {
    const u = BigInt.asUintN(64, packed);
    if (u === 0n) return null;
    const ptr = Number(u >> 32n);
    const len = Number(u & 0xffffffffn);
    try {
      return new Uint8Array(ex.memory.buffer, ptr, len).slice();
    } finally {
      ex.aura_free(ptr, len);
    }
  }

  function readLastError(ex) {
    const raw = unpackBytes(ex, ex.aura_last_error());
    return raw && raw.length ? dec.decode(raw) : "Unknown WASM error";
  }

  function withInput(ex, bytes, fn) {
    const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    const allocLen = Math.max(1, u8.length);
    const ptr = ex.aura_alloc(allocLen) >>> 0;
    try {
      if (u8.length > 0) {
        new Uint8Array(ex.memory.buffer, ptr, u8.length).set(u8);
      }
      return fn(ptr, u8.length);
    } finally {
      ex.aura_free(ptr, allocLen);
    }
  }

  function withStr(ex, str, fn) {
    const u8 = enc.encode(String(str || ""));
    if (u8.length === 0) return fn(0, 0);
    return withInput(ex, u8, fn);
  }

  const KNOWN_AUDIO_EXT_RE =
    /\.(aura|flac|wav|rf64|aiff?|aifc|au|snd|dsf|dff|mp3|m4a|m4b|mp4|aac|ogg|oga|opus|webm|mkv|wma|asf|alac)$/i;
  const SAFE_IMAGE_MIME_RE = /^image\/(jpeg|png|webp|gif|bmp|avif)$/i;
  const MAX_WASM_PCM_BYTES = 256 * 1024 * 1024;

  function stripAudioExt(filename) {
    const base = String(filename || "track").replace(/^.*[\\/]/, "");
    return base.replace(KNOWN_AUDIO_EXT_RE, "") || "track";
  }

  function parseTitleArtistFromName(filename) {
    let base = stripAudioExt(filename);
    base = base.replace(/[_]+/g, " ").trim() || "Untitled";
    const m = base.match(/^(.+?)\s+-\s+(.+)$/);
    if (m) return { artist: m[1].trim(), title: m[2].trim() };
    return { artist: "", title: base };
  }

  async function sniff(bytes, wasmUrl) {
    const ex = (await ensureWasm(wasmUrl)).exports;
    const raw = withInput(ex, bytes, (p, l) => unpackBytes(ex, ex.aura_sniff_json(p, l)));
    if (!raw) throw new Error(readLastError(ex));
    return JSON.parse(dec.decode(raw));
  }

  async function blake3Hex(bytes, wasmUrl) {
    const ex = (await ensureWasm(wasmUrl)).exports;
    const raw = withInput(ex, bytes, (p, l) => unpackBytes(ex, ex.aura_blake3_hex(p, l)));
    return raw ? dec.decode(raw) : "";
  }

  async function inspect(bytes, wasmUrl) {
    const ex = (await ensureWasm(wasmUrl)).exports;
    const raw = withInput(ex, bytes, (p, l) => unpackBytes(ex, ex.aura_inspect_json(p, l)));
    if (!raw) throw new Error(readLastError(ex));
    return JSON.parse(dec.decode(raw));
  }

  async function extractArtworkBlob(bytes, wasmUrl) {
    const ex = (await ensureWasm(wasmUrl)).exports;
    const raw = withInput(ex, bytes, (p, l) => unpackBytes(ex, ex.aura_extract_artwork(p, l)));
    if (!raw || raw.length < 4) return null;
    const dv = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
    const mimeLen = dv.getUint32(0, true);
    if (4 + mimeLen >= raw.length) return null;
    const rawMime = (dec.decode(raw.subarray(4, 4 + mimeLen)) || "").trim().toLowerCase();
    const mime = SAFE_IMAGE_MIME_RE.test(rawMime) ? rawMime : "application/octet-stream";
    if (mime === "application/octet-stream") return null;
    const imgBytes = raw.subarray(4 + mimeLen);
    return new Blob([imgBytes], { type: mime });
  }

  async function extractRawMetaBlock(bytes, index, wasmUrl) {
    const ex = (await ensureWasm(wasmUrl)).exports;
    const raw = withInput(ex, bytes, (p, l) =>
      unpackBytes(ex, ex.aura_extract_raw_meta_block(p, l, index >>> 0))
    );
    if (!raw || raw.length < 4) return null;
    const dv = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
    const kindLen = dv.getUint32(0, true);
    if (4 + kindLen > raw.length) return null;
    const kind = dec.decode(raw.subarray(4, 4 + kindLen)) || "meta";
    const payload = raw.subarray(4 + kindLen);
    return { kind, bytes: payload };
  }

  async function attachSignature(auraBytes, sigObj, wasmUrl) {
    const ex = (await ensureWasm(wasmUrl)).exports;
    const sigBytes = enc.encode(JSON.stringify(sigObj));
    const out = withInput(ex, auraBytes, (ap, al) =>
      withInput(ex, sigBytes, (sp, sl) => unpackBytes(ex, ex.aura_attach_signature(ap, al, sp, sl)))
    );
    if (!out) throw new Error(readLastError(ex));
    return out;
  }

  async function repair(auraBytes, wasmUrl) {
    const ex = (await ensureWasm(wasmUrl)).exports;
    const out = withInput(ex, auraBytes, (p, l) => unpackBytes(ex, ex.aura_repair(p, l)));
    if (!out) throw new Error(readLastError(ex));
    return out;
  }

  function interleaveAudioBuffer(audioBuf) {
    const ch = audioBuf.numberOfChannels;
    const frames = audioBuf.length;
    if (ch > 16) throw new Error(`Too many audio channels (${ch}); max 16 supported in browser.`);
    if (frames * ch * 4 > MAX_WASM_PCM_BYTES) {
      throw new Error(
        `Decoded audio (${formatBytes(frames * ch * 4)}) exceeds the 256 MB browser conversion limit; use the AURA CLI for huge masters.`
      );
    }
    const out = new Float32Array(frames * ch);
    const chData = [];
    for (let c = 0; c < ch; c++) chData.push(audioBuf.getChannelData(c));
    for (let i = 0; i < frames; i++) {
      const base = i * ch;
      for (let c = 0; c < ch; c++) {
        out[base + c] = chData[c][i];
      }
    }
    return {
      bytes: new Uint8Array(out.buffer, out.byteOffset, out.byteLength),
      sampleRate: audioBuf.sampleRate,
      channels: ch,
    };
  }

  /**
   * Convert ANY supported music file (lossless bit-exact in Rust WASM, or lossy via Web Audio)
   * into a genuine `.aura` container while leaving ALL original metadata (`META`), artwork,
   * chapters, lyrics, and verbatim raw metadata blocks (`XMET`) strictly untouched.
   * Conversion provenance (`sourceFormat`, `sourceLossless`, `encoder`) is stored separately in `PROV`.
   */
  async function convertToAura(inputBytes, opts = {}) {
    const wasmUrl = opts.wasmUrl;
    const ex = (await ensureWasm(wasmUrl)).exports;
    const u8 = inputBytes instanceof Uint8Array ? inputBytes : new Uint8Array(inputBytes);
    const sniffed = await sniff(u8, wasmUrl);

    if (sniffed.isAura) {
      const info = await inspect(u8, wasmUrl);
      const sigReport = root.AuraCrypto
        ? await root.AuraCrypto.verifySignature(info)
        : null;
      return {
        auraBytes: u8,
        info,
        sigReport,
        sourceFormat: info.sourceFormat || "AURA",
        sourceLossless: Boolean(info.sourceLossless),
        alreadyAura: true,
        converted: false,
      };
    }

    // Never override, trim, or replace original embedded title/artist metadata during conversion.
    const explicitTitle = "";
    const explicitArtist = "";
    const levelCode = Number.isInteger(opts.levelCode) ? opts.levelCode : 1;
    const withFec = opts.withFec ? 1 : 0;
    const origin = opts.origin || "direct-encode";

    let auraBytes = null;
    let sourceFormat = sniffed.format;
    let sourceLossless = false;

    if (sniffed.isNativeLossless) {
      sourceLossless = true;
      auraBytes = withInput(ex, u8, (p, l) =>
        withStr(ex, explicitTitle, (tp, tl) =>
          withStr(ex, explicitArtist, (ap, al) =>
            withStr(ex, origin, (op, ol) =>
              unpackBytes(ex, ex.aura_convert_lossless(p, l, tp, tl, ap, al, levelCode, withFec, op, ol))
            )
          )
        )
      );
      if (!auraBytes) {
        throw new Error(readLastError(ex));
      }
    } else {
      // Decode MP3/AAC/M4A/OGG/Opus/WebM/WMA via Web Audio API, preserving ALL original tags/art/XMET.
      const ctx = getAudioContext();
      const copyBuf = u8.buffer.slice(u8.byteOffset, u8.byteOffset + u8.byteLength);
      let audioBuf;
      try {
        audioBuf = await ctx.decodeAudioData(copyBuf);
      } catch (err) {
        throw new Error(
          `Cannot decode "${sniffed.format}" audio in this browser (${err && err.message ? err.message : err}).`
        );
      }
      // Pre-check decoded PCM size before allocating metadata/PCM buffers.
      if (audioBuf.length * audioBuf.numberOfChannels * 4 > MAX_WASM_PCM_BYTES) {
        throw new Error(
          `Decoded audio (${formatBytes(audioBuf.length * audioBuf.numberOfChannels * 4)}) exceeds the 256 MB browser conversion limit; use the AURA CLI for huge masters.`
        );
      }
      // Extract the complete MetadataBundle from the original bytes with decoded sample rate
      // BEFORE allocating the f32 PCM buffer in WASM memory, keeping peak WASM RAM minimal.
      const metaBundle = withInput(ex, u8, (p, l) =>
        unpackBytes(ex, ex.aura_extract_metadata_bundle(p, l, audioBuf.sampleRate >>> 0))
      );
      const interleaved = interleaveAudioBuffer(audioBuf);
      sourceFormat = sniffed.format === "UNKNOWN" ? "AUDIO" : sniffed.format;
      sourceLossless = false;
      auraBytes = withInput(ex, interleaved.bytes, (pp, pl) =>
        withInput(ex, metaBundle || new Uint8Array(0), (mp, ml) =>
          withStr(ex, explicitTitle, (tp, tl) =>
            withStr(ex, explicitArtist, (ap, al) =>
              withStr(ex, sourceFormat, (sfp, sfl) =>
                withStr(ex, origin, (op, ol) =>
                  unpackBytes(
                    ex,
                    ex.aura_encode_pcm_f32_with_meta(
                      pp,
                      pl,
                      interleaved.sampleRate,
                      interleaved.channels,
                      tp,
                      tl,
                      ap,
                      al,
                      sfp,
                      sfl,
                      0,
                      levelCode,
                      withFec,
                      op,
                      ol,
                      metaBundle && metaBundle.length ? mp : 0,
                      metaBundle ? ml : 0
                    )
                  )
                )
              )
            )
          )
        )
      );
      if (!auraBytes) throw new Error(readLastError(ex));
    }

    let info = await inspect(auraBytes, wasmUrl);

    // Attach real ECDSA-P256 cryptographic signature bound to masterBlake3 + payloadBlake3
    // (works for both PCM/spatial and DSD1 containers).
    if (opts.sign !== false && root.AuraCrypto && info.verified) {
      if (!root.crypto || !root.crypto.subtle) {
        throw new Error(
          "Web Crypto API (crypto.subtle) requires HTTPS or localhost to sign .aura files; uncheck signing or open over HTTPS."
        );
      }
      const sigObj = await root.AuraCrypto.createSignatureRecord(info, {
        signerName: opts.signerName,
        sourceFormat: info.sourceFormat || sourceFormat,
        sourceLossless: info.sourceLossless,
        origin,
      });
      auraBytes = await attachSignature(auraBytes, sigObj, wasmUrl);
      info = await inspect(auraBytes, wasmUrl);
    }

    const sigReport = root.AuraCrypto
      ? await root.AuraCrypto.verifySignature(info)
      : null;

    return {
      auraBytes,
      info,
      sigReport,
      sourceFormat,
      sourceLossless,
      alreadyAura: false,
      converted: true,
    };
  }

  /**
   * Decode `.aura` bytes into a Web Audio `AudioBuffer` at full quality (`direct`)
   * or full 3D binaural spatial audio (`spatial`, 252-dir FFT HRIR + head tracking).
   */
  async function decodeToAudioBuffer(auraBytes, opts = {}) {
    const ex = (await ensureWasm(opts.wasmUrl)).exports;
    const mode = opts.mode === "spatial" ? 1 : 0;
    const drcCode = Number.isInteger(opts.drcCode) ? opts.drcCode : 0;
    const useFft = mode === 1 && opts.useFftHrtf !== false ? 1 : 0;
    const yaw = Number(opts.yaw || 0);
    const pitch = Number(opts.pitch || 0);
    const roll = Number(opts.roll || 0);
    const normalizePeak = opts.normalizePeak ? 1 : 0;

    const raw = withInput(ex, auraBytes, (p, l) =>
      unpackBytes(
        ex,
        ex.aura_decode_spatial_f32(p, l, drcCode, useFft, yaw, pitch, roll, mode, normalizePeak)
      )
    );
    if (!raw) throw new Error(readLastError(ex));
    if (raw.length < 8) throw new Error("Decoded audio buffer header is truncated.");
    const dv = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
    const sr = dv.getUint32(0, true);
    const frames = dv.getUint32(4, true);
    if (!sr || !frames) throw new Error("Decoded audio stream contains zero frames or invalid sample rate.");
    if (raw.length < 8 + frames * 8) throw new Error("Decoded audio buffer payload is truncated.");
    const ctx = getAudioContext();
    let audioBuf;
    try {
      audioBuf = ctx.createBuffer(2, frames, sr);
    } catch (err) {
      throw new Error(
        `Browser Web Audio cannot play ${sr} Hz audio directly (${err && err.message ? err.message : err}).`
      );
    }
    const left = audioBuf.getChannelData(0);
    const right = audioBuf.getChannelData(1);
    let off = 8;
    for (let i = 0; i < frames; i++) {
      left[i] = dv.getFloat32(off, true);
      right[i] = dv.getFloat32(off + 4, true);
      off += 8;
    }
    return audioBuf;
  }

  /**
   * Sign an existing unsigned or re-signed genuine `.aura` file (PCM or DSD1) with this device's ECDSA key.
   */
  async function signAuraBytes(auraBytes, opts = {}) {
    const info = await inspect(auraBytes, opts.wasmUrl);
    if (!info.verified) throw new Error("Refusing to sign a corrupted AURA container.");
    const sigObj = await root.AuraCrypto.createSignatureRecord(info, {
      signerName: opts.signerName,
      origin: opts.origin || info.origin || "signed-by-creator",
      sourceFormat: info.sourceFormat,
      sourceLossless: info.sourceLossless,
    });
    const signedBytes = await attachSignature(auraBytes, sigObj, opts.wasmUrl);
    const updatedInfo = await inspect(signedBytes, opts.wasmUrl);
    const sigReport = await root.AuraCrypto.verifySignature(updatedInfo);
    return { auraBytes: signedBytes, info: updatedInfo, sigReport };
  }

  async function pickUniqueBackupName(dirHandle, baseName) {
    for (let i = 0; i < 100; i++) {
      const candidate = i === 0 ? baseName : baseName.replace(/\.orig\./, `.orig.${i}.`);
      try {
        await dirHandle.getFileHandle(candidate, { create: false });
      } catch (e) {
        if (e && e.name === "NotFoundError") return candidate;
        return candidate;
      }
    }
    return `${baseName}.${Date.now()}`;
  }

  /**
   * Desktop Chrome/Edge File System Access API helper:
   * Recursively scans a chosen folder for `.aura` files whose raw bytes are NOT yet genuine AURA
   * (i.e. renamed FLAC/WAV/MP3/M4A/OGG/etc.), converts them to real signed `.aura` containers,
   * optionally saves a non-clobbering `.orig.<ext>` backup first, and overwrites the `.aura` file in place.
   */
  async function scanAndConvertDirectory(dirHandle, opts = {}, onProgress = () => {}) {
    const stats = { scanned: 0, alreadyGenuine: 0, converted: 0, failed: 0, items: [] };
    const maxDepth = opts.maxDepth ?? 3;

    async function walk(handle, prefix, depth) {
      if (depth > maxDepth) return;
      for await (const [name, entry] of handle.entries()) {
        if (opts.signal && opts.signal.aborted) return;
        const relPath = prefix ? `${prefix}/${name}` : name;
        if (entry.kind === "directory") {
          await walk(entry, relPath, depth + 1);
          continue;
        }
        if (!/\.aura$/i.test(name)) continue;
        stats.scanned++;
        onProgress({ phase: "checking", path: relPath, stats: { ...stats } });
        try {
          const file = await entry.getFile();
          const bytes = new Uint8Array(await file.arrayBuffer());
          const s = await sniff(bytes, opts.wasmUrl);
          if (s.isAura) {
            stats.alreadyGenuine++;
            stats.items.push({ path: relPath, status: "genuine", format: "AURA" });
            continue;
          }
          onProgress({ phase: "converting", path: relPath, format: s.format, stats: { ...stats } });
          const res = await convertToAura(bytes, {
            fileName: name,
            levelCode: opts.levelCode ?? 1,
            withFec: Boolean(opts.withFec),
            sign: opts.sign !== false,
            signerName: opts.signerName,
            origin: "auto-converted-rename",
            wasmUrl: opts.wasmUrl,
          });
          if (opts.keepBackup) {
            const ext = s.format.toLowerCase().replace(/[^a-z0-9]/g, "") || "bin";
            const rawBakName = name.replace(/\.aura$/i, "") + `.orig.${ext}`;
            const bakName = await pickUniqueBackupName(handle, rawBakName);
            const bakHandle = await handle.getFileHandle(bakName, { create: true });
            const bw = await bakHandle.createWritable();
            try {
              await bw.write(bytes);
              await bw.close();
            } catch (writeErr) {
              await bw.abort().catch(() => {});
              throw writeErr;
            }
          }
          const writable = await entry.createWritable();
          try {
            await writable.write(res.auraBytes);
            await writable.close();
          } catch (writeErr) {
            await writable.abort().catch(() => {});
            throw writeErr;
          }
          stats.converted++;
          stats.items.push({
            path: relPath,
            status: "converted",
            format: res.sourceFormat,
            lossless: res.sourceLossless,
            outBytes: res.auraBytes.length,
          });
          onProgress({ phase: "converted", path: relPath, result: res, stats: { ...stats } });
        } catch (err) {
          stats.failed++;
          const msg = err && err.message ? err.message : String(err);
          stats.items.push({ path: relPath, status: "error", error: msg });
          onProgress({ phase: "error", path: relPath, error: msg, stats: { ...stats } });
        }
      }
    }

    await walk(dirHandle, "", 0);
    return stats;
  }

  function formatBytes(n) {
    const v = Number(n || 0);
    if (v >= 1024 * 1024) return (v / (1024 * 1024)).toFixed(2) + " MB";
    if (v >= 1024) return (v / 1024).toFixed(1) + " KB";
    return v + " B";
  }

  function formatTime(sec) {
    const s = Math.max(0, Math.floor(Number(sec || 0)));
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const rem = s % 60;
    if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${String(rem).padStart(2, "0")}`;
    return `${m}:${String(rem).padStart(2, "0")}`;
  }

  function getUnsyncedLyricTags(info) {
    if (!info || !info.tags) return [];
    const out = [];
    for (const [k, v] of Object.entries(info.tags)) {
      const kl = k.toLowerCase();
      if (
        kl === "lyrics" ||
        kl === "unsyncedlyrics" ||
        kl === "unsynced lyrics" ||
        kl.startsWith("lyrics:")
      ) {
        out.push({ key: k, text: String(v) });
      }
    }
    return out;
  }

  function metadataSummary(info) {
    if (!info) return "";
    const tagCount = info.tags ? Object.keys(info.tags).length : 0;
    const rawCount = Array.isArray(info.rawMetadata) ? info.rawMetadata.length : 0;
    const unsyncedLyrics = getUnsyncedLyricTags(info);
    const parts = [`${tagCount} original tag${tagCount === 1 ? "" : "s"}`];
    if (info.hasArtwork) parts.push(`cover art (${formatBytes(info.artworkBytes || 0)})`);
    if (Array.isArray(info.chapters) && info.chapters.length) {
      parts.push(`${info.chapters.length} chapter${info.chapters.length === 1 ? "" : "s"}`);
    }
    if (Array.isArray(info.lyrics) && info.lyrics.length) {
      parts.push(`${info.lyrics.length} synced lyric line${info.lyrics.length === 1 ? "" : "s"}`);
    }
    if (unsyncedLyrics.length) {
      parts.push(`${unsyncedLyrics.length} lyric tag${unsyncedLyrics.length === 1 ? "" : "s"}`);
    }
    if (rawCount > 0) {
      parts.push(`${rawCount} raw XMET block${rawCount === 1 ? "" : "s"} (${formatBytes(info.rawMetadataBytes || 0)})`);
    }
    if (info.rawMetadataTruncated) {
      parts.push("XMET limit reached (truncated)");
    }
    return parts.join(" · ");
  }

  function triggerDownload(bytes, filename, mime = "application/octet-stream") {
    const blob = new Blob([bytes], { type: mime });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 30000);
  }

  root.AuraEngine = {
    getAudioContext,
    ensureWasm,
    sniff,
    blake3Hex,
    inspect,
    extractArtworkBlob,
    extractRawMetaBlock,
    attachSignature,
    repair,
    convertToAura,
    decodeToAudioBuffer,
    signAuraBytes,
    scanAndConvertDirectory,
    stripAudioExt,
    parseTitleArtistFromName,
    getUnsyncedLyricTags,
    metadataSummary,
    formatBytes,
    formatTime,
    triggerDownload,
  };
})(typeof globalThis !== "undefined" ? globalThis : window);
