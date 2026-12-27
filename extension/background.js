/**
 * AURA Manifest V3 Service Worker.
 * Stateless: all preferences live in chrome.storage.local.
 */
"use strict";

const MENU_OPEN_ID = "aura-open-link";
const MENU_VERIFY_ID = "aura-verify-link";
const DEFAULT_SETTINGS = {
  autoInterceptFileUrls: true,
  autoConvertRenamed: true,
  autoSignOnConvert: true,
  addFecParity: true,
  compressionLevel: 1,
  signerName: "Local AURA Creator"
};

async function getSettings() {
  try {
    const stored = await chrome.storage.local.get("auraSettings");
    return { ...DEFAULT_SETTINGS, ...(stored.auraSettings || {}) };
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

async function notifyUser(title, message) {
  try {
    await chrome.notifications.create({
      type: "basic",
      iconUrl: chrome.runtime.getURL("icons/icon-128.png"),
      title,
      message
    });
  } catch {
    // Notification permission may be disabled by OS; fail silently.
  }
}

function isLocalAuraUrl(urlStr) {
  if (!urlStr || !/^file:\/\//i.test(urlStr)) return false;
  try {
    const u = new URL(urlStr);
    if (u.searchParams.get("aura_raw") === "1") return false;
    return /\.aura$/i.test(decodeURIComponent(u.pathname));
  } catch {
    return false;
  }
}

function playerUrl(params = {}) {
  const base = chrome.runtime.getURL("player.html");
  const qs = new URLSearchParams(params).toString();
  return qs ? `${base}?${qs}` : base;
}

chrome.runtime.onInstalled.addListener(async () => {
  try {
    const cur = await chrome.storage.local.get("auraSettings");
    if (!cur.auraSettings) {
      await chrome.storage.local.set({ auraSettings: DEFAULT_SETTINGS });
    }
    await chrome.contextMenus.removeAll();
    chrome.contextMenus.create({
      id: MENU_OPEN_ID,
      title: "Open / Convert with AURA Player",
      contexts: ["link", "audio"]
    });
    chrome.contextMenus.create({
      id: MENU_VERIFY_ID,
      title: "Verify .aura Authenticity",
      contexts: ["link", "audio"]
    });
  } catch (err) {
    console.error("AURA onInstalled error:", err);
  }
});

chrome.contextMenus.onClicked.addListener(async (info) => {
  const target = info.linkUrl || info.srcUrl;
  if (!target) {
    await notifyUser("AURA Player", "No audio or file link was found at that menu target.");
    return;
  }
  const tab = info.menuItemId === MENU_VERIFY_ID ? "verify" : "play";
  await chrome.tabs.create({ url: playerUrl({ src: target, tab }) });
  await notifyUser(
    tab === "verify" ? "Verifying in AURA" : "Opening in AURA Player",
    "Opened target in a dedicated offline AURA tab."
  );
});

chrome.tabs.onUpdated.addListener(async (tabId, changeInfo, tab) => {
  const url = changeInfo.url || (changeInfo.status === "loading" ? tab && tab.url : "");
  if (!isLocalAuraUrl(url)) return;
  const settings = await getSettings();
  if (!settings.autoInterceptFileUrls) return;
  try {
    await chrome.tabs.update(tabId, { url: playerUrl({ src: url, tab: "play" }) });
  } catch (err) {
    console.error("AURA tab redirect failed:", err);
  }
});

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  (async () => {
    if (!message || typeof message !== "object") {
      sendResponse({ ok: false, error: "Invalid message" });
      return;
    }
    if (message.type === "GET_SETTINGS") {
      sendResponse({ ok: true, settings: await getSettings() });
      return;
    }
    if (message.type === "SET_SETTINGS") {
      const merged = { ...(await getSettings()), ...(message.patch || {}) };
      await chrome.storage.local.set({ auraSettings: merged });
      sendResponse({ ok: true, settings: merged });
      return;
    }
    if (message.type === "OPEN_PLAYER") {
      const url = playerUrl(message.params || {});
      await chrome.tabs.create({ url });
      sendResponse({ ok: true });
      return;
    }
    if (message.type === "NOTIFY") {
      await notifyUser(message.title || "AURA", message.message || "");
      sendResponse({ ok: true });
      return;
    }
    sendResponse({ ok: false, error: "Unknown message type" });
  })().catch((err) => sendResponse({ ok: false, error: String(err && err.message ? err.message : err) }));
  return true;
});
