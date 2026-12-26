<div align="center">

<img src="docs/images/logo.svg" width="96" height="96" alt="CMBCore Downloader logo">

# CMBCore Downloader

**Trình quản lý tải xuống mã nguồn mở cho Windows, viết bằng Rust.**

Đa kết nối · Tải tiếp · Hàng đợi và lập lịch · Tải YouTube và video trực tuyến · Tích hợp trình duyệt

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6?logo=windows&logoColor=white)](#cài-extension)
[![Rust](https://img.shields.io/badge/Rust-stable-B7410E?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB?logo=tauri&logoColor=white)](https://tauri.app)
[![Languages](https://img.shields.io/badge/UI-13%20ng%C3%B4n%20ng%E1%BB%AF-2EA44F)](#)
[![PRs welcome](https://img.shields.io/badge/PRs-welcome-2EA44F)](CONTRIBUTING.md)

[English](README.md) · **Tiếng Việt**

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-window-dark.png">
  <img src="docs/images/main-window.png" width="860" alt="Cửa sổ chính CMBCore Downloader">
</picture>

</div>

> [!NOTE]
> Lấy cảm hứng từ cách dùng của **Internet Download Manager (IDM)**: bố cục quen thuộc, danh mục, hàng đợi và bắt tải từ trình duyệt, được viết lại từ đầu bằng Rust thành phần mềm miễn phí, mã nguồn mở. CMBCore Downloader là dự án độc lập, không liên kết và không được Tonec Inc. bảo trợ. "Internet Download Manager" và "IDM" là nhãn hiệu của chủ sở hữu tương ứng.

- **Lõi tải**: đa kết nối với *dynamic segmentation*, tạm dừng / tải tiếp (kể cả sau khi tắt máy), tự thử lại, giới hạn tốc độ (chung và từng file, áp dụng ngay), tải video HLS (m3u8, AES-128) và ghép thành MP4 bằng ffmpeg nếu có.
- **Làm mới liên kết hết hạn**: khi máy chủ từ chối link cũ (401/403/404/410, hoặc file đã thay đổi), app giữ nguyên phần đã tải, mở trang nguồn và chờ người dùng bấm tải lại. Extension bắt link và cookie mới, app ghép vào đúng file rồi tải tiếp.
- **Giao diện**: thanh công cụ (Thêm URL, Tiếp tục, Dừng, Dừng tất cả, Xóa, Xóa hoàn tất, Tùy chọn, Lập lịch, Hàng đợi), cây danh mục, danh sách tải, menu chuột phải, hộp thoại Thông tin tập tin, cửa sổ tiến trình có thanh phân đoạn theo từng kết nối, hộp thoại Tải hoàn tất, Tải hàng loạt, Lập lịch, khay hệ thống, theo dõi clipboard, kéo thả liên kết.
- **Giao thức**: HTTP/HTTPS, FTP (tải tiếp + đa kết nối), HLS (AES-128, fMP4, âm thanh tách riêng), DASH (video + âm thanh, ghép bằng ffmpeg). Proxy hệ thống/HTTP/SOCKS5, đăng nhập theo trang.
- **YouTube và các trang video**: nút **Tải video này** có menu chọn chất lượng (2160p…144p, chỉ âm thanh). YouTube và hơn 1000 trang khác được phân giải bằng [yt-dlp](https://github.com/yt-dlp/yt-dlp), sau đó lõi CMBCore tải chia đoạn đa kết nối, tạm dừng/tải tiếp được, mỗi lần chạy lấy link mới. yt-dlp và ffmpeg được tự tải về khi cần (yt-dlp tự cập nhật ngầm).
- **Bắt video thông minh**: đọc playlist mà player của trang đang phát (kể cả khi trang mã hóa playlist), tự bóc các đoạn video ngụy trang thành ảnh, bỏ qua video quảng cáo đầu phim và đoạn quảng cáo chèn giữa, bỏ playlist phụ đề, lấy link cả file từ các request chia khúc (kiểu Facebook). Khi không bắt được luồng nào, mục **Tải trang này bằng yt-dlp** gửi trang (kèm cookie) cho yt-dlp.
- **Hàng đợi & lập lịch**: nhiều hàng đợi, mỗi hàng đợi có lịch riêng (hằng ngày hoặc một lần), số file tải cùng lúc, sắp xếp thứ tự, việc làm khi xong (thoát/ngủ/tắt máy).
- **Site Grabber**: quét trang theo độ sâu, giới hạn máy chủ/thư mục, lọc kiểu tập tin, chọn rồi tải hoặc đưa vào hàng đợi. Gọi từ menu chuột phải trên trang web.
- **Tiện ích**: danh mục tự định nghĩa, hỏi khi tải trùng, kiểm tra dung lượng ổ đĩa, mã băm MD5/SHA, âm thanh, thông báo, tiến trình trên taskbar, quét virus sau khi tải, biểu đồ tốc độ, thống kê, nhật ký, sao lưu/khôi phục.
- **Đa ngôn ngữ**: 13 ngôn ngữ (Việt, Anh, Trung giản thể/phồn thể, Nhật, Hàn, Tây Ban Nha, Pháp, Đức, Nga, Bồ Đào Nha (Brazil), Thái, Indonesia). Chọn trong Tùy chọn → Giao diện, đổi ngay cho mọi cửa sổ, menu và khay hệ thống. Extension dùng ngôn ngữ của trình duyệt.
- **Dòng lệnh**: `cmb-app.exe /d URL [/p thư_mục] [/f tên] [/n] [/q] [/a] [/s]`.
- **Tích hợp trình duyệt**: extension MV3 riêng, native messaging host `com.cmbcore.downloader`.

Danh sách đầy đủ và trạng thái: `docs/FEATURES.md`.

## Cấu trúc

| Thư mục | Nội dung |
|---|---|
| `crates/cmb-core` | Engine tải, hàng đợi, lưu trạng thái (`%APPDATA%\CMBCore Downloader\tasks.json`) |
| `crates/cmb-proto` | Định nghĩa message giữa extension, host và app |
| `crates/cmb-ipc` | Named pipe `\\.\pipe\com.cmbcore.downloader` |
| `crates/cmb-host` | `cmb-host.exe`: native messaging host |
| `crates/cmb-app` | `cmb-app.exe`: ứng dụng Tauri v2 (UI trong `ui/`) |
| `browser-ext` | Extension Chrome/Edge |
| `keys` | Khóa riêng để đóng gói extension, **không commit** |

## Build (Windows)

Yêu cầu: Rust stable, Visual Studio Build Tools 2022 (C++), WebView2 (có sẵn trên Windows 10/11).

```powershell
. .\scripts\env.ps1          # tùy chọn: nạp môi trường MSVC nếu link.exe của Git Bash che mất link.exe của MSVC
cargo test                   # chạy test
cargo build -p cmb-app -p cmb-host
.\target\debug\cmb-app.exe   # app tự đăng ký native host khi chạy
```

Bản phát hành: `powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1`. Script tạo thư mục `dist\CMBCoreDownloader`, sau đó chạy `install.ps1` trong thư mục đó để cài cho người dùng hiện tại.

## Cài extension

1. Mở `chrome://extensions` (hoặc `edge://extensions`), bật **Developer mode**.
2. **Load unpacked**, chọn thư mục `browser-ext` (đã cài thì nằm trong `%LOCALAPPDATA%\Programs\CMBCore Downloader\browser-ext`).
3. ID extension phải là `cknpjfnfjooiipobncamjnfhcpkgfpgk`. Biểu tượng không có dấu `!` nghĩa là đã kết nối được với app.

Giữ **Alt** khi bấm liên kết để trình duyệt tự tải. Tải video: rê chuột lên video, bấm **Tải video này**, hoặc dùng popup của extension.

## Ghi chú
- Video có DRM (Widevine/PlayReady, SAMPLE-AES) không tải được (cố ý). Luồng trực tiếp (live) chưa hỗ trợ.
- ffmpeg (để có file MP4 từ HLS và ghép hình với tiếng: DASH, HLS có âm thanh riêng, YouTube) được app tự tải về `%APPDATA%\CMBCore Downloader\tools\ffmpeg` khi máy chưa có. Nếu đã có `ffmpeg.exe` cạnh `cmb-app.exe`, trong PATH, hoặc khai báo trong Tùy chọn → Chung thì dùng bản đó.
- yt-dlp được app tự quản lý trong `%APPDATA%\CMBCore Downloader\tools`; muốn dùng bản riêng thì khai báo đường dẫn trong Tùy chọn → Chung.
- Trang cần đăng nhập: hãy đăng nhập trên trình duyệt, extension gửi cookie của trang cho app. Riêng cookie YouTube chỉ được gửi khi bật tùy chọn trong Tùy chọn → Chung, chỉ dùng khi YouTube chặn tải vì nghi là bot, không lưu vào danh sách tải hay bản sao lưu, và file tạm đưa cho yt-dlp được xóa ngay sau đó. YouTube có thể hạn chế hoặc khóa tài khoản dùng theo cách này, nên dùng tài khoản phụ.
- Thêm/sửa bản dịch: khóa là chuỗi tiếng Việt gốc, bản dịch nằm ở `crates/cmb-app/ui/locales/<mã>.json` (giữ nguyên `{0}`, `{1}` và thẻ HTML; test `every_locale_parses_and_keeps_placeholders` kiểm tra). Chuỗi của extension ở `browser-ext/_locales/<mã>/messages.json`.
- Sau khi cập nhật code extension, bấm **Reload** extension trong `chrome://extensions` rồi tải lại các tab video đang mở.

## Sản phẩm khác từ CMBCore

- **[CMBcore Seller](https://app.cmbcore.com)**: phần mềm quản lý bán hàng đa sàn Shopee, TikTok, Lazada. *Bán nhiều sàn, quản một nơi.*
- **[CMBcore Chat](https://chat.cmbcore.com)**: hộp thư chung Facebook, Instagram, Zalo, Telegram, WhatsApp, email; AI trả lời khách và tạo đơn ngay trong hộp thư.
- **[CMB Marketing](https://ads.cmbcore.com)**: quản lý quảng cáo Facebook Ads và TikTok Ads trên một màn hình, báo cáo hằng ngày, AI đề xuất tắt hoặc tăng ngân sách chiến dịch.

## Giấy phép

[MIT](LICENSE) © 2026 CMBCore
