//! Default download categories (same grouping users know from classic download managers).

pub const GENERAL: &str = "General";

pub const CATEGORIES: &[(&str, &[&str])] = &[
    ("Compressed", &["zip", "rar", "7z", "gz", "tgz", "bz2", "xz", "tar", "arj", "ace", "sit", "sitx", "sea", "lzh", "z", "cab", "iso", "img"]),
    ("Documents", &["doc", "docx", "pdf", "ppt", "pptx", "pps", "xls", "xlsx", "odt", "ods", "odp", "rtf", "txt", "epub", "csv"]),
    ("Music", &["mp3", "wav", "wma", "mpa", "ram", "ra", "aac", "aif", "aiff", "m4a", "flac", "ogg", "opus", "mid"]),
    ("Programs", &["exe", "msi", "msu", "msix", "appx", "apk", "dmg", "pkg", "deb", "rpm", "bat", "jar"]),
    ("Video", &["avi", "mpg", "mpe", "mpeg", "asf", "wmv", "mov", "qt", "rm", "rmvb", "mp4", "flv", "m4v", "webm", "ogv", "mkv", "ts", "3gp", "m3u8"]),
];

/// Names of all categories, General first.
pub fn all() -> Vec<&'static str> {
    std::iter::once(GENERAL).chain(CATEGORIES.iter().map(|(n, _)| *n)).collect()
}

pub fn for_file_name(name: &str) -> &'static str {
    let ext = match name.rsplit_once('.') {
        Some((_, e)) => e.to_ascii_lowercase(),
        None => return GENERAL,
    };
    for (cat, exts) in CATEGORIES {
        if exts.contains(&ext.as_str()) || (ext.len() == 3 && (ext.starts_with("r0") || ext.starts_with("r1")) && *cat == "Compressed") {
            return cat;
        }
    }
    GENERAL
}

#[cfg(test)]
mod tests {
    #[test]
    fn categorize() {
        assert_eq!(super::for_file_name("a.ZIP"), "Compressed");
        assert_eq!(super::for_file_name("movie.mkv"), "Video");
        assert_eq!(super::for_file_name("setup.exe"), "Programs");
        assert_eq!(super::for_file_name("noext"), "General");
        assert_eq!(super::for_file_name("part.r01"), "Compressed");
    }
}
