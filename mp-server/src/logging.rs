// SPDX-License-Identifier: GPL-3.0-or-later
//! Zero-file-I/O logging facade for `vicelink-mp-server`.
//!
//! All server log lines are forwarded to the standard [`log`] crate and, when configured,
//! to an in-process callback supplied by the host (e.g. the MP DLL's async log ring or the
//! standalone executable's stdout printer). No file is ever opened per log line: the standalone
//! server's [`DailyFileLog`] keeps one file open per day.

use std::fmt;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Severity level passed to an optional [`LogCallback`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

impl LogLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
        }
    }
}

/// Callback invoked for every server log message when configured on [`crate::Config`].
pub type LogCallback = Arc<dyn Fn(LogLevel, &str) + Send + Sync>;

/// Lightweight cloneable logger that writes to [`log`] and an optional callback.
#[derive(Clone, Default)]
pub struct Logger {
    callback: Option<LogCallback>,
}

impl Logger {
    /// Creates a logger that forwards solely to the [`log`] facade.
    pub fn new() -> Self {
        Self { callback: None }
    }

    /// Creates a logger that forwards to both the [`log`] facade and `cb`.
    pub fn with_callback(cb: impl Fn(LogLevel, &str) + Send + Sync + 'static) -> Self {
        Self { callback: Some(Arc::new(cb)) }
    }

    /// Creates a logger from a pre-wrapped [`LogCallback`].
    pub fn from_arc(cb: LogCallback) -> Self {
        Self { callback: Some(cb) }
    }

    /// Emits a log line at `level`.
    pub fn emit(&self, level: LogLevel, msg: &str) {
        match level {
            LogLevel::Error => log::error!(target: "vicelink_mp_server", "{msg}"),
            LogLevel::Warn => log::warn!(target: "vicelink_mp_server", "{msg}"),
            LogLevel::Info => log::info!(target: "vicelink_mp_server", "{msg}"),
            LogLevel::Debug => log::debug!(target: "vicelink_mp_server", "{msg}"),
        }
        if let Some(cb) = &self.callback {
            cb(level, msg);
        }
    }

    pub fn error(&self, msg: impl AsRef<str>) {
        self.emit(LogLevel::Error, msg.as_ref());
    }

    pub fn warn(&self, msg: impl AsRef<str>) {
        self.emit(LogLevel::Warn, msg.as_ref());
    }

    pub fn info(&self, msg: impl AsRef<str>) {
        self.emit(LogLevel::Info, msg.as_ref());
    }

    pub fn debug(&self, msg: impl AsRef<str>) {
        self.emit(LogLevel::Debug, msg.as_ref());
    }
}

impl fmt::Debug for Logger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Logger")
            .field("has_callback", &self.callback.is_some())
            .finish()
    }
}

/// UTC `(year, month, day, hour, minute, second)` for Unix time `secs` (proleptic Gregorian).
pub fn utc_parts(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, (rem / 3600) as u32, (rem % 3600 / 60) as u32, (rem % 60) as u32)
}

/// Seconds since the Unix epoch now.
pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn log_name(secs: u64) -> String {
    let (y, m, d, ..) = utc_parts(secs);
    format!("server-{y:04}-{m:02}-{d:02}.log")
}

/// Daily log files (`server-YYYY-MM-DD.log`, UTC) to delete so `keep_days` days remain, today included.
pub fn logs_to_prune(names: impl IntoIterator<Item = String>, now_secs: u64, keep_days: u32) -> Vec<String> {
    let oldest_kept = log_name(now_secs.saturating_sub(u64::from(keep_days.saturating_sub(1)) * 86_400));
    let shape = |n: &str| n.len() == oldest_kept.len() && n.starts_with("server-") && n.ends_with(".log");
    names.into_iter().filter(|n| shape(n) && *n < oldest_kept).collect()
}

/// One log file per UTC day in `dir`, older ones deleted after `keep_days`. Lines carry a UTC time.
pub struct DailyFileLog {
    dir: PathBuf,
    keep_days: u32,
    /// `(file name, open file)`; `None` after a failed open (retried on the next day).
    current: Mutex<Option<(String, Option<File>)>>,
}

impl DailyFileLog {
    pub fn new(dir: &Path, keep_days: u32) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self { dir: dir.to_path_buf(), keep_days: keep_days.max(1), current: Mutex::new(None) })
    }

    pub fn write(&self, level: LogLevel, msg: &str) {
        let now = unix_now();
        let name = log_name(now);
        let Ok(mut cur) = self.current.lock() else { return };
        if cur.as_ref().is_none_or(|(n, _)| *n != name) {
            let file = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join(&name));
            if let Err(e) = &file {
                eprintln!("[WARN] cannot write log file {}: {e}", self.dir.join(&name).display());
            }
            *cur = Some((name, file.ok()));
            if let Ok(rd) = std::fs::read_dir(&self.dir) {
                let names = rd.filter_map(Result::ok).filter_map(|e| e.file_name().into_string().ok());
                for old in logs_to_prune(names, now, self.keep_days) {
                    let _ = std::fs::remove_file(self.dir.join(old));
                }
            }
        }
        if let Some((_, Some(f))) = cur.as_mut() {
            let (_, _, _, h, mi, s) = utc_parts(now);
            let _ = writeln!(f, "{h:02}:{mi:02}:{s:02} [{}] {msg}", level.as_str());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_dates() {
        assert_eq!(utc_parts(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(utc_parts(951_782_400), (2000, 2, 29, 0, 0, 0));
        assert_eq!(utc_parts(1_797_172_496), (2026, 12, 13, 14, 34, 56));
    }

    #[test]
    fn prune_keeps_the_last_days() {
        let now = 1_797_172_496; // 2026-12-13
        let names = ["server-2026-11-29.log", "server-2026-11-30.log", "server-2026-12-13.log", "notes.log", "server-x.log"]
            .map(String::from);
        assert_eq!(logs_to_prune(names.clone(), now, 14), vec!["server-2026-11-29.log".to_owned()]);
        assert_eq!(logs_to_prune(names, now, 1).len(), 2);
    }

    #[test]
    fn file_log_writes_lines() {
        let dir = std::env::temp_dir().join(format!("g2mp_logs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = DailyFileLog::new(&dir, 14).unwrap();
        log.write(LogLevel::Info, "hello");
        let text = std::fs::read_to_string(dir.join(log_name(unix_now()))).unwrap();
        assert!(text.ends_with("[INFO] hello\n"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
