/**
 * AURA Cryptographic Authenticity Signature Module (ECDSA P-256 / SHA-256).
 *
 * Uses native Web Crypto (`crypto.subtle`) with zero external dependencies across
 * Windows, macOS, iOS Safari, Android Chrome, Firefox, Edge, and MV3 extensions.
 *
 * Security notes:
 * - Private keys are generated locally in the user's browser/extension storage and
 *   never leave the device or get hardcoded into source code.
 * - Signatures bind BOTH the AHDR `masterBlake3` audio hash AND `payloadBlake3`
 *   (all container bytes preceding the `ASIG` chunk), while `END!` covers `ASIG` too.
 * - Verification clearly distinguishes:
 *     1. Pinned/trusted signer match (explicit user/official public key fingerprint)
 *     2. Self-signed creator key (valid signature proving zero tampering since signing)
 *     3. Unsigned authentic AURA container
 *     4. Tampered / invalid signature
 *     5. Impostor / renamed non-AURA file
 */
(function (root) {
  "use strict";

  const DB_NAME = "aura-crypto-keys-v1";
  const DB_STORE = "kv";
  const KEY_SLOT = "signingKeypairJwk";
  const TRUST_SLOT = "pinnedSigners";

  // Official public-key fingerprints can be listed here (public keys only — NEVER private keys).
  // Kept empty until an official offline release-signing keypair is published.
  const OFFICIAL_TRUSTED_KEYS = Object.freeze([]);

  let keyGenPromise = null;

  function hasChromeStorage() {
    return typeof chrome !== "undefined" && Boolean(chrome.storage && chrome.storage.local);
  }

  function idbOpen() {
    return new Promise((resolve, reject) => {
      if (typeof indexedDB === "undefined") {
        reject(new Error("IndexedDB unavailable"));
        return;
      }
      const req = indexedDB.open(DB_NAME, 1);
      req.onupgradeneeded = () => {
        if (!req.result.objectStoreNames.contains(DB_STORE)) {
          req.result.createObjectStore(DB_STORE);
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error || new Error("IndexedDB open failed"));
    });
  }

  async function kvGet(key) {
    if (hasChromeStorage()) {
      try {
        const obj = await chrome.storage.local.get(key);
        return obj ? obj[key] : undefined;
      } catch {
        return undefined;
      }
    }
    let db;
    try {
      db = await idbOpen();
      return await new Promise((resolve, reject) => {
        const tx = db.transaction(DB_STORE, "readonly");
        const req = tx.objectStore(DB_STORE).get(key);
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => reject(req.error);
      });
    } catch {
      try {
        const raw = localStorage.getItem(DB_NAME + ":" + key);
        return raw ? JSON.parse(raw) : undefined;
      } catch {
        return undefined;
      }
    } finally {
      if (db) db.close();
    }
  }

  async function kvSet(key, val) {
    if (hasChromeStorage()) {
      try {
        await chrome.storage.local.set({ [key]: val });
      } catch {
        // Ignore storage write errors (e.g. quota or context invalidated)
      }
      return;
    }
    let db;
    try {
      db = await idbOpen();
      await new Promise((resolve, reject) => {
        const tx = db.transaction(DB_STORE, "readwrite");
        tx.objectStore(DB_STORE).put(val, key);
        tx.oncomplete = () => resolve();
        tx.onerror = () => reject(tx.error);
      });
    } catch {
      try {
        localStorage.setItem(DB_NAME + ":" + key, JSON.stringify(val));
      } catch {
        // Ignore private-mode / quota errors
      }
    } finally {
      if (db) db.close();
    }
  }

  function bytesToB64(bytes) {
    let bin = "";
    const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    for (let i = 0; i < u8.length; i += 0x8000) {
      bin += String.fromCharCode.apply(null, u8.subarray(i, i + 0x8000));
    }
    return btoa(bin);
  }

  function b64ToBytes(b64) {
    const bin = atob(b64);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }

  function bytesToHex(bytes) {
    const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    let hex = "";
    for (let i = 0; i < u8.length; i++) {
      hex += u8[i].toString(16).padStart(2, "0");
    }
    return hex;
  }

  function isHex64(s) {
    return typeof s === "string" && /^[0-9a-f]{64}$/i.test(s);
  }

  function formatFingerprint(hex) {
    const clean = String(hex || "").toUpperCase().replace(/[^0-9A-F]/g, "");
    if (!clean) return "—";
    const short = clean.slice(0, 16);
    return "AURA-KEY " + short.match(/.{1,4}/g).join(":");
  }

  function normalizeFingerprint(raw) {
    return String(raw || "")
      .toLowerCase()
      .replace(/^aura-key\s*/i, "")
      .replace(/[^0-9a-f]/g, "");
  }

  function validateExpectedFingerprint(raw) {
    const trimmed = String(raw || "").trim();
    if (!trimmed) return { empty: true, hex: "" };
    const stripped = trimmed.replace(/^aura-key\s*/i, "").replace(/[:\-\s]/g, "");
    if (!/^[0-9a-f]+$/i.test(stripped) || stripped.length < 16) {
      return {
        empty: false,
        invalid: true,
        hex: stripped.toLowerCase(),
      };
    }
    return { empty: false, invalid: false, hex: stripped.toLowerCase() };
  }

  async function sha256Hex(bytes) {
    if (!root.crypto || !root.crypto.subtle) {
      throw new Error("Web Crypto API (crypto.subtle) requires HTTPS or localhost.");
    }
    const buf = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    const digest = await crypto.subtle.digest("SHA-256", buf);
    return bytesToHex(digest);
  }

  function canonicalPayloadString(obj) {
    const ordered = {
      alg: obj.alg,
      issuedAt: obj.issuedAt,
      masterBlake3: obj.masterBlake3,
      origin: obj.origin,
      payloadBlake3: obj.payloadBlake3,
      publicKeySpkiB64: obj.publicKeySpkiB64,
      sampleRate: obj.sampleRate,
      signerFingerprint: obj.signerFingerprint,
      signerName: obj.signerName,
      sourceFormat: obj.sourceFormat,
      sourceLossless: obj.sourceLossless === true,
      totalFrames: obj.totalFrames,
      v: obj.v,
    };
    return JSON.stringify(ordered);
  }

  async function generateKeypairRecord(label) {
    if (!root.crypto || !root.crypto.subtle) {
      throw new Error("Web Crypto API (crypto.subtle) requires HTTPS or localhost.");
    }
    const pair = await crypto.subtle.generateKey(
      { name: "ECDSA", namedCurve: "P-256" },
      true,
      ["sign", "verify"]
    );
    const privJwk = await crypto.subtle.exportKey("jwk", pair.privateKey);
    const pubJwk = await crypto.subtle.exportKey("jwk", pair.publicKey);
    const spki = new Uint8Array(await crypto.subtle.exportKey("spki", pair.publicKey));
    const fingerprint = await sha256Hex(spki);
    const rec = {
      privJwk,
      pubJwk,
      spkiB64: bytesToB64(spki),
      fingerprint,
      label: (label || "Local AURA Creator").trim().slice(0, 64),
      createdAt: new Date().toISOString(),
    };
    await kvSet(KEY_SLOT, rec);
    return rec;
  }

  async function getOrCreateSignerKey(label) {
    const existing = await kvGet(KEY_SLOT);
    if (existing && existing.privJwk && existing.spkiB64 && existing.fingerprint) {
      return existing;
    }
    if (!keyGenPromise) {
      keyGenPromise = generateKeypairRecord(label).finally(() => {
        keyGenPromise = null;
      });
    }
    return await keyGenPromise;
  }

  async function rotateSignerKey(label) {
    return await generateKeypairRecord(label);
  }

  async function setSignerLabel(label) {
    const rec = await getOrCreateSignerKey();
    rec.label = String(label || "Local AURA Creator").trim().slice(0, 64) || "Local AURA Creator";
    await kvSet(KEY_SLOT, rec);
    return rec;
  }

  async function exportPublicTrustCard() {
    const rec = await getOrCreateSignerKey();
    return {
      schema: "aura-public-key-v1",
      alg: "ECDSA-P256-SHA256",
      label: rec.label,
      fingerprint: rec.fingerprint,
      fingerprintDisplay: formatFingerprint(rec.fingerprint),
      publicKeySpkiB64: rec.spkiB64,
      createdAt: rec.createdAt,
    };
  }

  async function getPinnedSigners() {
    const list = await kvGet(TRUST_SLOT);
    return Array.isArray(list) ? list : [];
  }

  async function pinSigner(fingerprint, label, spkiB64) {
    const check = validateExpectedFingerprint(fingerprint);
    if (check.empty || check.invalid) {
      throw new Error("Fingerprint must contain at least 16 valid hex characters.");
    }
    const fp = check.hex;
    const list = await getPinnedSigners();
    const filtered = list.filter((x) => normalizeFingerprint(x.fingerprint) !== fp);
    filtered.unshift({
      fingerprint: fp,
      label: String(label || "Trusted Signer").trim().slice(0, 64),
      spkiB64: spkiB64 || "",
      pinnedAt: new Date().toISOString(),
    });
    await kvSet(TRUST_SLOT, filtered.slice(0, 64));
    return filtered;
  }

  async function unpinSigner(fingerprint) {
    const fp = normalizeFingerprint(fingerprint);
    const list = await getPinnedSigners();
    const next = list.filter((x) => normalizeFingerprint(x.fingerprint) !== fp);
    await kvSet(TRUST_SLOT, next);
    return next;
  }

  /**
   * Sign metadata derived from an already-encoded `.aura` container's `inspect()` output.
   * Returns canonical JSON object ready to embed inside the `ASIG` chunk right before `END!`.
   */
  async function createSignatureRecord(info, opts = {}) {
    if (!root.crypto || !root.crypto.subtle) {
      throw new Error("Web Crypto API (crypto.subtle) requires HTTPS or localhost.");
    }
    const rec = await getOrCreateSignerKey(opts.signerName);
    const privKey = await crypto.subtle.importKey(
      "jwk",
      rec.privJwk,
      { name: "ECDSA", namedCurve: "P-256" },
      false,
      ["sign"]
    );
    const payload = {
      v: 1,
      alg: "ECDSA-P256-SHA256",
      masterBlake3: String(info.blake3 || ""),
      payloadBlake3: String(info.payloadBlake3 || ""),
      sampleRate: Number(info.sampleRate || 0),
      format: String(info.format || ""),
      totalFrames: Number(info.totalFrames || 0),
      sourceFormat: String(opts.sourceFormat || info.sourceFormat || "AURA"),
      sourceLossless:
        typeof opts.sourceLossless === "boolean"
          ? opts.sourceLossless
          : info.sourceLossless === true,
      origin: String(opts.origin || info.origin || "direct-encode"),
      signerName: String(opts.signerName || rec.label || "Local AURA Creator").slice(0, 64),
      signerFingerprint: rec.fingerprint,
      publicKeySpkiB64: rec.spkiB64,
      issuedAt: new Date().toISOString(),
    };
    const msgBytes = new TextEncoder().encode(canonicalPayloadString(payload));
    const sigBuf = await crypto.subtle.sign(
      { name: "ECDSA", hash: { name: "SHA-256" } },
      privKey,
      msgBytes
    );
    payload.sigB64 = bytesToB64(sigBuf);
    return payload;
  }

  /**
   * Verify an `.aura` file's embedded `ASIG` cryptographic signature and provenance.
   * @param {object} info - Output of `aura_inspect_json`
   * @param {string} [expectedFingerprint] - Optional fingerprint/prefix user expects (min 16 hex chars)
   */
  async function verifySignature(info, expectedFingerprint) {
    if (!info || !info.verified) {
      return {
        status: "invalid-container",
        badge: "CORRUPTED / TAMPERED CONTAINER",
        tone: "err",
        detail: "Container BLAKE3 integrity verification failed before signature check.",
        signed: false,
      };
    }

    if (info.asigMalformed) {
      return {
        status: "invalid-signature",
        badge: "INVALID / MALFORMED ASIG CHUNK",
        tone: "err",
        detail:
          "Container audio BLAKE3 passed, but the ASIG signature chunk is malformed or misplaced.",
        signed: true,
      };
    }

    const sig = info.signature;
    if (!sig || typeof sig !== "object" || Array.isArray(sig)) {
      return {
        status: "unsigned",
        badge: "GENUINE CONTAINER · UNSIGNED",
        tone: "warn",
        detail:
          "Valid AURA bitstream with verified BLAKE3-128 frame hashes and BLAKE3-256 footer digest, but no cryptographic ASIG author signature attached.",
        signed: false,
      };
    }

    if (
      sig.v !== 1 ||
      sig.alg !== "ECDSA-P256-SHA256" ||
      typeof sig.publicKeySpkiB64 !== "string" ||
      !sig.publicKeySpkiB64 ||
      typeof sig.sigB64 !== "string" ||
      !sig.sigB64 ||
      typeof sig.signerFingerprint !== "string" ||
      !isHex64(sig.signerFingerprint)
    ) {
      return {
        status: "invalid-signature",
        badge: "INVALID SIGNATURE FORMAT",
        tone: "err",
        detail: "ASIG chunk is malformed or uses an unsupported signature algorithm.",
        signed: true,
      };
    }

    // 1. Check content binding against inspected container values.
    if (
      !isHex64(sig.masterBlake3) ||
      !isHex64(info.blake3) ||
      sig.masterBlake3.toLowerCase() !== info.blake3.toLowerCase()
    ) {
      return {
        status: "mismatch-master",
        badge: "TAMPERED · MASTER HASH MISMATCH",
        tone: "err",
        detail: "Embedded signature was issued for a different master audio BLAKE3-256 hash.",
        signed: true,
      };
    }
    if (
      !isHex64(sig.payloadBlake3) ||
      !isHex64(info.payloadBlake3) ||
      sig.payloadBlake3.toLowerCase() !== info.payloadBlake3.toLowerCase()
    ) {
      return {
        status: "mismatch-payload",
        badge: "TAMPERED · PAYLOAD MODIFIED",
        tone: "err",
        detail:
          "Metadata, artwork, or container chunks changed after signing (payload BLAKE3-256 mismatch).",
        signed: true,
      };
    }
    if (typeof sig.sourceLossless !== "boolean" || sig.sourceLossless !== (info.sourceLossless === true)) {
      return {
        status: "mismatch-provenance",
        badge: "TAMPERED · PROVENANCE MISMATCH",
        tone: "err",
        detail: "Signed lossless provenance flag disagrees with container PROV/META tags.",
        signed: true,
      };
    }
    if (
      (sig.sampleRate !== undefined && Number(sig.sampleRate) !== Number(info.sampleRate)) ||
      (sig.totalFrames !== undefined && Number(sig.totalFrames) !== Number(info.totalFrames)) ||
      (sig.format !== undefined && typeof sig.format === "string" && sig.format !== String(info.format || "")) ||
      (sig.sourceFormat !== undefined &&
        String(sig.sourceFormat) !== String(info.sourceFormat || "AURA")) ||
      (sig.origin !== undefined &&
        info.origin !== undefined &&
        String(sig.origin) !== String(info.origin))
    ) {
      return {
        status: "mismatch-stream-params",
        badge: "TAMPERED · STREAM HEADER MISMATCH",
        tone: "err",
        detail:
          "Signed sample rate, frame count, format, origin, or source format disagrees with the inspected container.",
        signed: true,
      };
    }

    if (!root.crypto || !root.crypto.subtle) {
      return {
        status: "invalid-signature",
        badge: "CRYPTO UNAVAILABLE (NEEDS HTTPS)",
        tone: "warn",
        detail:
          "Container BLAKE3 passed, but Web Crypto (crypto.subtle) requires HTTPS or localhost to verify ECDSA signatures.",
        signed: true,
      };
    }

    // 2. Verify public key fingerprint & ECDSA P-256 signature.
    let spkiBytes;
    let sigBytes;
    try {
      spkiBytes = b64ToBytes(sig.publicKeySpkiB64);
      sigBytes = b64ToBytes(sig.sigB64);
    } catch {
      return {
        status: "invalid-signature",
        badge: "INVALID SIGNATURE ENCODING",
        tone: "err",
        detail: "ASIG public key or signature bytes are not valid base64.",
        signed: true,
      };
    }

    let computedFp;
    try {
      computedFp = await sha256Hex(spkiBytes);
    } catch (e) {
      return {
        status: "invalid-signature",
        badge: "SIGNATURE VERIFICATION ERROR",
        tone: "err",
        detail: String(e && e.message ? e.message : e),
        signed: true,
      };
    }
    if (computedFp !== sig.signerFingerprint.toLowerCase()) {
      return {
        status: "mismatch-fingerprint",
        badge: "FORGED · KEY FINGERPRINT MISMATCH",
        tone: "err",
        detail: "Signer fingerprint inside ASIG does not match SHA-256 of the embedded public key.",
        signed: true,
      };
    }

    let ok = false;
    try {
      const pubKey = await crypto.subtle.importKey(
        "spki",
        spkiBytes,
        { name: "ECDSA", namedCurve: "P-256" },
        false,
        ["verify"]
      );
      const msgBytes = new TextEncoder().encode(canonicalPayloadString(sig));
      ok = await crypto.subtle.verify(
        { name: "ECDSA", hash: { name: "SHA-256" } },
        pubKey,
        sigBytes,
        msgBytes
      );
    } catch (e) {
      return {
        status: "invalid-signature",
        badge: "SIGNATURE VERIFICATION ERROR",
        tone: "err",
        detail: String(e && e.message ? e.message : e),
        signed: true,
      };
    }

    if (!ok) {
      return {
        status: "invalid-signature",
        badge: "INVALID · SIGNATURE FAILED",
        tone: "err",
        detail: "ECDSA-P256-SHA256 cryptographic signature check failed — file was altered or forged.",
        signed: true,
      };
    }

    // 3. Evaluate trust status honestly (official list, user-pinned list, or expected fingerprint).
    const expCheck = validateExpectedFingerprint(expectedFingerprint);
    if (!expCheck.empty) {
      if (expCheck.invalid) {
        return {
          status: "untrusted-mismatch",
          badge: "INVALID EXPECTED FINGERPRINT",
          tone: "warn",
          detail:
            "Expected fingerprint must contain at least 16 valid hexadecimal characters (0–9, A–F).",
          signed: true,
          trusted: false,
          signerFingerprint: computedFp,
          signerFingerprintDisplay: formatFingerprint(computedFp),
          signerName: sig.signerName,
          issuedAt: sig.issuedAt,
          origin: sig.origin,
          publicKeySpkiB64: sig.publicKeySpkiB64,
        };
      }
      if (!computedFp.startsWith(expCheck.hex)) {
        return {
          status: "untrusted-mismatch",
          badge: "VALID SIGNATURE · WRONG SIGNER",
          tone: "warn",
          detail:
            "Signature is mathematically valid, but the signer fingerprint does NOT match the expected key you entered.",
          signed: true,
          trusted: false,
          signerFingerprint: computedFp,
          signerFingerprintDisplay: formatFingerprint(computedFp),
          signerName: sig.signerName,
          issuedAt: sig.issuedAt,
          origin: sig.origin,
          publicKeySpkiB64: sig.publicKeySpkiB64,
        };
      }
      return {
        status: "verified-expected",
        badge: "VERIFIED · MATCHES EXPECTED KEY",
        tone: "ok",
        detail:
          "Genuine AURA container, intact BLAKE3 hashes, valid ECDSA-P256 signature, and match to your expected signer fingerprint.",
        signed: true,
        trusted: true,
        signerFingerprint: computedFp,
        signerFingerprintDisplay: formatFingerprint(computedFp),
        signerName: sig.signerName,
        issuedAt: sig.issuedAt,
        origin: sig.origin,
        publicKeySpkiB64: sig.publicKeySpkiB64,
      };
    }

    const isOfficial = OFFICIAL_TRUSTED_KEYS.some(
      (k) => normalizeFingerprint(k.fingerprint) === computedFp
    );
    const pinned = await getPinnedSigners();
    const pinnedHit = pinned.find((k) => {
      const pf = normalizeFingerprint(k.fingerprint);
      return pf.length >= 16 && computedFp.startsWith(pf);
    });
    const localRec = await kvGet(KEY_SLOT);
    const isOwnKey = localRec && localRec.fingerprint === computedFp;

    if (isOfficial) {
      return {
        status: "verified-official",
        badge: "VERIFIED · OFFICIAL AURA KEY",
        tone: "ok",
        detail: "Genuine AURA container with valid signature from an official project key.",
        signed: true,
        trusted: true,
        signerFingerprint: computedFp,
        signerFingerprintDisplay: formatFingerprint(computedFp),
        signerName: sig.signerName,
        issuedAt: sig.issuedAt,
        origin: sig.origin,
        publicKeySpkiB64: sig.publicKeySpkiB64,
      };
    }
    if (pinnedHit) {
      return {
        status: "verified-pinned",
        badge: "VERIFIED · PINNED TRUSTED SIGNER",
        tone: "ok",
        detail: `Genuine AURA container signed by your pinned key "${pinnedHit.label}".`,
        signed: true,
        trusted: true,
        signerFingerprint: computedFp,
        signerFingerprintDisplay: formatFingerprint(computedFp),
        signerName: sig.signerName,
        issuedAt: sig.issuedAt,
        origin: sig.origin,
        publicKeySpkiB64: sig.publicKeySpkiB64,
      };
    }
    return {
      status: isOwnKey ? "verified-self" : "verified-creator",
      badge: isOwnKey
        ? "AUTHENTIC · SIGNED BY THIS DEVICE"
        : "VALID SIGNATURE · UNPINNED CREATOR KEY",
      tone: "mint",
      detail: isOwnKey
        ? "Genuine AURA container signed by your local ECDSA-P256 key. Zero bytes modified since signing."
        : "Genuine AURA container with a valid self-contained ECDSA-P256 signature. Pin this signer fingerprint if you recognize the author.",
      signed: true,
      trusted: Boolean(isOwnKey),
      signerFingerprint: computedFp,
      signerFingerprintDisplay: formatFingerprint(computedFp),
      signerName: sig.signerName,
      issuedAt: sig.issuedAt,
      origin: sig.origin,
      publicKeySpkiB64: sig.publicKeySpkiB64,
    };
  }

  root.AuraCrypto = {
    getOrCreateSignerKey,
    rotateSignerKey,
    setSignerLabel,
    exportPublicTrustCard,
    getPinnedSigners,
    pinSigner,
    unpinSigner,
    createSignatureRecord,
    verifySignature,
    formatFingerprint,
    normalizeFingerprint,
  };
})(typeof globalThis !== "undefined" ? globalThis : window);
