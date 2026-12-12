//! Hot single-use Python worker pool.
//!
//! At most two workers live at once: one running the current script and one
//! pre-warmed spare waiting for its `X` run frame. Each worker has dedicated
//! reader threads for its binary protocol pipe and its stderr log so it can
//! never stall on a full pipe buffer.

use super::protocol::{read_frame, write_run, Frame, ScriptError};
use cantera_core::python::Interpreter;
use cantera_world::{Delta, Known};
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;

const STDERR_TAIL_LINES: usize = 40;

#[derive(Debug, Clone)]
pub struct RunRequest {
    pub script: PathBuf,
    pub args: Vec<String>,
    pub mc_version: Option<String>,
    pub known: Known,
}

pub trait WorkerProc: Send {
    fn stdin(&mut self) -> &mut dyn Write;
    fn take_stdout(&mut self) -> Box<dyn Read + Send>;
    fn take_stderr(&mut self) -> Box<dyn Read + Send>;
    fn kill(&mut self);
    fn exit_code(&mut self) -> Option<i32>;
}

pub trait Spawner: Send {
    fn spawn(&mut self, preload: &[String]) -> io::Result<Box<dyn WorkerProc>>;
}

pub struct PythonSpawner {
    pub interpreter: Interpreter,
}

struct ChildWorker {
    child: Child,
    stdin: ChildStdin,
    stdout: Option<Box<dyn Read + Send>>,
    stderr: Option<Box<dyn Read + Send>>,
}

impl WorkerProc for ChildWorker {
    fn stdin(&mut self) -> &mut dyn Write {
        &mut self.stdin
    }

    fn take_stdout(&mut self) -> Box<dyn Read + Send> {
        self.stdout.take().expect("stdout already taken")
    }

    fn take_stderr(&mut self) -> Box<dyn Read + Send> {
        self.stderr.take().expect("stderr already taken")
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn exit_code(&mut self) -> Option<i32> {
        // Give the process a brief moment to finish after closing stdout.
        for _ in 0..20 {
            match self.child.try_wait() {
                Ok(Some(status)) => return status.code(),
                Ok(None) => thread::sleep(std::time::Duration::from_millis(5)),
                Err(_) => return None,
            }
        }
        None
    }
}

impl Spawner for PythonSpawner {
    fn spawn(&mut self, preload: &[String]) -> io::Result<Box<dyn WorkerProc>> {
        let mut cmd = self.interpreter.command();
        cmd.args(["-m", "cantera._worker"])
            .env("CANTERA_PRELOAD", preload.join(","))
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("worker stdin unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("worker stdout unavailable"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| io::Error::other("worker stderr unavailable"))?;
        Ok(Box::new(ChildWorker {
            child,
            stdin,
            stdout: Some(Box::new(stdout)),
            stderr: Some(Box::new(stderr)),
        }))
    }
}

#[derive(Debug)]
pub enum PoolEvent {
    Output {
        run: u64,
        line: String,
    },
    Imports {
        run: u64,
        local: Vec<PathBuf>,
        modules: Vec<String>,
    },
    Result {
        run: u64,
        mc_version: String,
        script_ms: f64,
        delta: Delta,
    },
    Failed {
        run: u64,
        error: ScriptError,
    },
    Crashed {
        run: u64,
        code: Option<i32>,
        stderr_tail: String,
    },
    SpareFailed {
        stderr: String,
    },
}

enum WorkerMsg {
    Frame { id: u64, frame: Frame },
    ProtoEnd { id: u64, err: Option<String> },
    StderrLine { id: u64, line: String },
}

struct WorkerSlot {
    id: u64,
    proc: Box<dyn WorkerProc>,
    ready: bool,
    finished: bool,
    stderr_tail: VecDeque<String>,
}

impl WorkerSlot {
    fn push_stderr(&mut self, line: String) {
        if self.stderr_tail.len() >= STDERR_TAIL_LINES {
            self.stderr_tail.pop_front();
        }
        self.stderr_tail.push_back(line);
    }

    fn stderr_text(&self) -> String {
        self.stderr_tail
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    }
}

struct ActiveRun {
    run: u64,
    slot: WorkerSlot,
    pending: Option<RunRequest>,
}

pub struct Pool {
    spawner: Box<dyn Spawner>,
    preload: Vec<String>,
    next_worker_id: u64,
    next_run_id: u64,
    spare: Option<WorkerSlot>,
    active: Option<ActiveRun>,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
    wakeup: Arc<dyn Fn() + Send + Sync>,
    /// Deferred events (e.g. spawn failure inside `new` or `run`) returned on
    /// the next `poll()`.
    queued: Vec<PoolEvent>,
}

impl Pool {
    pub fn new(spawner: Box<dyn Spawner>) -> Self {
        Self::with_wakeup(spawner, Arc::new(|| {}))
    }

    pub fn with_wakeup(spawner: Box<dyn Spawner>, wakeup: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut pool = Pool {
            spawner,
            preload: Vec::new(),
            next_worker_id: 0,
            next_run_id: 0,
            spare: None,
            active: None,
            tx,
            rx,
            wakeup,
            queued: Vec::new(),
        };
        pool.spawn_spare();
        pool
    }

    pub fn set_preload(&mut self, modules: Vec<String>) {
        self.preload = modules;
    }

    /// Starts a new run, killing any currently running worker, promoting the
    /// warm spare (or spawning a fresh worker), and warming a new spare.
    pub fn run(&mut self, req: RunRequest) -> u64 {
        self.cancel();
        self.next_run_id += 1;
        let run = self.next_run_id;

        let slot = match self.spare.take() {
            Some(s) => Some(s),
            None => self
                .spawn_worker()
                .map_err(|e| {
                    self.queued.push(PoolEvent::Crashed {
                        run,
                        code: None,
                        stderr_tail: format!("failed to start Python worker: {e}"),
                    });
                })
                .ok(),
        };

        if let Some(mut slot) = slot {
            let pending = if slot.ready {
                if let Err(e) = send_request(&mut slot, &req) {
                    slot.proc.kill();
                    self.queued.push(PoolEvent::Crashed {
                        run,
                        code: None,
                        stderr_tail: format!("failed to send run request: {e}"),
                    });
                    self.spawn_spare();
                    return run;
                }
                None
            } else {
                Some(req)
            };
            self.active = Some(ActiveRun { run, slot, pending });
        }

        self.spawn_spare();
        run
    }

    /// Kills the currently running worker, if any.
    pub fn cancel(&mut self) {
        if let Some(mut active) = self.active.take() {
            active.slot.proc.kill();
        }
    }

    /// Drains all events produced by the active and spare workers.
    pub fn poll(&mut self) -> Vec<PoolEvent> {
        let mut events = std::mem::take(&mut self.queued);
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                WorkerMsg::StderrLine { id, line } => {
                    if let Some(active) = &mut self.active {
                        if active.slot.id == id {
                            active.slot.push_stderr(line.clone());
                            events.push(PoolEvent::Output {
                                run: active.run,
                                line,
                            });
                            continue;
                        }
                    }
                    if let Some(spare) = &mut self.spare {
                        if spare.id == id {
                            spare.push_stderr(line);
                        }
                    }
                }
                WorkerMsg::Frame { id, frame } => {
                    if let Some(spare) = &mut self.spare {
                        if spare.id == id {
                            if matches!(frame, Frame::Ready) {
                                spare.ready = true;
                            }
                            continue;
                        }
                    }
                    let mut drop_active = false;
                    if let Some(active) = &mut self.active {
                        if active.slot.id == id {
                            match frame {
                                Frame::Ready => {
                                    active.slot.ready = true;
                                    if let Some(req) = active.pending.take() {
                                        if let Err(e) = send_request(&mut active.slot, &req) {
                                            active.slot.proc.kill();
                                            events.push(PoolEvent::Crashed {
                                                run: active.run,
                                                code: None,
                                                stderr_tail: format!(
                                                    "failed to send run request: {e}"
                                                ),
                                            });
                                            drop_active = true;
                                        }
                                    }
                                }
                                Frame::Imports { local, modules } => {
                                    events.push(PoolEvent::Imports {
                                        run: active.run,
                                        local,
                                        modules,
                                    });
                                }
                                Frame::Delta {
                                    mc_version,
                                    script_ms,
                                    delta,
                                } => {
                                    active.slot.finished = true;
                                    events.push(PoolEvent::Result {
                                        run: active.run,
                                        mc_version,
                                        script_ms,
                                        delta,
                                    });
                                }
                                Frame::Error(error) => {
                                    active.slot.finished = true;
                                    events.push(PoolEvent::Failed {
                                        run: active.run,
                                        error,
                                    });
                                }
                            }
                        }
                    }
                    if drop_active {
                        self.active = None;
                    }
                }
                WorkerMsg::ProtoEnd { id, err } => {
                    if self.spare.as_ref().is_some_and(|s| s.id == id) {
                        let mut spare = self.spare.take().unwrap();
                        if !spare.ready {
                            let mut stderr = spare.stderr_text();
                            if let Some(e) = err {
                                if !stderr.is_empty() {
                                    stderr.push('\n');
                                }
                                stderr.push_str(&e);
                            }
                            spare.proc.kill();
                            // Report once; do not respawn until the next `run()`.
                            events.push(PoolEvent::SpareFailed { stderr });
                        }
                        continue;
                    }
                    if self.active.as_ref().is_some_and(|a| a.slot.id == id) {
                        let mut active = self.active.take().unwrap();
                        if !active.slot.finished {
                            let code = active.slot.proc.exit_code();
                            let mut stderr_tail = active.slot.stderr_text();
                            if let Some(e) = err {
                                if !stderr_tail.is_empty() {
                                    stderr_tail.push('\n');
                                }
                                stderr_tail.push_str(&e);
                            }
                            events.push(PoolEvent::Crashed {
                                run: active.run,
                                code,
                                stderr_tail,
                            });
                        }
                    }
                }
            }
        }
        events
    }

    fn spawn_spare(&mut self) {
        if self.spare.is_some() {
            return;
        }
        match self.spawn_worker() {
            Ok(slot) => self.spare = Some(slot),
            Err(e) => {
                self.queued.push(PoolEvent::SpareFailed {
                    stderr: format!("failed to start spare Python worker: {e}"),
                });
            }
        }
    }

    fn spawn_worker(&mut self) -> io::Result<WorkerSlot> {
        let mut proc = self.spawner.spawn(&self.preload)?;
        self.next_worker_id += 1;
        let id = self.next_worker_id;

        let mut stdout = proc.take_stdout();
        let stderr = proc.take_stderr();

        let tx_out = self.tx.clone();
        let wake_out = Arc::clone(&self.wakeup);
        thread::spawn(move || loop {
            match read_frame(&mut stdout) {
                Ok(Some(frame)) => {
                    if tx_out.send(WorkerMsg::Frame { id, frame }).is_err() {
                        break;
                    }
                    wake_out();
                }
                Ok(None) => {
                    let _ = tx_out.send(WorkerMsg::ProtoEnd { id, err: None });
                    wake_out();
                    break;
                }
                Err(e) => {
                    let _ = tx_out.send(WorkerMsg::ProtoEnd {
                        id,
                        err: Some(e.to_string()),
                    });
                    wake_out();
                    break;
                }
            }
        });

        let tx_err = self.tx.clone();
        let wake_err = Arc::clone(&self.wakeup);
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines() {
                match line {
                    Ok(line) => {
                        if tx_err.send(WorkerMsg::StderrLine { id, line }).is_err() {
                            break;
                        }
                        wake_err();
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(WorkerSlot {
            id,
            proc,
            ready: false,
            finished: false,
            stderr_tail: VecDeque::new(),
        })
    }
}

fn send_request(slot: &mut WorkerSlot, req: &RunRequest) -> io::Result<()> {
    write_run(
        &mut slot.proc.stdin(),
        &req.script,
        &req.args,
        req.mc_version.as_deref(),
        &req.known,
    )
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.cancel();
        if let Some(mut spare) = self.spare.take() {
            spare.proc.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex};
    use std::time::{Duration, Instant};

    /// In-memory byte pipe for deterministic worker tests without OS processes.
    #[derive(Clone)]
    struct MemPipe {
        inner: Arc<(Mutex<MemPipeState>, Condvar)>,
    }

    struct MemPipeState {
        buf: VecDeque<u8>,
        closed: bool,
    }

    impl MemPipe {
        fn new() -> Self {
            MemPipe {
                inner: Arc::new((
                    Mutex::new(MemPipeState {
                        buf: VecDeque::new(),
                        closed: false,
                    }),
                    Condvar::new(),
                )),
            }
        }

        fn push(&self, data: &[u8]) {
            let (lock, cv) = &*self.inner;
            let mut st = lock.lock().unwrap();
            st.buf.extend(data);
            cv.notify_all();
        }

        fn close(&self) {
            let (lock, cv) = &*self.inner;
            let mut st = lock.lock().unwrap();
            st.closed = true;
            cv.notify_all();
        }
    }

    impl Read for MemPipe {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let (lock, cv) = &*self.inner;
            let mut st = lock.lock().unwrap();
            while st.buf.is_empty() && !st.closed {
                st = cv.wait(st).unwrap();
            }
            if st.buf.is_empty() {
                return Ok(0);
            }
            let n = out.len().min(st.buf.len());
            for byte in out.iter_mut().take(n) {
                *byte = st.buf.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    struct SinkWrite;
    impl Write for SinkWrite {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    struct FakeWorker {
        stdin: SinkWrite,
        stdout: Option<MemPipe>,
        stderr: Option<MemPipe>,
        stdout_ctl: MemPipe,
        stderr_ctl: MemPipe,
        killed: Arc<AtomicBool>,
        code: Option<i32>,
    }

    impl WorkerProc for FakeWorker {
        fn stdin(&mut self) -> &mut dyn Write {
            &mut self.stdin
        }
        fn take_stdout(&mut self) -> Box<dyn Read + Send> {
            Box::new(self.stdout.take().unwrap())
        }
        fn take_stderr(&mut self) -> Box<dyn Read + Send> {
            Box::new(self.stderr.take().unwrap())
        }
        fn kill(&mut self) {
            self.killed.store(true, Ordering::SeqCst);
            self.stdout_ctl.close();
            self.stderr_ctl.close();
        }
        fn exit_code(&mut self) -> Option<i32> {
            self.code
        }
    }

    struct FakeHandle {
        stdout: MemPipe,
        stderr: MemPipe,
        killed: Arc<AtomicBool>,
    }

    struct FakeSpawner {
        spawned: Arc<AtomicUsize>,
        handles: Arc<Mutex<Vec<FakeHandle>>>,
        next_code: Option<i32>,
        send_ready: bool,
    }

    impl FakeSpawner {
        fn new(
            send_ready: bool,
            code: Option<i32>,
        ) -> (Self, Arc<AtomicUsize>, Arc<Mutex<Vec<FakeHandle>>>) {
            let spawned = Arc::new(AtomicUsize::new(0));
            let handles = Arc::new(Mutex::new(Vec::new()));
            (
                FakeSpawner {
                    spawned: Arc::clone(&spawned),
                    handles: Arc::clone(&handles),
                    next_code: code,
                    send_ready,
                },
                spawned,
                handles,
            )
        }
    }

    fn ready_bytes() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&1u32.to_le_bytes());
        b.push(b'R');
        b
    }

    impl Spawner for FakeSpawner {
        fn spawn(&mut self, _preload: &[String]) -> io::Result<Box<dyn WorkerProc>> {
            self.spawned.fetch_add(1, Ordering::SeqCst);
            let stdout = MemPipe::new();
            let stderr = MemPipe::new();
            let killed = Arc::new(AtomicBool::new(false));
            if self.send_ready {
                stdout.push(&ready_bytes());
            }
            self.handles.lock().unwrap().push(FakeHandle {
                stdout: stdout.clone(),
                stderr: stderr.clone(),
                killed: Arc::clone(&killed),
            });
            Ok(Box::new(FakeWorker {
                stdin: SinkWrite,
                stdout: Some(stdout.clone()),
                stderr: Some(stderr.clone()),
                stdout_ctl: stdout,
                stderr_ctl: stderr,
                killed,
                code: self.next_code,
            }))
        }
    }

    fn dummy_req() -> RunRequest {
        RunRequest {
            script: PathBuf::from("casa.py"),
            args: Vec::new(),
            mc_version: None,
            known: Known::default(),
        }
    }

    fn wait_event(pool: &mut Pool) -> PoolEvent {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            let evs = pool.poll();
            if let Some(ev) = evs.into_iter().next() {
                return ev;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out waiting for PoolEvent");
    }

    #[test]
    fn run_uses_spare_and_spawns_new_spare() {
        let (spawner, spawned, _) = FakeSpawner::new(true, Some(0));
        let mut pool = Pool::new(Box::new(spawner));
        assert_eq!(spawned.load(Ordering::SeqCst), 1);
        pool.run(dummy_req());
        assert_eq!(spawned.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn second_run_kills_first() {
        let (spawner, _, handles) = FakeSpawner::new(true, Some(0));
        let mut pool = Pool::new(Box::new(spawner));
        pool.run(dummy_req());
        assert!(!handles.lock().unwrap()[0].killed.load(Ordering::SeqCst));
        pool.run(dummy_req());
        assert!(handles.lock().unwrap()[0].killed.load(Ordering::SeqCst));
    }

    #[test]
    fn crash_reported() {
        let (spawner, _, handles) = FakeSpawner::new(true, Some(3));
        let mut pool = Pool::new(Box::new(spawner));
        let run = pool.run(dummy_req());
        {
            let h = handles.lock().unwrap();
            h[0].stderr.push(b"segfault\n");
            h[0].stdout.close();
        }
        // Drain until Crashed (Output may arrive first).
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got = None;
        while Instant::now() < deadline && got.is_none() {
            for ev in pool.poll() {
                if let PoolEvent::Crashed {
                    run: r,
                    code,
                    stderr_tail,
                } = ev
                {
                    got = Some((r, code, stderr_tail));
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        let (r, code, _tail) = got.expect("expected Crashed event");
        assert_eq!(r, run);
        assert_eq!(code, Some(3));
    }

    #[test]
    fn spare_failure_reported_once() {
        let (spawner, spawned, handles) = FakeSpawner::new(false, Some(1));
        let mut pool = Pool::new(Box::new(spawner));
        assert_eq!(spawned.load(Ordering::SeqCst), 1);
        {
            let h = handles.lock().unwrap();
            h[0].stderr.push(b"ImportError: no cantera\n");
            h[0].stdout.close();
            h[0].stderr.close();
        }
        let ev = wait_event(&mut pool);
        assert!(matches!(ev, PoolEvent::SpareFailed { .. }));
        thread::sleep(Duration::from_millis(30));
        assert!(pool.poll().is_empty(), "no repeated SpareFailed");
        assert_eq!(
            spawned.load(Ordering::SeqCst),
            1,
            "spare is not respawned until next run()"
        );
    }
}
