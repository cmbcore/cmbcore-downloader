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

async function sendDownload({ url, referer, filename, size, mime, kind, pageTitle, silent, format, playlist }) {
  return send({
    type: "download", url, kind: kind || "file", referer: referer || null,
    // yt-dlp fetches YouTube itself: that session is never handed over. Other sites get
    // the page's cookies (videos behind a login).
    cookies: kind === "ytdlp" && isYouTube(url) ? null : await cookiesFor(url),
    userAgent: navigator.userAgent, filename: filename || null, size: size > 0 ? size : null, mime: mime || null,
    pageTitle: pageTitle || null, silent: !!silent, format: format || null, playlist: playlist || null,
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

// After an install, update or reload, put the content script into the tabs that are
// already open (the old copies there are disconnected and remove themselves).
async function injectIntoOpenTabs() {
  const tabs = await chrome.tabs.query({ url: ["http://*/*", "https://*/*"] }).catch(() => []);
  for (const t of tabs) {
    chrome.scripting.insertCSS({ target: { tabId: t.id, allFrames: true }, files: ["content.css"] }).catch(() => {});
    chrome.scripting.executeScript({ target: { tabId: t.id, allFrames: true }, files: ["content.js"] }).catch(() => {});
  }
}

chrome.runtime.onInstalled.addListener(() => {
  injectIntoOpenTabs();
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
    if (isYouTube(info.pageUrl || tab?.url) || isYouTube(info.frameUrl)) {
      const { options, info: yt } = await youTubeOptions(tab.id, info.frameId || 0, null);
      if (options.length) downloadYouTube(yt, options[0], tab);
    } else if (/^https?:/i.test(src) && !isAd(src)) {
      sendDownload({ url: src, referer: info.pageUrl, filename: nameFromUrl(src) || `${safeTitle(tab?.title)}.mp4` });
    } else {
      // blob: source (MSE player): the best stream detected for this tab, else yt-dlp.
      const best = mediaChoices(media.get(tab?.id) || [])[0]?.item;
      if (best) downloadMedia(best, tab);
      else sendDownload({ url: tab.url, kind: "ytdlp", format: "bv*+ba/b", filename: `${safeTitle(tab?.title)}.mp4`, referer: tab.url, pageTitle: tab?.title });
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
// Like IDM: every response of the page is checked, whatever player made it (MSE / blob:
// players included). Ranged requests are turned back into whole-file addresses.

const HLS_TYPES = ["application/vnd.apple.mpegurl", "application/x-mpegurl", "audio/mpegurl", "audio/x-mpegurl"];
const SEGMENT_TYPES = ["video/mp2t", "video/iso.segment", "audio/aac"];
const MEDIA_EXT = /\.(mp4|m4v|webm|mkv|mov|flv|f4v|3gp|avi|wmv|mpe?g|m4a|mp3|ogg|oga|opus|wav|flac|wma)$/i;
const GENERIC_TYPES = ["application/octet-stream", "binary/octet-stream", "application/binary", "application/force-download", ""];
// Query parameters that ask for a piece of the file (Facebook/Instagram, old YouTube, CDNs).
const RANGE_PARAMS = ["range", "bytestart", "byteend", "rn", "rbuf", "start", "end", "begin"];
const MIN_MEDIA = 300 * 1024;

/// The whole-file address of a ranged request, or null when nothing was removed.
function stripRange(url) {
  try {
    const u = new URL(url);
    const hadRange = ["range", "bytestart", "byteend"].some((p) => u.searchParams.has(p));
    if (!hadRange) return null;
    for (const p of RANGE_PARAMS) u.searchParams.delete(p);
    return u.toString();
  } catch {
    return null;
  }
}

/// Total size of the file: `Content-Range: bytes a-b/TOTAL` or `Content-Length`.
function totalSize(h, status) {
  const cr = /\/(\d+)\s*$/.exec(h("content-range"));
  if (cr) return +cr[1];
  return status === 206 ? 0 : parseInt(h("content-length"), 10) || 0;
}

const playlistKey = (u) => u.split(/[?#]/)[0];

function addMedia(tabId, item) {
  const list = media.get(tabId) || [];
  const same = list.find((m) => m.key === item.key);
  if (same) {
    if (item.size > same.size) same.size = item.size;
    return;
  }
  // Playlists of an already detected master (qualities, audio, subtitles) are part of it.
  if (item.kind === "hls" && list.some((m) => m.children?.has(playlistKey(item.url)))) return;
  list.unshift(item);
  media.set(tabId, list.slice(0, 40));
  chrome.tabs.sendMessage(tabId, { type: "mediaFound", count: list.length }).catch(() => {});
  if (item.kind === "hls" && !item.playlist) inspectHls(tabId, item);
}

// Pre-roll / mid-roll commercials players fetch next to the programme (IMA, VAST, TVC...).
const AD_URL = /(^|[./_-])(ads?|adv|advert\w*|tvc|vast|vmap|preroll|midroll|postroll|commercials?|quangcao)([./_?=-]|$)|doubleclick|googlesyndication|imasdk|adservice|adnxs|\/ad[sx]?\//i;
function isAd(url) {
  try {
    const u = new URL(url);
    return AD_URL.test(u.hostname) || AD_URL.test(u.pathname);
  } catch {
    return false;
  }
}

function classify(d) {
  if (d.statusCode >= 400) return null;
  if (isAd(d.url)) return null;
  const h = (n) => d.responseHeaders?.find((x) => x.name.toLowerCase() === n)?.value || "";
  const mime = h("content-type").split(";")[0].trim().toLowerCase();
  let path = "";
  try { path = new URL(d.url).pathname.toLowerCase(); } catch { return null; }
  if (HLS_TYPES.includes(mime) || path.endsWith(".m3u8")) {
    // Subtitle, caption and trick-play playlists are not the video.
    if (/\/(subtitles?|subs|captions?|cc|texts?|vtt|iframes?|trickplay|thumbnails?)\/|iframes?[^/]*\.m3u8$/.test(path)) return null;
    return { url: d.url, key: d.url, kind: "hls", mime, size: 0 };
  }
  if (mime === "application/dash+xml" || path.endsWith(".mpd")) return { url: d.url, key: d.url, kind: "dash", mime, size: 0 };
  if (SEGMENT_TYPES.includes(mime) || /\.(ts|m4s|cmfv|cmfa)$/.test(path)) return null; // pieces of a stream
  const isMedia = mime.startsWith("video/") || mime.startsWith("audio/");
  if (!isMedia && !(GENERIC_TYPES.includes(mime) && MEDIA_EXT.test(path))) return null;
  const whole = stripRange(d.url);
  const size = totalSize(h, d.statusCode);
  if (size && size < MIN_MEDIA) return null;
  if (!size && !whole && d.statusCode !== 206) return null; // tiny or unknown non-ranged answer
  const url = whole || d.url;
  const effMime = isMedia ? mime : MEDIA_EXT.exec(path)?.[1] ? `video/${MEDIA_EXT.exec(path)[1]}` : mime;
  return { url, key: url.split("#")[0], kind: "file", mime: effMime, size, audio: effMime.startsWith("audio/") };
}

chrome.webRequest.onHeadersReceived.addListener(
  (d) => {
    const item = classify(d);
    if (!item) return;
    item.time = Date.now();
    if (d.tabId >= 0) return addMedia(d.tabId, item);
    // Fetched by a service worker: give it to the tab(s) of the same site.
    if (!d.initiator) return;
    chrome.tabs.query({}).then((tabs) => {
      for (const t of tabs) {
        try { if (new URL(t.url).origin === d.initiator) addMedia(t.id, { ...item }); } catch {}
      }
    });
  },
  { urls: ["<all_urls>"], types: ["media", "xmlhttprequest", "other"] },
  ["responseHeaders"]
);

/// Read a playlist like IDM does: a master playlist offers its qualities (1080p, 720p...)
/// and swallows its own sub-playlists; a media playlist of subtitles is dropped.
async function inspectHls(tabId, item) {
  try {
    const text = await (await fetch(item.url, { credentials: "include" })).text();
    const lines = text.split(/\r?\n/).map((l) => l.trim());
    const abs = (u) => { try { return new URL(u, item.url).toString(); } catch { return u; } };
    const drop = () => media.set(tabId, (media.get(tabId) || []).filter((m) => m !== item));
    if (!text.includes("#EXT-X-STREAM-INF")) {
      const segs = lines.filter((l) => l && !l.startsWith("#"));
      if (segs.length && segs.every((l) => /\.(vtt|webvtt|srt|ttml|dfxp)(\?|$)/i.test(l))) return drop();
      item.duration = lines.reduce((a, l) => a + (+(/^#EXTINF:([\d.]+)/.exec(l)?.[1]) || 0), 0);
      // Audio-only rendition: label it as such.
      if (segs.length && /\/(audio|aac|mp4a)[^/]*\//i.test(item.url)) item.audio = true;
      return;
    }
    item.master = true;
    const children = new Set();
    for (const l of lines) {
      const uri = /URI="([^"]+)"/.exec(l)?.[1];
      if (uri && /^#EXT-X-(MEDIA|I-FRAME-STREAM-INF)/.test(l)) children.add(playlistKey(abs(uri)));
    }
    const variants = [];
    for (let i = 0; i < lines.length; i++) {
      if (!lines[i].startsWith("#EXT-X-STREAM-INF")) continue;
      const res = /RESOLUTION=(\d+)x(\d+)/i.exec(lines[i]);
      const bw = +(/[^-]BANDWIDTH=(\d+)/i.exec(lines[i])?.[1] || 0);
      const uri = lines.slice(i + 1).find((l) => l && !l.startsWith("#"));
      if (!uri) continue;
      children.add(playlistKey(abs(uri)));
      variants.push({ url: abs(uri), height: res ? +res[2] : 0, bandwidth: bw });
    }
    item.children = children;
    // Forget sub-playlists that were seen before the master.
    media.set(tabId, (media.get(tabId) || []).filter((m) => m === item || !children.has(playlistKey(m.url))));
    variants.sort((a, b) => b.height - a.height || b.bandwidth - a.bandwidth);
    const seen = new Set();
    item.variants = variants.filter((v) => !seen.has(v.height || v.bandwidth) && seen.add(v.height || v.bandwidth));
  } catch {}
}

/// Menu entries for the detected media of a tab (best first), as {label, item}.
function mediaChoices(list) {
  const out = [];
  for (const m of list) {
    if (m.kind === "hls" && m.variants?.length) {
      for (const v of m.variants) {
        const q = v.height ? `${v.height}p` : `${Math.round(v.bandwidth / 1000)} kbps`;
        // The master is downloaded with the picked height, so that a separate audio
        // rendition comes along; without a height, the variant itself.
        const item = v.height ? { ...m, format: String(v.height) } : { ...m, url: v.url };
        out.push({ label: `HLS ${q}`, item: { ...item, variants: undefined, children: undefined } });
      }
    } else {
      const ext = (m.mime || "video/mp4").split("/")[1].toUpperCase().replace(/^MP4$/, m.audio ? "M4A" : "MP4");
      const hls = m.audio ? `${chrome.i18n.getMessage("audioOnly")} (HLS)` : m.height ? `HLS ${m.height}p` : "HLS (m3u8)";
      const label = m.kind === "hls" ? hls : m.kind === "dash" ? "DASH (mpd)" : m.audio ? `${chrome.i18n.getMessage("audioOnly")} ${ext}` : ext;
      const extra = m.duration ? ` – ${fmtDuration(m.duration)}` : m.size ? fmtMB(m.size) : "";
      out.push({ label: `${label}${extra}`, item: m });
    }
  }
  // What the player plays first (longest), then other streams, then whole files by size.
  const rank = (c) => (c.item.player ? 0 : c.item.kind === "file" ? 2 : 1);
  return out.sort((a, b) => rank(a) - rank(b) || (b.item.duration || 0) - (a.item.duration || 0) || (b.item.size || 0) - (a.item.size || 0));
}

chrome.tabs.onUpdated.addListener((tabId, change) => {
  // Also on in-page navigation (YouTube is a single-page app).
  if (change.url) media.delete(tabId);
});
chrome.tabs.onRemoved.addListener((tabId) => media.delete(tabId));

function fmtDuration(s) {
  s = Math.round(s);
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
  return (h ? `${h}:${String(m).padStart(2, "0")}` : `${m}`) + `:${String(sec).padStart(2, "0")}`;
}

function downloadMedia(m, tab) {
  const title = safeTitle(tab?.title);
  const name = m.kind === "hls" || m.kind === "dash" ? `${title}.mp4` : nameFromUrl(m.url) || `${title}.${(m.mime || "video/mp4").split("/")[1] || "mp4"}`;
  return sendDownload({ url: m.url, kind: m.kind, referer: m.referer || tab?.url, filename: name, size: m.size, mime: m.mime, pageTitle: tab?.title, playlist: m.playlist, format: m.format });
}

// ------------------------------------------------------------------ YouTube (downloaded by the app with yt-dlp)

function isYouTube(url) {
  try {
    return /(^|\.)(youtube|youtube-nocookie)\.com$/i.test(new URL(url).hostname);
  } catch {
    return false;
  }
}

// Runs in the page (MAIN world): the player knows every format of the current video,
// even though YouTube streams them through SABR without plain URLs.
function readYouTubePlayer(videoId) {
  const players = [...document.querySelectorAll(".html5-video-player")].filter((p) => typeof p.getPlayerResponse === "function");
  const p = players.find((x) => x.getVideoData?.().video_id === videoId) || players[0];
  const pr = p?.getPlayerResponse?.();
  const vd = pr?.videoDetails;
  if (!vd || (videoId && vd.videoId !== videoId)) return { videoId, title: document.title.replace(/ - YouTube$/, "") };
  const formats = (pr.streamingData?.adaptiveFormats || []).map((f) => ({
    itag: f.itag, mime: f.mimeType || "", height: f.height || 0, fps: f.fps || 0, quality: f.qualityLabel || "",
    size: +f.contentLength || 0, bitrate: f.averageBitrate || f.bitrate || 0, durMs: +f.approxDurationMs || 0,
  }));
  return { videoId: vd.videoId, title: vd.title, live: !!vd.isLive, formats };
}

const fmtMB = (b) => (b > 0 ? ` – ${b >= 1073741824 ? (b / 1073741824).toFixed(2) + " GB" : (b / 1048576).toFixed(1) + " MB"}` : "");

function buildYouTubeOptions(info) {
  const fmts = info.formats || [];
  const est = (f) => f.size || Math.round((f.bitrate * f.durMs) / 8000);
  const audios = fmts.filter((f) => f.mime.startsWith("audio/"));
  const m4a = audios.filter((f) => f.mime.startsWith("audio/mp4")).sort((a, b) => b.bitrate - a.bitrate)[0] || audios.sort((a, b) => b.bitrate - a.bitrate)[0];
  const audioSize = m4a ? est(m4a) : 0;
  const videos = fmts.filter((f) => f.mime.startsWith("video/") && f.height >= 144);
  const heights = [...new Set(videos.map((f) => f.height))].sort((a, b) => b - a);
  const options = [];
  if (!info.live) {
    for (const h of heights) {
      const at = videos.filter((f) => f.height === h);
      const avc = at.filter((f) => /avc1/.test(f.mime)).sort((a, b) => b.bitrate - a.bitrate)[0];
      const pick = avc || at.sort((a, b) => b.bitrate - a.bitrate)[0];
      // "1080p60" from YouTube (also right for vertical videos, whose height is larger).
      const q = at.map((f) => f.quality).filter(Boolean).sort((a, b) => b.length - a.length)[0] || `${h}p`;
      options.push({
        label: `MP4 ${q}${fmtMB(est(pick) + audioSize)}`,
        format: `bv*[height=${h}][vcodec^=avc1]+ba[ext=m4a]/bv*[height=${h}]+ba[ext=m4a]/bv*[height=${h}]+ba/b[height<=${h}]`,
        ext: "mp4", size: est(pick) + audioSize,
      });
    }
    if (m4a) {
      options.push({ label: `${chrome.i18n.getMessage("audioOnly")} M4A ${Math.round(m4a.bitrate / 1000)} kbps${fmtMB(audioSize)}`, format: "ba[ext=m4a]/ba", ext: "m4a", size: audioSize });
    }
  }
  if (!options.length) options.push({ label: chrome.i18n.getMessage("bestQuality"), format: "bv*+ba/b", ext: "mp4", size: 0 });
  return options;
}

async function youTubeOptions(tabId, frameId, videoId) {
  let info = { videoId };
  try {
    const [r] = await chrome.scripting.executeScript({ target: { tabId, frameIds: [frameId] }, world: "MAIN", func: readYouTubePlayer, args: [videoId] });
    if (r?.result) info = r.result;
  } catch (e) {
    lastError = String(e?.message || e);
  }
  return { info, options: info.videoId ? buildYouTubeOptions(info) : [] };
}

function downloadYouTube(info, opt, tab) {
  return sendDownload({
    url: `https://www.youtube.com/watch?v=${info.videoId}`, kind: "ytdlp", format: opt.format,
    filename: `${safeTitle(info.title || tab?.title)}.${opt.ext}`, size: opt.size, referer: tab?.url, pageTitle: info.title || tab?.title,
  });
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
      chrome.tabs.get(msg.tabId ?? tab?.id).then((t) => downloadMedia(msg.item, t)).then((ok) => reply({ ok }));
      return true;
    case "hlsParsed": {
      // A media playlist as the page's player decoded it (encrypted/obfuscated playlists).
      const i = msg.info || {};
      if (!tab || !i.playlist || i.live || isAd(i.url) || isAd(i.firstSegment || "")) break;
      const list = media.get(tab.id) || [];
      const same = list.find((m) => m.key === i.url || (m.kind === "hls" && m.url === i.url) || (i.firstSegment && m.firstSegment === i.firstSegment));
      if (same) {
        same.playlist = i.playlist;
        same.height = same.height || i.height;
        same.duration = i.duration;
        break;
      }
      addMedia(tab.id, {
        url: i.url, key: i.url, kind: "hls", mime: "application/vnd.apple.mpegurl", size: 0, time: Date.now(),
        playlist: i.playlist, height: i.height, duration: i.duration, referer: msg.frameUrl, player: true, firstSegment: i.firstSegment,
      });
      break;
    }
    case "mediaMenu": {
      const list = media.get(tab?.id) || [];
      reply({ choices: mediaChoices(list).slice(0, 15), srcIsAd: !!msg.src && isAd(msg.src) });
      break;
    }
    case "ytdlpPage": {
      // Any page yt-dlp knows (Facebook, TikTok, X, Vimeo...): best video + audio.
      const page = tab?.url || msg.url;
      sendDownload({ url: page, kind: "ytdlp", format: "bv*+ba/b", filename: `${safeTitle(tab?.title)}.mp4`, referer: page, pageTitle: tab?.title }).then((ok) => reply({ ok }));
      return true;
    }
    case "ytOptions":
      youTubeOptions(tab.id, sender.frameId || 0, msg.videoId).then(({ info, options }) => reply({ info, options }));
      return true;
    case "ytDownload":
      downloadYouTube(msg.info, msg.option, tab).then((ok) => reply({ ok }));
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
