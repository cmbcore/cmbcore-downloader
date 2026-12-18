// CMBCore Downloader Integration – content script.
(() => {
  // One live copy per page. A copy left behind by a reloaded extension reports dead.
  const alive = () => { try { return !!chrome.runtime?.id; } catch { return false; } };
  if (window.__cmbcore?.alive?.()) return;
  window.__cmbcore = { alive };

  // After the extension is reloaded or updated, scripts already injected in open tabs
  // lose their connection: chrome.runtime.sendMessage then throws "Extension context
  // invalidated" synchronously (a .catch() does not see it). Every call goes through
  // send(), and an orphaned script removes its UI and listeners.
  let teardown = () => {};
  async function send(message) {
    if (!alive()) { teardown(); return null; }
    try {
      return await chrome.runtime.sendMessage(message);
    } catch (e) {
      if (!alive() || /context invalidated/i.test(String(e?.message))) teardown();
      return null;
    }
  }

  // Playlists the page's player parsed (player-hook.js, main world).
  const onPlayerHls = (e) => {
    try { send({ type: "hlsParsed", info: JSON.parse(e.detail), frameUrl: location.href }); } catch {}
  };
  document.addEventListener("cmbcore-hls", onPlayerHls);
  document.dispatchEvent(new CustomEvent("cmbcore-hls-pull"));

  // Alt + click lets the browser handle the download itself.
  const onMouseDown = (e) => { if (e.altKey) send({ type: "skip" }); };
  document.addEventListener("mousedown", onMouseDown, true);

  const msg = (k) => { try { return chrome.i18n.getMessage(k); } catch { return ""; } };
  const isYouTube = /(^|\.)(youtube|youtube-nocookie)\.com$/i.test(location.hostname);
  let btn = null, menu = null, current = null, hidden = new WeakSet(), hideTimer = null;
  let showButton = false, showCheckedAt = 0, lastMove = 0;
  const ICON = '<svg viewBox="0 0 16 16"><path d="M6 1h4v6h3l-5 6-5-6h3z" fill="#fff"/><rect x="2" y="14" width="12" height="1.6" fill="#9ef09e"/></svg>';

  // Video of the current YouTube page: watch, shorts, embed and live URLs.
  function youTubeId() {
    const u = new URL(location.href);
    const v = u.searchParams.get("v");
    if (v) return v;
    const m = /^\/(?:shorts|embed|live|v)\/([\w-]{6,})/.exec(u.pathname);
    return m ? m[1] : null;
  }

  // The UI goes into the fullscreen element when there is one, so it stays visible.
  const host = () => document.fullscreenElement || document.documentElement;

  function ensureButton() {
    if (!btn) {
      btn = document.createElement("div");
      btn.className = "cmbcore-vbtn";
      btn.innerHTML = `${ICON}<span>${msg("btnVideo")}</span><span class="x" title="${msg("hide")}">✕</span>`;
      btn.addEventListener("mouseenter", () => clearTimeout(hideTimer));
      btn.addEventListener("mouseleave", scheduleHide);
      btn.addEventListener("click", onButtonClick, true);
    }
    if (btn.parentNode !== host()) host().appendChild(btn);
    return btn;
  }

  function place(anchor) {
    const r = anchor.getBoundingClientRect();
    if (r.width < 200 || r.height < 110) return false;
    const b = ensureButton();
    b.style.display = "flex";
    b.style.top = `${Math.max(0, r.top) + 8}px`;
    b.style.left = `${Math.min(r.right, window.innerWidth) - b.offsetWidth - 8}px`;
    return true;
  }

  function scheduleHide() {
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => { if (btn) btn.style.display = "none"; }, 2500);
  }

  function closeMenu() {
    if (menu) menu.remove();
    menu = null;
  }

  function openMenu(title, entries) {
    closeMenu();
    menu = document.createElement("div");
    menu.className = "cmbcore-menu";
    const r = btn.getBoundingClientRect();
    menu.style.top = `${r.bottom + 2}px`;
    menu.style.left = `${Math.max(4, r.right - 360)}px`;
    const hdr = document.createElement("div");
    hdr.className = "hdr";
    hdr.textContent = title;
    menu.appendChild(hdr);
    for (const { text, tip, run } of entries) {
      const d = document.createElement("div");
      d.textContent = text;
      if (tip) d.title = tip;
      d.onclick = (e) => { e.stopPropagation(); closeMenu(); run(); };
      menu.appendChild(d);
    }
    host().appendChild(menu);
    setTimeout(() => document.addEventListener("click", closeMenu, { once: true }), 0);
  }

  const checkOk = (res) => { if (res && res.ok === false) alert(msg("appNotConnected")); };

  async function onYouTubeClick() {
    const { info, options } = (await send({ type: "ytOptions", videoId: youTubeId() })) || {};
    if (!options?.length) return alive() && alert(msg("noStream"));
    openMenu(msg("pickQuality"), options.map((o) => ({
      text: o.label,
      run: async () => checkOk(await send({ type: "ytDownload", info, option: o })),
    })));
  }

  async function onButtonClick(e) {
    e.preventDefault();
    e.stopPropagation();
    if (e.target.classList.contains("x")) {
      if (current) hidden.add(current);
      btn.style.display = "none";
      return;
    }
    if (isYouTube && youTubeId()) return onYouTubeClick();
    // The <video> address itself, when it is a plain file (and not a commercial).
    const src = current && (current.currentSrc || current.src);
    const res = await send({ type: "mediaMenu", src, duration: current?.duration || 0 });
    if (!res) return;
    const { choices, srcIsAd, declared } = res;
    const entries = choices.map(({ label, item }) => {
      let name = "";
      try { name = decodeURIComponent(new URL(item.url).pathname.split("/").pop()); } catch {}
      return { text: name && item.kind === "file" ? `${label} – ${name}` : label, tip: item.url, run: () => download(item) };
    });
    if (src && !srcIsAd && /^https?:/i.test(src) && !choices.some((c) => c.item.url === src)) {
      // Below what the page declares: the player may still be showing a commercial.
      entries[declared ? "push" : "unshift"]({ text: `${msg("thisVideo")} – ${src.split("?")[0].split("/").pop()}`, tip: src, run: () => download({ url: src, direct: true }) });
    }
    // Fallback for sites whose player hides its streams: let yt-dlp read the page.
    entries.push({ text: msg("viaYtdlp"), run: async () => checkOk(await send({ type: "ytdlpPage", url: location.href })) });
    openMenu(msg(entries.length > 1 ? "pickStream" : "noStreamYtdlp"), entries);
  }

  async function download(item) {
    checkOk(item.direct ? await send({ type: "downloadUrl", url: item.url }) : await send({ type: "downloadMedia", item }));
  }

  const inside = (r, e) => r.width >= 200 && r.height >= 110 && e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;

  // The box a video is shown in. Players cover the <video> with their own controls, and
  // YouTube even moves it off screen until playback starts, so use the player around it.
  function frameOf(v) {
    const yt = v.closest(".html5-video-player");
    if (yt) return yt;
    const vr = v.getBoundingClientRect();
    if (vr.width >= 200 && vr.height >= 110 && vr.bottom > 0 && vr.top < innerHeight) return v;
    let el = v.parentElement;
    for (let i = 0; el && i < 4; i++, el = el.parentElement) {
      const r = el.getBoundingClientRect();
      if (r.width >= 200 && r.height >= 110 && r.width <= innerWidth && r.height <= innerHeight * 1.2) return el;
    }
    return v;
  }

  /// The video under the pointer and the box to put the button on, or null.
  function videoAt(e) {
    const direct = e.target.closest && e.target.closest("video");
    if (direct) return { v: direct, anchor: frameOf(direct) };
    for (const v of document.querySelectorAll("video")) {
      const anchor = frameOf(v);
      if (inside(anchor.getBoundingClientRect(), e)) return { v, anchor };
    }
    return null;
  }

  async function buttonAllowed() {
    if (Date.now() - showCheckedAt > 3000) {
      showCheckedAt = Date.now();
      const res = await send({ type: "getMedia" });
      showButton = !!res?.showButton;
    }
    return showButton;
  }

  const onMouseMove = async (e) => {
    if (Date.now() - lastMove < 250) return;
    lastMove = Date.now();
    if (btn && (e.target === btn || btn.contains(e.target))) return;
    const hit = videoAt(e);
    if (!hit || hidden.has(hit.v)) return;
    const v = hit.v;
    // On YouTube only real video pages (not feed previews) get the button.
    if (isYouTube && !youTubeId()) return;
    if (!(await buttonAllowed())) return;
    current = v;
    clearTimeout(hideTimer);
    if (place(hit.anchor)) scheduleHide();
  };
  const onScroll = () => { if (btn) btn.style.display = "none"; closeMenu(); };

  document.addEventListener("mousemove", onMouseMove, { capture: true, passive: true });
  window.addEventListener("scroll", onScroll, { passive: true });
  document.addEventListener("fullscreenchange", onScroll);

  teardown = () => {
    teardown = () => {};
    document.removeEventListener("mousedown", onMouseDown, true);
    document.removeEventListener("cmbcore-hls", onPlayerHls);
    document.removeEventListener("mousemove", onMouseMove, { capture: true });
    window.removeEventListener("scroll", onScroll);
    document.removeEventListener("fullscreenchange", onScroll);
    clearTimeout(hideTimer);
    closeMenu();
    if (btn) btn.remove();
    btn = null;
    // Let the script of the reloaded extension take over this page.
    if (window.__cmbcore?.alive === alive) window.__cmbcore = null;
  };
})();
