#![windows_subsystem = "windows"]

mod commands;
mod i18n;
mod menu;
mod notify;
mod register;
mod services;
mod windows;

use cmb_core::Manager;
use cmb_proto::ToExt;
use std::sync::Arc;
use tauri::{Manager as _, RunEvent};
use tokio::sync::broadcast;

pub struct AppState {
    pub mgr: Arc<Manager>,
    pub push: broadcast::Sender<ToExt>,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--register-host") {
        match register::register() {
            Ok(msg) => println!("{msg}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if args.iter().any(|a| a == "--unregister-host") {
        register::unregister();
        return;
    }
    let background = args.iter().any(|a| a == "--background");

    let log_dir = cmb_core::settings::data_dir();
    let _ = std::fs::create_dir_all(&log_dir);
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(log_dir.join("cmbcore.log")) {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
            .with_writer(std::sync::Mutex::new(f))
            .with_ansi(false)
            .try_init();
    }

    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
    tauri::async_runtime::set(rt.handle().clone());
    let mgr = {
        let _guard = rt.enter();
        Manager::new(rt.handle().clone())
    };
    {
        // First run: follow the Windows language.
        let mut s = mgr.settings();
        if !mgr.data_dir().join("settings.json").exists() {
            s.language = i18n::system_language();
            let _ = mgr.set_settings(s.clone());
        }
        i18n::set_lang(&s.language);
    }
    let (push, _) = broadcast::channel(16);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // A second launch (e.g. from the Start menu or the native host) just shows us.
            if !argv.iter().any(|a| a == "--background") {
                windows::show_main(app);
            }
            services::handle_cli_urls(app, &argv);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(AppState { mgr, push })
        .invoke_handler(commands::handler())
        .on_menu_event(menu::on_menu_event)
        .setup(move |app| {
            let handle = app.handle().clone();
            menu::setup_tray(&handle)?;
            if !background {
                windows::show_main(&handle);
            }
            if let Err(e) = register::register() {
                tracing::warn!("register native host: {e}");
            }
            // Keep the Run entry in sync with the setting and the current exe path
            // (the app may have been moved or reinstalled elsewhere).
            let autostart = handle.state::<AppState>().mgr.settings().start_with_windows;
            if let Err(e) = register::set_autostart(autostart) {
                tracing::warn!("sync autostart: {e}");
            }
            services::start(&handle);
            notify::start_status_ticker(handle.clone());
            services::handle_cli_urls(&handle, &std::env::args().collect::<Vec<_>>());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building CMBCore Downloader");

    app.run(|app, event| match event {
        // Keep running in the tray when the last window closes; only an explicit exit quits.
        RunEvent::ExitRequested { api, code, .. } if code.is_none() => api.prevent_exit(),
        RunEvent::Exit => {
            let state = app.state::<AppState>();
            state.mgr.stop_all();
            state.mgr.persist();
        }
        _ => {}
    });
    drop(rt);
}
