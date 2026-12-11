# CMBCore Downloader — Kế hoạch triển khai (Rust)

> Native host: `com.cmbcore.downloader`

## 1. Kiến trúc

```
Browser Extension (MV3, viết mới)
   │  Native Messaging: stdin/stdout, [u32 LE length][JSON UTF-8]
   ▼
cmb-host.exe  (native host, rất nhỏ, sống theo vòng đời port)
   │  Named Pipe: \\.\pipe\com.cmbcore.downloader  (JSON lines)
   ▼
cmb-app.exe   (Tauri v2: UI + tray + engine chạy trong cùng process)
   └─ cmb-core (engine tải) + SQLite
```

Nếu app chưa chạy, `cmb-host` tự khởi động `cmb-app.exe --background` rồi thử kết nối lại pipe (retry 5 lần × 300 ms).

## 2. Cargo workspace

```
CMBdownloaded/
├─ Cargo.toml                 # [workspace]
├─ crates/
│  ├─ cmb-proto/              # serde DTO: message giữa extension/host/app + version
│  ├─ cmb-core/               # engine tải, không phụ thuộc UI
│  │  ├─ http.rs              # reqwest (rustls), probe HEAD/GET Range 0-0
│  │  ├─ segment.rs           # dynamic segmentation
│  │  ├─ writer.rs            # ghi theo offset (FileExt::seek_write), preallocate
│  │  ├─ limiter.rs           # token bucket toàn cục + theo task
│  │  ├─ ftp.rs               # suppaftp (REST để resume)
│  │  ├─ hls.rs / dash.rs     # m3u8-rs, dash-mpd; AES-128; ghép bằng ffmpeg sidecar
│  │  ├─ store.rs             # rusqlite: tasks, segments, settings, queues
│  │  ├─ queue.rs, scheduler.rs
│  │  └─ events.rs            # tokio::broadcast<Event> → UI
│  ├─ cmb-ipc/                # named pipe server/client (tokio::net::windows::named_pipe)
│  ├─ cmb-host/               # bin: native messaging host
│  └─ cmb-app/                # Tauri v2 (src-tauri) + frontend (Vite + TS/Svelte)
├─ browser-ext/               # extension MV3 của CMBCore (viết mới)
├─ installer/                 # NSIS hook đăng ký native host vào registry
└─ tests/                     # test server Range + mô phỏng lỗi (axum)
```

### Crate chính
| Mục đích | Crate |
|---|---|
| Async | `tokio` (full) |
| HTTP | `reqwest` (rustls, stream, cookies, socks) |
| FTP | `suppaftp` (async) |
| HLS / DASH | `m3u8-rs`, `dash-mpd`, `aes` + `cbc` |
| DB | `rusqlite` (bundled) |
| Serde | `serde`, `serde_json` |
| Lỗi / log | `thiserror`, `anyhow`, `tracing`, `tracing-appender` |
| UI | `tauri` v2 + plugin: tray, single-instance, clipboard-manager, notification, updater, autostart, dialog, shell |
| Registry | `winreg` |
| Test | `axum` (server Range), `tempfile`, `wiremock` |

## 3. Engine — thiết kế cốt lõi

**Probe:** `HEAD` (fallback `GET` + `Range: bytes=0-0`) → `Content-Length`, `Accept-Ranges`, `ETag`, `Last-Modified`, `Content-Disposition` (tên file, RFC 5987).

**Dynamic segmentation:**
1. Bắt đầu với N kết nối (mặc định 8), chia file đều.
2. Khi 1 worker xong segment → tìm segment còn lại lớn nhất (> min 1 MiB), chia đôi phần chưa tải, worker nhận nửa sau.
3. Server không hỗ trợ Range → 1 kết nối, không resume.

**Ghi file:** preallocate `set_len`, mỗi worker ghi theo offset; flush metadata segment vào SQLite mỗi 1 s hoặc mỗi 4 MiB.

**Resume:** so `ETag`/`Last-Modified`/size; khác → hỏi người dùng (tải lại / cập nhật link). Link hết hạn (403/410) → trạng thái "Cần làm mới link"; extension bắt lại link mới (refresh address).

**Retry:** backoff 1s→2s→4s… tối đa 30 s, số lần cấu hình; lỗi mạng tạm thời không làm hỏng segment.

**Trạng thái task:** `Queued → Probing → Downloading ⇄ Paused → Merging → Verifying → Completed | Failed`.

## 4. Giao thức (cmb-proto, v1)

Extension → Host → App:
```json
{"v":1,"type":"hello","browser":"chrome","extVersion":"1.0.0"}
{"v":1,"type":"download","url":"","referer":"","cookies":"","userAgent":"","filename":"","size":0,"mime":"","method":"GET","postData":null,"silent":false}
{"v":1,"type":"downloadMany","items":[{"url":"","filename":""}],"referer":""}
{"v":1,"type":"media","tabId":0,"pageUrl":"","title":"","kind":"hls|dash|file","url":"","headers":{}}
```
App → Extension:
```json
{"v":1,"type":"config","enabled":true,"captureExts":["zip","exe","mp4"],"minSize":0,"blacklist":[],"skipKey":"alt"}
{"v":1,"type":"ack","id":"","accepted":true}
```

## 5. Extension MV3 (browser-ext/, viết mới)

- `manifest.json`: quyền `nativeMessaging, downloads, cookies, contextMenus, webRequest, storage, scripting, tabs`; `host_permissions: <all_urls>`; khóa `key` cố định để ID không đổi.
- `background.js`: `connectNative("com.cmbcore.downloader")`, tự reconnect; `downloads.onCreated` → hủy + gửi app (theo filter); `webRequest.onHeadersReceived` phát hiện media theo MIME / đuôi; context menu; gom cookie bằng `chrome.cookies.getAll`.
- `content.js`: theo dõi `<video>/<audio>`, hiện nút "Tải bằng CMBCore"; thu thập link cho "Tải tất cả".
- `page-hook.js` (world: MAIN): hook `fetch`/`XHR` phát hiện `.m3u8`/`.mpd`.
- `popup` + `options`: bật/tắt, blacklist, danh sách media của tab.
- Firefox: dùng `browser_specific_settings.gecko.id`, background `scripts` thay service worker.

## 6. Đăng ký native host (installer)

File `com.cmbcore.downloader.json`:
```json
{
  "name": "com.cmbcore.downloader",
  "description": "CMBCore Downloader native host",
  "path": "cmb-host.exe",
  "type": "stdio",
  "allowed_origins": ["chrome-extension://<EXT_ID>/"]
}
```
Registry (HKCU, default value = đường dẫn file json):
- `Software\Google\Chrome\NativeMessagingHosts\com.cmbcore.downloader`
- `Software\Microsoft\Edge\NativeMessagingHosts\com.cmbcore.downloader`
- `Software\Mozilla\NativeMessagingHosts\com.cmbcore.downloader` (json riêng, dùng `allowed_extensions`)

`cmb-app.exe --register-host` cũng tự ghi các key này (để dev không cần installer).

## 6b. Trạng thái hiện tại (2026-12-11)

| Phase | Trạng thái |
|---|---|
| P0 Workspace, test server | ✅ (lưu trữ dùng JSON thay cho SQLite: đơn giản, không cần C compiler) |
| P1 Core engine | ✅ đa segment + dynamic split, resume qua restart, retry, limiter chung và từng file, hàng đợi; 18 test |
| P2 proto / ipc / host | ✅ đã kiểm tra end-to-end host ↔ pipe ↔ app |
| P3 App Tauri | ✅ cửa sổ chính, menu, tray, mọi hộp thoại, 5 theme màu |
| P4 Extension | ✅ đã viết (bắt download, menu chuột phải, Alt-bỏ qua, tải tất cả link); **chưa thử trên Chrome thật** |
| P5 Video | 🟡 HLS + AES-128 + ffmpeg; DASH chưa có |
| P6 | 🟡 scheduler, clipboard, batch, export/import xong; Site Grabber, FTP, i18n tiếng Anh chưa |
| P7 | 🟡 script build/cài đặt per-user; chưa có NSIS, updater, ký code |
| Làm mới link hết hạn | ✅ phát hiện 401/403/404/410 hoặc file đã đổi → hộp thoại → mở trang nguồn → extension bắt link + cookie mới → tải tiếp |

## 7. Lộ trình

| Phase | Nội dung | Tiêu chí xong |
|---|---|---|
| P0 | Cài Rust + MSVC Build Tools, workspace, CI (`cargo fmt/clippy/test`), test server axum | `cargo test` xanh |
| P1 | `cmb-core`: probe, đa segment, dynamic split, resume, retry, limiter, SQLite; CLI `cmb-cli` | Tải 1 GB qua test server, ngắt giữa chừng, resume đúng checksum |
| P2 | `cmb-proto` + `cmb-ipc` + `cmb-host` | Test tích hợp: gửi frame stdin → app nhận qua pipe |
| P3 | `cmb-app` Tauri: danh sách, thêm URL, tiến trình segment, tray, settings, single-instance | Thao tác đầy đủ pause/resume/xóa |
| P4 | `browser-ext`: bắt download, cookie/referer, context menu, đăng ký host | Click link .zip trên Chrome/Edge → tải trong app |
| P5 | Video grabber: page hook, HLS/DASH, ffmpeg merge, nút nổi | Tải được HLS test stream công khai |
| P6 | Queue, scheduler, tắt máy khi xong, clipboard, batch `[001-100]`, site grabber, category, i18n (vi/en) | |
| P7 | Installer NSIS, updater, ký code, Firefox, đưa lên store | |

MVP = P0–P4 (~8–10 tuần).

## 8. Giới hạn
- Không vượt DRM (Widevine/PlayReady).
- Chrome Web Store sẽ không duyệt tính năng tải YouTube — nếu cần, phát hành bản tự cài (developer mode / Edge Add-ons).
