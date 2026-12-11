# CMBCore Downloader

**English** · [Tiếng Việt](README.vi.md)

Fast, open-source download manager for Windows, built with Rust and Tauri. Multi-connection downloads, resume, queues, scheduler, HLS/DASH video capture and browser integration.

CMBCore Downloader splits each file into multiple connections with dynamic segmentation, so downloads stay fast and can resume after a restart or a dropped connection. A companion browser extension for Chrome and Edge captures downloads and streaming video and hands them to the app over native messaging.

## Features

- **Download engine**: 1–32 connections per file with dynamic segmentation, pause/resume (also across restarts), automatic retry with backoff, global and per-file speed limits applied live, per-host connection limit, free disk space check.
- **Protocols**: HTTP/HTTPS, FTP (resume and parallel connections), HLS (m3u8, AES-128) and DASH (video + audio), merged to MP4 with ffmpeg. System, HTTP and SOCKS5 proxies; per-site logins.
- **Expired-link refresh**: when the server rejects an old link (401/403/404/410 or a changed file), the downloaded part is kept, the source page is reopened, and the next matching browser download supplies the new link and cookies so the file continues where it stopped.
- **Queues and scheduler**: multiple queues, each with its own schedule (daily or one-off), concurrency, ordering, retry of failed files and an action when done (exit, sleep, hibernate, shut down).
- **Site Grabber**: crawl a page to a chosen depth, limit by host or folder, filter by file type, then download or queue the results.
- **Browser integration**: Manifest V3 extension with capture by file type, Alt-click to bypass, context menus (link, selection, all links, media, grab page), a "Download this video" button and a skip list.
- **Utilities**: custom categories, duplicate handling, MD5/SHA-1/SHA-256 verification, sounds, Windows notifications, taskbar progress, post-download virus scan, speed chart, statistics, log viewer, backup and restore, clipboard monitor, drag and drop, batch downloads from a `*` template.
- **Interface**: classic download-manager layout with five color themes, available in 13 languages (Vietnamese, English, Simplified and Traditional Chinese, Japanese, Korean, Spanish, French, German, Russian, Brazilian Portuguese, Thai, Indonesian). The extension follows the browser language.
- **Command line**: `cmb-app.exe /d URL [/p folder] [/f name] [/n] [/q] [/a] [/s]`.

Full feature list and status (Vietnamese): [docs/FEATURES.md](docs/FEATURES.md).

## How it works

```
Browser extension (MV3)
   │  native messaging (stdin/stdout)
   ▼
cmb-host.exe   native messaging host "com.cmbcore.downloader"
   │  named pipe \\.\pipe\com.cmbcore.downloader
   ▼
cmb-app.exe    Tauri v2 app: UI, tray and download engine
```

If the app is not running, `cmb-host` starts it in the background.

| Path | Contents |
|---|---|
| `crates/cmb-core` | Download engine, queues, persistence (`%APPDATA%\CMBCore Downloader\tasks.json`) |
| `crates/cmb-proto` | Messages shared by the extension, host and app |
| `crates/cmb-ipc` | Named-pipe transport |
| `crates/cmb-host` | `cmb-host.exe`, the native messaging host |
| `crates/cmb-app` | `cmb-app.exe`, the Tauri v2 application (web UI in `ui/`) |
| `browser-ext` | Chrome/Edge extension |
| `scripts` | Build, install and uninstall scripts |

## Building (Windows)

Requirements: stable Rust, Visual Studio 2022 Build Tools (C++ workload) and WebView2 (included in Windows 10/11).

```powershell
cargo test --workspace
cargo build -p cmb-app -p cmb-host
.\target\debug\cmb-app.exe        # registers the native messaging host on start
```

If Git for Windows puts its own `link.exe` ahead of the MSVC linker, load the MSVC environment first with `. .\scripts\env.ps1`.

Release build: `powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1` creates `dist\CMBCoreDownloader`; run `install.ps1` inside it to install for the current user.

## Installing the extension

1. Open `chrome://extensions` (or `edge://extensions`) and turn on **Developer mode**.
2. Choose **Load unpacked** and select the `browser-ext` folder (after installing: `%LOCALAPPDATA%\Programs\CMBCore Downloader\browser-ext`).
3. The extension ID must be `cknpjfnfjooiipobncamjnfhcpkgfpgk`. When the toolbar icon shows no `!` badge, it is connected to the app.

Hold **Alt** while clicking a link to let the browser download it. To grab a video, hover it and click **Download this video**, or use the extension popup.

## Notes

- DRM-protected streams (Widevine, PlayReady, SAMPLE-AES) are not supported, by design. Live streams are not supported yet.
- ffmpeg is needed to produce MP4 from HLS and to merge DASH audio and video. Put `ffmpeg.exe` next to `cmb-app.exe`, on `PATH`, or set its path in Options. Without it, HLS is saved as `.ts`.
- Translations: keys are the Vietnamese source strings; translations live in `crates/cmb-app/ui/locales/<code>.json` and must keep `{0}`, `{1}` and HTML tags (checked by a test). Extension strings are in `browser-ext/_locales/<code>/messages.json`.

## Contributing

Issues and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md). To report a security problem, see [SECURITY.md](SECURITY.md).

## More from CMBCore

- **[CMBcore Seller](https://app.cmbcore.com)**: multi-channel sales management for TikTok Shop, Shopee and Lazada sellers: orders, inventory, fulfillment, accounting and reports in one dashboard.
- **[CMBcore Chat](https://chat.cmbcore.com)**: a shared inbox for Facebook, Instagram, Zalo, Telegram, WhatsApp and email, with an AI assistant that replies to customers and creates orders right in the conversation.
- **[CMB Marketing](https://ads.cmbcore.com)**: Facebook Ads and TikTok Ads in one view, with a daily performance report and AI suggestions to pause or scale campaigns, applied only when you approve.

## License

[MIT](LICENSE) © 2026 CMBCore
