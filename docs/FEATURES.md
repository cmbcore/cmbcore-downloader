# CMBCore Downloader – Danh sách tính năng

Ký hiệu: ✅ đã xong · ⏸ hoãn · ⬜ chưa làm.

## 1. Engine tải
| | Tính năng | Ghi chú |
|---|---|---|
| ✅ | Đa kết nối + dynamic segmentation | 1–32 kết nối |
| ✅ | Tạm dừng / tải tiếp, kể cả sau khi khởi động lại | |
| ✅ | Tự thử lại khi lỗi mạng (backoff) | |
| ✅ | Giới hạn tốc độ chung + từng file (áp dụng ngay) | |
| ✅ | Làm mới địa chỉ tải khi link hết hạn | tự phát hiện 401/403/404/410/file đổi |
| ✅ | Tải video HLS (m3u8, AES-128) | ghép MP4 bằng ffmpeg |
| ✅ | HLS có âm thanh tách riêng (`EXT-X-MEDIA`), segment fMP4, chọn chất lượng | tải hình + tiếng rồi ghép (kiểu FPT Play) |
| ✅ | Bóc segment ngụy trang thành ảnh (PNG/JPEG/GIF, chunk riêng, XOR) | trang lưu video trên CDN ảnh |
| ✅ | Bỏ đoạn quảng cáo chèn giữa HLS (`EXT-X-DISCONTINUITY` từ nguồn khác) | |
| ✅ | Tải video DASH (.mpd) | video + audio, ghép bằng ffmpeg |
| ✅ | YouTube và >1000 trang qua yt-dlp | yt-dlp phân giải link, lõi CMBCore tải chia đoạn đa kết nối, tạm dừng/tải tiếp; luồng khác (HLS...) để yt-dlp tự tải |
| ✅ | yt-dlp tự tải về và tự cập nhật ngầm | `%APPDATA%\CMBCore Downloader\tools`, `-U` tối đa 1 lần/ngày, cập nhật ngay khi gặp lỗi trích xuất |
| ✅ | ffmpeg tự tải về khi chưa có | `tools\ffmpeg` (bản của yt-dlp, dự phòng gyan.dev); tải ngầm lúc khởi động và khi cần ghép, hiện tiến độ "Đang tải ffmpeg (x%)"; ưu tiên đường dẫn trong Tùy chọn, ffmpeg cạnh app, PATH |
| ✅ | Giao thức FTP (tải tiếp bằng REST, đa kết nối) | |
| ✅ | Proxy: hệ thống / HTTP / SOCKS5, có xác thực | |
| ✅ | Đăng nhập theo trang (Site logins: mẫu URL → user/pass) | Basic auth |
| ✅ | Xử lý tải trùng: hỏi / đánh số / ghi đè / mở file cũ | |
| ✅ | Quét virus sau khi tải (chạy chương trình tùy chọn) | |
| ✅ | Kiểm tra dung lượng ổ đĩa trước khi tải | báo lỗi rõ ràng thay vì lỗi ghi |
| ✅ | Kiểm tra checksum MD5 / SHA-1 / SHA-256 | trong Thuộc tính |
| ✅ | Giới hạn số kết nối tối đa mỗi máy chủ | tránh bị chặn |

## 2. Hàng đợi & lập lịch
| | Tính năng | Ghi chú |
|---|---|---|
| ✅ | Hàng đợi chính, số file tải cùng lúc | |
| ✅ | Lập lịch bắt đầu / dừng, chọn ngày | |
| ✅ | Khi xong: thoát / ngủ / ngủ đông / tắt máy | |
| ✅ | Nhiều hàng đợi tùy chỉnh (tạo / đổi tên / xóa), mỗi hàng đợi có lịch riêng | |
| ✅ | "Tải về sau" → chọn hàng đợi | |
| ✅ | Sắp xếp thứ tự file trong hàng đợi (lên/xuống) | |
| ✅ | Lập lịch một lần theo ngày cụ thể | |

## 3. Giao diện chính
| | Tính năng | Ghi chú |
|---|---|---|
| ✅ | Thanh công cụ, danh mục, danh sách, menu, menu chuột phải | |
| ✅ | Sắp xếp, đổi độ rộng cột, tìm kiếm | |
| ✅ | Khay hệ thống, đóng = thu nhỏ | |
| ✅ | 5 theme màu | |
| ✅ | Ẩn / hiện cột (chuột phải tiêu đề cột) | |
| ✅ | Quản lý danh mục: thêm / sửa / xóa, đuôi file + thư mục riêng | |
| ✅ | Cây danh mục hiển thị hàng đợi tùy chỉnh | |
| ✅ | Âm thanh khi tải xong / lỗi / hàng đợi xong | |
| ✅ | Thông báo khay khi tải xong | |
| ✅ | Tooltip khay hiện tốc độ, số file đang tải | |
| ✅ | Tiến trình trên thanh taskbar Windows | |
| ✅ | Biểu đồ tốc độ trong cửa sổ tiến trình | |
| ✅ | Thống kê: tổng đã tải hôm nay / tháng | |
| ✅ | Đa ngôn ngữ: Tiếng Việt, English, 简体中文, 繁體中文, 日本語, 한국어, Español, Français, Deutsch, Русский, Português (Brasil), ไทย, Bahasa Indonesia | Tùy chọn → Giao diện; lần đầu theo ngôn ngữ Windows; đổi ngay không cần khởi động lại; extension theo ngôn ngữ trình duyệt |

## 4. Thêm tải
| | Tính năng | Ghi chú |
|---|---|---|
| ✅ | Thêm URL, Thông tin tập tin, Tải về sau | |
| ✅ | Tải hàng loạt theo mẫu `*`, từ clipboard, nhập/xuất danh sách | |
| ✅ | Theo dõi clipboard, kéo thả liên kết | |
| ✅ | Dòng lệnh: `/d URL /p thư_mục /f tên /n /a /s` | |
| ✅ | Site Grabber: quét trang theo độ sâu, lọc kiểu file, cùng tên miền | |
| ✅ | Nút "Tải xuống" trong hộp thoại thêm: chọn hàng đợi | |

## 5. Tích hợp trình duyệt
| | Tính năng | Ghi chú |
|---|---|---|
| ✅ | Bắt tải xuống theo kiểu file, Alt để bỏ qua, danh sách trang loại trừ | |
| ✅ | Menu chuột phải: tải link / tải tất cả / tải link đã chọn / tải video | |
| ✅ | Phát hiện video + nút "Tải video này" | HLS + file trực tiếp, menu chọn chất lượng |
| ✅ | YouTube: menu chất lượng 2160p…144p, chỉ âm thanh | đọc định dạng từ player, tải bằng yt-dlp |
| ✅ | Đọc playlist player đang phát (hls.js, blob:) | trang mã hóa playlist vẫn bắt được |
| ✅ | Bỏ qua video quảng cáo, playlist phụ đề | đọc cấu hình player nên có link video chính ngay khi quảng cáo đầu đang chạy |
| ✅ | "Tải trang này bằng yt-dlp" kèm cookie của trang | khi không bắt được luồng nào |
| ✅ | Mang theo cookie, referer, user-agent | |
| ✅ | Bỏ qua địa chỉ theo mẫu (ví dụ `*.update.microsoft.com/*`) | |

## 6. Phát hành
| | Tính năng | Ghi chú |
|---|---|---|
| ✅ | Script build + cài đặt cho từng người dùng | |
| ✅ | Sao lưu / khôi phục danh sách tải + cài đặt (JSON) | |
| ✅ | Nhật ký (log) xem được trong app | |

## 7. Còn lại / ý tưởng sau
| | Tính năng | Ghi chú |
|---|---|---|
| ⬜ | Bộ cài NSIS/MSI + tự cập nhật | hiện dùng `install.ps1` (cài theo user, không cần admin) |
| ⬜ | Ký số (code signing) cho exe | cần chứng chỉ của công ty |
| ⬜ | Đăng extension lên Chrome Web Store / policy cài tự động | hiện cài bằng "Load unpacked" |
| ⏸ | Luồng DASH/HLS trực tiếp (live) | không cần cho nhu cầu hiện tại |
