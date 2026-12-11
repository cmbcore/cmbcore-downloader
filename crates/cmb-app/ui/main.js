// Main window: toolbar, categories tree, download list.

const tasks = new Map(); // id -> task
let order = []; // ids in list order (as added)
const selected = new Set();
let lastClicked = null;
let filter = "all";
let sort = JSON.parse(localStorage.getItem("sort") || "null") || { key: null, dir: 1 };
let findText = "";
let settings = {};
let runningQueues = new Set();
const queueRunning = () => runningQueues.size > 0;
const queueName = (id) => (settings.queues || []).find((q) => q.id === id)?.name || "Hàng đợi";
let hiddenCols = new Set(JSON.parse(localStorage.getItem("hiddenCols") || "[]"));
const shownCols = () => cols.filter((c) => !hiddenCols.has(c.key));
let refreshWaiting = null;

// ------------------------------------------------------------------ columns

const DEFAULT_COLS = [
  { key: "name", title: "Tên tập tin", w: 300 },
  { key: "q", title: "Q", w: 26 },
  { key: "size", title: "Kích thước", w: 90 },
  { key: "status", title: "Trạng thái", w: 110 },
  { key: "eta", title: "Thời gian còn lại", w: 115 },
  { key: "speed", title: "Tốc độ", w: 105 },
  { key: "last", title: "Lần thử cuối", w: 120 },
  { key: "desc", title: "Mô tả", w: 220 },
];
let cols = loadCols();

function loadCols() {
  try {
    const saved = JSON.parse(localStorage.getItem("cols") || "null");
    if (Array.isArray(saved) && saved.length === DEFAULT_COLS.length) {
      return DEFAULT_COLS.map((c) => ({ ...c, w: saved.find((s) => s.key === c.key)?.w || c.w }));
    }
  } catch {}
  return DEFAULT_COLS.map((c) => ({ ...c }));
}
const saveCols = () => localStorage.setItem("cols", JSON.stringify(cols.map(({ key, w }) => ({ key, w }))));

const CELL = {
  name: (t) => `${fileIcon(t.category, t.status)}${esc(t.fileName)}`,
  q: (t) => (t.queue ? `<span title="${esc(queueName(t.queue))}">≡</span>` : ""),
  size: (t) => (t.size ? fmtSize(t.size) : t.kind === "hls" && t.downloaded ? fmtSize(t.downloaded) : ""),
  status: (t) => {
    const s = esc(statusText(t));
    return t.status === "error" ? `<span class="status-err" title="${esc(t.error || "")}">${s}</span>` : s;
  },
  eta: (t) => fmtTime(etaOf(t)),
  speed: (t) => (t.status === "downloading" ? fmtSpeed(t.speed) : ""),
  last: (t) => fmtDate(t.lastTry || t.addedAt),
  desc: (t) => esc(t.description || ""),
};
const SORT_VALUE = {
  name: (t) => t.fileName.toLowerCase(),
  q: (t) => (t.queue ? 1 : 0),
  size: (t) => t.size || 0,
  status: (t) => (t.status === "completed" ? 101 : percentOf(t) ?? -1),
  eta: (t) => etaOf(t) ?? Infinity,
  speed: (t) => t.speed || 0,
  last: (t) => t.lastTry || t.addedAt || 0,
  desc: (t) => (t.description || "").toLowerCase(),
};
const NUM_COLS = new Set(["size", "speed"]);

function renderHead() {
  $("#cols").innerHTML = shownCols().map((c) => `<col style="width:${c.w}px">`).join("");
  $("#head").innerHTML = shownCols()
    .map((c) => {
      const arrow = sort.key === c.key ? `<span class="arrow">${sort.dir > 0 ? "▲" : "▼"}</span>` : "";
      return `<th data-key="${c.key}">${esc(c.title)}${arrow}<span class="rz"></span></th>`;
    })
    .join("");
  const total = shownCols().reduce((a, c) => a + c.w, 0);
  $("#grid").style.width = `${total}px`;
  $("#grid").style.minWidth = "100%";
}

// Right click on the header: choose visible columns.
$("#head").addEventListener("contextmenu", async (e) => {
  e.preventDefault();
  e.stopPropagation();
  const items = await Promise.all(
    cols.filter((c) => c.key !== "name").map((c) =>
      T.menu.CheckMenuItem.new({
        text: c.title, checked: !hiddenCols.has(c.key),
        action: () => {
          hiddenCols.has(c.key) ? hiddenCols.delete(c.key) : hiddenCols.add(c.key);
          localStorage.setItem("hiddenCols", JSON.stringify([...hiddenCols]));
          renderHead(); renderRows();
        },
      })
    )
  );
  const m = await T.menu.Menu.new({ items });
  m.popup();
});

$("#head").addEventListener("mousedown", (e) => {
  if (e.button !== 0) return;
  const th = e.target.closest("th");
  if (!th) return;
  const key = th.dataset.key;
  if (e.target.classList.contains("rz")) {
    e.preventDefault();
    const col = cols.find((c) => c.key === key);
    const startX = e.clientX, startW = col.w;
    const move = (ev) => {
      col.w = Math.max(24, startW + ev.clientX - startX);
      renderHead();
    };
    const up = () => {
      document.removeEventListener("mousemove", move);
      document.removeEventListener("mouseup", up);
      saveCols();
    };
    document.addEventListener("mousemove", move);
    document.addEventListener("mouseup", up);
    return;
  }
  sort = sort.key === key ? { key, dir: -sort.dir } : { key, dir: 1 };
  localStorage.setItem("sort", JSON.stringify(sort));
  renderHead();
  renderRows();
});

// ------------------------------------------------------------------ filtering

function inFilter(t) {
  if (findText) {
    const hay = `${t.fileName} ${t.url} ${t.description || ""}`.toLowerCase();
    if (!hay.includes(findText)) return false;
  }
  const [kind, cat] = filter.split(":");
  const catOk = !cat || t.category === cat;
  switch (kind) {
    case "all": return catOk;
    case "unfinished": return t.status !== "completed" && catOk;
    case "finished": return t.status === "completed" && catOk;
    case "queue": return cat ? t.queue === cat : !!t.queue;
    default: return true;
  }
}

function visibleIds() {
  let ids = order.filter((id) => tasks.has(id) && inFilter(tasks.get(id)));
  if (filter.startsWith("queue:") && !sort.key) {
    ids.sort((a, b) => tasks.get(a).queuePos - tasks.get(b).queuePos);
  } else if (sort.key) {
    const f = SORT_VALUE[sort.key];
    ids.sort((a, b) => {
      const va = f(tasks.get(a)), vb = f(tasks.get(b));
      return (va < vb ? -1 : va > vb ? 1 : 0) * sort.dir;
    });
  }
  return ids;
}

// ------------------------------------------------------------------ rows

function rowHtml(t) {
  const sel = selected.has(t.id) ? ' class="sel"' : "";
  return `<tr data-id="${t.id}"${sel}>${shownCols().map((c) => `<td class="${c.key}${NUM_COLS.has(c.key) ? " num" : ""}">${CELL[c.key](t)}</td>`).join("")}</tr>`;
}

function renderRows() {
  const ids = visibleIds();
  for (const id of [...selected]) if (!ids.includes(id)) selected.delete(id);
  $("#rows").innerHTML = ids.map((id) => rowHtml(tasks.get(id))).join("");
  $("#empty").style.display = ids.length ? "none" : "block";
  renderTree();
  updateToolbar();
  updateStatusbar();
}

function updateRow(id) {
  const t = tasks.get(id);
  const row = $(`#rows tr[data-id="${id}"]`);
  if (!t || !row) return;
  shownCols().forEach((c, i) => {
    const html = CELL[c.key](t);
    if (row.children[i] && row.children[i].innerHTML !== html) row.children[i].innerHTML = html;
  });
}

function setSelection(ids) {
  selected.clear();
  ids.forEach((id) => selected.add(id));
  $$("#rows tr").forEach((row) => row.classList.toggle("sel", selected.has(+row.dataset.id)));
  updateToolbar();
}

$("#rows").addEventListener("mousedown", (e) => {
  const row = e.target.closest("tr");
  if (!row) return;
  const id = +row.dataset.id;
  if (e.button === 2 && selected.has(id)) return; // keep multi-selection for context menu
  const ids = visibleIds();
  if (e.shiftKey && lastClicked != null) {
    const a = ids.indexOf(lastClicked), b = ids.indexOf(id);
    const [lo, hi] = a < b ? [a, b] : [b, a];
    setSelection(ids.slice(lo, hi + 1));
  } else if (e.ctrlKey) {
    selected.has(id) ? selected.delete(id) : selected.add(id);
    setSelection([...selected]);
    lastClicked = id;
  } else {
    setSelection([id]);
    lastClicked = id;
  }
});
$("#listWrap").addEventListener("mousedown", (e) => {
  if (!e.target.closest("tr") && !e.target.closest("thead") && e.button === 0) setSelection([]);
});
$("#rows").addEventListener("dblclick", (e) => {
  const row = e.target.closest("tr");
  if (row) openItem(+row.dataset.id);
});
$("#listWrap").addEventListener("contextmenu", (e) => {
  e.preventDefault();
  showContextMenu();
});

function openItem(id) {
  const t = tasks.get(id);
  if (!t) return;
  if (t.status === "error" && t.linkExpired) return invoke("open_window", { kind: "refresh", args: { id } });
  invoke("open_window", { kind: "progress", args: { id } });
}

// ------------------------------------------------------------------ tree

function renderTree() {
  const all = [...tasks.values()];
  const count = (f) => all.filter(f).length;
  const cats = (settings.categories || []).map((c) => c.name);
  const node = (key, label, n, depth, icon, twisty = "") =>
    `<div class="node${filter === key ? " sel" : ""}" data-key="${key}" style="padding-left:${4 + depth * 14}px"><span class="tw">${twisty}</span>${icon}${esc(label)}<span class="cnt">${n ? `(${n})` : ""}</span></div>`;
  let h = "";
  const group = (kind, label, pred, color) => {
    h += node(kind, label, count(pred), 0, folderIcon(color), "▾");
    for (const c of cats) h += node(`${kind}:${c}`, CAT_NAMES[c], count((t) => pred(t) && t.category === c), 1, fileIcon(c));
  };
  group("all", "Tất cả tải về", () => true, "#e8b33a");
  group("unfinished", "Chưa hoàn tất", (t) => t.status !== "completed", "#5c9bd6");
  group("finished", "Đã hoàn tất", (t) => t.status === "completed", "#4caf50");
  h += node("queue", "Hàng đợi", count((t) => !!t.queue), 0, folderIcon("#9c6ade"), "▾");
  for (const q of settings.queues || []) {
    h += node(`queue:${q.id}`, `${trAny(q.name)}${runningQueues.has(q.id) ? " " + tr("(đang chạy)") : ""}`, count((t) => t.queue === q.id), 1, folderIcon(runningQueues.has(q.id) ? "#43a047" : "#b39ddb"));
  }
  $("#tree").innerHTML = h;
}

$("#tree").addEventListener("mousedown", (e) => {
  const n = e.target.closest(".node");
  if (!n) return;
  filter = n.dataset.key;
  renderRows();
});
$("#catsClose").onclick = () => toggleCategories(false);
function toggleCategories(show) {
  const hide = show === undefined ? !$("#cats").classList.contains("hidden") : !show;
  $("#cats").classList.toggle("hidden", hide);
  localStorage.setItem("catsHidden", hide ? "1" : "");
}
if (localStorage.getItem("catsHidden")) $("#cats").classList.add("hidden");

$("#splitter").addEventListener("mousedown", (e) => {
  e.preventDefault();
  const startX = e.clientX, startW = $("#cats").offsetWidth;
  const move = (ev) => ($("#cats").style.width = `${Math.max(120, Math.min(480, startW + ev.clientX - startX))}px`);
  const up = () => {
    document.removeEventListener("mousemove", move);
    document.removeEventListener("mouseup", up);
    localStorage.setItem("catsW", $("#cats").style.width);
  };
  document.addEventListener("mousemove", move);
  document.addEventListener("mouseup", up);
});
if (localStorage.getItem("catsW")) $("#cats").style.width = localStorage.getItem("catsW");

// ------------------------------------------------------------------ toolbar

const TOOLBAR = [
  ["add_url", "Thêm URL"],
  ["resume", "Tiếp tục"],
  ["stop", "Dừng"],
  ["stop_all", "Dừng tất cả"],
  ["delete", "Xóa"],
  ["delete_completed", "Xóa hoàn tất"],
  "|",
  ["options", "Tùy chọn"],
  ["scheduler", "Lập lịch"],
  ["start_queue", "Bắt đầu hàng đợi"],
  ["stop_queue", "Dừng hàng đợi"],
  "|",
  ["grabber", "Grabber"],
];
const TB_TITLES = {
  add_url: "Thêm tải mới (Ctrl+N)", resume: "Tiếp tục tải các tập tin đã chọn", stop: "Dừng tải các tập tin đã chọn",
  stop_all: "Dừng tất cả", delete: "Xóa các tập tin đã chọn (Delete)", delete_completed: "Xóa tất cả tập tin đã tải xong khỏi danh sách",
  options: "Tùy chọn", scheduler: "Lập lịch tải", start_queue: "Bắt đầu hàng đợi chính", stop_queue: "Dừng hàng đợi chính", grabber: "Site Grabber",
};
$("#defs").innerHTML = TB_DEFS;
$("#toolbar").innerHTML = TOOLBAR.map((b) =>
  b === "|" ? `<div class="tb-sep"></div>` : `<div class="tb" data-act="${b[0]}" title="${TB_TITLES[b[0]]}">${TB_ICONS[b[0]]}<span>${b[1]}</span></div>`
).join("");
$("#toolbar").addEventListener("click", (e) => {
  const b = e.target.closest(".tb");
  if (b && !b.classList.contains("disabled")) doAction(b.dataset.act);
});

function selTasks() {
  return [...selected].map((id) => tasks.get(id)).filter(Boolean);
}
const isActive = (t) => ["connecting", "downloading", "assembling"].includes(t.status);

function updateToolbar() {
  const sel = selTasks();
  const all = [...tasks.values()];
  const state = {
    resume: sel.some((t) => t.status !== "completed" && !isActive(t)),
    stop: sel.some(isActive),
    stop_all: all.some(isActive) || queueRunning(),
    delete: sel.length > 0,
    delete_completed: all.some((t) => t.status === "completed"),
    start_queue: (settings.queues || []).some((q) => !runningQueues.has(q.id) && all.some((t) => t.queue === q.id && t.status !== "completed")),
    stop_queue: queueRunning(),
  };
  $$("#toolbar .tb").forEach((b) => b.classList.toggle("disabled", state[b.dataset.act] === false));
}

function updateStatusbar() {
  const all = [...tasks.values()];
  const active = all.filter(isActive);
  const speed = active.reduce((a, t) => a + (t.speed || 0), 0);
  $("#sbCount").textContent = tr("{0} tập tin, {1} đang tải", all.length, active.length);
  $("#sbQueue").textContent = queueRunning() ? tr("Đang chạy: {0}", [...runningQueues].map((id) => trAny(queueName(id))).join(", ")) : "";
  $("#sbSpeed").textContent = speed > 0 ? tr("Tổng tốc độ: {0}", fmtSpeed(speed)) : "";
  $("#sbLimit").textContent = settings.speedLimitEnabled ? tr("Giới hạn tốc độ: {0} KB/giây", settings.speedLimitKbps) : "";
}

// ------------------------------------------------------------------ actions

function modal({ title = "CMBCore Downloader", text, check, okText = "Đồng ý", cancelText = "Hủy" }) {
  return new Promise((resolve) => {
    $("#modalTitle").textContent = title;
    $("#modalText").innerHTML = text;
    $("#modalCheckWrap").style.display = check ? "" : "none";
    $("#modalCheckText").textContent = check || "";
    $("#modalCheck").checked = false;
    $("#modalOk").textContent = okText;
    $("#modalCancel").textContent = cancelText;
    $("#modalCancel").style.display = cancelText ? "" : "none";
    $("#modal").hidden = false;
    $("#modalOk").focus();
    const done = (ok) => {
      $("#modal").hidden = true;
      $("#modalOk").onclick = $("#modalCancel").onclick = null;
      resolve(ok ? { ok: true, checked: $("#modalCheck").checked } : { ok: false });
    };
    $("#modalOk").onclick = () => done(true);
    $("#modalCancel").onclick = () => done(false);
  });
}

async function setSetting(patch) {
  const s = await invoke("get_settings");
  await invoke("save_settings", { settings: { ...s, ...patch } });
}

async function doAction(act) {
  const sel = selTasks();
  const ids = sel.map((t) => t.id);
  const one = sel.length === 1 ? sel[0] : null;
  try {
    switch (act) {
      case "add_url": return invoke("open_window", { kind: "addurl", args: { url: await invoke("clipboard_url") } });
      case "resume": return invoke("resume", { ids: sel.filter((t) => t.status !== "completed" && !isActive(t)).map((t) => t.id) });
      case "stop": return invoke("stop", { ids });
      case "stop_all": return invoke("stop_all");
      case "delete": {
        if (!ids.length) return;
        const names = sel.slice(0, 5).map((t) => `• ${esc(t.fileName)}`).join("<br>") + (sel.length > 5 ? "<br>" + tr("... và {0} tập tin khác", sel.length - 5) : "");
        const r = await modal({ title: "Xác nhận xóa", text: `${tr("Bạn có chắc muốn xóa {0} tập tin khỏi danh sách?", sel.length)}<br><br>${names}`, check: "Xóa luôn tập tin đã tải xong trên ổ đĩa" });
        if (r.ok) invoke("remove", { ids, deleteFiles: r.checked });
        return;
      }
      case "delete_completed": {
        const r = await modal({ title: "Xóa đã hoàn tất", text: "Xóa tất cả tập tin đã tải xong khỏi danh sách?<br><span class='muted'>(Các tập tin trên ổ đĩa vẫn được giữ nguyên.)</span>" });
        if (r.ok) invoke("remove_completed");
        return;
      }
      case "options": return invoke("open_window", { kind: "options" });
      case "speed_settings": return invoke("open_window", { kind: "options", args: { tab: "connection" } });
      case "browser_integration": return invoke("open_window", { kind: "options", args: { tab: "integration" } });
      case "scheduler": return invoke("open_window", { kind: "scheduler" });
      case "start_queue": return pickQueue("start", (id) => invoke("start_queue", { id }));
      case "stop_queue": return pickQueue("stop", (id) => invoke("stop_queue", { id }));
      case "queue_up": return invoke("move_in_queue", { ids, delta: -1 });
      case "queue_down": return invoke("move_in_queue", { ids, delta: 1 });
      case "grabber": return invoke("open_window", { kind: "grabber" });
      case "batch_add": return invoke("open_window", { kind: "batch", args: { mode: "pattern" } });
      case "batch_clipboard": {
        let text = "";
        try { text = await navigator.clipboard.readText(); } catch {}
        const urls = (text.match(/https?:\/\/[^\s"'<>]+/g) || []).map((url) => ({ url }));
        if (!urls.length) return modal({ text: "Clipboard không chứa liên kết nào.", cancelText: "" });
        return invoke("open_window", { kind: "batch", args: { mode: "links", items: urls } });
      }
      case "export": {
        const n = await invoke("export_list");
        if (n != null) modal({ text: tr("Đã xuất {0} liên kết.", n), cancelText: "" });
        return;
      }
      case "import": return invoke("import_list");
      case "redownload":
        if (one && (await modal({ text: tr("Tải lại từ đầu “{0}”?", esc(one.fileName)) })).ok) invoke("redownload", { id: one.id });
        return;
      case "open": if (one) await invoke("open_file", { id: one.id }); return;
      case "open_with": if (one) await invoke("open_with", { id: one.id }); return;
      case "open_folder": if (one) await invoke("open_folder", { id: one.id }); return;
      case "move_rename": {
        if (!one) return;
        if (isActive(one)) return modal({ text: "Hãy dừng tải trước khi di chuyển hoặc đổi tên.", cancelText: "" });
        const p = await invoke("save_as_dialog", { path: `${one.saveDir}\\${one.fileName}` });
        if (p) await invoke("move_rename", { id: one.id, path: p });
        return;
      }
      case "refresh_address": if (one) invoke("open_window", { kind: "refresh", args: { id: one.id } }); return;
      case "properties": if (one) invoke("open_window", { kind: "properties", args: { id: one.id } }); return;
      case "add_to_queue": return invoke("set_queue", { ids, queue: "main" });
      case "checksum": if (one) invoke("open_window", { kind: "properties", args: { id: one.id, tab: "checksum" } }); return;
      case "remove_from_queue": return invoke("set_queue", { ids, queue: null });
      case "speed_on": return setSetting({ speedLimitEnabled: true });
      case "speed_off": return setSetting({ speedLimitEnabled: false });
      case "find": return showFind();
      case "toggle_categories": return toggleCategories();
      case "reset_columns":
        localStorage.removeItem("cols");
        cols = loadCols();
        renderHead();
        return renderRows();
      case "open_ext_dir": return invoke("register_host", { openExtDir: true });
      case "open_log": return invoke("open_window", { kind: "log" });
      case "backup": {
        const p = await invoke("backup");
        if (p) modal({ text: `${tr("Đã sao lưu vào:")}<br><b>${esc(p)}</b>`, cancelText: "" });
        return;
      }
      case "restore": {
        if (!(await modal({ text: "Khôi phục sẽ thay cài đặt hiện tại và thêm các tập tin chưa có vào danh sách. Tiếp tục?" })).ok) return;
        const n = await invoke("restore");
        if (n != null) modal({ text: tr("Đã khôi phục cài đặt và thêm {0} tập tin vào danh sách.", n), cancelText: "" });
        return;
      }
      case "stats": return showStats();
      case "about": return invoke("open_window", { kind: "about" });
      case "select_all": return setSelection(visibleIds());
      default:
        if (act.startsWith("theme_")) return setSetting({ theme: act.slice(6) });
    }
  } catch (e) {
    showError(e);
  }
}

function showStats() {
  const all = [...tasks.values()].filter((t) => t.status === "completed" && t.completedAt);
  const now = new Date();
  const dayStart = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const weekStart = dayStart - ((now.getDay() + 6) % 7) * 86400000;
  const monthStart = new Date(now.getFullYear(), now.getMonth(), 1).getTime();
  const sum = (from) => {
    const l = all.filter((t) => t.completedAt >= from);
    return tr("{0} tập tin — {1}", l.length, fmtSize(l.reduce((a, t) => a + (t.size || t.downloaded || 0), 0)) || tr("{0} Byte", 0));
  };
  const byCat = {};
  all.forEach((t) => (byCat[t.category] = (byCat[t.category] || 0) + (t.size || 0)));
  const cats = Object.entries(byCat).sort((a, b) => b[1] - a[1]).map(([c, b]) => `<tr><td>${esc(CAT_NAMES[c] || c)}</td><td style="text-align:right">${fmtSize(b)}</td></tr>`).join("");
  modal({
    title: "Thống kê tải về",
    text: `<table class="grid" style="table-layout:auto"><tr><td>Hôm nay</td><td style="text-align:right">${sum(dayStart)}</td></tr><tr><td>Tuần này</td><td style="text-align:right">${sum(weekStart)}</td></tr>
      <tr><td>Tháng này</td><td style="text-align:right">${sum(monthStart)}</td></tr><tr><td><b>Tất cả</b></td><td style="text-align:right"><b>${sum(0)}</b></td></tr></table>
      ${cats ? `<br><div>Theo danh mục:</div><table class="grid" style="table-layout:auto">${cats}</table>` : ""}
      <div class="muted" style="margin-top:6px">Tính theo các tập tin đã tải xong còn trong danh sách.</div>`,
    cancelText: "",
  });
}

// Start/stop queue from the toolbar: the queue being viewed, the only candidate, or ask.
async function pickQueue(kind, run) {
  const qs = (settings.queues || []).filter((q) => (kind === "stop" ? runningQueues.has(q.id) : !runningQueues.has(q.id)));
  const viewing = filter.startsWith("queue:") ? filter.slice(6) : null;
  if (viewing && qs.some((q) => q.id === viewing)) return run(viewing);
  if (qs.length <= 1) return qs.length && run(qs[0].id);
  const items = await Promise.all(qs.map((q) => T.menu.MenuItem.new({ text: q.name, action: () => run(q.id) })));
  (await T.menu.Menu.new({ items })).popup();
}

async function showContextMenu() {
  const sel = selTasks();
  const one = sel.length === 1 ? sel[0] : null;
  const done = one && one.status === "completed";
  const { Menu } = T.menu;
  const it = (id, text, enabled = true) => ({ id, text, enabled, action: () => doAction(id) });
  const sep = { item: "Separator" };
  const items = sel.length
    ? [
        it("open", "Mở", !!done),
        it("open_with", "Mở bằng...", !!done),
        it("open_folder", "Mở thư mục", !!one),
        it("move_rename", "Di chuyển/Đổi tên...", !!one && !isActive(one)),
        it("redownload", "Tải lại", !!one),
        sep,
        it("resume", "Tiếp tục tải", sel.some((t) => t.status !== "completed" && !isActive(t))),
        it("stop", "Dừng tải", sel.some(isActive)),
        it("refresh_address", "Làm mới địa chỉ tải...", !!one && !done),
        sep,
        it("delete", "Xóa"),
        sep,
        {
          text: "Thêm vào hàng đợi",
          enabled: sel.some((t) => t.status !== "completed"),
          items: (settings.queues || []).map((q) => ({ id: `q_${q.id}`, text: q.name, action: () => invoke("set_queue", { ids: sel.map((t) => t.id), queue: q.id }) })),
        },
        it("remove_from_queue", "Xóa khỏi hàng đợi", sel.some((t) => t.queue)),
        ...(filter.startsWith("queue:") ? [it("queue_up", "Lên trong hàng đợi"), it("queue_down", "Xuống trong hàng đợi")] : []),
        sep,
        it("checksum", "Kiểm tra mã băm (MD5/SHA)...", !!done),
        it("properties", "Thuộc tính", !!one),
      ]
    : [it("add_url", "Thêm tải mới..."), it("batch_add", "Thêm tải hàng loạt..."), sep, it("select_all", "Chọn tất cả"), it("delete_completed", "Xóa tất cả đã hoàn tất")];
  const menu = await Menu.new({ items });
  await menu.popup();
}

// ------------------------------------------------------------------ keyboard / find / drop

document.addEventListener("keydown", (e) => {
  if (!$("#modal").hidden) {
    if (e.key === "Escape") $("#modalCancel").click();
    if (e.key === "Enter") $("#modalOk").click();
    return;
  }
  if (e.target.matches("input, textarea")) {
    if (e.key === "Escape" && e.target.id === "findInput") hideFind();
    return;
  }
  if (e.key === "Delete") doAction("delete");
  else if (e.key === "Enter" && selected.size === 1) openItem([...selected][0]);
  else if (e.ctrlKey && e.key.toLowerCase() === "a") { e.preventDefault(); doAction("select_all"); }
  else if (e.ctrlKey && e.key.toLowerCase() === "n") { e.preventDefault(); doAction("add_url"); }
  else if (e.ctrlKey && e.key.toLowerCase() === "f") { e.preventDefault(); showFind(); }
  else if (e.ctrlKey && e.key.toLowerCase() === "g") { e.preventDefault(); doAction("grabber"); }
  else if (e.ctrlKey && e.key.toLowerCase() === "b") { e.preventDefault(); doAction("batch_add"); }
  else if (e.ctrlKey && e.key.toLowerCase() === "v") {
    invoke("clipboard_url").then((url) => url && invoke("open_window", { kind: "fileinfo", args: { url } }));
  } else if (["ArrowUp", "ArrowDown"].includes(e.key)) {
    e.preventDefault();
    const ids = visibleIds();
    if (!ids.length) return;
    let i = ids.indexOf(lastClicked);
    i = e.key === "ArrowUp" ? Math.max(0, i - 1) : Math.min(ids.length - 1, i + 1);
    lastClicked = ids[i];
    setSelection([ids[i]]);
    $(`#rows tr[data-id="${ids[i]}"]`)?.scrollIntoView({ block: "nearest" });
  }
});

function showFind() {
  $("#findbar").hidden = false;
  $("#findInput").focus();
  $("#findInput").select();
}
function hideFind() {
  $("#findbar").hidden = true;
  $("#findInput").value = "";
  findText = "";
  renderRows();
}
$("#findInput").addEventListener("input", (e) => {
  findText = e.target.value.trim().toLowerCase();
  renderRows();
});
$("#findClose").onclick = hideFind;

const lw = $("#listWrap");
lw.addEventListener("dragover", (e) => { e.preventDefault(); lw.classList.add("drop"); });
lw.addEventListener("dragleave", () => lw.classList.remove("drop"));
lw.addEventListener("drop", (e) => {
  e.preventDefault();
  lw.classList.remove("drop");
  const text = e.dataTransfer.getData("text/uri-list") || e.dataTransfer.getData("text/plain") || "";
  const urls = text.split(/\s+/).filter((u) => /^https?:\/\//i.test(u));
  if (urls.length === 1) invoke("open_window", { kind: "fileinfo", args: { url: urls[0] } });
  else if (urls.length > 1) invoke("open_window", { kind: "batch", args: { mode: "links", items: urls.map((url) => ({ url })) } });
});

// ------------------------------------------------------------------ events

listen("menu", (id) => doAction(id));

let rowRefresh = null;
listen("dl", (ev) => {
  switch (ev.type) {
    case "added":
      tasks.set(ev.task.id, ev.task);
      order.push(ev.task.id);
      renderRows();
      break;
    case "updated": {
      const prev = tasks.get(ev.task.id);
      tasks.set(ev.task.id, ev.task);
      if (!prev || prev.status !== ev.task.status || prev.queue !== ev.task.queue || prev.category !== ev.task.category) renderRows();
      else updateRow(ev.task.id);
      break;
    }
    case "progress": {
      const t = tasks.get(ev.id);
      if (!t) return;
      Object.assign(t, { downloaded: ev.downloaded, size: ev.size, speed: ev.speed, hlsDone: ev.hlsDone, hlsTotal: ev.hlsTotal });
      if (t.status === "connecting") t.status = "downloading";
      updateRow(ev.id);
      clearTimeout(rowRefresh);
      rowRefresh = setTimeout(updateStatusbar, 200);
      break;
    }
    case "removed":
      ev.ids.forEach((id) => { tasks.delete(id); selected.delete(id); });
      order = order.filter((id) => tasks.has(id));
      renderRows();
      break;
    case "queue":
      ev.running ? runningQueues.add(ev.id) : runningQueues.delete(ev.id);
      renderTree();
      updateToolbar();
      updateStatusbar();
      break;
    case "settings":
      settings = ev.settings;
      renderRows();
      break;
  }
});

// ------------------------------------------------------------------ init

(async () => {
  settings = await applyTheme();
  runningQueues = new Set(await invoke("running_queues"));
  const list = await invoke("list_tasks");
  list.forEach((t) => tasks.set(t.id, t));
  order = list.map((t) => t.id);
  renderHead();
  renderRows();
  $("#listWrap").focus();
})();
