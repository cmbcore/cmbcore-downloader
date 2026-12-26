<div align="center">

<img src="docs/images/logo.svg" width="96" height="96" alt="CMBCore Downloader logo">

# CMBCore Downloader

**Fast, open-source download manager for Windows, built with Rust.**

Multi-connection downloads · Resume · Queues and scheduler · YouTube and streaming video capture · Browser integration

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6?logo=windows&logoColor=white)](#installation)
[![Rust](https://img.shields.io/badge/Rust-stable-B7410E?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app)
[![Languages](https://img.shields.io/badge/UI-13%20languages-2EA44F)](#languages)
[![PRs welcome](https://img.shields.io/badge/PRs-welcome-2EA44F)](CONTRIBUTING.md)
[![GitHub stars](https://img.shields.io/github/stars/cmbcore/cmbcore-downloader?style=social)](https://github.com/cmbcore/cmbcore-downloader/stargazers)

[Features](#features) · [Screenshots](#screenshots) · [Installation](#installation) · [Building](#building-from-source) · [Contributing](#contributing)

**English** · [Tiếng Việt](README.vi.md)

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-window-dark.png">
  <img src="docs/images/main-window.png" width="860" alt="CMBCore Downloader main window">
</picture>

</div>

## About

CMBCore Downloader splits each file into multiple connections with dynamic segmentation, so downloads stay fast and resume after a restart or a dropped connection. A companion extension for Chrome and Edge captures downloads and streaming video in the browser and hands them to the app. YouTube and many other video sites are handled through a bundled, self-updating [yt-dlp](https://github.com/yt-dlp/yt-dlp), with the actual transfer done by CMBCore's own multi-connection engine.

> [!NOTE]
> Inspired by the workflow of **Internet Download Manager (IDM)**: the familiar layout, categories, queues and browser capture, rebuilt from scratch as free, open-source software in Rust. CMBCore Downloader is an independent project and is not affiliated with or endorsed by Tonec Inc. "Internet Download Manager" and "IDM" are trademarks of their respective owner.

## Features

| | |
|---|---|
| ⚡ **Fast downloads** | 1–32 connections per file with dynamic segmentation, automatic retry with backoff, per-host connection limit |
| ⏯️ **Pause and resume** | Continue where you stopped, even after closing the app or restarting Windows |
| 🔗 **Expired-link refresh** | When a link expires (401/403/404/410 or a changed file), keep the downloaded part, reopen the source page and continue with the new link and cookies |
| 🎬 **Video capture** | "Download this video" button on web pages with a quality menu (1080p, 720p... audio only). HLS (m3u8, AES-128, fMP4, separate audio renditions) and DASH (video + audio), merged to MP4 with ffmpeg |
| ▶️ **YouTube and video sites** | YouTube (2160p/1440p/1080p..., audio only) and 1000+ sites via yt-dlp: streams are resolved by yt-dlp and downloaded in segments over multiple connections, with pause/resume and fresh links on every start. yt-dlp is downloaded on first use and kept up to date in the background; ffmpeg is downloaded automatically too |
| 🕵️ **Smart stream detection** | Reads the playlist the page's player actually plays (works when sites encrypt their playlist), unwraps segments disguised as images, skips pre-roll ads and ad breaks, ignores subtitle and trick-play playlists, recovers whole files from ranged requests (Facebook-style) |
| 🌐 **Browser integration** | Chrome/Edge extension: capture by file type, Alt-click to bypass, context menus, skip list |
| 🗂️ **Queues and scheduler** | Multiple queues with their own schedule, concurrency and order; exit, sleep, hibernate or shut down when done |
| 🕸️ **Site Grabber** | Crawl a site to a chosen depth and pick the files to download |
| 🚦 **Speed limiter** | Global and per-file limits, applied instantly |
| 🔌 **Protocols and network** | HTTP/HTTPS, FTP, system/HTTP/SOCKS5 proxy, per-site logins |
| 🧰 **Utilities** | Categories, duplicate handling, MD5/SHA checksums, virus scan hook, sounds, notifications, taskbar progress, statistics, log viewer, backup and restore, clipboard monitor, batch downloads |
| 🎨 **Themes** | Classic, Light, Dark, Ocean and Green color schemes |
| 🌍 **13 languages** | Switch instantly, no restart needed |

Full feature list and status (Vietnamese): [docs/FEATURES.md](docs/FEATURES.md).

## Screenshots

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/images/progress.png" alt="Download progress with per-connection segments"><br><sub>Download progress with per-connection segments</sub></td>
    <td align="center" width="50%"><img src="docs/images/main-window-dark.png" alt="Dark theme"><br><sub>Dark theme</sub></td>
  </tr>
</table>

## Installation

CMBCore Downloader runs on Windows 10 and 11 (WebView2 is already included).

1. Build the release package (see [Building from source](#building-from-source)), or download it from [Releases](https://github.com/cmbcore/cmbcore-downloader/releases) when available.
2. In the package folder, run `install.ps1` to install for the current user. The app registers its native messaging host on first start.
3. Install the browser extension:
   1. Open `chrome://extensions` (or `edge://extensions`) and turn on **Developer mode**.
   2. Choose **Load unpacked** and select `%LOCALAPPDATA%\Programs\CMBCore Downloader\browser-ext`.
   3. The extension ID must be `cknpjfnfjooiipobncamjnfhcpkgfpgk`. When the toolbar icon shows no `!` badge, the extension is connected to the app.

**Tips**
- Hold **Alt** while clicking a link to let the browser download it instead.
- To grab a video, hover it and click **Download this video**, or use the extension popup. When no stream is detected, **Download this page with yt-dlp** sends the page (with its cookies) to yt-dlp.
- ffmpeg (MP4 output from HLS, merging audio and video for DASH, HLS with separate audio and YouTube) is downloaded automatically into `%APPDATA%\CMBCore Downloader\tools\ffmpeg` when none is found. A `ffmpeg.exe` next to `cmb-app.exe`, on `PATH`, or set in **Options → General** is used instead.
- yt-dlp is managed automatically in `%APPDATA%\CMBCore Downloader\tools`; to use your own copy, set its path in **Options → General**.
- After updating the extension, click **Reload** in `chrome://extensions` and refresh the open video tabs.

Command line:

```text
cmb-app.exe /d URL [/p folder] [/f name] [/n] [/q] [/a] [/s]
```

## Building from source

Requirements: stable [Rust](https://rustup.rs), Visual Studio 2022 Build Tools (C++ workload) and WebView2.

```powershell
git clone https://github.com/cmbcore/cmbcore-downloader.git
cd cmbcore-downloader
cargo test --workspace
cargo build -p cmb-app -p cmb-host
.\target\debug\cmb-app.exe
```

Release package: `powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1` creates `dist\CMBCoreDownloader`.

If Git for Windows puts its own `link.exe` ahead of the MSVC linker, load the MSVC environment first with `. .\scripts\env.ps1`.

### How it works

```text
Browser extension (MV3)
   │  native messaging (stdin/stdout)
   ▼
cmb-host.exe   native messaging host "com.cmbcore.downloader"
   │  named pipe \\.\pipe\com.cmbcore.downloader
   ▼
cmb-app.exe    Tauri v2 app: UI, tray and download engine
   │  resolves video pages (YouTube...), self-updated
   ▼
yt-dlp.exe     stream addresses → downloaded by the CMBCore engine, merged by ffmpeg
```

| Path | Contents |
|---|---|
| `crates/cmb-core` | Download engine, queues, persistence |
| `crates/cmb-proto` | Messages shared by the extension, host and app |
| `crates/cmb-ipc` | Named-pipe transport |
| `crates/cmb-host` | Native messaging host (`cmb-host.exe`) |
| `crates/cmb-app` | Tauri v2 application (`cmb-app.exe`), web UI in `ui/` |
| `browser-ext` | Chrome/Edge extension |
| `scripts` | Build, install and uninstall scripts |

## Languages

Tiếng Việt · English · 简体中文 · 繁體中文 · 日本語 · 한국어 · Español · Français · Deutsch · Русский · Português (Brasil) · ไทย · Bahasa Indonesia

Translations live in `crates/cmb-app/ui/locales/<code>.json` (keys are the Vietnamese source strings) and `browser-ext/_locales/<code>/messages.json`. Improvements are welcome.

## Limitations

- DRM-protected streams (Widevine, PlayReady, SAMPLE-AES) are not supported, by design. This includes paid content on many streaming services.
- Live streams are not supported yet.
- Sites that require a login need you to be signed in in the browser; the extension passes the page's cookies to the app. YouTube cookies are not passed unless you turn that on in **Options → General**; they are then used only when YouTube blocks a download as a suspected bot, are never saved in the download list or backups, and the temporary file given to yt-dlp is deleted afterwards. YouTube may restrict or ban accounts used this way, so use a secondary account.

## Contributing

Issues and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md). To report a security problem privately, see [SECURITY.md](SECURITY.md).

## More from CMBCore

| | |
|---|---|
| 🛒 **[CMBcore Seller](https://app.cmbcore.com)** | Multi-channel sales management for TikTok Shop, Shopee and Lazada: orders, inventory, fulfillment, accounting and reports in one dashboard. |
| 💬 **[CMBcore Chat](https://chat.cmbcore.com)** | Shared inbox for Facebook, Instagram, Zalo, Telegram, WhatsApp and email, with an AI assistant that replies to customers and creates orders in the conversation. |
| 📈 **[CMB Marketing](https://ads.cmbcore.com)** | Facebook Ads and TikTok Ads in one view, with a daily report and AI suggestions to pause or scale campaigns, applied only when you approve. |

## License

Released under the [MIT License](LICENSE). © 2026 CMBCore
