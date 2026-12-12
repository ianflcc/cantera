//! Binary frame protocol between the GUI and `python -m cantera._worker`.
//!
//! Each frame is `u32 LE` length (of tag + payload), `u8` tag, and payload.
//! - Worker -> GUI: `R` ready, `I` imports, `D` delta, `E` error.
//! - GUI -> worker: `X` run request + known section hashes.

use cantera_world::{decode_delta, encode_known, Delta, Known};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// Largest frame accepted on the pipe (2 GiB).
pub const MAX_FRAME: u32 = 1 << 31;

/// Maximum bytes read per chunk when draining a frame, so a corrupt or
/// malicious length header never causes an upfront multi-gigabyte allocation.
const READ_CHUNK: usize = 16 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ScriptError {
    pub kind: String,
    pub message: String,
    pub traceback: String,
    pub file: Option<PathBuf>,
    pub line: Option<u32>,
}

#[derive(Debug)]
pub enum Frame {
    Ready,
    Imports {
        local: Vec<PathBuf>,
        modules: Vec<String>,
    },
    Delta {
        mc_version: String,
        script_ms: f64,
        delta: Delta,
    },
    Error(ScriptError),
}

#[derive(Deserialize)]
struct ImportsPayload {
    local: Vec<PathBuf>,
    modules: Vec<String>,
}

#[derive(Deserialize)]
struct DeltaMeta {
    mc_version: String,
    script_ms: f64,
}

#[derive(Serialize)]
struct RunMeta<'a> {
    script: &'a str,
    args: &'a [String],
    mc_version: Option<&'a str>,
}

/// Reads the next frame from `r`. Returns `Ok(None)` on a clean EOF between
/// frames, and `Err` on a truncated frame, an oversized length, or invalid
/// payload data.
pub fn read_frame(r: &mut impl Read) -> io::Result<Option<Frame>> {
    let mut head = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        match r.read(&mut head[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated frame length header",
                ));
            }
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    let len = u32::from_le_bytes(head);
    if len == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "empty frame (missing tag)",
        ));
    }
    if len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame length {len} exceeds maximum {MAX_FRAME}"),
        ));
    }

    let total = len as usize;
    let mut buf = Vec::with_capacity(total.min(READ_CHUNK));
    let mut remaining = total;
    while remaining > 0 {
        let step = remaining.min(READ_CHUNK);
        let start = buf.len();
        buf.resize(start + step, 0);
        let mut filled = 0;
        while filled < step {
            match r.read(&mut buf[start + filled..start + step]) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        format!(
                            "pipe closed mid-frame ({} of {total} bytes read)",
                            start + filled
                        ),
                    ));
                }
                Ok(n) => filled += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        remaining -= step;
    }

    let tag = buf[0];
    let payload = &buf[1..];
    match tag {
        b'R' => {
            if !payload.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unexpected payload in Ready frame",
                ));
            }
            Ok(Some(Frame::Ready))
        }
        b'I' => {
            let p: ImportsPayload = serde_json::from_slice(payload).map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidData, format!("bad Imports JSON: {e}"))
            })?;
            Ok(Some(Frame::Imports {
                local: p.local,
                modules: p.modules,
            }))
        }
        b'D' => {
            if payload.len() < 4 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Delta frame missing metadata length",
                ));
            }
            let jlen = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
            if payload.len() - 4 < jlen {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Delta frame truncated inside metadata JSON",
                ));
            }
            let meta: DeltaMeta = serde_json::from_slice(&payload[4..4 + jlen]).map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidData, format!("bad Delta JSON: {e}"))
            })?;
            let delta = decode_delta(&payload[4 + jlen..]).map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidData, format!("bad Delta data: {e}"))
            })?;
            Ok(Some(Frame::Delta {
                mc_version: meta.mc_version,
                script_ms: meta.script_ms,
                delta,
            }))
        }
        b'E' => {
            let err: ScriptError = serde_json::from_slice(payload).map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidData, format!("bad Error JSON: {e}"))
            })?;
            Ok(Some(Frame::Error(err)))
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unknown frame tag 0x{other:02x}"),
        )),
    }
}

/// Writes an `X` (run) frame followed by the encoded `known` hashes and
/// flushes `w`.
pub fn write_run(
    w: &mut impl Write,
    script: &Path,
    args: &[String],
    mc_version: Option<&str>,
    known: &Known,
) -> io::Result<()> {
    let script_str = script.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "script path is not valid UTF-8",
        )
    })?;
    let meta = serde_json::to_vec(&RunMeta {
        script: script_str,
        args,
        mc_version,
    })
    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut known_bytes = Vec::new();
    encode_known(known, &mut known_bytes);

    let total = 1usize
        .checked_add(4)
        .and_then(|n| n.checked_add(meta.len()))
        .and_then(|n| n.checked_add(known_bytes.len()))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "run frame too large"))?;
    let total_u32 = u32::try_from(total)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "run frame exceeds u32"))?;

    w.write_all(&total_u32.to_le_bytes())?;
    w.write_all(b"X")?;
    w.write_all(&(meta.len() as u32).to_le_bytes())?;
    w.write_all(&meta)?;
    w.write_all(&known_bytes)?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cantera_world::{encode_delta, BlockId, World};
    use glam::IVec3;
    use std::io::Cursor;

    fn frame_bytes(tag: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&((1 + payload.len()) as u32).to_le_bytes());
        out.push(tag);
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn roundtrip_every_frame_variant() {
        let mut stream = Vec::new();
        // Ready
        stream.extend_from_slice(&frame_bytes(b'R', &[]));
        // Imports
        stream.extend_from_slice(&frame_bytes(
            b'I',
            br#"{"local":["/tmp/piezas.py"],"modules":["scipy"]}"#,
        ));
        // Delta
        let mut world = World::new();
        world.set(
            IVec3::new(1, 2, 3),
            BlockId::parse("minecraft:stone").unwrap(),
        );
        let delta = world.delta_since(&Known::default());
        let meta = br#"{"mc_version":"1.21.4","script_ms":12.5}"#;
        let mut dp = Vec::new();
        dp.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        dp.extend_from_slice(meta);
        encode_delta(&delta, &mut dp);
        stream.extend_from_slice(&frame_bytes(b'D', &dp));
        // Error
        let err = ScriptError {
            kind: "exception".into(),
            message: "ValueError: boom".into(),
            traceback: "Traceback...".into(),
            file: Some(PathBuf::from("casa.py")),
            line: Some(7),
        };
        stream.extend_from_slice(&frame_bytes(b'E', &serde_json::to_vec(&err).unwrap()));

        let mut cur = Cursor::new(stream);
        assert!(matches!(read_frame(&mut cur).unwrap(), Some(Frame::Ready)));
        match read_frame(&mut cur).unwrap().unwrap() {
            Frame::Imports { local, modules } => {
                assert_eq!(local, vec![PathBuf::from("/tmp/piezas.py")]);
                assert_eq!(modules, vec!["scipy".to_string()]);
            }
            other => panic!("expected Imports, got {other:?}"),
        }
        match read_frame(&mut cur).unwrap().unwrap() {
            Frame::Delta {
                mc_version,
                script_ms,
                delta: got,
            } => {
                assert_eq!(mc_version, "1.21.4");
                assert!((script_ms - 12.5).abs() < 1e-9);
                assert_eq!(got.changed.len(), 1);
            }
            other => panic!("expected Delta, got {other:?}"),
        }
        match read_frame(&mut cur).unwrap().unwrap() {
            Frame::Error(got) => assert_eq!(got, err),
            other => panic!("expected Error, got {other:?}"),
        }
        assert!(read_frame(&mut cur).unwrap().is_none());
    }

    #[test]
    fn frame_too_long_is_error() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 10]);
        let err = read_frame(&mut Cursor::new(bytes)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn truncated_frame_is_error() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&100u32.to_le_bytes());
        bytes.extend_from_slice(&[b'I'; 10]);
        let err = read_frame(&mut Cursor::new(bytes)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn clean_eof_is_none() {
        assert!(read_frame(&mut Cursor::new(Vec::<u8>::new()))
            .unwrap()
            .is_none());
    }

    #[test]
    fn bad_delta_inside_frame_is_error() {
        let meta = br#"{"mc_version":"1.21.4","script_ms":1.0}"#;
        let mut dp = Vec::new();
        dp.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        dp.extend_from_slice(meta);
        // Bogus delta bytes (count = u32::MAX, truncated).
        dp.extend_from_slice(&u32::MAX.to_le_bytes());
        dp.extend_from_slice(&[1, 2, 3]);
        let bytes = frame_bytes(b'D', &dp);
        let err = read_frame(&mut Cursor::new(bytes)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn write_run_encodes_x_frame() {
        let mut buf = Vec::new();
        let mut known = Known::default();
        known.insert(IVec3::new(-1, 2, 3), 0xdead_beef);
        write_run(
            &mut buf,
            Path::new("casa.py"),
            &["--fast".into()],
            Some("1.21.4"),
            &known,
        )
        .unwrap();
        let total = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
        assert_eq!(total, buf.len() - 4);
        assert_eq!(buf[4], b'X');
        let jlen = u32::from_le_bytes(buf[5..9].try_into().unwrap()) as usize;
        let meta: serde_json::Value = serde_json::from_slice(&buf[9..9 + jlen]).unwrap();
        assert_eq!(meta["script"], "casa.py");
        assert_eq!(meta["args"], serde_json::json!(["--fast"]));
        assert_eq!(meta["mc_version"], "1.21.4");
        let decoded = cantera_world::decode_known(&buf[9 + jlen..]).unwrap();
        assert_eq!(decoded, known);
    }
}
