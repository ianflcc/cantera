//! Script mode: worker pool, binary pipe protocol, file watching and live
//! reload session with incremental `check()` and hand-edit persistence.

pub mod pool;
pub mod protocol;
pub mod watch;

use crate::view::mesher::with_neighbors;
use cantera_world::{CheckOptions, EditedWorld, EditsFile, Issue, Known, World};
use glam::IVec3;
use pool::{Pool, PoolEvent, RunRequest};
use protocol::ScriptError;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::{Instant, SystemTime};

/// Maximum number of log lines kept in memory for the script Output tab.
pub const LOG_LINES: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub text: String,
    pub is_error: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ScriptApplied {
    None,
    Imports {
        local: Vec<PathBuf>,
        modules: Vec<String>,
    },
    Sections(HashSet<IVec3>),
    Error,
}

enum FloatingDone {
    Ok(Vec<Issue>),
    Note(String),
}

pub struct ScriptSession {
    pub script: PathBuf,
    pub edits_path: PathBuf,
    pub hashes: Known,
    pub current_run: Option<u64>,
    pub run_started: Option<Instant>,
    pub reload_at: Option<SystemTime>,
    pub last_script_ms: Option<f64>,
    pub mc_version: String,
    pub issues: HashMap<IVec3, Vec<Issue>>,
    pub too_new: Vec<Issue>,
    pub floating: Vec<Issue>,
    pub floating_note: Option<String>,
    pub log: VecDeque<LogLine>,
    pub last_error: Option<ScriptError>,
    pub status_error: Option<String>,
    pub stale: bool,
    pub air_edits_notice: Option<String>,
    floating_cancel: Arc<AtomicBool>,
    floating_rx: Option<Receiver<FloatingDone>>,
}

impl ScriptSession {
    /// Sidecar edits path next to `script`: `casa.py` -> `casa.edits.json`.
    pub fn edits_path_for(script: &Path) -> PathBuf {
        script.with_extension("edits.json")
    }

    pub fn new(script: PathBuf) -> Self {
        let edits_path = Self::edits_path_for(&script);
        ScriptSession {
            script,
            edits_path,
            hashes: Known::default(),
            current_run: None,
            run_started: None,
            reload_at: None,
            last_script_ms: None,
            mc_version: "1.21.4".to_string(),
            issues: HashMap::new(),
            too_new: Vec::new(),
            floating: Vec::new(),
            floating_note: None,
            log: VecDeque::new(),
            last_error: None,
            status_error: None,
            stale: false,
            air_edits_notice: None,
            floating_cancel: Arc::new(AtomicBool::new(false)),
            floating_rx: None,
        }
    }

    pub fn push_log(&mut self, text: String, is_error: bool) {
        if self.log.len() >= LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(LogLine { text, is_error });
    }

    /// Launches a new script execution on `pool`, cancelling any in-flight
    /// floating-block check.
    pub fn start_run(
        &mut self,
        pool: &mut Pool,
        mc_version: Option<&str>,
        reload_at: Option<SystemTime>,
    ) -> u64 {
        self.cancel_floating();
        let run = pool.run(RunRequest {
            script: self.script.clone(),
            args: Vec::new(),
            mc_version: mc_version.map(str::to_string),
            known: self.hashes.clone(),
        });
        self.current_run = Some(run);
        self.run_started = Some(Instant::now());
        self.reload_at = reload_at;
        run
    }

    pub fn cancel_run(&mut self, pool: &mut Pool) {
        pool.cancel();
        self.current_run = None;
        self.run_started = None;
        self.reload_at = None;
    }

    /// Applies one [`PoolEvent`] to the session and `world`. Events from an
    /// older run are discarded.
    pub fn on_event(&mut self, ev: PoolEvent, world: &mut EditedWorld) -> ScriptApplied {
        match ev {
            PoolEvent::Output { run, line } => {
                if self.current_run != Some(run) {
                    return ScriptApplied::None;
                }
                self.push_log(line, false);
                ScriptApplied::None
            }
            PoolEvent::Imports {
                run,
                local,
                modules,
            } => {
                if self.current_run != Some(run) {
                    return ScriptApplied::None;
                }
                ScriptApplied::Imports { local, modules }
            }
            PoolEvent::Result {
                run,
                mc_version,
                script_ms,
                delta,
            } => {
                if self.current_run != Some(run) {
                    return ScriptApplied::None;
                }
                self.current_run = None;
                self.run_started = None;
                match world.apply_base_delta(&delta) {
                    Ok(touched) => {
                        for s in &delta.changed {
                            self.hashes.insert(s.key, s.hash);
                        }
                        for k in &delta.removed {
                            self.hashes.remove(k);
                        }
                        self.mc_version = mc_version;
                        self.last_script_ms = Some(script_ms);
                        self.last_error = None;
                        self.status_error = None;
                        self.stale = false;
                        self.update_air_edits_notice(world);
                        ScriptApplied::Sections(with_neighbors(touched))
                    }
                    Err(e) => {
                        let msg = format!("rejected invalid delta: {e}");
                        self.stale = true;
                        self.status_error = Some(msg.clone());
                        self.push_log(msg, true);
                        ScriptApplied::Error
                    }
                }
            }
            PoolEvent::Failed { run, error } => {
                if self.current_run != Some(run) {
                    return ScriptApplied::None;
                }
                self.current_run = None;
                self.run_started = None;
                self.reload_at = None;
                self.stale = true;
                let text = if error.traceback.is_empty() {
                    error.message.clone()
                } else {
                    error.traceback.clone()
                };
                for line in text.lines() {
                    self.push_log(line.to_string(), true);
                }
                self.last_error = Some(error);
                ScriptApplied::Error
            }
            PoolEvent::Crashed {
                run,
                code,
                stderr_tail,
            } => {
                if self.current_run != Some(run) {
                    return ScriptApplied::None;
                }
                self.current_run = None;
                self.run_started = None;
                self.reload_at = None;
                self.stale = true;
                let code_str = code.map_or_else(|| "unknown".into(), |c| c.to_string());
                let msg = if stderr_tail.is_empty() {
                    format!("Python process exited without result (code {code_str})")
                } else {
                    format!("Python process exited without result (code {code_str})\n{stderr_tail}")
                };
                for line in msg.lines() {
                    self.push_log(line.to_string(), true);
                }
                self.status_error = Some(msg);
                ScriptApplied::Error
            }
            PoolEvent::SpareFailed { stderr } => {
                let msg = if stderr.is_empty() {
                    "Python spare worker failed to start".to_string()
                } else {
                    stderr
                };
                for line in msg.lines() {
                    self.push_log(line.to_string(), true);
                }
                self.status_error = Some(msg);
                ScriptApplied::Error
            }
        }
    }

    fn update_air_edits_notice(&mut self, world: &EditedWorld) {
        let base = world.base();
        let on_air = world
            .edits()
            .into_iter()
            .filter(|(pos, id)| !id.is_air() && base.get(*pos).is_air())
            .count();
        self.air_edits_notice = match on_air {
            0 => None,
            1 => Some("1 edit sits on air the script removed".to_string()),
            n => Some(format!("{n} edits sit on air the script removed")),
        };
    }

    /// Incrementally updates the per-section `check()` cache and `too_new`
    /// issues on `world` (typically `EditedWorld::materialize()`).
    pub fn recheck(&mut self, world: &World, keys: &HashSet<IVec3>) {
        let opts = self.check_options();
        let key_vec: Vec<IVec3> = keys.iter().copied().collect();
        for (k, list) in world.check_sections(&key_vec, &opts) {
            if list.is_empty() {
                self.issues.remove(&k);
            } else {
                self.issues.insert(k, list);
            }
        }
        self.too_new = world.check_too_new(&opts);
    }

    /// Starts the global floating-blocks pass on a background thread; any
    /// previous pass is cancelled.
    pub fn start_floating_check(&mut self, world: World, wakeup: Arc<dyn Fn() + Send + Sync>) {
        self.cancel_floating();
        let Some(bounds) = world.bounds() else {
            self.floating.clear();
            self.floating_note = None;
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.floating_cancel = Arc::clone(&cancel);
        let opts = self.check_options();
        let (tx, rx) = mpsc::channel();
        self.floating_rx = Some(rx);
        thread::spawn(move || {
            if let Some(res) = world.check_floating(bounds, &opts, &cancel) {
                let msg = match res {
                    Ok(issues) => FloatingDone::Ok(issues),
                    Err(note) => FloatingDone::Note(note),
                };
                if tx.send(msg).is_ok() {
                    wakeup();
                }
            }
        });
    }

    /// Polls the background floating-blocks pass; returns `true` when new
    /// results arrived.
    pub fn poll_floating(&mut self) -> bool {
        let Some(rx) = &self.floating_rx else {
            return false;
        };
        match rx.try_recv() {
            Ok(FloatingDone::Ok(list)) => {
                self.floating = list;
                self.floating_note = None;
                self.floating_rx = None;
                true
            }
            Ok(FloatingDone::Note(note)) => {
                self.floating.clear();
                self.floating_note = Some(note);
                self.floating_rx = None;
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.floating_rx = None;
                false
            }
        }
    }

    fn cancel_floating(&mut self) {
        self.floating_cancel.store(true, Ordering::SeqCst);
        self.floating_rx = None;
    }

    fn check_options(&self) -> CheckOptions {
        let data_version = cantera_core::version::find(&self.mc_version)
            .unwrap_or_else(|_| cantera_core::version::latest())
            .data_version;
        CheckOptions {
            floating: true,
            ground: None,
            limit: 200,
            data_version,
        }
    }

    /// All current check issues (per-section + too_new + floating).
    pub fn all_issues(&self) -> Vec<Issue> {
        let mut out: Vec<Issue> = self.issues.values().flatten().cloned().collect();
        out.extend(self.too_new.iter().cloned());
        out.extend(self.floating.iter().cloned());
        out
    }

    /// Atomically persists the hand-edit layer next to the script.
    pub fn save_edits(&self, world: &EditedWorld) -> cantera_world::Result<()> {
        EditsFile::from_world(world, &self.mc_version).write_atomic(&self.edits_path)
    }

    /// Loads the sidecar `.edits.json` if it exists and applies it to `world`.
    pub fn load_edits(&self, world: &mut EditedWorld) -> cantera_world::Result<Vec<String>> {
        if !self.edits_path.exists() {
            return Ok(Vec::new());
        }
        let ef = EditsFile::read(&self.edits_path)?;
        ef.apply_to(world)
    }
}

impl Drop for ScriptSession {
    fn drop(&mut self) {
        self.floating_cancel.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_world::{BlockId, EditKind};
    use pool::{Spawner, WorkerProc};
    use std::io::{self, Read, Write};
    use tempfile::TempDir;

    struct IdleProc;
    impl WorkerProc for IdleProc {
        fn stdin(&mut self) -> &mut dyn Write {
            struct Sink;
            impl Write for Sink {
                fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                    Ok(b.len())
                }
                fn flush(&mut self) -> io::Result<()> {
                    Ok(())
                }
            }
            Box::leak(Box::new(Sink))
        }
        fn take_stdout(&mut self) -> Box<dyn Read + Send> {
            Box::new(io::empty())
        }
        fn take_stderr(&mut self) -> Box<dyn Read + Send> {
            Box::new(io::empty())
        }
        fn kill(&mut self) {}
        fn exit_code(&mut self) -> Option<i32> {
            Some(0)
        }
    }

    struct IdleSpawner;
    impl Spawner for IdleSpawner {
        fn spawn(&mut self, _preload: &[String]) -> io::Result<Box<dyn WorkerProc>> {
            Ok(Box::new(IdleProc))
        }
    }

    fn stone() -> BlockId {
        BlockId::parse("minecraft:stone").unwrap()
    }
    fn glass() -> BlockId {
        BlockId::parse("minecraft:glass").unwrap()
    }
    fn dirt() -> BlockId {
        BlockId::parse("minecraft:dirt").unwrap()
    }

    #[test]
    fn stale_run_result_ignored() {
        let mut pool = Pool::new(Box::new(IdleSpawner));
        let mut sess = ScriptSession::new(PathBuf::from("casa.py"));
        let mut world = EditedWorld::new(Arc::new(World::new()));

        let r1 = sess.start_run(&mut pool, None, None);
        let r2 = sess.start_run(&mut pool, None, None);

        let mut w1 = World::new();
        w1.set(IVec3::ZERO, stone());
        let d1 = w1.delta_since(&Known::default());
        assert_eq!(
            sess.on_event(
                PoolEvent::Result {
                    run: r1,
                    mc_version: "1.21.4".into(),
                    script_ms: 5.0,
                    delta: d1,
                },
                &mut world,
            ),
            ScriptApplied::None
        );
        assert_eq!(world.get(IVec3::ZERO), BlockId::AIR);

        let mut w2 = World::new();
        w2.set(IVec3::ZERO, glass());
        let d2 = w2.delta_since(&Known::default());
        assert!(matches!(
            sess.on_event(
                PoolEvent::Result {
                    run: r2,
                    mc_version: "1.21.4".into(),
                    script_ms: 6.0,
                    delta: d2,
                },
                &mut world,
            ),
            ScriptApplied::Sections(_)
        ));
        assert_eq!(world.get(IVec3::ZERO), glass());
    }

    #[test]
    fn delta_remeshes_only_changed_and_neighbors() {
        let mut base = World::new();
        for x in 0..10 {
            for z in 0..10 {
                base.set(IVec3::new(x * 16, 0, z * 16), stone());
            }
        }
        let hashes = base.section_hashes();
        assert_eq!(hashes.len(), 100);

        let mut updated = base.clone();
        updated.set(IVec3::new(5 * 16 + 1, 1, 5 * 16 + 1), glass());
        let delta = updated.delta_since(&hashes);
        assert_eq!(delta.changed.len(), 1);

        let mut world = EditedWorld::new(Arc::new(base));
        let mut sess = ScriptSession::new(PathBuf::from("casa.py"));
        sess.hashes = hashes;
        sess.current_run = Some(1);

        match sess.on_event(
            PoolEvent::Result {
                run: 1,
                mc_version: "1.21.4".into(),
                script_ms: 2.0,
                delta,
            },
            &mut world,
        ) {
            ScriptApplied::Sections(keys) => assert_eq!(keys.len(), 7),
            other => panic!("expected Sections(7), got {other:?}"),
        }
    }

    #[test]
    fn hand_edits_survive_reload() {
        let tmp = TempDir::new().unwrap();
        let script = tmp.path().join("casa.py");
        let mut sess = ScriptSession::new(script);

        let mut base = World::new();
        for x in 0..4 {
            base.set(IVec3::new(x, 0, 0), stone());
        }
        let mut world = EditedWorld::new(Arc::new(base.clone()));
        sess.hashes = base.section_hashes();

        // Hand-edit 3 cells and save sidecar.
        let edits = [
            (IVec3::new(0, 0, 0), glass()),
            (IVec3::new(1, 0, 0), glass()),
            (IVec3::new(2, 0, 0), glass()),
        ];
        let e = world.plan_set(EditKind::Paint, &edits);
        world.apply(&e);
        sess.save_edits(&world).unwrap();

        // Script reloads and changes that section to dirt.
        let mut next = World::new();
        for x in 0..4 {
            next.set(IVec3::new(x, 0, 0), dirt());
        }
        let delta = next.delta_since(&sess.hashes);
        sess.current_run = Some(1);
        sess.on_event(
            PoolEvent::Result {
                run: 1,
                mc_version: "1.21.4".into(),
                script_ms: 1.0,
                delta,
            },
            &mut world,
        );

        // The 3 hand edits survive; the unedited cell updates to dirt.
        for (p, b) in edits {
            assert_eq!(world.get(p), b);
        }
        assert_eq!(world.get(IVec3::new(3, 0, 0)), dirt());

        // Sidecar edits file also contains the 3 edits.
        let ef = EditsFile::read(&sess.edits_path).unwrap();
        let mut check_world = EditedWorld::new(Arc::new(next));
        ef.apply_to(&mut check_world).unwrap();
        for (p, b) in edits {
            assert_eq!(check_world.get(p), b);
        }
    }

    #[test]
    fn failed_run_keeps_last_good() {
        let mut sess = ScriptSession::new(PathBuf::from("casa.py"));
        let mut world = EditedWorld::new(Arc::new(World::new()));

        let mut w1 = World::new();
        w1.set(IVec3::new(1, 2, 3), stone());
        let d1 = w1.delta_since(&Known::default());
        sess.current_run = Some(1);
        sess.on_event(
            PoolEvent::Result {
                run: 1,
                mc_version: "1.21.4".into(),
                script_ms: 3.0,
                delta: d1,
            },
            &mut world,
        );
        let good_fp = world.materialize().fingerprint();

        sess.current_run = Some(2);
        let res = sess.on_event(
            PoolEvent::Failed {
                run: 2,
                error: ScriptError {
                    kind: "exception".into(),
                    message: "ValueError: boom".into(),
                    traceback: "Traceback:\n  File casa.py, line 3\nValueError: boom".into(),
                    file: Some(PathBuf::from("casa.py")),
                    line: Some(3),
                },
            },
            &mut world,
        );
        assert_eq!(res, ScriptApplied::Error);
        assert!(sess.stale);
        assert_eq!(world.materialize().fingerprint(), good_fp);
        assert!(sess.log.iter().any(|l| l.text.contains("ValueError: boom")));
    }

    #[test]
    fn incremental_check_matches_full() {
        let mut sess = ScriptSession::new(PathBuf::from("casa.py"));
        let mut world = EditedWorld::new(Arc::new(World::new()));
        let torch = BlockId::parse("minecraft:torch").unwrap();
        let water = BlockId::parse("minecraft:water").unwrap();

        let steps: Vec<Vec<(IVec3, BlockId)>> = vec![
            vec![(IVec3::new(0, 1, 0), torch), (IVec3::new(16, 5, 0), water)],
            vec![(IVec3::new(0, 0, 0), stone()), (IVec3::new(5, 5, 5), torch)],
            vec![
                (IVec3::new(16, 5, 0), BlockId::AIR),
                (IVec3::new(0, 1, 0), BlockId::AIR),
            ],
        ];

        let mut cur = World::new();
        for (idx, changes) in steps.into_iter().enumerate() {
            for (p, b) in changes {
                cur.set(p, b);
            }
            let delta = cur.delta_since(&sess.hashes);
            sess.current_run = Some(idx as u64 + 1);
            let ScriptApplied::Sections(keys) = sess.on_event(
                PoolEvent::Result {
                    run: idx as u64 + 1,
                    mc_version: "1.21.4".into(),
                    script_ms: 1.0,
                    delta,
                },
                &mut world,
            ) else {
                panic!("expected Sections");
            };
            let mat = world.materialize();
            sess.recheck(&mat, &keys);

            let opts = sess.check_options();
            let all_keys = mat.section_keys();
            let mut expected: Vec<_> = mat
                .check_sections(&all_keys, &opts)
                .into_iter()
                .flat_map(|(_, v)| v)
                .map(|i| (i.kind, i.pos.map(|p| p.to_array())))
                .collect();
            expected.sort();
            let mut got: Vec<_> = sess
                .issues
                .values()
                .flatten()
                .map(|i| (i.kind, i.pos.map(|p| p.to_array())))
                .collect();
            got.sort();
            assert_eq!(got, expected, "step {idx}");
        }
    }

    #[test]
    fn log_capped() {
        let mut sess = ScriptSession::new(PathBuf::from("casa.py"));
        for i in 0..20_000 {
            sess.push_log(format!("line {i}"), false);
        }
        assert_eq!(sess.log.len(), LOG_LINES);
        assert_eq!(sess.log.front().unwrap().text, "line 10000");
        assert_eq!(sess.log.back().unwrap().text, "line 19999");
    }

    #[test]
    fn edits_json_roundtrip_matches_python() {
        let Some(py) = std::env::var_os("CANTERA_TEST_PYTHON") else {
            eprintln!("skipped: CANTERA_TEST_PYTHON not set");
            return;
        };
        let tmp = TempDir::new().unwrap();
        let script = tmp.path().join("casa.py");
        let sess = ScriptSession::new(script.clone());

        let mut base = World::new();
        for x in 0..4 {
            base.set(IVec3::new(x, 0, 0), stone());
        }
        let mut world = EditedWorld::new(Arc::new(base));
        let e = world.plan_set(
            EditKind::Place,
            &[
                (IVec3::new(1, 0, 0), glass()),
                (IVec3::new(0, 1, 0), dirt()),
                (IVec3::new(3, 0, 0), BlockId::AIR),
            ],
        );
        world.apply(&e);
        sess.save_edits(&world).unwrap();

        let expected_fp = world.materialize().fingerprint();
        let edits_str = sess.edits_path.to_string_lossy().replace('\\', "\\\\");
        let code = format!(
            "import cantera\nw = cantera.World()\nfor x in range(4):\n    w.set((x, 0, 0), 'minecraft:stone')\nw.apply_edits('{edits_str}')\nprint(w.fingerprint())\n"
        );
        let out = std::process::Command::new(py)
            .args(["-c", &code])
            .output()
            .expect("run python");
        assert!(
            out.status.success(),
            "python failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let py_fp = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert_eq!(py_fp, format!("{expected_fp:016x}"));
    }
}
