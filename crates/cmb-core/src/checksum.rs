//! File checksums for the Properties dialog.

use md5::Digest;
use std::io::Read;
use std::path::Path;

/// `algo`: "md5" | "sha1" | "sha256". Returns lower-case hex.
pub fn file_checksum(path: &Path, algo: &str) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 1 << 20];
    macro_rules! run {
        ($h:expr) => {{
            let mut h = $h;
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()
        }};
    }
    Ok(match algo {
        "md5" => run!(md5::Md5::new()),
        "sha1" => run!(sha1::Sha1::new()),
        _ => run!(sha2::Sha256::new()),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_values() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.txt");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(super::file_checksum(&p, "md5").unwrap(), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(super::file_checksum(&p, "sha1").unwrap(), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(super::file_checksum(&p, "sha256").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
