//! A local server the agent side (`cantera.mcp`) connects to, so what an
//! agent builds shows up in the window as it happens and what the person
//! paints by hand can be asked back.
//!
//! It listens on `127.0.0.1` only, on a free port, and writes
//! `{port, token, pid}` to `~/.cantera/live.json` (or `CANTERA_LIVE_FILE`).
//! A client must open with the token. Frames are `u32 LE` length of
//! tag + payload, a tag byte, and the payload:
//!
//! - client -> GUI: `H` hello (the token), `D` section delta (the bytes of
//!   `encode_delta`), `Q` ask for the hand edits made since the last `Q`,
//!   `B` bye.
//! - GUI -> client: `K` ok, `U` edits as JSON `[[x, y, z, "block"], ...]`,
//!   `E` error text (the connection is closed after it).

use cantera_world::{decode_delta, BlockId, Delta};
use glam::IVec3;
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Largest frame a client may send.
const MAX_FRAME: u32 = 1 << 30;
/// How long a new connection has to say hello.
const HELLO_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(40);

type Wake = Arc<dyn Fn() + Send + Sync>;

struct Shared {
    token: String,
    inbox: Mutex<Vec<Delta>>,
    /// The hand edits as the window has them now.
    edits: Mutex<Vec<(IVec3, BlockId)>>,
    wake: Wake,
    stop: AtomicBool,
}

pub struct Live {
    shared: Arc<Shared>,
    port: u16,
    info: Option<PathBuf>,
}

/// Where the connection details go: `CANTERA_LIVE_FILE`, else
/// `~/.cantera/live.json`.
pub fn info_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CANTERA_LIVE_FILE") {
        return Some(PathBuf::from(p));
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(Path::new(&home).join(".cantera").join("live.json"))
}

fn random_token() -> String {
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u32(std::process::id());
        if let Ok(t) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            h.write_u128(t.as_nanos());
        }
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

fn read_frame(r: &mut impl Read) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0u8; 4];
    match r.read_exact(&mut head) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(head);
    if len == 0 || len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("bad frame length {len}"),
        ));
    }
    let mut tag = [0u8; 1];
    r.read_exact(&mut tag)?;
    let mut payload = Vec::new();
    r.take(u64::from(len) - 1).read_to_end(&mut payload)?;
    if payload.len() as u64 != u64::from(len) - 1 {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    Ok(Some((tag[0], payload)))
}

fn write_frame(w: &mut impl Write, tag: u8, payload: &[u8]) -> io::Result<()> {
    w.write_all(&(payload.len() as u32 + 1).to_le_bytes())?;
    w.write_all(&[tag])?;
    w.write_all(payload)?;
    w.flush()
}

fn serve(mut stream: TcpStream, shared: Arc<Shared>) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(HELLO_WAIT))?;
    match read_frame(&mut stream)? {
        Some((b'H', token)) if token == shared.token.as_bytes() => {
            write_frame(&mut stream, b'K', b"")?
        }
        _ => {
            let _ = write_frame(&mut stream, b'E', b"bad token");
            return Ok(());
        }
    }
    // After hello the client may idle; poll so a closing window ends us.
    stream.set_read_timeout(Some(POLL))?;
    // What this client has already been told about the hand edits.
    let mut reported: HashMap<IVec3, BlockId> = HashMap::new();
    while !shared.stop.load(Ordering::Relaxed) {
        // Wait for a frame to begin; once it does, give all of it time.
        match stream.peek(&mut [0u8; 1]) {
            Ok(0) => return Ok(()),
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(e) => return Err(e),
        }
        stream.set_read_timeout(Some(HELLO_WAIT))?;
        let Some((tag, payload)) = read_frame(&mut stream)? else {
            return Ok(());
        };
        let reply = match tag {
            b'D' => match decode_delta(&payload) {
                Ok(delta) => {
                    shared
                        .inbox
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(delta);
                    (shared.wake)();
                    write_frame(&mut stream, b'K', b"")
                }
                Err(e) => write_frame(&mut stream, b'E', e.to_string().as_bytes()),
            },
            b'Q' => {
                let now = shared
                    .edits
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let changed = new_edits(&mut reported, &now);
                write_frame(&mut stream, b'U', changed.as_bytes())
            }
            b'B' => return Ok(()),
            other => write_frame(
                &mut stream,
                b'E',
                format!("unknown message {other}").as_bytes(),
            ),
        };
        reply?;
        stream.set_read_timeout(Some(POLL))?;
    }
    Ok(())
}

/// The edits in `now` that differ from what `reported` holds, as JSON. A
/// hand edit the person has since undone is reported with `null` for the
/// block: what is under it is the script's, not known here.
fn new_edits(reported: &mut HashMap<IVec3, BlockId>, now: &[(IVec3, BlockId)]) -> String {
    let mut out: Vec<serde_json::Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut sorted: Vec<&(IVec3, BlockId)> = now.iter().collect();
    sorted.sort_unstable_by_key(|(p, _)| (p.x, p.y, p.z));
    for &(p, b) in sorted {
        seen.insert(p);
        if reported.get(&p) != Some(&b) {
            out.push(serde_json::json!([p.x, p.y, p.z, &*b.name()]));
            reported.insert(p, b);
        }
    }
    let mut gone: Vec<IVec3> = reported
        .keys()
        .filter(|p| !seen.contains(p))
        .copied()
        .collect();
    gone.sort_unstable_by_key(|p| (p.x, p.y, p.z));
    for p in gone {
        reported.remove(&p);
        out.push(serde_json::json!([p.x, p.y, p.z, null]));
    }
    serde_json::Value::Array(out).to_string()
}

impl Live {
    /// Starts listening. `wake` is called (from another thread) whenever
    /// something arrives for the window; `info` is where the connection
    /// details are written (`None` writes nothing).
    pub fn start(wake: Wake, info: Option<PathBuf>) -> io::Result<Live> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared {
            token: random_token(),
            inbox: Mutex::new(Vec::new()),
            edits: Mutex::new(Vec::new()),
            wake,
            stop: AtomicBool::new(false),
        });
        if let Some(path) = &info {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let json = serde_json::json!({
                "port": port,
                "token": shared.token,
                "pid": std::process::id(),
            });
            std::fs::write(path, json.to_string())?;
        }
        let accept = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("cantera-live".into())
            .spawn(move || {
                while !accept.stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let shared = Arc::clone(&accept);
                            let _ = stream.set_nonblocking(false);
                            std::thread::spawn(move || {
                                let _ = serve(stream, shared);
                            });
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(POLL),
                        Err(_) => std::thread::sleep(POLL),
                    }
                }
            })?;
        Ok(Live { shared, port, info })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn token(&self) -> &str {
        &self.shared.token
    }

    /// The deltas that arrived since the last call, oldest first.
    pub fn take_deltas(&self) -> Vec<Delta> {
        std::mem::take(&mut *self.shared.inbox.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Tells the server what the hand edits are now, for clients asking.
    pub fn publish_edits(&self, edits: Vec<(IVec3, BlockId)>) {
        *self.shared.edits.lock().unwrap_or_else(|e| e.into_inner()) = edits;
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(path) = &self.info {
            // Only take down the file if it is still ours.
            let ours = std::fs::read_to_string(path)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .is_some_and(|v| v["token"] == self.shared.token.as_str());
            if ours {
                let _ = std::fs::remove_file(path);
            }
        }
        // Wake the accept loop's sockets so clients see the close promptly.
        let _ = TcpStream::connect(("127.0.0.1", self.port)).map(|s| s.shutdown(Shutdown::Both));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_world::{encode_delta, encode_known, Known, World};

    fn start() -> (Live, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let live = Live::start(Arc::new(|| {}), Some(dir.path().join("live.json"))).unwrap();
        (live, dir)
    }

    fn connect(live: &Live, token: &str) -> TcpStream {
        let mut s = TcpStream::connect(("127.0.0.1", live.port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write_frame(&mut s, b'H', token.as_bytes()).unwrap();
        s
    }

    fn reply(s: &mut TcpStream) -> (u8, Vec<u8>) {
        read_frame(s).unwrap().expect("a reply")
    }

    fn stone_delta() -> Vec<u8> {
        let mut w = World::new();
        w.set(IVec3::new(1, 2, 3), BlockId::parse("stone").unwrap());
        let mut out = Vec::new();
        encode_delta(&w.delta_since(&Known::default()), &mut out);
        out
    }

    #[test]
    fn writes_connection_details_and_removes_them_on_drop() {
        let (live, dir) = start();
        let path = dir.path().join("live.json");
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["port"], live.port());
        assert_eq!(v["token"], live.token());
        assert_eq!(v["pid"], std::process::id());
        assert_eq!(live.token().len(), 32);
        drop(live);
        assert!(!path.exists());
    }

    #[test]
    fn rejects_connection_with_wrong_token() {
        let (live, _dir) = start();
        let mut s = connect(&live, "not-the-token");
        let (tag, _) = reply(&mut s);
        assert_eq!(tag, b'E');
        // Its delta never reaches the window, even if sent anyway.
        let _ = write_frame(&mut s, b'D', &stone_delta());
        std::thread::sleep(Duration::from_millis(150));
        assert!(live.take_deltas().is_empty());
        // A client that skips hello is refused too.
        let mut s = TcpStream::connect(("127.0.0.1", live.port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write_frame(&mut s, b'D', &stone_delta()).unwrap();
        assert_eq!(reply(&mut s).0, b'E');
        assert!(live.take_deltas().is_empty());
    }

    #[test]
    fn delta_from_agent_appears_in_edited_world() {
        let (live, _dir) = start();
        let mut s = connect(&live, live.token());
        assert_eq!(reply(&mut s).0, b'K');
        write_frame(&mut s, b'D', &stone_delta()).unwrap();
        assert_eq!(reply(&mut s).0, b'K');
        let deltas = live.take_deltas();
        assert_eq!(deltas.len(), 1);
        let mut world = cantera_world::EditedWorld::new(Arc::new(World::new()));
        world.apply_base_delta(&deltas[0]).unwrap();
        assert_eq!(
            world.get(IVec3::new(1, 2, 3)).name().as_ref(),
            "minecraft:stone"
        );
        assert!(live.take_deltas().is_empty(), "taken once");
        // A garbage delta is answered with an error, not applied.
        write_frame(&mut s, b'D', b"nonsense").unwrap();
        assert_eq!(reply(&mut s).0, b'E');
        assert!(live.take_deltas().is_empty());
    }

    #[test]
    fn user_edit_is_reported_back_once() {
        let (live, _dir) = start();
        let mut s = connect(&live, live.token());
        assert_eq!(reply(&mut s).0, b'K');
        write_frame(&mut s, b'Q', b"").unwrap();
        assert_eq!(reply(&mut s), (b'U', b"[]".to_vec()));
        let gold = BlockId::parse("gold_block").unwrap();
        live.publish_edits(vec![(IVec3::new(0, 5, 0), gold)]);
        write_frame(&mut s, b'Q', b"").unwrap();
        let (tag, body) = reply(&mut s);
        assert_eq!(tag, b'U');
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!([[0, 5, 0, "minecraft:gold_block"]])
        );
        write_frame(&mut s, b'Q', b"").unwrap();
        assert_eq!(reply(&mut s), (b'U', b"[]".to_vec()), "once");
        // Undone by hand: reported as gone.
        live.publish_edits(Vec::new());
        write_frame(&mut s, b'Q', b"").unwrap();
        assert_eq!(reply(&mut s), (b'U', b"[[0,5,0,null]]".to_vec()));
        // A second client starts from nothing.
        live.publish_edits(vec![(IVec3::new(0, 5, 0), gold)]);
        let mut other = connect(&live, live.token());
        assert_eq!(reply(&mut other).0, b'K');
        write_frame(&mut other, b'Q', b"").unwrap();
        assert_eq!(reply(&mut other).1, b"[[0,5,0,\"minecraft:gold_block\"]]");
    }

    #[test]
    fn wake_is_called_when_a_delta_arrives() {
        let dir = tempfile::tempdir().unwrap();
        let woke = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&woke);
        let live = Live::start(
            Arc::new(move || flag.store(true, Ordering::SeqCst)),
            Some(dir.path().join("l.json")),
        )
        .unwrap();
        let mut s = connect(&live, live.token());
        assert_eq!(reply(&mut s).0, b'K');
        write_frame(&mut s, b'D', &stone_delta()).unwrap();
        assert_eq!(reply(&mut s).0, b'K');
        assert!(woke.load(Ordering::SeqCst));
        let mut known = Vec::new();
        encode_known(&Known::default(), &mut known);
        assert_eq!(known, [0, 0, 0, 0]);
    }

    #[test]
    fn oversized_or_truncated_frames_do_not_hurt_the_server() {
        let (live, _dir) = start();
        let mut s = TcpStream::connect(("127.0.0.1", live.port())).unwrap();
        s.write_all(&u32::MAX.to_le_bytes()).unwrap();
        drop(s);
        let mut s = connect(&live, live.token());
        assert_eq!(reply(&mut s).0, b'K');
        s.write_all(&100u32.to_le_bytes()).unwrap();
        s.write_all(b"D12").unwrap();
        drop(s);
        // Still serving.
        let mut s = connect(&live, live.token());
        assert_eq!(reply(&mut s).0, b'K');
    }
}
