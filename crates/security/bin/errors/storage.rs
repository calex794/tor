use super::Report;
use flate2::read::MultiGzDecoder;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const MIB: u64 = 1024 * 1024;
const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;
const ROOT: &str = "/var/lib/tor-errors";
const LOGS: &str = "/var/log/tor-errors";

#[derive(Default, Deserialize, Serialize)]
struct State {
    report: Report,
    cursors: BTreeMap<String, u64>,
    active: Option<String>,
}

fn read_log(mut reader: impl BufRead, report: &mut Report) -> io::Result<u64> {
    let mut consumed = 0;
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = reader.by_ref().take(4097).read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        let mut size = n;
        if !line.ends_with(b"\n") {
            if n < 4097 {
                break;
            }
            let skipped = reader.skip_until(b'\n')?;
            if skipped == 0 {
                break;
            }
            size += skipped;
        }
        consumed += size as u64;
        if consumed > 64 * MIB {
            return Err(INVALID.into());
        }
        report.ingest(if n > 4096 { &[] } else { &line });
    }
    Ok(consumed)
}

fn regular(path: &Path) -> io::Result<File> {
    if !path.symlink_metadata()?.is_file() {
        return Err(INVALID.into());
    }
    File::open(path)
}

fn collect(dir: &Path, state: &mut State) -> io::Result<()> {
    let mut next = BTreeMap::new();
    let mut current = None;
    for i in (0..=7).rev() {
        let name = if i == 0 {
            "pages.log".to_owned()
        } else {
            format!("pages.log.{i}")
        };
        for gzip in [false, true] {
            let path = dir.join(if gzip {
                format!("{name}.gz")
            } else {
                name.clone()
            });
            let mut file = match regular(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound && i != 0 => continue,
                other => other?,
            };
            let meta = file.metadata()?;
            let key = format!("{}:{}:{gzip}", meta.dev(), meta.ino());
            if next.contains_key(&key) || meta.len() > 64 * MIB {
                return Err(INVALID.into());
            }
            if i == 0 {
                current = Some(key.clone());
            }
            // delaycompress keeps the preceding inode readable for a full
            // rotation. Never replay a recompressed copy after initial import.
            let offset = if gzip {
                if state.active.is_none() {
                    let stream = MultiGzDecoder::new(file).take(64 * MIB + 1);
                    read_log(BufReader::new(stream), &mut state.report)?;
                } else if !state.cursors.contains_key(&key)
                    && state
                        .active
                        .as_ref()
                        .is_some_and(|s| !dir.join("pages.log.1").exists() && !next.contains_key(s))
                {
                    state.report.partial = true;
                }
                meta.len()
            } else {
                let mut offset = state.cursors.get(&key).copied().unwrap_or(0);
                if offset > meta.len() {
                    offset = 0;
                    state.report.partial = true;
                }
                file.seek(SeekFrom::Start(offset))?;
                let end = offset
                    + read_log(
                        BufReader::new(file.take(meta.len() - offset)),
                        &mut state.report,
                    )?;
                if i > 0 && end < meta.len() {
                    state.report.partial = true;
                }
                end
            };
            next.insert(key, offset);
            break;
        }
    }
    if state.active.as_ref().is_some_and(|k| !next.contains_key(k)) {
        state.report.partial = true;
    }
    state.active = current;
    state.cursors = next;
    Ok(())
}

fn atomic(path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    if tmp.try_exists()? {
        fs::remove_file(&tmp)?;
    }
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(data)?;
    f.set_permissions(fs::Permissions::from_mode(mode))?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    File::open(path.parent().ok_or(INVALID)?)?.sync_all()
}

pub(crate) fn run() -> io::Result<()> {
    let root = Path::new(ROOT);
    for dir in [
        root.to_owned(),
        root.join("private"),
        root.join("public"),
        Path::new(LOGS).to_owned(),
    ] {
        if dir.canonicalize()? != dir || !dir.is_dir() {
            return Err(INVALID.into());
        }
    }
    let lock = File::open(root.join("private"))?;
    lock.try_lock().map_err(|_| io::ErrorKind::WouldBlock)?;
    let path = root.join("private/state.json");
    let mut state = match regular(&path) {
        Ok(f) if f.metadata()?.len() <= 8 * MIB => {
            let saved: State = serde_json::from_reader(BufReader::new(f))?;
            if saved.report.version != 1 {
                return Err(INVALID.into());
            }
            saved
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => State::default(),
        _ => return Err(INVALID.into()),
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| INVALID)?
        .as_secs();
    state.report.prepare(now);
    collect(Path::new(LOGS), &mut state)?;
    let snapshot = serde_json::to_vec(&state.report)?;
    let private = serde_json::to_vec(&state)?;
    if snapshot.len() > 2 * MIB as usize || private.len() > 8 * MIB as usize {
        return Err(INVALID.into());
    }
    atomic(&path, &private, 0o600)?;
    atomic(&root.join("public/summary.json"), &snapshot, 0o640)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::GzEncoder, Compression};

    #[test]
    fn restart_rotation_and_partial_lines() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("tor-errors-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let log = dir.join("pages.log");
        let old = dir.join("pages.log.1");
        let mut gz = GzEncoder::new(
            File::create(dir.join("pages.log.2.gz"))?,
            Compression::fast(),
        );
        gz.write_all(b"old\n")?;
        gz.finish()?;
        fs::write(&log, b"invalid\npartial")?;
        let mut state = State::default();
        state.report.prepare(86400);
        collect(&dir, &mut state)?;
        let mut state: State = serde_json::from_slice(&serde_json::to_vec(&state)?)?;
        collect(&dir, &mut state)?;
        assert_eq!(state.report.days[&1].invalid, 2);
        fs::rename(&log, &old)?;
        OpenOptions::new()
            .append(true)
            .open(&old)?
            .write_all(b"\n")?;
        fs::write(&log, format!("{}\n", "x".repeat(9000)))?;
        collect(&dir, &mut state)?;
        assert_eq!(state.report.days[&1].invalid, 4);
        assert!(!state.report.partial);
        fs::write(&log, b"")?;
        collect(&dir, &mut state)?;
        assert!(state.report.partial);
        fs::remove_dir_all(dir)
    }
}
