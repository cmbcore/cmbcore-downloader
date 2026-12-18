for (const el of document.querySelectorAll("[data-msg]")) el.textContent = chrome.i18n.getMessage(el.dataset.msg);
for (const el of document.querySelectorAll("[data-msg-html]")) el.innerHTML = chrome.i18n.getMessage(el.dataset.msgHtml);
const $ = (s) => document.querySelector(s);
let tabId = null;

async function render() {
  const s = await chrome.runtime.sendMessage({ type: "status" });
  $("#status").innerHTML = s.connected ? `<span class="ok">${chrome.i18n.getMessage("connectedApp")}</span>` : `<span class="err">${chrome.i18n.getMessage("notConnectedApp")}</span>`;
  $("#error").textContent = s.connected ? "" : s.lastError || chrome.i18n.getMessage("installApp");
  $("#enabled").checked = s.localEnabled;
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  tabId = tab?.id;
  const { list } = await chrome.runtime.sendMessage({ type: "getMedia", tabId, declared: true });
  const box = $("#media");
  box.innerHTML = "";
  if (!list.length) {
    box.innerHTML = `<div class="muted">${chrome.i18n.getMessage("notDetected")}</div>`;
    return;
  }
  for (const it of list) {
    const row = document.createElement("div");
    const name = document.createElement("span");
    let n = it.url;
    try { n = decodeURIComponent(new URL(it.url).pathname.split("/").pop()) || it.url; } catch {}
    name.textContent = `${it.kind === "hls" ? "HLS" : it.kind === "dash" ? "DASH" : (it.mime || "").split("/")[1] || "file"}${it.height ? ` ${it.height}p` : ""} · ${n}`;
    name.title = it.url;
    const b = document.createElement("button");
    b.textContent = chrome.i18n.getMessage("dl");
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
  $("#status").textContent = chrome.i18n.getMessage("connecting");
  await chrome.runtime.sendMessage({ type: "reconnect" });
  render();
};
render();
