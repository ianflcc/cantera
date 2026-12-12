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

#[test]
#[ignore = "release latency benchmark for phase 7 closure"]
fn measure_reload_latency() {
    use cantera_gui::script::{ScriptApplied, ScriptSession};
    use cantera_gui::view::mesher::{mesh_all, mesh_keys, Shaped};
    use cantera_world::{EditedWorld, World};
    use std::sync::Arc;

    let Some(interp) = test_python() else {
        eprintln!("skipped: CANTERA_TEST_PYTHON not set");
        return;
    };
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let examples = manifest_dir.join("../cantera-py/examples");
    let tmp = tempfile::TempDir::new().unwrap();
    // Copy local helper modules used by pueblo/ciudad.
    for helper in ["casa.py", "torre.py"] {
        std::fs::copy(examples.join(helper), tmp.path().join(helper)).unwrap();
    }

    for (name, extra_line) in [
        ("pueblo.py", "w.set((1, 45, 1), 'minecraft:gold_block')"),
        ("ciudad.py", "w.set((1, 45, 1), 'minecraft:gold_block')"),
        ("terreno.py", "w.set((1, 60, 1), 'minecraft:gold_block')"),
    ] {
        let src = std::fs::read_to_string(examples.join(name)).unwrap();
        let script = tmp.path().join(name);
        std::fs::write(&script, &src).unwrap();

        let mut pool = Pool::new(Box::new(PythonSpawner {
            interpreter: Interpreter::new(interp.program.clone()),
        }));
        let mut sess = ScriptSession::new(script.clone());
        let mut world = EditedWorld::new(Arc::new(World::new()));

        // Wait briefly for the spare worker to warm up.
        std::thread::sleep(Duration::from_millis(600));
        let _ = pool.poll();

        // Initial load.
        let t0 = Instant::now();
        sess.start_run(&mut pool, None, None);
        let mut first_script_ms = 0.0;
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            let mut done = false;
            for ev in pool.poll() {
                if let ScriptApplied::Sections(_) = sess.on_event(ev, &mut world) {
                    first_script_ms = sess.last_script_ms.unwrap_or(0.0);
                    let _chunks = mesh_all(&Shaped::new(&world));
                    done = true;
                }
            }
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let first_total_ms = t0.elapsed().as_secs_f64() * 1000.0;

        // 5 reloads changing 1 block.
        let mut totals = Vec::new();
        let mut scripts = Vec::new();
        let mut overheads = Vec::new();
        for rep in 0..5u32 {
            // Wait for spare worker to finish warming up between saves.
            std::thread::sleep(Duration::from_millis(500));
            let _ = pool.poll();

            // Inject a 1-block tweak right before w.save() in __main__ (or return w).
            let tweaked = src.replace(
                "    return w\n",
                &format!(
                    "    {}\n    return w\n",
                    extra_line.replace("(1,", &format!("({},", 1 + rep))
                ),
            );
            std::fs::write(&script, tweaked).unwrap();

            let t0 = Instant::now();
            sess.start_run(&mut pool, None, None);
            let deadline = Instant::now() + Duration::from_secs(60);
            while Instant::now() < deadline {
                let mut done = false;
                for ev in pool.poll() {
                    if let ScriptApplied::Sections(dirty) = sess.on_event(ev, &mut world) {
                        let _remeshed = mesh_keys(&Shaped::new(&world), &dirty);
                        let mat = world.materialize();
                        sess.recheck(&mat, &dirty);
                        let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
                        let script_ms = sess.last_script_ms.unwrap_or(0.0);
                        totals.push(total_ms);
                        scripts.push(script_ms);
                        overheads.push(total_ms - script_ms);
                        done = true;
                    }
                }
                if done {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        totals.sort_by(|a, b| a.partial_cmp(b).unwrap());
        scripts.sort_by(|a, b| a.partial_cmp(b).unwrap());
        overheads.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = |v: &[f64]| v[v.len() / 2];
        println!(
            "{name}: first={first_total_ms:.1} ms (script {first_script_ms:.1} ms) | reload median: total={:.1} ms, script={:.1} ms, overhead={:.1} ms (runs: {totals:.1?})",
            med(&totals),
            med(&scripts),
            med(&overheads)
        );
    }
}
