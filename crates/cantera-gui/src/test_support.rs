//! Fixtures for the GUI's unit tests; everything is generated on the fly
//! (no Mojang data).

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

pub const WOOL: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// Unit cube as an ASCII STL (12 triangles).
pub fn write_cube_stl(dir: &Path) -> PathBuf {
    let v = |i: usize| [(i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32];
    let faces = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let mut text = String::from("solid cube\n");
    for q in faces {
        for tri in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
            text += "facet normal 0 0 0\nouter loop\n";
            for i in tri {
                let p = v(i);
                text += &format!("vertex {} {} {}\n", p[0], p[1], p[2]);
            }
            text += "endloop\nendfacet\n";
        }
    }
    text += "endsolid cube\n";
    let path = dir.join("cube.stl");
    std::fs::write(&path, text).unwrap();
    path
}

/// Color table with the 16 wool blocks plus stone.
pub fn write_wool_table(dir: &Path) -> PathBuf {
    let mut blocks: Vec<_> = WOOL
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let v = (i * 16) as u8;
            serde_json::json!({ "id": format!("minecraft:{name}_wool"), "rgb": [v, 255 - v, v / 2], "added": "1.20" })
        })
        .collect();
    blocks.push(
        serde_json::json!({ "id": "minecraft:stone", "rgb": [125, 125, 125], "added": "1.20" }),
    );
    let json = serde_json::json!({ "format": 1, "generated_from": ["1.20"], "blocks": blocks });
    let path = dir.join("table.json");
    std::fs::write(&path, json.to_string()).unwrap();
    path
}

fn solid_png(rgba: [u8; 4]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba(rgba));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A client-jar-shaped zip with `stone` and `red_wool` as plain cubes.
pub fn fake_jar(dir: &Path) -> PathBuf {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut file = |path: &str, bytes: &[u8]| {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    };
    file("version.json", br#"{"id":"1.21.4","world_version":4189}"#);
    for (name, rgba) in [
        ("stone", [125, 125, 125, 255]),
        ("red_wool", [160, 39, 34, 255]),
    ] {
        file(
            &format!("assets/minecraft/blockstates/{name}.json"),
            format!(r#"{{"variants":{{"":{{"model":"minecraft:block/{name}"}}}}}}"#).as_bytes(),
        );
        file(
            &format!("assets/minecraft/models/block/{name}.json"),
            format!(r#"{{"parent":"minecraft:block/cube_all","textures":{{"all":"minecraft:block/{name}"}}}}"#)
                .as_bytes(),
        );
        file(
            &format!("assets/minecraft/textures/block/{name}.png"),
            &solid_png(rgba),
        );
    }
    let path = dir.join("client.jar");
    std::fs::write(&path, zip.finish().unwrap().into_inner()).unwrap();
    path
}
