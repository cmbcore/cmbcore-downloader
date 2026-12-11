// CMBCore Downloader – helpers shared by every window.
const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args || {});
const listen = (ev, cb) => T.event.listen(ev, (e) => cb(e.payload));
const ARGS = window.__ARGS__ || {};
const $ = (s, root = document) => root.querySelector(s);
const $$ = (s, root = document) => Array.from(root.querySelectorAll(s));
const thisWindow = () => T.window.getCurrentWindow();
const closeSelf = () => thisWindow().close();

function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}

function fmtSize(b) {
  if (b == null || isNaN(b)) return "";
  if (b < 1024) return `${b} Byte`;
  const u = ["KB", "MB", "GB", "TB"];
  let i = -1;
  do { b /= 1024; i++; } while (b >= 1024 && i < u.length - 1);
  return `${b.toFixed(2)} ${u[i]}`;
}
const fmtSpeed = (bps) => (bps > 0 ? `${fmtSize(Math.round(bps))}/giây` : "");

function fmtTime(sec) {
  if (sec == null || !isFinite(sec) || sec < 0) return "";
  sec = Math.round(sec);
  const d = Math.floor(sec / 86400), h = Math.floor((sec % 86400) / 3600), m = Math.floor((sec % 3600) / 60), s = sec % 60;
  if (d) return `${d} ngày ${h} giờ`;
  if (h) return `${h} giờ ${m} phút`;
  if (m) return `${m} phút ${s} giây`;
  return `${s} giây`;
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

function statusText(t) {
  const pct = percentOf(t);
  switch (t.status) {
    case "completed": return "Hoàn tất";
    case "connecting": return "Đang kết nối...";
    case "assembling": return "Đang ghép file...";
    case "error": return t.linkExpired ? "Link hết hạn" : "Lỗi";
    case "downloading":
      return pct != null ? `${pct.toFixed(2)}%` : t.downloaded ? fmtSize(t.downloaded) : "Đang tải...";
    case "paused":
      return pct != null && t.downloaded ? `${pct.toFixed(2)}%` : "Đã dừng";
    default:
      return t.downloaded && pct != null ? `${pct.toFixed(2)}%` : "";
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

// Theme follows settings changes in every window.
listen("dl", (ev) => { if (ev.type === "settings") applyTheme(ev.settings); });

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
