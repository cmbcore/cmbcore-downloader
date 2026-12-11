const $ = (s) => document.querySelector(s);
let tabId = null;

async function render() {
  const s = await chrome.runtime.sendMessage({ type: "status" });
  $("#status").innerHTML = s.connected ? '<span class="ok">● Đã kết nối với ứng dụng</span>' : '<span class="err">● Chưa kết nối với ứng dụng</span>';
  $("#error").textContent = s.connected ? "" : s.lastError || "Hãy cài/mở CMBCore Downloader.";
  $("#enabled").checked = s.localEnabled;
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  tabId = tab?.id;
  const { list } = await chrome.runtime.sendMessage({ type: "getMedia", tabId });
  const box = $("#media");
  box.innerHTML = "";
  if (!list.length) {
    box.innerHTML = '<div class="muted">Chưa phát hiện. Hãy phát video vài giây.</div>';
    return;
  }
  for (const it of list) {
    const row = document.createElement("div");
    const name = document.createElement("span");
    let n = it.url;
    try { n = decodeURIComponent(new URL(it.url).pathname.split("/").pop()) || it.url; } catch {}
    name.textContent = `${it.kind === "hls" ? "HLS" : it.kind === "dash" ? "DASH" : (it.mime || "").split("/")[1] || "file"} · ${n}`;
    name.title = it.url;
    const b = document.createElement("button");
    b.textContent = "Tải";
    b.disabled = it.kind === "dash";
    b.onclick = async () => {
      const r = await chrome.runtime.sendMessage({ type: "downloadMedia", item: it, tabId });
      if (r?.ok) window.close();
    };
    row.append(name, b);
    box.appendChild(row);
  }
}

$("#enabled").onchange = (e) => chrome.runtime.sendMessage({ type: "setLocalEnabled", value: e.target.checked });
$("#reconnect").onclick = async () => {
  $("#status").textContent = "Đang kết nối...";
  await chrome.runtime.sendMessage({ type: "reconnect" });
  render();
};
render();
