//! Registers the native messaging host `com.cmbcore.downloader` for Chrome, Edge,
//! Chromium-based browsers and Firefox (per user, no admin rights needed).

use cmb_proto::HOST_NAME;
use std::path::PathBuf;

/// ID of the CMBCore browser extension (fixed by the `key` in its manifest.json).
pub const CHROME_EXT_ID: &str = "cknpjfnfjooiipobncamjnfhcpkgfpgk";
pub const FIREFOX_EXT_ID: &str = "downloader@cmbcore.local";

#[cfg(windows)]
const CHROMIUM_KEYS: &[&str] = &[
    r"Software\Google\Chrome\NativeMessagingHosts",
    r"Software\Chromium\NativeMessagingHosts",
    r"Software\Microsoft\Edge\NativeMessagingHosts",
    r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts",
    r"Software\Vivaldi\NativeMessagingHosts",
    r"Software\Opera Software\NativeMessagingHosts",
];
#[cfg(windows)]
const FIREFOX_KEY: &str = r"Software\Mozilla\NativeMessagingHosts";

fn host_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let host = exe.with_file_name("cmb-host.exe");
    if host.exists() {
        Ok(host)
    } else {
        Err(format!("Không tìm thấy {}", host.display()))
    }
}

fn manifest_dir() -> PathBuf {
    cmb_core::settings::data_dir().join("native-host")
}

pub fn register() -> Result<String, String> {
    let host = host_exe()?;
    let dir = manifest_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let chrome = serde_json::json!({
        "name": HOST_NAME,
        "description": "CMBCore Downloader native messaging host",
        "path": host,
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{CHROME_EXT_ID}/")]
    });
    let firefox = serde_json::json!({
        "name": HOST_NAME,
        "description": "CMBCore Downloader native messaging host",
        "path": host,
        "type": "stdio",
        "allowed_extensions": [FIREFOX_EXT_ID]
    });
    let chrome_path = dir.join(format!("{HOST_NAME}.json"));
    let firefox_path = dir.join(format!("{HOST_NAME}.firefox.json"));
    std::fs::write(&chrome_path, serde_json::to_vec_pretty(&chrome).unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&firefox_path, serde_json::to_vec_pretty(&firefox).unwrap()).map_err(|e| e.to_string())?;

    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for base in CHROMIUM_KEYS {
            let (key, _) = hkcu.create_subkey(format!(r"{base}\{HOST_NAME}")).map_err(|e| e.to_string())?;
            key.set_value("", &chrome_path.to_string_lossy().to_string()).map_err(|e| e.to_string())?;
        }
        let (key, _) = hkcu.create_subkey(format!(r"{FIREFOX_KEY}\{HOST_NAME}")).map_err(|e| e.to_string())?;
        key.set_value("", &firefox_path.to_string_lossy().to_string()).map_err(|e| e.to_string())?;
    }
    Ok(format!("Đã đăng ký {HOST_NAME} → {}", host.display()))
}

pub fn unregister() {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        let hkcu = winreg::RegKey::predef(HKEY_CURRENT_USER);
        for base in CHROMIUM_KEYS.iter().chain(std::iter::once(&FIREFOX_KEY)) {
            let _ = hkcu.delete_subkey_all(format!(r"{base}\{HOST_NAME}"));
        }
    }
    let _ = std::fs::remove_dir_all(manifest_dir());
}

pub fn is_registered() -> bool {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        let hkcu = winreg::RegKey::predef(HKEY_CURRENT_USER);
        return hkcu
            .open_subkey(format!(r"Software\Google\Chrome\NativeMessagingHosts\{HOST_NAME}"))
            .and_then(|k| k.get_value::<String, _>(""))
            .map(|p| std::path::Path::new(&p).exists())
            .unwrap_or(false);
    }
    #[allow(unreachable_code)]
    false
}

/// HKCU Run entry for "start with Windows".
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
        let hkcu = winreg::RegKey::predef(HKEY_CURRENT_USER);
        let run = hkcu
            .open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", KEY_SET_VALUE)
            .map_err(|e| e.to_string())?;
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            run.set_value("CMBCore Downloader", &format!("\"{}\" --background", exe.display())).map_err(|e| e.to_string())?;
        } else {
            let _ = run.delete_value("CMBCore Downloader");
        }
    }
    let _ = enabled;
    Ok(())
}
