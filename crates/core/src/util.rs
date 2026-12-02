//! Utility functions shared across termide crates.

use std::io::Read;
use std::path::Path;

/// Replace home directory prefix with `~` for display.
/// E.g. "/home/user/projects/foo" → "~/projects/foo"
pub fn shorten_home_path(path: &str) -> String {
    match dirs::home_dir() {
        Some(home) => shorten_under(path, &home.display().to_string()),
        None => path.to_string(),
    }
}

/// `path` with `home` shown as `~` when it is `home` or lies under it:
/// `/home/alice` is not under `/home/al`.
fn shorten_under(path: &str, home: &str) -> String {
    let home = home.trim_end_matches(['/', std::path::MAIN_SEPARATOR]);
    if home.is_empty() {
        return path.to_string();
    }
    match path.strip_prefix(home) {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', std::path::MAIN_SEPARATOR]) => {
            format!("~{rest}")
        }
        _ => path.to_string(),
    }
}

/// Check if file appears to be binary (has null bytes in first 8KB).
///
/// This is a heuristic: text files rarely contain null bytes,
/// while binary files (executables, images, etc.) typically do.
pub fn is_binary_file(path: &Path) -> bool {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut reader = std::io::BufReader::new(file);
    let mut buffer = [0u8; 8192];
    let bytes_read = match reader.read(&mut buffer) {
        Ok(n) => n,
        Err(_) => return false,
    };
    buffer[..bytes_read].contains(&0)
}

/// Whether the whole file is valid UTF-8, read in pieces so a large file
/// costs no more memory than a small one. A file that cannot be read counts
/// as valid: whoever opens it then reports why.
pub fn is_utf8_file(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return true;
    };
    let mut buffer = vec![0u8; 64 * 1024];
    // Bytes of a character cut by the end of the previous piece.
    let mut carried = 0;
    loop {
        let read = match file.read(&mut buffer[carried..]) {
            Ok(0) => return carried == 0,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return true,
        };
        let filled = carried + read;
        match std::str::from_utf8(&buffer[..filled]) {
            Ok(_) => carried = 0,
            // An invalid sequence, not one the next piece may complete.
            Err(e) if e.error_len().is_some() => return false,
            Err(e) => {
                let valid = e.valid_up_to();
                buffer.copy_within(valid..filled, 0);
                carried = filled - valid;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_utf8_whole_even_where_a_piece_cuts_a_character() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        // A two-byte character straddling the first 64 KiB piece.
        let mut straddling = vec![b'a'; 64 * 1024 - 1];
        straddling.extend("é and more".as_bytes());
        assert!(is_utf8_file(&write("straddling.txt", &straddling)));
        assert!(is_utf8_file(&write("empty.txt", b"")));

        // Raw gzip bytes past the first piece, as in a build log.
        let mut log = vec![b'a'; 100 * 1024];
        log.extend(b"\x1f\x8b\x08\0 text again\n");
        assert!(!is_utf8_file(&write("build.log", &log)));
        // A character cut by the end of the file.
        assert!(!is_utf8_file(&write(
            "cut.txt",
            "é".as_bytes().split_at(1).0
        )));
    }

    #[test]
    fn only_the_home_directory_and_what_lies_under_it_become_tilde() {
        assert_eq!(shorten_under("/home/al", "/home/al"), "~");
        assert_eq!(shorten_under("/home/al/x", "/home/al"), "~/x");
        assert_eq!(shorten_under("/home/alice/x", "/home/al"), "/home/alice/x");
        assert_eq!(shorten_under("/etc/passwd", "/home/al"), "/etc/passwd");
        assert_eq!(shorten_under("/home/al/x", "/home/al/"), "~/x");
        assert_eq!(shorten_under("/x", "/"), "/x");
    }
}
