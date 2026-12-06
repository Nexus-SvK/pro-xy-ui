//! Reading the end of pro-xy's log without loading the whole file.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const BLOCK: u64 = 16 * 1024;

/// The last `max_lines` lines of `path`, oldest first; `None` when the file doesn't exist.
/// Invalid UTF-8 is replaced rather than failing, since logs can contain any bytes.
pub fn tail(path: &Path, max_lines: usize) -> io::Result<Option<Vec<String>>> {
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if max_lines == 0 {
        return Ok(Some(Vec::new()));
    }
    let len = file.metadata()?.len();
    let mut start = len;
    let mut buf: Vec<u8> = Vec::new();
    // Read backwards until the buffer holds more line breaks than lines wanted
    // (one extra, because the last line usually ends with a break).
    while start > 0 && buf.iter().filter(|b| **b == b'\n').count() <= max_lines {
        let step = BLOCK.min(start);
        start -= step;
        file.seek(SeekFrom::Start(start))?;
        let mut block = vec![0; usize::try_from(step).map_err(io::Error::other)?];
        file.read_exact(&mut block)?;
        block.extend_from_slice(&buf);
        buf = block;
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let from = lines.len().saturating_sub(max_lines);
    // A partial first line (cut by the block boundary) is dropped by taking only the tail.
    Ok(Some(
        lines[from..]
            .iter()
            .map(|l| l.trim_end_matches('\r').to_owned())
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn missing_file_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(tail(&dir.path().join("nope.log"), 10).unwrap(), None);
    }

    #[test]
    fn returns_the_last_lines_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.log");
        fs::write(&path, "one\ntwo\nthree\nfour\n").unwrap();
        assert_eq!(tail(&path, 2).unwrap().unwrap(), ["three", "four"]);
        assert_eq!(
            tail(&path, 10).unwrap().unwrap(),
            ["one", "two", "three", "four"]
        );
        assert_eq!(tail(&path, 0).unwrap().unwrap(), Vec::<String>::new());
    }

    #[test]
    fn works_across_block_boundaries_and_without_a_final_newline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.log");
        let text: String = (0..20_000)
            .map(|i| format!("line {i} {}\n", "x".repeat(i % 50)))
            .collect();
        fs::write(&path, format!("{text}last without newline")).unwrap();
        let lines = tail(&path, 3).unwrap().unwrap();
        assert_eq!(lines[0], format!("line 19998 {}", "x".repeat(19998 % 50)));
        assert_eq!(lines[1], format!("line 19999 {}", "x".repeat(19999 % 50)));
        assert_eq!(lines[2], "last without newline");
    }

    #[test]
    fn invalid_utf8_and_crlf_are_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("odd.log");
        fs::write(&path, b"ok\r\nbad \xff byte\r\n").unwrap();
        assert_eq!(
            tail(&path, 5).unwrap().unwrap(),
            ["ok", "bad \u{fffd} byte"]
        );
    }
}
