// CMBCore Downloader Integration – runs in the page (MAIN world) at document_start.
//
// Many video sites encrypt or obfuscate the playlist they serve and let their own code
// decode it before giving it to hls.js, so the address seen on the network is useless.
// Like IDM reading what the player actually plays, this hooks hls.js and reports every
// media playlist the player has parsed (segment addresses, durations, keys), rebuilt as
// a plain m3u8, to the content script.
(() => {
  if (window.__cmbcoreHook) return;
  window.__cmbcoreHook = true;

  const sent = new Set();
  // Kept so that a content script loading later (document_idle) still gets them.
  const reports = [];
  const emit = (detail) => {
    reports.push(detail);
    document.dispatchEvent(new CustomEvent("cmbcore-hls", { detail }));
  };
  document.addEventListener("cmbcore-hls-pull", () => reports.forEach((detail) => document.dispatchEvent(new CustomEvent("cmbcore-hls", { detail }))));

  function toM3u8(details) {
    const frags = details.fragments || [];
    const lines = ["#EXTM3U", "#EXT-X-VERSION:6", `#EXT-X-TARGETDURATION:${Math.ceil(details.targetduration || 10)}`, `#EXT-X-MEDIA-SEQUENCE:${frags[0]?.sn ?? 0}`];
    let cc = frags[0]?.cc ?? 0, key = "", map = "";
    for (const f of frags) {
      if (f.cc !== cc) { lines.push("#EXT-X-DISCONTINUITY"); cc = f.cc; }
      const init = f.initSegment?.url;
      if (init && init !== map) { lines.push(`#EXT-X-MAP:URI="${init}"`); map = init; }
      // hls.js 1.x keeps the key in decryptdata (or levelkeys); only AES-128 can be downloaded.
      const d = f.decryptdata || (f.levelkeys && Object.values(f.levelkeys)[0]);
      let k = "#EXT-X-KEY:METHOD=NONE";
      if (d && d.method && d.method !== "NONE" && d.uri) {
        if (d.method !== "AES-128") return null; // DRM / SAMPLE-AES: not downloadable
        const iv = d.iv ? `,IV=0x${Array.from(d.iv, (b) => b.toString(16).padStart(2, "0")).join("")}` : "";
        k = `#EXT-X-KEY:METHOD=AES-128,URI="${d.uri}"${iv}`;
      }
      if (k !== key && !(key === "" && k.endsWith("NONE"))) { lines.push(k); key = k; }
      lines.push(`#EXTINF:${(+f.duration || 0).toFixed(3)},`, f.url);
    }
    if (!details.live) lines.push("#EXT-X-ENDLIST");
    return lines.join("\n") + "\n";
  }

  function report(hls, data) {
    try {
      const details = data.details;
      if (!details?.fragments?.length) return;
      const id = `${details.url}|${details.fragments.length}|${details.fragments[0].url}`;
      if (sent.has(id)) return;
      const playlist = toM3u8(details);
      if (!playlist) return;
      sent.add(id);
      const level = hls.levels?.[data.level] || {};
      emit(JSON.stringify({
        url: details.url, playlist, live: !!details.live,
        duration: details.totalduration || 0,
        height: level.height || 0, width: level.width || 0, bitrate: level.bitrate || 0,
        firstSegment: details.fragments[0].url,
      }));
    } catch {}
  }

  function watch(hls, H) {
    if (!hls || Object.prototype.hasOwnProperty.call(hls, "__cmbcoreWatched")) return;
    try {
      Object.defineProperty(hls, "__cmbcoreWatched", { value: true });
      const ev = (H && H.Events) || hls.constructor?.Events;
      hls.on(ev?.LEVEL_LOADED || "hlsLevelLoaded", (_, data) => report(hls, data));
    } catch {}
  }

  // Patch the class as soon as the page defines it: every instance is caught before it
  // loads anything, whatever variable the site keeps it in.
  function patch(H) {
    if (typeof H !== "function" || !H.prototype || Object.prototype.hasOwnProperty.call(H.prototype, "__cmbcorePatched")) return H;
    try {
      Object.defineProperty(H.prototype, "__cmbcorePatched", { value: true });
      for (const name of ["loadSource", "attachMedia", "startLoad"]) {
        const orig = H.prototype[name];
        if (typeof orig !== "function") continue;
        H.prototype[name] = function () {
          watch(this, H);
          return orig.apply(this, arguments);
        };
      }
    } catch {}
    return H;
  }

  // Players that build the decoded playlist themselves and load it from a blob: URL
  // (video.js, Plyr, custom hls.js loaders). Only playlists with absolute segment
  // addresses are usable outside the page.
  try {
    const create = URL.createObjectURL;
    URL.createObjectURL = function (obj) {
      const url = create.apply(this, arguments);
      try {
        if (obj instanceof Blob && obj.size > 0 && obj.size < 8e6 && (/mpegurl/i.test(obj.type) || /^(text\/|application\/octet|$)/i.test(obj.type))) {
          obj.slice(0, 7).text().then((head) => {
            if (head !== "#EXTM3U") return;
            obj.text().then((text) => {
              if (text.includes("#EXT-X-STREAM-INF") || text.includes("#EXT-X-ENDLIST") === false) return;
              const segs = text.split(/\r?\n/).filter((l) => l && !l.startsWith("#"));
              if (!segs.length || !segs.every((l) => /^https?:\/\//i.test(l))) return;
              const duration = [...text.matchAll(/#EXTINF:([\d.]+)/g)].reduce((a, m) => a + +m[1], 0);
              if (sent.has(url)) return;
              sent.add(url);
              emit(JSON.stringify({ url: location.href + "#cmbcore-blob-" + sent.size, playlist: text, live: false, duration, height: 0, width: 0, bitrate: 0, firstSegment: segs[0] }));
            });
          });
        }
      } catch {}
      return url;
    };
  } catch {}

  try {
    let current = patch(window.Hls);
    Object.defineProperty(window, "Hls", {
      configurable: true,
      enumerable: true,
      get: () => current,
      set: (v) => { current = patch(v); },
    });
  } catch {}
})();
