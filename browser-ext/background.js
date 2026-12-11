// CMBCore Downloader Integration – background service worker.
const HOST = "com.cmbcore.downloader";
const DEFAULT_CONFIG = {
  enabled: true, captureAll: false, minSize: 0, blacklist: [], skipKey: "alt", showVideoButton: true,
  captureExts: "3gp 7z aac ace aif apk arj asf avi bin bz2 exe gz gzip img iso lzh m4a m4v mkv mov mp3 mp4 mpa mpe mpeg mpg msi msu ogg ogv pdf plj pps ppt qt r0* r1* ra rar rm rmvb sea sit sitx tar tif tiff wav webm wma wmv xz z zip".split(" "),
};

let port = null;
let connected = false;
let lastError = "";
let config = { ...DEFAULT_CONFIG };
let localEnabled = true;
let skipUntil = 0;
let reconnectTimer = null;
const media = new Map(); // tabId -> [{url, kind, mime, size, title}]

chrome.storage.local.get(["config", "localEnabled"]).then((s) => {
  if (s.config) config = { ...DEFAULT_CONFIG, ...s.config };
  if (s.localEnabled === false) localEnabled = false;
});

// ------------------------------------------------------------------ native host

function browserName() {
  const ua = navigator.userAgent;
  if (ua.includes("Edg/")) return "edge";
  if (ua.includes("OPR/")) return "opera";
  if (ua.includes("Firefox/")) return "firefox";
  return "chrome";
}

function connect() {
  if (port) return;
  clearTimeout(reconnectTimer);
  try {
    port = chrome.runtime.connectNative(HOST);
  } catch (e) {
    lastError = String(e?.message || e);
    return scheduleReconnect();
  }
  port.onMessage.addListener(onNativeMessage);
  port.onDisconnect.addListener(() => {
    lastError = chrome.runtime.lastError?.message || chrome.i18n.getMessage("lostConn");
    port = null;
    connected = false;
    updateBadge();
    scheduleReconnect();
  });
  port.postMessage({ type: "hello", browser: browserName(), extVersion: chrome.runtime.getManifest().version });
}

function scheduleReconnect() {
  clearTimeout(reconnectTimer);
  reconnectTimer = setTimeout(connect, 10000);
}

function onNativeMessage(msg) {
  if (msg.type === "config") {
    config = { ...DEFAULT_CONFIG, ...msg };
    delete config.type;
    connected = true;
    lastError = "";
    chrome.storage.local.set({ config });
    updateBadge();
  } else if (msg.type === "error") {
    lastError = msg.message;
    updateBadge();
  }
}

function send(msg) {
  if (!port) connect();
  if (!port) return false;
  try {
    port.postMessage(msg);
    return true;
  } catch (e) {
    lastError = String(e?.message || e);
    return false;
  }
}

function updateBadge() {
  const off = !connected || !localEnabled || !config.enabled;
  chrome.action.setBadgeText({ text: !connected ? "!" : off ? "off" : "" });
  chrome.action.setBadgeBackgroundColor({ color: !connected ? "#c62828" : "#757575" });
  chrome.action.setTitle({ title: connected ? chrome.i18n.getMessage("connected") : `${chrome.i18n.getMessage("notConnected")}${lastError ? " – " + lastError : ""}` });
}

// ------------------------------------------------------------------ helpers

async function cookiesFor(url) {
  try {
    const list = await chrome.cookies.getAll({ url });
    return list.map((c) => `${c.name}=${c.value}`).join("; ") || null;
  } catch {
    return null;
  }
}

const baseName = (p) => (p || "").split(/[\\/]/).pop();
function extOf(name) {
  const m = /\.([a-z0-9]{1,8})$/i.exec(name || "");
  return m ? m[1].toLowerCase() : "";
}
function nameFromUrl(u) {
  try {
    return decodeURIComponent(new URL(u).pathname.split("/").filter(Boolean).pop() || "");
  } catch {
    return "";
  }
}
function extMatches(ext) {
  if (!ext) return false;
  return (config.captureExts || []).some((p) => (p.endsWith("*") ? ext.startsWith(p.slice(0, -1)) : p === ext));
}
function blacklisted(url) {
  try {
    const h = new URL(url).hostname;
    return (config.blacklist || []).some((b) => h === b || h.endsWith("." + b));
  } catch {
    return false;
  }
}
const safeTitle = (t) => (t || "video").replace(/[\\/:*?"<>|]+/g, " ").replace(/\s+/g, " ").trim().slice(0, 150) || "video";

async function sendDownload({ url, referer, filename, size, mime, kind, pageTitle, silent }) {
  return send({
    type: "download", url, kind: kind || "file", referer: referer || null, cookies: await cookiesFor(url),
    userAgent: navigator.userAgent, filename: filename || null, size: size > 0 ? size : null, mime: mime || null,
    pageTitle: pageTitle || null, silent: !!silent,
  });
}

// ------------------------------------------------------------------ capture browser downloads

function globToRegExp(p) {
  return new RegExp("^" + p.trim().replace(/[.+^${}()|[\]\\?]/g, "\\$&").replace(/\*/g, ".*") + "$", "i");
}
function skippedUrl(url) {
  const list = config.skipUrls || [];
  if (!list.length) return false;
  let hp = url;
  try {
    const u = new URL(url);
    hp = u.host + u.pathname;
  } catch (_) {}
  return list.some((p) => p.trim() && (globToRegExp(p).test(hp) || globToRegExp(p).test(url)));
}

function shouldCapture(item) {
  const url = item.finalUrl || item.url;
  if (!connected || !localEnabled || !config.enabled) return false;
  if (!/^https?:/i.test(url)) return false; // blob:, data:, file: stay in the browser
  if (Date.now() < skipUntil) return false; // Alt+click
  if (blacklisted(url) || blacklisted(item.referrer || "")) return false;
  if (skippedUrl(url)) return false;
  if (config.captureAll) return true; // the app waits for a fresh link of an expired download
  const size = item.totalBytes > 0 ? item.totalBytes : item.fileSize;
  if (config.minSize && size > 0 && size < config.minSize) return false;
  return extMatches(extOf(baseName(item.filename))) || extMatches(extOf(nameFromUrl(url)));
}

const captured = new Set();
function capture(item) {
  if (captured.has(item.id) || !shouldCapture(item)) return false;
  captured.add(item.id);
  chrome.downloads.cancel(item.id, () => {
    void chrome.runtime.lastError;
    chrome.downloads.erase({ id: item.id }, () => void chrome.runtime.lastError);
  });
  sendDownload({
    url: item.finalUrl || item.url,
    referer: item.referrer,
    filename: baseName(item.filename) || nameFromUrl(item.finalUrl || item.url),
    size: item.totalBytes > 0 ? item.totalBytes : item.fileSize,
    mime: item.mime,
  });
  return true;
}

if (chrome.downloads.onDeterminingFilename) {
  // Chromium: file name and MIME type are known here.
  chrome.downloads.onDeterminingFilename.addListener((item, suggest) => {
    if (!capture(item)) suggest();
  });
} else {
  chrome.downloads.onCreated.addListener((item) => capture(item));
}

// ------------------------------------------------------------------ context menus

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({ id: "cmb-link", title: chrome.i18n.getMessage("menuLink"), contexts: ["link"] });
    chrome.contextMenus.create({ id: "cmb-media", title: chrome.i18n.getMessage("menuMedia"), contexts: ["video", "audio"] });
    chrome.contextMenus.create({ id: "cmb-selected", title: chrome.i18n.getMessage("menuSelected"), contexts: ["selection"] });
    chrome.contextMenus.create({ id: "cmb-all", title: chrome.i18n.getMessage("menuAll"), contexts: ["page"] });
    chrome.contextMenus.create({ id: "cmb-grab", title: chrome.i18n.getMessage("menuGrab"), contexts: ["page"] });
  });
});

function collectLinks(selectedOnly) {
  let anchors;
  if (selectedOnly) {
    const sel = window.getSelection();
    anchors = [...document.querySelectorAll("a[href]")].filter((a) => sel && sel.containsNode(a, true));
  } else {
    anchors = [...document.querySelectorAll("a[href]")];
  }
  const media = [...document.querySelectorAll("video[src], audio[src], video source[src], audio source[src]")].map((e) => ({ url: e.src, text: "" }));
  return anchors.map((a) => ({ url: a.href, text: (a.textContent || "").trim().slice(0, 120) })).concat(media).filter((l) => /^https?:/i.test(l.url));
}

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === "cmb-link") {
    sendDownload({ url: info.linkUrl, referer: info.pageUrl, filename: nameFromUrl(info.linkUrl) });
  } else if (info.menuItemId === "cmb-media") {
    const src = info.srcUrl || "";
    if (/^https?:/i.test(src)) {
      sendDownload({ url: src, referer: info.pageUrl, filename: nameFromUrl(src) || `${safeTitle(tab?.title)}.mp4` });
    } else {
      // blob: source (MSE player): use the stream detected for this tab.
      const list = media.get(tab?.id) || [];
      const best = list.find((m) => m.kind === "hls") || list[0];
      if (best) downloadMedia(best, tab);
    }
  } else if (info.menuItemId === "cmb-grab") {
    send({ type: "grab", url: info.pageUrl, cookies: await cookiesFor(info.pageUrl) });
  } else if (info.menuItemId === "cmb-all" || info.menuItemId === "cmb-selected") {
    try {
      const results = await chrome.scripting.executeScript({ target: { tabId: tab.id, allFrames: true }, func: collectLinks, args: [info.menuItemId === "cmb-selected"] });
      const seen = new Set();
      const links = results.flatMap((r) => r.result || []).filter((l) => !seen.has(l.url) && seen.add(l.url));
      const byOrigin = {};
      const items = [];
      for (const l of links) {
        let origin = "";
        try { origin = new URL(l.url).origin; } catch { continue; }
        if (!(origin in byOrigin)) byOrigin[origin] = await cookiesFor(l.url);
        items.push({ url: l.url, filename: nameFromUrl(l.url) || null, referer: tab.url, cookies: byOrigin[origin], userAgent: navigator.userAgent });
      }
      send({ type: "downloadMany", items, referer: tab.url });
    } catch (e) {
      lastError = String(e?.message || e);
    }
  }
});

// ------------------------------------------------------------------ media detection

const HLS_TYPES = ["application/vnd.apple.mpegurl", "application/x-mpegurl", "audio/mpegurl", "audio/x-mpegurl"];
const SEGMENT_TYPES = ["video/mp2t", "video/iso.segment", "audio/aac"];

chrome.webRequest.onHeadersReceived.addListener(
  (d) => {
    if (d.tabId < 0 || d.statusCode >= 400) return;
    const h = (n) => d.responseHeaders?.find((x) => x.name.toLowerCase() === n)?.value || "";
    const mime = h("content-type").split(";")[0].trim().toLowerCase();
    const size = parseInt(h("content-length"), 10) || 0;
    const path = (() => { try { return new URL(d.url).pathname.toLowerCase(); } catch { return ""; } })();
    let kind = null;
    if (HLS_TYPES.includes(mime) || path.endsWith(".m3u8")) kind = "hls";
    else if (mime === "application/dash+xml" || path.endsWith(".mpd")) kind = "dash";
    else if ((mime.startsWith("video/") || mime.startsWith("audio/")) && !SEGMENT_TYPES.includes(mime) && size > 512 * 1024 && !/[?&](range|bytestart)=/i.test(d.url)) kind = "file";
    if (!kind) return;
    const list = media.get(d.tabId) || [];
    if (list.some((m) => m.url === d.url)) return;
    // Variant playlists of an already detected master playlist are not interesting.
    if (kind === "hls" && list.some((m) => m.kind === "hls") && /chunklist|index_\d|_\d+p|\/\d+\/[^/]*\.m3u8/i.test(d.url)) return;
    list.unshift({ url: d.url, kind, mime, size, time: Date.now() });
    media.set(d.tabId, list.slice(0, 30));
    chrome.tabs.sendMessage(d.tabId, { type: "mediaFound", count: list.length }).catch(() => {});
  },
  { urls: ["<all_urls>"], types: ["media", "xmlhttprequest", "other"] },
  ["responseHeaders"]
);

chrome.tabs.onUpdated.addListener((tabId, change) => {
  if (change.status === "loading" && change.url) media.delete(tabId);
});
chrome.tabs.onRemoved.addListener((tabId) => media.delete(tabId));

function downloadMedia(m, tab) {
  const title = safeTitle(tab?.title);
  const name = m.kind === "hls" || m.kind === "dash" ? `${title}.mp4` : nameFromUrl(m.url) || `${title}.${(m.mime || "video/mp4").split("/")[1] || "mp4"}`;
  return sendDownload({ url: m.url, kind: m.kind, referer: tab?.url, filename: name, size: m.size, mime: m.mime, pageTitle: tab?.title });
}

// ------------------------------------------------------------------ messages from content script / popup

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  const tab = sender.tab;
  switch (msg.type) {
    case "skip":
      skipUntil = Date.now() + 4000;
      break;
    case "getMedia":
      reply({ list: media.get(msg.tabId ?? tab?.id) || [], showButton: config.showVideoButton && connected && localEnabled });
      break;
    case "downloadMedia":
      chrome.tabs.get(msg.tabId ?? tab?.id).then((t) => reply({ ok: downloadMedia(msg.item, t) }));
      return true;
    case "downloadUrl":
      sendDownload({ url: msg.url, referer: tab?.url, filename: nameFromUrl(msg.url) || `${safeTitle(tab?.title)}.mp4` }).then((ok) => reply({ ok }));
      return true;
    case "status":
      reply({ connected, lastError, localEnabled, config });
      break;
    case "setLocalEnabled":
      localEnabled = !!msg.value;
      chrome.storage.local.set({ localEnabled });
      updateBadge();
      reply({ localEnabled });
      break;
    case "reconnect":
      if (port) { try { port.disconnect(); } catch {} port = null; }
      connect();
      setTimeout(() => reply({ connected, lastError }), 1500);
      return true;
  }
});

connect();
updateBadge();
