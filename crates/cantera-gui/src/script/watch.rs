//! Debounced file watching for script live-reload, using `notify` on the
//! containing folders plus a periodic `mtime` fallback.

use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher as NotifyWatcher};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use xxhash_rust::xxh3::xxh3_64;

pub const DEBOUNCE: Duration = Duration::from_millis(20);
pub const MTIME_POLL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    None,
    Changed { at: SystemTime },
    Missing(PathBuf),
}

struct FileState {
    path: PathBuf,
    dir_key: PathBuf,
    name_key: String,
    mtime: Option<SystemTime>,
    hash: Option<u64>,
    reported_missing: bool,
}

pub struct Watcher {
    notify: Option<RecommendedWatcher>,
    rx: Receiver<notify::Result<Event>>,
    watched_dirs: HashSet<PathBuf>,
    files: Vec<FileState>,
    last_event: Option<Instant>,
    last_mtime_poll: Instant,
}

fn dir_key(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let canon = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    #[cfg(windows)]
    {
        PathBuf::from(canon.to_string_lossy().to_lowercase())
    }
    #[cfg(not(windows))]
    {
        canon
    }
}

fn name_key(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    #[cfg(windows)]
    {
        name.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        name
    }
}

fn read_state(path: &Path) -> (Option<SystemTime>, Option<u64>) {
    match fs::read(path) {
        Ok(bytes) => {
            let mtime = fs::metadata(path)
                .and_then(|m| m.modified())
                .ok()
                .unwrap_or_else(SystemTime::now);
            (Some(mtime), Some(xxh3_64(&bytes)))
        }
        Err(_) => (None, None),
    }
}

impl Watcher {
    pub fn new() -> notify::Result<Self> {
        Self::with_wakeup(Arc::new(|| {}))
    }

    pub fn with_wakeup(wakeup: Arc<dyn Fn() + Send + Sync>) -> notify::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let watcher = RecommendedWatcher::new(
            move |res| {
                if tx.send(res).is_ok() {
                    wakeup();
                }
            },
            Config::default(),
        )?;
        Ok(Watcher {
            notify: Some(watcher),
            rx,
            watched_dirs: HashSet::new(),
            files: Vec::new(),
            last_event: None,
            last_mtime_poll: Instant::now(),
        })
    }

    #[cfg(test)]
    fn new_polling_only() -> Self {
        let (_tx, rx) = mpsc::channel();
        Watcher {
            notify: None,
            rx,
            watched_dirs: HashSet::new(),
            files: Vec::new(),
            last_event: None,
            last_mtime_poll: Instant::now(),
        }
    }

    /// Replaces the set of watched files. Watches their containing folders
    /// non-recursively and snapshots each file's current `mtime` and xxh3 hash.
    pub fn set_files(&mut self, files: Vec<PathBuf>) {
        let mut new_dirs: HashSet<PathBuf> = HashSet::new();
        let mut states = Vec::with_capacity(files.len());
        let mut seen = HashSet::new();

        for path in files {
            let dk = dir_key(&path);
            let nk = name_key(&path);
            if !seen.insert((dk.clone(), nk.clone())) {
                continue;
            }
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    new_dirs.insert(parent.to_path_buf());
                }
            }
            let (mtime, hash) = read_state(&path);
            states.push(FileState {
                path,
                dir_key: dk,
                name_key: nk,
                mtime,
                hash,
                reported_missing: false,
            });
        }

        if let Some(w) = &mut self.notify {
            for old in self.watched_dirs.difference(&new_dirs) {
                let _ = w.unwatch(old);
            }
            for added in new_dirs.difference(&self.watched_dirs) {
                let _ = w.watch(added, RecursiveMode::NonRecursive);
            }
        }
        self.watched_dirs = new_dirs;
        self.files = states;
        self.last_event = None;
        // Drain any stale events queued before the new file list took effect.
        while self.rx.try_recv().is_ok() {}
    }

    /// Returns whether a debounce timer is currently waiting (so the UI can
    /// schedule a repaint after [`DEBOUNCE`]).
    pub fn is_pending(&self) -> bool {
        self.last_event.is_some()
    }

    /// Polls for file changes. Events for unwatched filenames are ignored;
    /// matching events are debounced by [`DEBOUNCE`] and verified by content
    /// hash. A fallback scan runs every [`MTIME_POLL`].
    pub fn poll(&mut self, now: Instant) -> WatchEvent {
        while let Ok(res) = self.rx.try_recv() {
            if let Ok(ev) = res {
                if self.matches_any(&ev.paths) {
                    self.last_event = Some(now);
                }
            }
        }

        let due_debounce = self
            .last_event
            .is_some_and(|t| now.saturating_duration_since(t) >= DEBOUNCE);
        let due_poll = now.saturating_duration_since(self.last_mtime_poll) >= MTIME_POLL;

        if !due_debounce && !due_poll {
            return WatchEvent::None;
        }
        if due_debounce {
            self.last_event = None;
        }
        if due_poll {
            self.last_mtime_poll = now;
        }

        self.scan_files()
    }

    fn matches_any(&self, paths: &[PathBuf]) -> bool {
        for p in paths {
            let dk = dir_key(p);
            let nk = name_key(p);
            if self
                .files
                .iter()
                .any(|f| f.name_key == nk && f.dir_key == dk)
            {
                return true;
            }
        }
        false
    }

    fn scan_files(&mut self) -> WatchEvent {
        let mut changed_at: Option<SystemTime> = None;
        let mut missing: Option<PathBuf> = None;

        for f in &mut self.files {
            match fs::read(&f.path) {
                Ok(bytes) => {
                    let h = xxh3_64(&bytes);
                    let mtime = fs::metadata(&f.path)
                        .and_then(|m| m.modified())
                        .ok()
                        .unwrap_or_else(SystemTime::now);
                    if f.hash != Some(h) {
                        f.hash = Some(h);
                        f.mtime = Some(mtime);
                        f.reported_missing = false;
                        changed_at = Some(match changed_at {
                            Some(prev) => prev.max(mtime),
                            None => mtime,
                        });
                    } else {
                        f.mtime = Some(mtime);
                        f.reported_missing = false;
                    }
                }
                Err(_) => {
                    if !f.reported_missing {
                        f.reported_missing = true;
                        f.hash = None;
                        f.mtime = None;
                        if missing.is_none() {
                            missing = Some(f.path.clone());
                        }
                    }
                }
            }
        }

        if let Some(at) = changed_at {
            WatchEvent::Changed { at }
        } else if let Some(path) = missing {
            WatchEvent::Missing(path)
        } else {
            WatchEvent::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use tempfile::TempDir;

    fn wait_event(w: &mut Watcher, timeout: Duration) -> WatchEvent {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let ev = w.poll(Instant::now());
            if ev != WatchEvent::None {
                return ev;
            }
            thread::sleep(Duration::from_millis(10));
        }
        WatchEvent::None
    }

    #[test]
    fn write_triggers_once() {
        let tmp = TempDir::new().unwrap();
        let script = tmp.path().join("casa.py");
        fs::write(&script, "v = 0\n").unwrap();

        let mut w = Watcher::new().unwrap();
        w.set_files(vec![script.clone()]);
        thread::sleep(Duration::from_millis(30));

        // 3 rapid writes in ~5 ms.
        for i in 1..=3 {
            fs::write(&script, format!("v = {i}\n")).unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        assert!(matches!(
            wait_event(&mut w, Duration::from_secs(2)),
            WatchEvent::Changed { .. }
        ));
        // No second spurious reload.
        assert_eq!(
            wait_event(&mut w, Duration::from_millis(120)),
            WatchEvent::None
        );
    }

    #[test]
    fn same_bytes_no_reload() {
        let tmp = TempDir::new().unwrap();
        let script = tmp.path().join("casa.py");
        fs::write(&script, "same = 1\n").unwrap();

        let mut w = Watcher::new().unwrap();
        w.set_files(vec![script.clone()]);
        thread::sleep(Duration::from_millis(30));

        fs::write(&script, "same = 1\n").unwrap();
        assert_eq!(
            wait_event(&mut w, Duration::from_millis(150)),
            WatchEvent::None
        );
    }

    #[test]
    fn atomic_rename_detected() {
        let tmp = TempDir::new().unwrap();
        let script = tmp.path().join("casa.py");
        let temp = tmp.path().join("casa.py.tmp");
        fs::write(&script, "v = 1\n").unwrap();

        let mut w = Watcher::new().unwrap();
        w.set_files(vec![script.clone()]);
        thread::sleep(Duration::from_millis(30));

        fs::write(&temp, "v = 2\n").unwrap();
        fs::rename(&temp, &script).unwrap();
        assert!(matches!(
            wait_event(&mut w, Duration::from_secs(2)),
            WatchEvent::Changed { .. }
        ));
    }

    #[test]
    fn editor_temp_files_ignored() {
        let tmp = TempDir::new().unwrap();
        let script = tmp.path().join("casa.py");
        fs::write(&script, "v = 1\n").unwrap();

        let mut w = Watcher::new().unwrap();
        w.set_files(vec![script]);
        thread::sleep(Duration::from_millis(30));

        for name in ["casa.py~", ".casa.py.swp", "casa.py___jb_tmp___", "otro.py"] {
            let p = tmp.path().join(name);
            fs::write(&p, "temp\n").unwrap();
            let _ = fs::remove_file(&p);
        }
        assert_eq!(
            wait_event(&mut w, Duration::from_millis(150)),
            WatchEvent::None
        );
    }

    #[test]
    fn local_module_change_triggers() {
        let tmp = TempDir::new().unwrap();
        let script = tmp.path().join("casa.py");
        let piezas = tmp.path().join("piezas.py");
        fs::write(&script, "import piezas\n").unwrap();
        fs::write(&piezas, "X = 1\n").unwrap();

        let mut w = Watcher::new().unwrap();
        w.set_files(vec![script, piezas.clone()]);
        thread::sleep(Duration::from_millis(30));

        fs::write(&piezas, "X = 2\n").unwrap();
        assert!(matches!(
            wait_event(&mut w, Duration::from_secs(2)),
            WatchEvent::Changed { .. }
        ));
    }

    #[test]
    fn non_ascii_folder() {
        let tmp = TempDir::new().unwrap();
        let folder = tmp.path().join("mis casas ñ");
        fs::create_dir_all(&folder).unwrap();
        let script = folder.join("casa.py");
        fs::write(&script, "v = 0\n").unwrap();

        let mut w = Watcher::new().unwrap();
        w.set_files(vec![script.clone()]);
        thread::sleep(Duration::from_millis(30));

        for i in 1..=3 {
            fs::write(&script, format!("v = {i}\n")).unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        assert!(matches!(
            wait_event(&mut w, Duration::from_secs(2)),
            WatchEvent::Changed { .. }
        ));
    }

    #[test]
    fn deleted_script_reports_missing() {
        let tmp = TempDir::new().unwrap();
        let script = tmp.path().join("casa.py");
        fs::write(&script, "v = 1\n").unwrap();

        let mut w = Watcher::new().unwrap();
        w.set_files(vec![script.clone()]);
        thread::sleep(Duration::from_millis(30));

        fs::remove_file(&script).unwrap();
        assert_eq!(
            wait_event(&mut w, Duration::from_secs(2)),
            WatchEvent::Missing(script.clone())
        );

        fs::write(&script, "v = 1\n").unwrap();
        assert!(matches!(
            wait_event(&mut w, Duration::from_secs(2)),
            WatchEvent::Changed { .. }
        ));
    }

    #[test]
    fn mtime_fallback() {
        let tmp = TempDir::new().unwrap();
        let script = tmp.path().join("casa.py");
        fs::write(&script, "v = 1\n").unwrap();

        let mut w = Watcher::new_polling_only();
        w.set_files(vec![script.clone()]);

        fs::write(&script, "v = 2\n").unwrap();
        let now = Instant::now();
        // Before MTIME_POLL: nothing yet.
        assert_eq!(w.poll(now), WatchEvent::None);
        // At MTIME_POLL: detected via fallback scan.
        assert!(matches!(
            w.poll(now + MTIME_POLL + Duration::from_millis(1)),
            WatchEvent::Changed { .. }
        ));
    }
}
