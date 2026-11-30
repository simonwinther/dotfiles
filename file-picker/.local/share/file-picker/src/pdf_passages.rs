//! Background PDF text extraction and the shared, versioned passage cache.
use crate::{Options, Result, changed_time, home, scan_command, terminate_with_parent};
use base64::{Engine as _, engine::general_purpose::URL_SAFE};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use nucleo::Injector;
use rusqlite::{Connection, params};
use std::{
    env,
    fmt::Write as _,
    fs,
    io::{self, Read, Write as _},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Clone, Debug)]
pub(crate) struct Passage {
    pub path: Arc<Path>,
    pub page: u32,
    pub text: String,
}

#[derive(Default)]
struct Worker {
    stopped: bool,
    child: Option<Child>,
}

pub(crate) struct PassageScan {
    worker: Arc<Mutex<Worker>>,
    thread: Option<JoinHandle<std::result::Result<(), String>>>,
}

impl PassageScan {
    pub fn start(options: &Options, injector: Injector<Passage>) -> Result<Self> {
        let command = scan_command(&options.root, options.all, true)?;
        let worker = Arc::new(Mutex::new(Worker::default()));
        let background = Arc::clone(&worker);
        let thread = thread::Builder::new()
            .name("pdf-passages".into())
            .spawn(move || scan(command, &background, injector).map_err(|e| e.to_string()))?;
        Ok(Self {
            worker,
            thread: Some(thread),
        })
    }

    pub fn poll(&mut self) -> Result<bool> {
        if self.thread.as_ref().is_some_and(|job| !job.is_finished()) {
            return Ok(false);
        }
        if let Some(job) = self.thread.take() {
            job.join().map_err(|_| "PDF indexing thread stopped")??;
        }
        Ok(true)
    }
}

impl Drop for PassageScan {
    fn drop(&mut self) {
        let mut worker = self.worker.lock().unwrap();
        worker.stopped = true;
        if let Some(child) = &mut worker.child {
            let _ = child.kill();
        }
        // The worker owns the stdout reader and reaps its child after the pipe closes.
    }
}

fn output(mut command: Command, worker: &Mutex<Worker>) -> io::Result<(ExitStatus, Vec<u8>)> {
    let mut stdout = {
        let mut state = worker.lock().unwrap();
        if state.stopped {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "PDF picker closed",
            ));
        }
        let mut child = terminate_with_parent(&mut command)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        state.child = Some(child);
        stdout
    };
    let mut bytes = Vec::new();
    let read = stdout.read_to_end(&mut bytes);
    drop(stdout);
    let mut child = worker.lock().unwrap().child.take().unwrap();
    if read.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    read?;
    Ok((status, bytes))
}

fn cache(path: &Path) -> Result<Connection> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().unwrap())?;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_millis(200))?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS documents (path BLOB PRIMARY KEY, stamp TEXT, passages BLOB)",
    )?;
    Ok(db)
}

fn stamp(m: &fs::Metadata) -> String {
    let ns = |sec: i64, nsec: i64| sec as i128 * 1_000_000_000 + nsec as i128;
    format!(
        "{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.size(),
        ns(m.mtime(), m.mtime_nsec()),
        ns(m.ctime(), m.ctime_nsec())
    )
}

fn read_cached(db: &Connection, path: &Path, stamp: &str) -> Option<String> {
    let bytes: Vec<u8> = db
        .query_row(
            "SELECT passages FROM documents WHERE path=? AND stamp=?",
            params![path.as_os_str().as_bytes(), stamp],
            |r| r.get(0),
        )
        .ok()?;
    let mut rows = String::new();
    ZlibDecoder::new(bytes.as_slice())
        .read_to_string(&mut rows)
        .ok()?;
    Some(rows)
}

fn write_cached(db: &Connection, path: &Path, stamp: &str, rows: &str) -> Result<()> {
    let mut zip = ZlibEncoder::new(Vec::new(), Compression::fast());
    zip.write_all(rows.as_bytes())?;
    db.execute(
        "INSERT OR REPLACE INTO documents VALUES (?, ?, ?)",
        params![path.as_os_str().as_bytes(), stamp, zip.finish()?],
    )?;
    Ok(())
}

fn passage_rows(path: &Path, document: &str) -> String {
    // Keep the v1 format readable by both the native picker and older installations.
    let id = URL_SAFE.encode(path.as_os_str().as_bytes());
    let name: String = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { '�' } else { c })
        .collect();
    let mut rows = String::new();
    let mut passage = String::new();
    for (index, page) in document.split('\x0c').enumerate() {
        let number = index + 1;
        // A blank line ends a paragraph; also flush at each page boundary.
        for line in page.lines().chain(std::iter::once("")) {
            let line = line.trim();
            if line.is_empty() {
                if !passage.is_empty() {
                    writeln!(rows, "{id}\t{number}\t{name} · p. {number}\t{passage}").unwrap();
                    passage.clear();
                }
                continue;
            }
            let mut words = line
                .split(|c: char| c.is_whitespace() || c.is_control())
                .filter(|word| !word.is_empty());
            if let Some(first) = words.next() {
                if !passage.is_empty() && !passage.ends_with('-') {
                    passage.push(' ');
                }
                passage.push_str(first);
            }
            for word in words {
                passage.push(' ');
                passage.push_str(word);
            }
        }
    }
    rows
}

fn scan(command: Command, worker: &Mutex<Worker>, injector: Injector<Passage>) -> Result<()> {
    let (status, bytes) = output(command, worker)?;
    if !status.success() {
        return Err(format!("PDF scan failed ({status})").into());
    }
    let mut paths: Vec<_> = bytes
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .filter_map(|raw| {
            let path = Path::new(std::ffi::OsStr::from_bytes(raw));
            let metadata = path.metadata().ok()?;
            Some((changed_time(&metadata), path))
        })
        .collect();
    paths.sort_unstable_by(|(a, pa), (b, pb)| b.cmp(a).then_with(|| pa.cmp(pb)));
    let cache_root = env::var_os("XDG_CACHE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".cache"));
    let db = cache(&cache_root.join("file-picker/pdf-passages-v1.sqlite3")).ok();
    for (_, path) in paths {
        if worker.lock().unwrap().stopped {
            break;
        }
        let Ok(metadata) = path.metadata() else {
            continue;
        };
        let stamp = stamp(&metadata);
        let rows = if let Some(rows) = db.as_ref().and_then(|db| read_cached(db, path, &stamp)) {
            rows
        } else {
            let mut command = Command::new("pdftotext");
            command.args(["-enc", "UTF-8"]).arg(path).arg("-");
            let (status, text) = output(command, worker)?;
            if !status.success() {
                continue;
            }
            let rows = passage_rows(path, &String::from_utf8_lossy(&text));
            if let Some(db) = &db {
                let _ = write_cached(db, path, &stamp, &rows);
            }
            rows
        };
        let path: Arc<Path> = Arc::from(path);
        for (i, row) in rows.lines().enumerate() {
            if i % 128 == 0 && worker.lock().unwrap().stopped {
                return Ok(());
            }
            let mut fields = row.splitn(4, '\t');
            let page = fields.nth(1).and_then(|s| s.parse::<u32>().ok());
            if let (Some(page), Some(text)) = (page, fields.nth(1))
                && page > 0
            {
                injector.push(
                    Passage {
                        path: path.clone(),
                        page,
                        text: text.to_owned(),
                    },
                    |item, cols| cols[0] = item.text.as_str().into(),
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn extraction_keeps_physical_pages_and_joins_wrapped_terms() {
        let rows = passage_rows(
            Path::new("/tmp/a\nb.PDF"),
            "Title\n\nnon-\nmaximum\nsuppression\tworks.\n\x0c\x0cPage three",
        );
        let fields: Vec<_> = rows
            .lines()
            .map(|row| row.split('\t').collect::<Vec<_>>())
            .collect();
        assert_eq!(fields.len(), 3);
        assert_eq!(
            fields[1][1..],
            ["1", "a�b.PDF · p. 1", "non-maximum suppression works."]
        );
        assert_eq!(fields[2][1], "3");
    }

    #[test]
    fn cache_is_private_and_stamped() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("cache/pdf-passages-v1.sqlite3");
        let db = cache(&file).unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let pdf = Path::new("/tmp/document.pdf");
        let rows = "cGF0aA==\t3\tfile · p. 3\tneedle\n";
        write_cached(&db, pdf, "one", rows).unwrap();
        assert_eq!(read_cached(&db, pdf, "one").as_deref(), Some(rows));
        assert!(read_cached(&db, pdf, "two").is_none());
    }
}
