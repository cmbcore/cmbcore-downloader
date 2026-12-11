// CMBCore Downloader Integration – content script.
(() => {
  if (window.__cmbcore) return;
  window.__cmbcore = true;

  // Alt + click lets the browser handle the download itself.
  document.addEventListener("mousedown", (e) => { if (e.altKey) chrome.runtime.sendMessage({ type: "skip" }).catch(() => {}); }, true);

  let btn = null, menu = null, current = null, hidden = new WeakSet(), hideTimer = null;
  const ICON = '<svg viewBox="0 0 16 16"><path d="M6 1h4v6h3l-5 6-5-6h3z" fill="#fff"/><rect x="2" y="14" width="12" height="1.6" fill="#9ef09e"/></svg>';

  function ensureButton() {
    if (btn) return btn;
    btn = document.createElement("div");
    btn.className = "cmbcore-vbtn";
    btn.innerHTML = `${ICON}<span>Tải video này</span><span class="x" title="Ẩn">✕</span>`;
    btn.addEventListener("mouseenter", () => clearTimeout(hideTimer));
    btn.addEventListener("mouseleave", scheduleHide);
    btn.addEventListener("click", onButtonClick, true);
    document.documentElement.appendChild(btn);
    return btn;
  }

  function place(video) {
    const r = video.getBoundingClientRect();
    if (r.width < 200 || r.height < 110) return false;
    const b = ensureButton();
    b.style.display = "flex";
    b.style.top = `${window.scrollY + r.top + 8}px`;
    b.style.left = `${window.scrollX + r.right - b.offsetWidth - 8}px`;
    return true;
  }

  function scheduleHide() {
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => { if (btn) btn.style.display = "none"; }, 1800);
  }

  function closeMenu() {
    if (menu) menu.remove();
    menu = null;
  }

  async function onButtonClick(e) {
    e.preventDefault();
    e.stopPropagation();
    if (e.target.classList.contains("x")) {
      if (current) hidden.add(current);
      btn.style.display = "none";
      return;
    }
    const { list } = await chrome.runtime.sendMessage({ type: "getMedia" });
    const items = [...list];
    const src = current && (current.currentSrc || current.src);
    if (src && /^https?:/i.test(src) && !items.some((i) => i.url === src)) items.unshift({ url: src, kind: "file", direct: true });
    const usable = items;
    if (!usable.length) {
      alert("CMBCore Downloader: chưa phát hiện được luồng video. Hãy phát video vài giây rồi thử lại.\n(Video có DRM không thể tải.)");
      return;
    }
    if (usable.length === 1) return download(usable[0]);
    closeMenu();
    menu = document.createElement("div");
    menu.className = "cmbcore-menu";
    const r = btn.getBoundingClientRect();
    menu.style.top = `${window.scrollY + r.bottom + 2}px`;
    menu.style.left = `${Math.max(4, window.scrollX + r.right - 360)}px`;
    menu.innerHTML = `<div class="hdr">Chọn luồng để tải bằng CMBCore</div>`;
    for (const it of usable) {
      const d = document.createElement("div");
      const label = it.kind === "hls" ? "HLS (m3u8)" : it.kind === "dash" ? "DASH (mpd)" : (it.mime || "video").toUpperCase();
      const size = it.size ? ` – ${(it.size / 1048576).toFixed(1)} MB` : "";
      let name = it.url;
      try { name = decodeURIComponent(new URL(it.url).pathname.split("/").pop()) || it.url; } catch {}
      d.textContent = `${label}${size} – ${name}`;
      d.title = it.url;
      d.onclick = () => { closeMenu(); download(it); };
      menu.appendChild(d);
    }
    document.documentElement.appendChild(menu);
    setTimeout(() => document.addEventListener("click", closeMenu, { once: true }), 0);
  }

  async function download(item) {
    const res = item.direct
      ? await chrome.runtime.sendMessage({ type: "downloadUrl", url: item.url })
      : await chrome.runtime.sendMessage({ type: "downloadMedia", item });
    if (res && res.ok === false) alert("CMBCore Downloader chưa kết nối. Hãy mở ứng dụng CMBCore Downloader.");
  }

  document.addEventListener("mouseover", async (e) => {
    const v = e.target.closest && e.target.closest("video");
    if (!v || hidden.has(v)) return;
    const { showButton } = (await chrome.runtime.sendMessage({ type: "getMedia" }).catch(() => ({}))) || {};
    if (!showButton) return;
    current = v;
    clearTimeout(hideTimer);
    if (place(v)) scheduleHide();
  }, true);

  window.addEventListener("scroll", () => { if (btn) btn.style.display = "none"; closeMenu(); }, { passive: true });
})();
