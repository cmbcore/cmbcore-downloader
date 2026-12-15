// CMBCore Downloader – helpers shared by every window.
const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args || {});
const listen = (ev, cb) => T.event.listen(ev, (e) => cb(e.payload));
const ARGS = window.__ARGS__ || {};
const $ = (s, root = document) => root.querySelector(s);
const $$ = (s, root = document) => Array.from(root.querySelectorAll(s));
const thisWindow = () => T.window.getCurrentWindow();
const closeSelf = () => thisWindow().close();

// ------------------------------------------------------------------ i18n
// Keys are the Vietnamese source strings; window.__I18N__ (injected by the app, or
// stashed in sessionStorage when the language changes) maps them to the UI language.
const I18N = (() => {
  try { const s = sessionStorage.getItem("i18n"); if (s) return JSON.parse(s); } catch {}
  return window.__I18N__ || {};
})();
const LANG = (() => { try { return sessionStorage.getItem("lang") || window.__LANG__ || "vi"; } catch { return window.__LANG__ || "vi"; } })();
const VI_CHARS = /[àáạảãâầấậẩẫăằắặẳẵèéẹẻẽêềếệểễìíịỉĩòóọỏõôồốộổỗơờớợởỡùúụủũưừứựửữỳýỵỷỹđÀÁẠẢÃÂẦẤẬẨẪĂẰẮẶẲẴÈÉẸẺẼÊỀẾỆỂỄÌÍỊỈĨÒÓỌỎÕÔỒỐỘỔỖƠỜỚỢỞỠÙÚỤỦŨƯỪỨỰỬỮỲÝỴỶỸĐ]/;
const I18N_PATTERNS = Object.keys(I18N)
  .filter((k) => /\{\d\}/.test(k))
  .map((k) => {
    const order = [];
    const re = new RegExp("^" + k.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replace(/\\\{(\d)\\\}/g, (m, d) => { order.push(+d); return "(.+?)"; }) + "$", "s");
    return { re, key: k, order };
  });

/** Translate `key` and fill {0}, {1}... with `args`. */
function tr(key, ...args) {
  const s = I18N[key] ?? key;
  return args.length ? s.replace(/\{(\d)\}/g, (m, i) => (args[i] !== undefined ? args[i] : m)) : s;
}

/** Translate an already formatted string (exact entry, else a {n} pattern). */
function trAny(s) {
  if (!s || LANG === "vi") return s;
  if (I18N[s] !== undefined) return I18N[s];
  if (!VI_CHARS.test(s)) return s;
  for (const p of I18N_PATTERNS) {
    const m = p.re.exec(s);
    if (m) {
      const args = [];
      p.order.forEach((d, i) => (args[d] = trAny(m[i + 1])));
      return tr(p.key, ...args);
    }
  }
  return s;
}

function translateTextNode(n) {
  const raw = n.nodeValue;
  const core = raw.trim();
  if (!core) return;
  const out = trAny(core);
  if (out !== core) n.nodeValue = raw.replace(core, out);
}
const htmlKey = (el) => el.innerHTML.replace(/\s+/g, " ").trim();
function translateHtml(el) {
  const v = I18N[htmlKey(el)];
  if (v !== undefined) el.innerHTML = v;
  el.setAttribute("data-i18n-done", "");
}
function translateTree(root) {
  if (LANG === "vi" || !root) return;
  if (root.nodeType === 3) return translateTextNode(root);
  if (root.nodeType !== 1) return;
  if (root.hasAttribute("data-i18n") && !root.hasAttribute("data-i18n-done")) return translateHtml(root);
  root.querySelectorAll("[data-i18n]:not([data-i18n-done])").forEach(translateHtml);
  if (root.closest && root.closest("[data-no-i18n]")) return;
  const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT, {
    acceptNode: (n) => (n.nodeType === 1 && (n.hasAttribute("data-no-i18n") || n.hasAttribute("data-i18n") || n.tagName === "SCRIPT" || n.tagName === "STYLE") ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
  });
  for (let n = root; n; n = w.nextNode()) {
    if (n.nodeType === 3) translateTextNode(n);
    else for (const a of ["title", "placeholder", "aria-label"]) {
      const v = n.getAttribute(a);
      if (v) { const tv = trAny(v); if (tv !== v) n.setAttribute(a, tv); }
    }
  }
}
if (LANG !== "vi") {
  document.documentElement.lang = LANG;
  const _alert = window.alert.bind(window), _confirm = window.confirm.bind(window), _prompt = window.prompt.bind(window);
  window.alert = (m) => _alert(trAny(String(m)));
  window.confirm = (m) => _confirm(trAny(String(m)));
  window.prompt = (m, d) => _prompt(trAny(String(m)), d);
  const translateTitle = () => { const tt = trAny(document.title); if (tt !== document.title) document.title = tt; };
  const start = () => {
    translateTitle();
    translateTree(document.body);
    new MutationObserver((list) => {
      for (const m of list) {
        if (m.type === "characterData") translateTextNode(m.target);
        else if (m.type === "attributes") translateTree(m.target);
        else m.addedNodes.forEach(translateTree);
      }
    }).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ["title", "placeholder"] });
    new MutationObserver(translateTitle).observe(document.querySelector("title") || document.head, { childList: true, subtree: true, characterData: true });
  };
  document.readyState === "loading" ? document.addEventListener("DOMContentLoaded", start) : start();
}

/** Reload this window in a new language (dictionary fetched from the app). */
async function switchLanguage(lang) {
  if (lang === LANG) return;
  const dict = await invoke("get_locale", { lang });
  try { sessionStorage.setItem("i18n", JSON.stringify(dict)); sessionStorage.setItem("lang", lang); } catch {}
  location.reload();
}

function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

function fmtSize(b) {
  if (b == null || isNaN(b)) return "";
  if (b < 1024) return tr("{0} Byte", b);
  const u = ["KB", "MB", "GB", "TB"];
  let i = -1;
  do { b /= 1024; i++; } while (b >= 1024 && i < u.length - 1);
  return `${b.toFixed(2)} ${u[i]}`;
}
const fmtSpeed = (bps) => (bps > 0 ? tr("{0}/giây", fmtSize(Math.round(bps))) : "");

function fmtTime(sec) {
  if (sec == null || !isFinite(sec) || sec < 0) return "";
  sec = Math.round(sec);
  const d = Math.floor(sec / 86400), h = Math.floor((sec % 86400) / 3600), m = Math.floor((sec % 3600) / 60), s = sec % 60;
  if (d) return tr("{0} ngày {1} giờ", d, h);
  if (h) return tr("{0} giờ {1} phút", h, m);
  if (m) return tr("{0} phút {1} giây", m, s);
  return tr("{0} giây", s);
}

function fmtDate(ms) {
  if (!ms) return "";
  const d = new Date(ms), p = (n) => String(n).padStart(2, "0");
  return `${p(d.getDate())}/${p(d.getMonth() + 1)}/${d.getFullYear()} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function percentOf(t) {
  if (t.status === "completed") return 100;
  if (t.kind === "hls" && t.hlsTotal) return (t.hlsDone / t.hlsTotal) * 100;
  if (!t.size) return null;
  return Math.min(100, (t.downloaded / t.size) * 100);
}

function etaOf(t) {
  if (t.status !== "downloading" || !t.speed || !t.size) return null;
  return (t.size - t.downloaded) / t.speed;
}

/// Stage of a yt-dlp download ("extracting", "wait:6", "video:1/2", "merging", "ffmpeg:42"...), or "".
function stageText(t) {
  const n = t.note || "";
  const [k, v = ""] = n.split(":");
  const [a, b] = v.split("/");
  switch (k) {
    case "extracting": return tr("Đang lấy thông tin video...");
    case "wait": return tr("Trang web yêu cầu chờ {0} giây...", v);
    case "video": return tr("Đang tải hình ({0}/{1})...", a, b);
    case "audio": return tr("Đang tải âm thanh ({0}/{1})...", a, b);
    case "stream": return tr("Đang tải luồng {0}/{1}...", a, b);
    case "merging": return tr("Đang ghép hình và âm thanh...");
    case "ffmpeg": return v ? tr("Đang tải ffmpeg ({0}%)...", v) : tr("Đang tải ffmpeg...");
  }
  return "";
}

function statusText(task) {
  const pct = percentOf(task);
  switch (task.status) {
    case "completed": return tr("Hoàn tất");
    case "connecting": return stageText(task) || tr("Đang kết nối...");
    case "assembling": return stageText(task) || tr("Đang ghép file...");
    case "error": return task.linkExpired ? tr("Link hết hạn") : tr("Lỗi");
    case "downloading":
      return pct != null ? `${pct.toFixed(2)}%` : task.downloaded ? fmtSize(task.downloaded) : tr("Đang tải...");
    case "paused":
      return pct != null && task.downloaded ? `${pct.toFixed(2)}%` : tr("Đã dừng");
    default:
      return task.downloaded && pct != null ? `${pct.toFixed(2)}%` : "";
  }
}

const CAT_COLORS = { Compressed: "#e0a800", Documents: "#2b6cd4", Music: "#c2185b", Programs: "#6d4c41", Video: "#7b1fa2", General: "#607d8b" };
const CAT_NAMES = { General: "Chung", Compressed: "Nén", Documents: "Tài liệu", Music: "Nhạc", Programs: "Chương trình", Video: "Video" };

function fileIcon(cat, status) {
  const c = CAT_COLORS[cat] || CAT_COLORS.General;
  const badge = status === "completed" ? `<circle cx="12" cy="12" r="3.6" fill="#2e9d34" stroke="#fff" stroke-width="1"/>`
    : status === "error" ? `<circle cx="12" cy="12" r="3.6" fill="#d32f2f" stroke="#fff" stroke-width="1"/>`
    : status === "downloading" || status === "connecting" ? `<path d="M12 8.5v6M9.5 12l2.5 2.6 2.5-2.6" stroke="#1e6fd9" stroke-width="1.6" fill="none"/>` : "";
  return `<svg class="icon" viewBox="0 0 16 16"><path d="M3 1.5h6.5l3.5 3.5v9.5H3z" fill="#fff" stroke="${c}"/><path d="M9.5 1.5V5H13" fill="none" stroke="${c}"/><rect x="4.5" y="6.5" width="5" height="3" fill="${c}"/>${badge}</svg>`;
}

function folderIcon(color = "#e8b33a") {
  return `<svg class="icon" viewBox="0 0 16 16"><path d="M1.5 3.5h4.5l1.5 1.5h7v8.5h-13z" fill="${color}" stroke="#a87b16"/></svg>`;
}

async function applyTheme(settings) {
  const s = settings || (await invoke("get_settings"));
  document.documentElement.dataset.theme = s.theme || "classic";
  return s;
}

// Theme and language follow settings changes in every window.
listen("dl", (ev) => {
  if (ev.type !== "settings") return;
  applyTheme(ev.settings);
  if (ev.settings.language && ev.settings.language !== LANG) switchLanguage(ev.settings.language);
});

// Dialog windows: Esc closes; no browser context menu outside text fields.
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && document.body.dataset.dialog !== undefined) closeSelf();
});
document.addEventListener("contextmenu", (e) => {
  if (!e.target.closest("input, textarea")) e.preventDefault();
});

function showError(e) {
  alert(typeof e === "string" ? e : e?.message || JSON.stringify(e));
}
