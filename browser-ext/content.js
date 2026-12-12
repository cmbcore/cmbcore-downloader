// CMBCore Downloader Integration – content script.
(() => {
  if (window.__cmbcore) return;
  window.__cmbcore = true;

  // Alt + click lets the browser handle the download itself.
  document.addEventListener("mousedown", (e) => { if (e.altKey) chrome.runtime.sendMessage({ type: "skip" }).catch(() => {}); }, true);

  const msg = (k) => chrome.i18n.getMessage(k);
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

  function place(video) {
    const r = video.getBoundingClientRect();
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
    const { info, options } = await chrome.runtime.sendMessage({ type: "ytOptions", videoId: youTubeId() });
    if (!options?.length) return alert(msg("noStream"));
    openMenu(msg("pickQuality"), options.map((o) => ({
      text: o.label,
      run: async () => checkOk(await chrome.runtime.sendMessage({ type: "ytDownload", info, option: o })),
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
    const { choices } = await chrome.runtime.sendMessage({ type: "mediaMenu" });
    const entries = choices.map(({ label, item }) => {
      let name = "";
      try { name = decodeURIComponent(new URL(item.url).pathname.split("/").pop()); } catch {}
      return { text: name && item.kind === "file" ? `${label} – ${name}` : label, tip: item.url, run: () => download(item) };
    });
    // The <video> address itself, when it is a plain file.
    const src = current && (current.currentSrc || current.src);
    if (src && /^https?:/i.test(src) && !choices.some((c) => c.item.url === src)) {
      entries.unshift({ text: `${msg("thisVideo")} – ${src.split("?")[0].split("/").pop()}`, tip: src, run: () => download({ url: src, direct: true }) });
    }
    // Fallback for sites whose player hides its streams: let yt-dlp read the page.
    entries.push({ text: msg("viaYtdlp"), run: async () => checkOk(await chrome.runtime.sendMessage({ type: "ytdlpPage", url: location.href })) });
    openMenu(msg(entries.length > 1 ? "pickStream" : "noStreamYtdlp"), entries);
  }

  async function download(item) {
    checkOk(item.direct
      ? await chrome.runtime.sendMessage({ type: "downloadUrl", url: item.url })
      : await chrome.runtime.sendMessage({ type: "downloadMedia", item }));
  }

  // The video under the pointer. Players such as YouTube's cover the <video> with
  // their own controls, so the event target alone is not enough.
  function videoAt(e) {
    const direct = e.target.closest && e.target.closest("video");
    if (direct) return direct;
    for (const v of document.querySelectorAll("video")) {
      const r = v.getBoundingClientRect();
      if (r.width >= 200 && e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom) return v;
    }
    return null;
  }

  async function buttonAllowed() {
    if (Date.now() - showCheckedAt > 3000) {
      showCheckedAt = Date.now();
      const res = await chrome.runtime.sendMessage({ type: "getMedia" }).catch(() => null);
      showButton = !!res?.showButton;
    }
    return showButton;
  }

  document.addEventListener("mousemove", async (e) => {
    if (Date.now() - lastMove < 250) return;
    lastMove = Date.now();
    if (btn && (e.target === btn || btn.contains(e.target))) return;
    const v = videoAt(e);
    if (!v || hidden.has(v)) return;
    // On YouTube only real video pages (not feed previews) get the button.
    if (isYouTube && !youTubeId()) return;
    if (!(await buttonAllowed())) return;
    current = v;
    clearTimeout(hideTimer);
    if (place(v)) scheduleHide();
  }, { capture: true, passive: true });

  window.addEventListener("scroll", () => { if (btn) btn.style.display = "none"; closeMenu(); }, { passive: true });
  document.addEventListener("fullscreenchange", () => { if (btn) btn.style.display = "none"; closeMenu(); });
})();
