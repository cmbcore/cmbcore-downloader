//! Native menu bar of the main window and the tray icon menu.

use crate::i18n::tr;
use crate::{windows, AppState};
use tauri::menu::{Menu, MenuBuilder, MenuEvent, MenuItemBuilder, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

fn item(app: &AppHandle, id: &str, text: &str, accel: Option<&str>) -> tauri::Result<tauri::menu::MenuItem<Wry>> {
    let mut b = MenuItemBuilder::with_id(id, tr(text));
    if let Some(a) = accel {
        b = b.accelerator(a);
    }
    b.build(app)
}

pub fn main_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let tasks = SubmenuBuilder::new(app, tr("&Tác vụ"))
        .item(&item(app, "add_url", "Thêm tải mới...", Some("Ctrl+N"))?)
        .item(&item(app, "batch_add", "Thêm tải hàng loạt...", Some("Ctrl+B"))?)
        .item(&item(app, "batch_clipboard", "Thêm tải hàng loạt từ clipboard", None)?)
        .item(&item(app, "grabber", "Site Grabber...", Some("Ctrl+G"))?)
        .separator()
        .item(&item(app, "export", "Xuất danh sách...", None)?)
        .item(&item(app, "import", "Nhập danh sách...", None)?)
        .item(&item(app, "backup", "Sao lưu danh sách và cài đặt...", None)?)
        .item(&item(app, "restore", "Khôi phục từ bản sao lưu...", None)?)
        .separator()
        .item(&item(app, "exit", "Thoát", None)?)
        .build()?;
    let file = SubmenuBuilder::new(app, tr("Tập &tin"))
        .item(&item(app, "resume", "Tải ngay", None)?)
        .item(&item(app, "stop", "Dừng tải", None)?)
        .item(&item(app, "delete", "Xóa", Some("Delete"))?)
        .item(&item(app, "redownload", "Tải lại", None)?)
        .separator()
        .item(&item(app, "open", "Mở", None)?)
        .item(&item(app, "open_with", "Mở bằng...", None)?)
        .item(&item(app, "open_folder", "Mở thư mục", None)?)
        .item(&item(app, "move_rename", "Di chuyển/Đổi tên...", None)?)
        .item(&item(app, "refresh_address", "Làm mới địa chỉ tải...", None)?)
        .separator()
        .item(&item(app, "properties", "Thuộc tính", None)?)
        .build()?;
    let speed = SubmenuBuilder::new(app, tr("Giới hạn tốc độ"))
        .item(&item(app, "speed_on", "Bật", None)?)
        .item(&item(app, "speed_off", "Tắt", None)?)
        .separator()
        .item(&item(app, "speed_settings", "Cài đặt...", None)?)
        .build()?;
    let downloads = SubmenuBuilder::new(app, tr("Tải &về"))
        .item(&item(app, "stop_all", "Dừng tất cả", None)?)
        .item(&item(app, "delete_completed", "Xóa tất cả đã hoàn tất", None)?)
        .item(&item(app, "find", "Tìm kiếm...", Some("Ctrl+F"))?)
        .separator()
        .item(&item(app, "scheduler", "Lập lịch...", None)?)
        .item(&item(app, "start_queue", "Bắt đầu hàng đợi", None)?)
        .item(&item(app, "stop_queue", "Dừng hàng đợi", None)?)
        .separator()
        .item(&speed)
        .separator()
        .item(&item(app, "options", "Tùy chọn...", None)?)
        .build()?;
    let theme = SubmenuBuilder::new(app, tr("Giao diện màu"))
        .item(&item(app, "theme_classic", "Cổ điển", None)?)
        .item(&item(app, "theme_light", "Sáng", None)?)
        .item(&item(app, "theme_dark", "Tối", None)?)
        .item(&item(app, "theme_ocean", "Xanh biển", None)?)
        .item(&item(app, "theme_green", "Xanh lá", None)?)
        .build()?;
    let view = SubmenuBuilder::new(app, tr("&Hiển thị"))
        .item(&item(app, "toggle_categories", "Ẩn/Hiện danh mục", None)?)
        .item(&theme)
        .item(&item(app, "reset_columns", "Đặt lại cột", None)?)
        .separator()
        .item(&item(app, "stats", "Thống kê tải về...", None)?)
        .build()?;
    let help = SubmenuBuilder::new(app, tr("Trợ &giúp"))
        .item(&item(app, "browser_integration", "Tích hợp trình duyệt...", None)?)
        .item(&item(app, "open_ext_dir", "Mở thư mục extension", None)?)
        .item(&item(app, "open_log", "Xem nhật ký...", None)?)
        .separator()
        .item(&item(app, "about", "Giới thiệu", None)?)
        .build()?;
    MenuBuilder::new(app).items(&[&tasks, &file, &downloads, &view, &help]).build()
}

pub fn tray_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    MenuBuilder::new(app)
        .item(&item(app, "tray_show", "Mở CMBCore Downloader", None)?)
        .item(&item(app, "tray_add", "Thêm tải mới...", None)?)
        .separator()
        .item(&item(app, "tray_start_queue", "Bắt đầu hàng đợi", None)?)
        .item(&item(app, "tray_stop_all", "Dừng tất cả", None)?)
        .item(&item(app, "tray_speed", "Bật/Tắt giới hạn tốc độ", None)?)
        .separator()
        .item(&item(app, "tray_exit", "Thoát", None)?)
        .build()
}

/// Rebuild native menus after the UI language changed.
pub fn relabel(app: &AppHandle) {
    if let (Some(w), Ok(m)) = (app.get_webview_window("main"), main_menu(app)) {
        let _ = w.set_menu(m);
    }
    if let (Some(t), Ok(m)) = (app.tray_by_id("main"), tray_menu(app)) {
        let _ = t.set_menu(Some(m));
    }
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = tray_menu(app)?;
    let mut b = TrayIconBuilder::with_id("main").tooltip("CMBCore Downloader").menu(&menu);
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.on_tray_icon_event(|tray, ev| match ev {
        TrayIconEvent::DoubleClick { button: MouseButton::Left, .. }
        | TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => {
            windows::show_main(tray.app_handle())
        }
        _ => {}
    })
    .build(app)?;
    Ok(())
}

pub fn on_menu_event(app: &AppHandle, ev: MenuEvent) {
    let id = ev.id().as_ref().to_string();
    let state = app.state::<AppState>();
    match id.as_str() {
        "tray_show" => windows::show_main(app),
        "tray_add" => windows::open_add_url(app, crate::services::clipboard_url()),
        "tray_start_queue" => state.mgr.start_queue(cmb_core::MAIN_QUEUE),
        "tray_stop_all" => state.mgr.stop_all(),
        "tray_speed" => {
            let mut s = state.mgr.settings();
            s.speed_limit_enabled = !s.speed_limit_enabled;
            let _ = state.mgr.set_settings(s);
        }
        "tray_exit" | "exit" => app.exit(0),
        // Everything else acts on the main list selection: let the main window handle it.
        _ => {
            let _ = app.emit_to("main", "menu", id);
        }
    }
}
