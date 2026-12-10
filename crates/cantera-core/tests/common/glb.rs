#![allow(dead_code)]
//! In-memory `.glb` writer for loader and pipeline tests.

use super::write_png;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};

pub struct GlbPrim {
    pub material: usize,
    /// Emit `COLOR_0` (1.0, 0.5, 0.25, 1.0) for this primitive.
    pub colors: bool,
}

pub struct GlbSpec {
    /// Scale of the child node that holds the mesh.
    pub scale: f32,
    /// Translation of the parent node.
    pub translation: [f32; 3],
    pub prims: Vec<GlbPrim>,
    /// Material 0 gets a 2×2 `baseColorTexture`.
    pub texture: bool,
    /// Emit `TEXCOORD_0` (uv = vertex xy).
    pub uvs: bool,
    /// Alpha of the first texel of the texture.
    pub texture_alpha: u8,
    pub alpha_mode: &'static str,
}

impl Default for GlbSpec {
    fn default() -> Self {
        GlbSpec {
            scale: 1.0,
            translation: [0.0; 3],
            prims: vec![GlbPrim {
                material: 0,
                colors: false,
            }],
            texture: false,
            uvs: true,
            texture_alpha: 255,
            alpha_mode: "OPAQUE",
        }
    }
}

const CUBE_POS: [[f32; 3]; 8] = [
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
    [1.0, 0.0, 1.0],
    [1.0, 1.0, 1.0],
    [0.0, 1.0, 1.0],
];
const CUBE_QUADS: [[u16; 4]; 6] = [
    [0, 3, 2, 1],
    [4, 5, 6, 7],
    [0, 1, 5, 4],
    [3, 7, 6, 2],
    [0, 4, 7, 3],
    [1, 2, 6, 5],
];

struct Builder {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Builder {
    fn view(&mut self, bytes: &[u8]) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let offset = self.bin.len();
        self.bin.extend_from_slice(bytes);
        self.views.push(json!({
            "buffer": 0, "byteOffset": offset, "byteLength": bytes.len()
        }));
        self.views.len() - 1
    }

    fn accessor(&mut self, value: Value) -> usize {
        self.accessors.push(value);
        self.accessors.len() - 1
    }

    fn float_accessor(&mut self, vals: &[f32], kind: &str, count: usize) -> usize {
        let bytes: Vec<u8> = vals.iter().flat_map(|f| f.to_le_bytes()).collect();
        let view = self.view(&bytes);
        self.accessor(json!({
            "bufferView": view, "componentType": 5126, "count": count, "type": kind
        }))
    }
}

pub fn write_glb(dir: &Path, spec: &GlbSpec) -> PathBuf {
    let mut b = Builder {
        bin: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
    };

    let pos: Vec<f32> = CUBE_POS.iter().flatten().copied().collect();
    let pos_acc = b.float_accessor(&pos, "VEC3", 8);
    b.accessors[pos_acc]["min"] = json!([0.0, 0.0, 0.0]);
    b.accessors[pos_acc]["max"] = json!([1.0, 1.0, 1.0]);
    let color_acc = spec.prims.iter().any(|p| p.colors).then(|| {
        let col: Vec<f32> = (0..8).flat_map(|_| [1.0, 0.5, 0.25, 1.0]).collect();
        b.float_accessor(&col, "VEC4", 8)
    });
    let uv_acc = spec.uvs.then(|| {
        let uv: Vec<f32> = CUBE_POS.iter().flat_map(|p| [p[0], p[1]]).collect();
        b.float_accessor(&uv, "VEC2", 8)
    });

    let tris: Vec<[u16; 3]> = CUBE_QUADS
        .iter()
        .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
        .collect();
    let per_prim = tris.len() / spec.prims.len();
    let mut primitives = Vec::new();
    for (i, prim) in spec.prims.iter().enumerate() {
        let idx: Vec<u8> = tris[i * per_prim..(i + 1) * per_prim]
            .iter()
            .flatten()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        let view = b.view(&idx);
        let acc = b.accessor(json!({
            "bufferView": view, "componentType": 5123, "count": per_prim * 3, "type": "SCALAR"
        }));
        let mut attrs = json!({ "POSITION": pos_acc });
        if prim.colors {
            attrs["COLOR_0"] = json!(color_acc.unwrap());
        }
        if let Some(uv) = uv_acc {
            attrs["TEXCOORD_0"] = json!(uv);
        }
        primitives.push(json!({
            "attributes": attrs, "indices": acc, "material": prim.material
        }));
    }

    let material_count = spec.prims.iter().map(|p| p.material).max().unwrap() + 1;
    let mut materials: Vec<Value> = (0..material_count)
        .map(|i| {
            let color = if i == 0 {
                [1.0, 0.0, 0.0, 1.0]
            } else {
                [0.0, 1.0, 0.0, 1.0]
            };
            json!({
                "pbrMetallicRoughness": { "baseColorFactor": color },
                "alphaMode": spec.alpha_mode
            })
        })
        .collect();
    let mut gltf = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [
            { "children": [1], "translation": spec.translation },
            { "mesh": 0, "scale": [spec.scale, spec.scale, spec.scale] }
        ],
        "meshes": [{ "primitives": primitives }],
    });
    if spec.texture {
        let png_path = dir.join("embedded.png");
        write_png(
            &png_path,
            2,
            2,
            &[
                [255, 0, 0, spec.texture_alpha],
                [0, 255, 0, 255],
                [0, 0, 255, 255],
                [255, 255, 255, 255],
            ],
        );
        let png = fs::read(&png_path).unwrap();
        fs::remove_file(&png_path).unwrap();
        let view = b.view(&png);
        gltf["images"] = json!([{ "bufferView": view, "mimeType": "image/png" }]);
        gltf["textures"] = json!([{ "source": 0 }]);
        materials[0]["pbrMetallicRoughness"] = json!({
            "baseColorFactor": [1.0, 1.0, 1.0, 1.0],
            "baseColorTexture": { "index": 0 }
        });
    }
    gltf["materials"] = json!(materials);
    gltf["accessors"] = json!(b.accessors);
    gltf["bufferViews"] = json!(b.views);
    gltf["buffers"] = json!([{ "byteLength": b.bin.len() }]);

    let glb = gltf::binary::Glb {
        header: gltf::binary::Header {
            magic: *b"glTF",
            version: 2,
            length: 0, // recomputed by `to_writer`
        },
        json: Cow::Owned(serde_json::to_vec(&gltf).unwrap()),
        bin: Some(Cow::Owned(b.bin)),
    };
    let path = dir.join("model.glb");
    glb.to_writer(fs::File::create(&path).unwrap()).unwrap();
    path
}

/// Unit cube 0..1 under a child node scaled by `node_scale`; with
/// `two_materials` the cube is split into two primitives (red / green).
pub fn write_cube_glb(dir: &Path, node_scale: f32, two_materials: bool) -> PathBuf {
    let prims = (0..if two_materials { 2 } else { 1 })
        .map(|material| GlbPrim {
            material,
            colors: false,
        })
        .collect();
    write_glb(
        dir,
        &GlbSpec {
            scale: node_scale,
            prims,
            ..GlbSpec::default()
        },
    )
}
