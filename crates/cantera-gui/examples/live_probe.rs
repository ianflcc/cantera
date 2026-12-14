//! A window-less stand-in for the GUI's live link, to try `cantera.mcp` or
//! the tests of `_live.py` against the real server:
//!
//!     CANTERA_LIVE_FILE=/tmp/live.json cargo run -p cantera-gui --example live_probe -- 20
//!
//! It listens for the given seconds, applies every delta it receives to an
//! `EditedWorld`, pretends the person painted a gold block at (0, 70, 0) and
//! prints what it holds when the time is up.

use cantera_gui::live::{info_path, Live};
use cantera_world::{BlockId, EditedWorld, World};
use glam::IVec3;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() {
    let secs: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let live = Live::start(Arc::new(|| {}), info_path()).expect("the live link starts");
    println!("listening on 127.0.0.1:{}", live.port());
    let mut world = EditedWorld::new(Arc::new(World::new()));
    live.publish_edits(vec![(
        IVec3::new(0, 70, 0),
        BlockId::intern("minecraft:gold_block"),
    )]);
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        for d in live.take_deltas() {
            world.apply_base_delta(&d).expect("a valid delta");
            println!(
                "applied a delta; the world has {} blocks",
                world.materialize().total_blocks()
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
