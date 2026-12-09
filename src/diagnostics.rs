//! Local, bounded operational diagnostics. Never record HID events, input
//! text, configuration contents or raw firmware files. Compiler diagnostics
//! may contain source snippets and paths, so review logs before sharing them.
use anyhow::{bail, Context, Result};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 1024 * 1024;
const MAX_DETAIL_CHARS: usize = 2048;
const LOG_NAMES: [&str; 3] = [
    "diagnostics.jsonl",
    "diagnostics.1.jsonl",
    "diagnostics.2.jsonl",
];

pub struct DiagnosticLog {
    directory: Option<PathBuf>,
    home: Option<String>,
    error: Option<String>,
}

impl DiagnosticLog {
    pub fn new() -> Self {
        let directory = crate::oryx_api::cache_dir().map(|p| p.join("logs"));
        Self {
            home: directories::UserDirs::new().map(|u| u.home_dir().to_string_lossy().into_owned()),
            error: directory.as_ref().err().map(|e| format!("{e:#}")),
            directory: directory.ok(),
        }
    }

    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Nonfatal: diagnostic failures never prevent firmware operations.
    pub fn record(&mut self, component: &'static str, event: &'static str, detail: &str) {
        let Some(directory) = &self.directory else {
            return;
        };
        let detail = sanitize(detail, self.home.as_deref());
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let result = (|| -> Result<()> {
            let mut line = serde_json::to_vec(&serde_json::json!({
                "timestamp_ms": timestamp_ms,
                "version": env!("CARGO_PKG_VERSION"),
                "pid": std::process::id(),
                "component": component,
                "event": event,
                "detail": detail,
            }))?;
            line.push(b'\n');
            append_record(directory, &line, MAX_LOG_BYTES)
        })();
        self.error = result.err().map(|e| format!("{e:#}"));
    }

    pub fn output(&mut self, component: &'static str, line: &str) {
        let clean = strip_terminal(line);
        let lower = clean.to_ascii_lowercase();
        let event = if lower.contains("warning:") {
            "warning"
        } else if lower.contains("error:") || lower.contains("fatal error") {
            "error_output"
        } else {
            "output"
        };
        // Layout identity is already represented by the build's state marker.
        if clean.starts_with("Embedded firmware state identity:") {
            return;
        }
        self.record(component, event, &clean);
    }
}

fn regular_size(path: &Path) -> Result<Option<u64>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    bail!("refusing a linked diagnostic file");
                }
            }
            Ok(Some(meta.len()))
        }
        Ok(_) => bail!("refusing a non-regular diagnostic file"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn ensure_directory(dir: &Path) -> Result<()> {
    if !dir.exists() {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(dir)?;
    }
    if !fs::symlink_metadata(dir)?.is_dir() {
        bail!("diagnostics directory is not a real directory");
    }
    Ok(())
}

fn private_open(path: &Path, lock: bool) -> Result<File> {
    regular_size(path)?;
    let mut options = OpenOptions::new();
    options.create(true).write(true);
    if lock {
        options.read(true).truncate(false);
    } else {
        options.append(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        bail!("diagnostic file is not regular");
    }
    Ok(file)
}

fn append_record(dir: &Path, line: &[u8], limit: u64) -> Result<()> {
    if line.len() as u64 > limit {
        bail!("diagnostic record exceeds file limit");
    }
    ensure_directory(dir)?;
    // A short-lived OS lock coordinates GUI instances and the updater helper.
    // Do not block the GUI if another process owns the lock.
    let lock = private_open(&dir.join("diagnostics.lock"), true)?;
    lock.try_lock()
        .map_err(|e| anyhow::anyhow!("diagnostics busy: {e}"))?;
    let paths = LOG_NAMES.map(|name| dir.join(name));
    let sizes = [
        regular_size(&paths[0])?,
        regular_size(&paths[1])?,
        regular_size(&paths[2])?,
    ];
    // Keep at most three bounded files even after an interrupted rotation.
    for i in 0..paths.len() {
        if sizes[i].is_some_and(|size| size > limit) {
            fs::remove_file(&paths[i])?;
        }
    }
    let current = regular_size(&paths[0])?.unwrap_or(0);
    if current.saturating_add(line.len() as u64) > limit {
        if regular_size(&paths[2])?.is_some() {
            fs::remove_file(&paths[2])?;
        }
        for i in (0..2).rev() {
            if regular_size(&paths[i])?.is_some() {
                fs::rename(&paths[i], &paths[i + 1])?;
            }
        }
    }
    let mut file = private_open(&paths[0], false)?;
    file.write_all(line).context("writing diagnostic record")?;
    Ok(())
}

fn strip_terminal(input: &str) -> String {
    let mut chars = input.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else if !c.is_control() {
            out.push(c);
        } else if c.is_whitespace() {
            out.push(' ');
        }
    }
    out
}

fn sanitize(input: &str, home: Option<&str>) -> String {
    let mut text = strip_terminal(input);
    let lower = text.to_ascii_lowercase();
    if [
        "authorization:",
        "bearer ",
        "password=",
        "password:",
        "token=",
        "api_key=",
        "apikey=",
        "secret=",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return "[credential-like diagnostic omitted]".into();
    }
    if let Some(home) = home.filter(|home| !home.is_empty()) {
        text = text.replace(home, "~");
        if home.contains('\\') {
            text = text.replace(&home.replace('\\', "/"), "~");
        }
    }
    let redacted = text
        .split_whitespace()
        .map(|word| if word.contains("://") { "[url]" } else { word })
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = redacted.chars();
    let mut result: String = chars.by_ref().take(MAX_DETAIL_CHARS).collect();
    if chars.next().is_some() {
        result.push_str(" [truncated]");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_output_redacts_urls_home_and_terminal_sequences() {
        let text = sanitize(
            "\x1b[31mwarning:\x1b[0m /Users/example/file.c https://name:secret@example.com/path?tokenvalue=private\nnext",
            Some("/Users/example"),
        );
        assert_eq!(text, "warning: ~/file.c [url] next");
        assert_eq!(
            sanitize("Authorization: Bearer hidden", None),
            "[credential-like diagnostic omitted]"
        );
        assert_eq!(sanitize("\x1b]0;title\x07hello", None), "hello");
        assert!(sanitize(&"a".repeat(5000), None).ends_with("[truncated]"));
    }

    #[test]
    fn diagnostic_records_survive_new_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let make_log = || DiagnosticLog {
            directory: Some(dir.path().to_path_buf()),
            home: None,
            error: None,
        };
        let mut first = make_log();
        first.record("setup", "started", "fixture");
        first.output("build", "warning: example compiler diagnostic");
        assert!(first.error().is_none());
        drop(first);
        let mut next = make_log();
        next.record("update", "up_to_date", "");
        assert!(next.error().is_none());
        let records: Vec<serde_json::Value> = fs::read_to_string(dir.path().join(LOG_NAMES[0]))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(records.len(), 3);
        assert_eq!(records[0]["component"], "setup");
        assert_eq!(records[1]["event"], "warning");
        assert_eq!(records[2]["event"], "up_to_date");
        assert!(records.iter().all(|record| record["timestamp_ms"].is_u64()));
    }

    #[test]
    fn rotation_bounds_files_and_retains_newest_records() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..10 {
            let line = format!("record-{n:02}\n");
            append_record(dir.path(), line.as_bytes(), 20).unwrap();
        }
        assert_eq!(
            fs::read_to_string(dir.path().join(LOG_NAMES[0])).unwrap(),
            "record-08\nrecord-09\n"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join(LOG_NAMES[1])).unwrap(),
            "record-06\nrecord-07\n"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join(LOG_NAMES[2])).unwrap(),
            "record-04\nrecord-05\n"
        );
        for name in LOG_NAMES {
            assert!(fs::metadata(dir.path().join(name)).unwrap().len() <= 20);
        }
        assert!(append_record(dir.path(), &[0; 21], 20).is_err());
    }

    #[test]
    fn unavailable_diagnostic_storage_is_nonfatal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("not-a-directory");
        fs::write(&path, "keep").unwrap();
        let mut log = DiagnosticLog {
            directory: Some(path.clone()),
            home: None,
            error: None,
        };
        log.record("test", "failure", "example");
        assert!(log.error().is_some());
        assert_eq!(fs::read_to_string(path).unwrap(), "keep");
    }

    #[cfg(unix)]
    #[test]
    fn diagnostic_writer_refuses_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("outside");
        fs::write(&other, "keep").unwrap();
        std::os::unix::fs::symlink(&other, dir.path().join(LOG_NAMES[0])).unwrap();
        assert!(append_record(dir.path(), b"record\n", 20).is_err());
        assert_eq!(fs::read_to_string(other).unwrap(), "keep");
    }
}
