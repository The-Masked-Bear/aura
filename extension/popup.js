"use strict";

async function send(msg) {
  return await chrome.runtime.sendMessage(msg);
}

async function initPopup() {
  const optIntercept = document.getElementById("optIntercept");
  const optAutoConvert = document.getElementById("optAutoConvert");
  const optAutoSign = document.getElementById("optAutoSign");
  const fpEl = document.getElementById("popupFp");

  let s = {};
  try {
    const res = await send({ type: "GET_SETTINGS" });
    s = (res && res.settings) || {};
  } catch (err) {
    console.error("AURA popup GET_SETTINGS failed:", err);
  }
  optIntercept.checked = s.autoInterceptFileUrls !== false;
  optAutoConvert.checked = s.autoConvertRenamed !== false;
  optAutoSign.checked = s.autoSignOnConvert !== false;

  optIntercept.addEventListener("change", async () => {
    try { await send({ type: "SET_SETTINGS", patch: { autoInterceptFileUrls: optIntercept.checked } }); } catch (err) { console.error(err); }
  });
  optAutoConvert.addEventListener("change", async () => {
    try { await send({ type: "SET_SETTINGS", patch: { autoConvertRenamed: optAutoConvert.checked } }); } catch (err) { console.error(err); }
  });
  optAutoSign.addEventListener("change", async () => {
    try { await send({ type: "SET_SETTINGS", patch: { autoSignOnConvert: optAutoSign.checked } }); } catch (err) { console.error(err); }
  });

  document.getElementById("btnOpenPlay").addEventListener("click", async () => {
    try { await send({ type: "OPEN_PLAYER", params: { tab: "play" } }); } catch (err) { console.error(err); }
    window.close();
  });
  document.getElementById("btnOpenConvert").addEventListener("click", async () => {
    try { await send({ type: "OPEN_PLAYER", params: { tab: "convert" } }); } catch (err) { console.error(err); }
    window.close();
  });
  document.getElementById("btnOpenVerify").addEventListener("click", async () => {
    try { await send({ type: "OPEN_PLAYER", params: { tab: "verify" } }); } catch (err) { console.error(err); }
    window.close();
  });

  try {
    const key = await AuraCrypto.getOrCreateSignerKey();
    fpEl.textContent = AuraCrypto.formatFingerprint(key.fingerprint);
  } catch (err) {
    fpEl.textContent = "Unavailable";
    console.error(err);
  }
}

initPopup();
