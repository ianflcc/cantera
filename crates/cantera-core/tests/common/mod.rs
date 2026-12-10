#![allow(dead_code)]
//! Fixture writers shared by unit tests (via `#[path]`) and integration tests.
//! Nothing binary is committed; every fixture is generated on the fly.

mod glb;
#[allow(unused_imports)]
pub use glb::*;

use std::fs;
use std::path::{Path, PathBuf};

pub fn write_png(path: &Path, w: u32, h: u32, px: &[[u8; 4]]) {
    let mut img = image::RgbaImage::new(w, h);
    for (i, p) in px.iter().enumerate() {
        img.put_pixel(i as u32 % w, i as u32 / w, image::Rgba(*p));
    }
    img.save(path).unwrap();
}

/// Unit cube 0..1 as 12 triangles with UVs. Writes `cube.obj`, `cube.mtl` and,
/// when `with_texture`, a 2×2 `checker.png`.
pub fn write_cube_obj(dir: &Path, with_texture: bool) -> PathBuf {
    let mut obj = String::from("mtllib cube.mtl\nusemtl mat\n");
    for v in [
        [0, 0, 0],
        [1, 0, 0],
        [1, 1, 0],
        [0, 1, 0],
        [0, 0, 1],
        [1, 0, 1],
        [1, 1, 1],
        [0, 1, 1],
    ] {
        obj += &format!("v {} {} {}\n", v[0], v[1], v[2]);
    }
    obj += "vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n";
    for q in [
        [1, 4, 3, 2],
        [5, 6, 7, 8],
        [1, 2, 6, 5],
        [4, 8, 7, 3],
        [1, 5, 8, 4],
        [2, 3, 7, 6],
    ] {
        obj += &format!("f {}/1 {}/2 {}/3\n", q[0], q[1], q[2]);
        obj += &format!("f {}/1 {}/3 {}/4\n", q[0], q[2], q[3]);
    }
    let mut mtl = String::from("newmtl mat\nKd 1 1 1\n");
    if with_texture {
        mtl += "map_Kd checker.png\n";
        write_png(
            &dir.join("checker.png"),
            2,
            2,
            &[
                [255, 255, 255, 255],
                [0, 0, 0, 255],
                [0, 0, 0, 255],
                [255, 255, 255, 255],
            ],
        );
    }
    fs::write(dir.join("cube.mtl"), mtl).unwrap();
    let path = dir.join("cube.obj");
    fs::write(&path, obj).unwrap();
    path
}

/// ASCII STL with a single triangle (0,0,0) (1,0,0) (0,1,0).
pub fn write_tri_stl(dir: &Path) -> PathBuf {
    let path = dir.join("tri.stl");
    fs::write(
        &path,
        "solid t\n facet normal 0 0 1\n  outer loop\n   vertex 0 0 0\n   vertex 1 0 0\n   vertex 0 1 0\n  endloop\n endfacet\nendsolid t\n",
    )
    .unwrap();
    path
}
