//! Translations. Keys are the Vietnamese source strings; `ui/locales/<lang>.json`
//! maps them to other languages and is shared by the web UI and the native parts.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

/// (code, native name)
pub const LANGUAGES: &[(&str, &str)] = &[
    ("vi", "Tiếng Việt"),
    ("en", "English"),
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("es", "Español"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("ru", "Русский"),
    ("pt-BR", "Português (Brasil)"),
    ("th", "ไทย"),
    ("id", "Bahasa Indonesia"),
];

fn raw(lang: &str) -> Option<&'static str> {
    Some(match lang {
        "en" => include_str!("../ui/locales/en.json"),
        "zh-CN" => include_str!("../ui/locales/zh-CN.json"),
        "zh-TW" => include_str!("../ui/locales/zh-TW.json"),
        "ja" => include_str!("../ui/locales/ja.json"),
        "ko" => include_str!("../ui/locales/ko.json"),
        "es" => include_str!("../ui/locales/es.json"),
        "fr" => include_str!("../ui/locales/fr.json"),
        "de" => include_str!("../ui/locales/de.json"),
        "ru" => include_str!("../ui/locales/ru.json"),
        "pt-BR" => include_str!("../ui/locales/pt-BR.json"),
        "th" => include_str!("../ui/locales/th.json"),
        "id" => include_str!("../ui/locales/id.json"),
        _ => return None,
    })
}

struct Dict {
    map: HashMap<String, String>,
    /// Keys with {0}.. placeholders: (prefix/suffix pieces, placeholder order, key).
    patterns: Vec<(Vec<String>, Vec<usize>, String)>,
    json: String,
}

fn dicts() -> &'static HashMap<&'static str, Dict> {
    static D: OnceLock<HashMap<&'static str, Dict>> = OnceLock::new();
    D.get_or_init(|| {
        let mut out = HashMap::new();
        for (code, _) in LANGUAGES {
            let Some(text) = raw(code) else { continue };
            let map: HashMap<String, String> = serde_json::from_str(text).unwrap_or_else(|e| {
                tracing::error!("locale {code}: {e}");
                HashMap::new()
            });
            let mut patterns = vec![];
            for k in map.keys() {
                if let Some(p) = split_pattern(k) {
                    patterns.push((p.0, p.1, k.clone()));
                }
            }
            // Longer (more specific) patterns first.
            patterns.sort_by_key(|p| std::cmp::Reverse(p.2.len()));
            let json = serde_json::to_string(&map).unwrap_or_else(|_| "{}".into());
            out.insert(*code, Dict { map, patterns, json });
        }
        out
    })
}

/// "a {0} b {1}" -> (["a ", " b ", ""], [0, 1])
fn split_pattern(k: &str) -> Option<(Vec<String>, Vec<usize>)> {
    let mut pieces = vec![];
    let mut order = vec![];
    let mut cur = String::new();
    let chars: Vec<char> = k.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' && chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()) && chars.get(i + 2) == Some(&'}') {
            pieces.push(std::mem::take(&mut cur));
            order.push(chars[i + 1].to_digit(10).unwrap() as usize);
            i += 3;
        } else {
            cur.push(chars[i]);
            i += 1;
        }
    }
    if order.is_empty() {
        return None;
    }
    pieces.push(cur);
    Some((pieces, order))
}

fn match_pattern(pieces: &[String], s: &str) -> Option<Vec<String>> {
    let mut rest = s.strip_prefix(pieces[0].as_str())?;
    let mut caps = vec![];
    for (n, piece) in pieces[1..].iter().enumerate() {
        let last = n == pieces.len() - 2;
        let idx = if last {
            if !rest.ends_with(piece.as_str()) {
                return None;
            }
            rest.len() - piece.len()
        } else if piece.is_empty() {
            return None;
        } else {
            rest.find(piece.as_str())?
        };
        caps.push(rest[..idx].to_string());
        rest = &rest[idx + piece.len()..];
    }
    Some(caps)
}

static CURRENT: RwLock<String> = RwLock::new(String::new());

pub fn set_lang(lang: &str) {
    *CURRENT.write().unwrap() = lang.to_string();
}

pub fn lang() -> String {
    let l = CURRENT.read().unwrap().clone();
    if l.is_empty() { "vi".into() } else { l }
}

fn translate_in(d: &Dict, s: &str) -> String {
    if let Some(v) = d.map.get(s) {
        return v.clone();
    }
    for (pieces, order, key) in &d.patterns {
        if let Some(caps) = match_pattern(pieces, s) {
            let mut out = d.map[key].clone();
            for (i, d_idx) in order.iter().enumerate() {
                out = out.replace(&format!("{{{d_idx}}}"), &translate_in(d, &caps[i]));
            }
            return out;
        }
    }
    s.to_string()
}

/// Translate a (possibly formatted) Vietnamese string into the current language.
pub fn tr(s: &str) -> String {
    let l = lang();
    match dicts().get(l.as_str()) {
        Some(d) => translate_in(d, s),
        None => s.to_string(),
    }
}

/// Dictionary for the web UI.
pub fn dict_json(lang: &str) -> &'static str {
    dicts().get(lang).map(|d| d.json.as_str()).unwrap_or("{}")
}

pub fn dict_map(lang: &str) -> HashMap<String, String> {
    dicts().get(lang).map(|d| d.map.clone()).unwrap_or_default()
}

/// Script injected into every window before the page loads.
pub fn init_script() -> String {
    let l = lang();
    format!("window.__LANG__ = {};window.__I18N__ = {};", serde_json::to_string(&l).unwrap(), dict_json(&l))
}

/// Windows UI language mapped to one of [`LANGUAGES`] (English when unknown).
pub fn system_language() -> String {
    let name = system_locale_name().to_ascii_lowercase();
    let pick = |c: &str| c.to_string();
    if name.starts_with("zh") {
        return pick(if name.contains("tw") || name.contains("hk") || name.contains("hant") { "zh-TW" } else { "zh-CN" });
    }
    if name.starts_with("pt") {
        return pick("pt-BR");
    }
    let base = name.split('-').next().unwrap_or("");
    LANGUAGES.iter().find(|(c, _)| *c == base).map(|(c, _)| c.to_string()).unwrap_or_else(|| "en".into())
}

fn system_locale_name() -> String {
    #[cfg(windows)]
    {
        let mut buf = [0u16; 85];
        // SAFETY: buffer of LOCALE_NAME_MAX_LENGTH wide chars.
        let n = unsafe { windows_sys::Win32::Globalization::GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if n > 1 {
            return String::from_utf16_lossy(&buf[..(n - 1) as usize]);
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        let (p, o) = split_pattern("{0} tập tin, {1} đang tải").unwrap();
        assert_eq!(p, vec!["", " tập tin, ", " đang tải"]);
        assert_eq!(o, vec![0, 1]);
        assert_eq!(match_pattern(&p, "6 tập tin, 2 đang tải").unwrap(), vec!["6", "2"]);
        assert!(match_pattern(&p, "6 files").is_none());
    }

    #[test]
    fn every_locale_parses_and_keeps_placeholders() {
        for (code, _) in LANGUAGES.iter().skip(1) {
            let map: HashMap<String, String> = serde_json::from_str(raw(code).unwrap()).unwrap_or_else(|e| panic!("{code}: {e}"));
            for (k, v) in &map {
                for i in 0..4 {
                    let ph = format!("{{{i}}}");
                    assert_eq!(k.contains(&ph), v.contains(&ph), "{code}: placeholder {ph} in {k:?} -> {v:?}");
                }
            }
        }
    }

    #[test]
    fn english_translates_formatted() {
        set_lang("en");
        assert_eq!(tr("Thêm tải mới..."), dicts()["en"].map["Thêm tải mới..."]);
        let t = tr("6 tập tin, 2 đang tải");
        assert!(t.contains('6') && t.contains('2') && !t.contains("tập tin"), "{t}");
        set_lang("vi");
    }
}
