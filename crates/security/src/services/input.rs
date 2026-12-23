use flate2::read::MultiGzDecoder;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

pub const MAX_LINE: usize = 1024;

/// Invalid UTF-8, torn and oversized records each produce one invalid event.
/// Drain the rest of the line without buffering it or reflecting its contents.
pub fn lines(mut reader: impl BufRead, mut accept: impl FnMut(&str)) -> io::Result<()> {
    let mut buffer = Vec::with_capacity(MAX_LINE + 1);
    loop {
        buffer.clear();
        let size = reader
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut buffer)?;
        if size == 0 {
            return Ok(());
        }
        if !buffer.ends_with(b"\n") {
            reader.skip_until(b'\n')?;
            accept("");
        } else if size > MAX_LINE {
            accept("");
        } else {
            accept(std::str::from_utf8(&buffer).unwrap_or_default());
        }
    }
}

pub fn files(paths: &[PathBuf], mut accept: impl FnMut(&str)) -> io::Result<()> {
    if !(1..=32).contains(&paths.len()) {
        return Err(io::Error::other("invalid input count"));
    }
    let mut ids = HashSet::new();
    for path in paths {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || !ids.insert((meta.dev(), meta.ino())) {
            return Err(io::Error::other("expected distinct regular files"));
        }
        let reader = BufReader::with_capacity(64 * 1024, file);
        if path.extension().is_some_and(|s| s == "gz") {
            lines(BufReader::new(MultiGzDecoder::new(reader)), &mut accept)?;
        } else {
            lines(reader, &mut accept)?;
        }
    }
    Ok(())
}
