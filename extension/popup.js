"use strict";

async function send(msg) {
  return await chrome.runtime.sendMessage(msg);
}

async function initPopup() {
  const optIntercept = document.getElementById("optIntercept");
  const optAutoConvert = document.getElementById("optAutoConvert");
  const optAutoSign = document.getElementById("optAutoSign");
  const fpEl = document.getElementById("popupFp");

  const res = await send({ type: "GET_SETTINGS" });
  const s = (res && res.settings) || {};
  optIntercept.checked = s.autoInterceptFileUrls !== false;
  optAutoConvert.checked = s.autoConvertRenamed !== false;
  optAutoSign.checked = s.autoSignOnConvert !== false;

  optIntercept.addEventListener("change", async () => {
    await send({ type: "SET_SETTINGS", patch: { autoInterceptFileUrls: optIntercept.checked } });
  });
  optAutoConvert.addEventListener("change", async () => {
    await send({ type: "SET_SETTINGS", patch: { autoConvertRenamed: optAutoConvert.checked } });
  });
  optAutoSign.addEventListener("change", async () => {
    await send({ type: "SET_SETTINGS", patch: { autoSignOnConvert: optAutoSign.checked } });
  });

  document.getElementById("btnOpenPlay").addEventListener("click", async () => {
    await send({ type: "OPEN_PLAYER", params: { tab: "play" } });
    window.close();
  });
  document.getElementById("btnOpenConvert").addEventListener("click", async () => {
    await send({ type: "OPEN_PLAYER", params: { tab: "convert" } });
    window.close();
  });
  document.getElementById("btnOpenVerify").addEventListener("click", async () => {
    await send({ type: "OPEN_PLAYER", params: { tab: "verify" } });
    window.close();
  });

  try {
    const key = await AuraCrypto.getOrCreateSignerKey(s.signerName);
    fpEl.textContent = AuraCrypto.formatFingerprint(key.fingerprint);
  } catch (err) {
    fpEl.textContent = "Unavailable";
    console.error(err);
  }
}

initPopup();
