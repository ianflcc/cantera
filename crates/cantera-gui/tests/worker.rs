//! Integration test against a real Python worker (`python -m cantera._worker`).
//! Skipped unless `CANTERA_TEST_PYTHON` is set (same convention as cantera-cli).

use cantera_core::python::Interpreter;
use cantera_gui::script::pool::{Pool, PoolEvent, PythonSpawner, RunRequest};
use cantera_world::Known;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn test_python() -> Option<Interpreter> {
    let p = std::env::var_os("CANTERA_TEST_PYTHON")?;
    Some(Interpreter::new(PathBuf::from(p)))
}

#[test]
fn real_worker_roundtrip() {
    let Some(interp) = test_python() else {
        eprintln!("skipped: CANTERA_TEST_PYTHON not set");
        return;
    };
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let pueblo = manifest_dir.join("../cantera-py/examples/pueblo.py");
    assert!(pueblo.exists(), "missing {}", pueblo.display());

    let mut pool = Pool::new(Box::new(PythonSpawner {
        interpreter: interp,
    }));

    // First run with empty known hashes: should receive sections.
    let run1 = pool.run(RunRequest {
        script: pueblo.clone(),
        args: Vec::new(),
        mc_version: None,
        known: Known::default(),
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut known = Known::default();
    let mut got_result1 = false;
    while Instant::now() < deadline && !got_result1 {
        for ev in pool.poll() {
            match ev {
                PoolEvent::Result { run, delta, .. } if run == run1 => {
                    assert!(
                        !delta.changed.is_empty(),
                        "first run should return sections"
                    );
                    for s in &delta.changed {
                        known.insert(s.key, s.hash);
                    }
                    got_result1 = true;
                }
                PoolEvent::Failed { error, .. } => panic!("script failed: {error:?}"),
                PoolEvent::Crashed {
                    code, stderr_tail, ..
                } => panic!("worker crashed ({code:?}): {stderr_tail}"),
                PoolEvent::SpareFailed { stderr } => panic!("spare failed: {stderr}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(got_result1, "timed out waiting for first run");

    // Second run with the received hashes: unchanged script -> empty delta!
    let run2 = pool.run(RunRequest {
        script: pueblo,
        args: Vec::new(),
        mc_version: None,
        known,
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut got_result2 = false;
    while Instant::now() < deadline && !got_result2 {
        for ev in pool.poll() {
            match ev {
                PoolEvent::Result { run, delta, .. } if run == run2 => {
                    assert!(
                        delta.changed.is_empty() && delta.removed.is_empty(),
                        "second run should have empty delta, got {} changed / {} removed",
                        delta.changed.len(),
                        delta.removed.len()
                    );
                    got_result2 = true;
                }
                PoolEvent::Failed { error, .. } => panic!("script failed: {error:?}"),
                PoolEvent::Crashed {
                    code, stderr_tail, ..
                } => panic!("worker crashed ({code:?}): {stderr_tail}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(got_result2, "timed out waiting for second run");
}
