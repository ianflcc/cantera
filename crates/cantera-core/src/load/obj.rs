use crate::error::{CanteraError, Result};
use crate::mesh::{Material, Mesh, Texture};
use crate::report::{Report, Warning};
use glam::{Vec2, Vec3};
use std::cell::RefCell;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

const DEFAULT_GRAY: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

fn parse_err(msg: impl ToString) -> CanteraError {
    CanteraError::Parse {
        format: "obj".into(),
        msg: msg.to_string(),
    }
}

fn read_texture(path: &Path) -> Option<Texture> {
    let img = image::open(path).ok()?.to_rgba8();
    Some(Texture {
        width: img.width(),
        height: img.height(),
        rgba: img.pixels().map(|p| p.0).collect(),
    })
}

pub(crate) fn load_obj(path: &Path, report: &dyn Report) -> Result<Mesh> {
    let obj_dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let mtl_dir: RefCell<Option<PathBuf>> = RefCell::new(None);
    let mut reader = BufReader::new(File::open(path)?);
    let options = tobj::LoadOptions {
        single_index: true,
        triangulate: true,
        ..Default::default()
    };
    let (models, mtl) = tobj::load_obj_buf(&mut reader, &options, |mtl_path| {
        let full = obj_dir.join(mtl_path);
        *mtl_dir.borrow_mut() = full.parent().map(Path::to_path_buf);
        let file = File::open(&full).map_err(|_| tobj::LoadError::OpenFileFailed)?;
        tobj::load_mtl_buf(&mut BufReader::new(file))
    })
    .map_err(parse_err)?;

    // Texture paths are relative to the .mtl directory; accept `\` and `/`.
    let base = mtl_dir.into_inner().unwrap_or(obj_dir);
    let mut materials: Vec<Material> = mtl
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            let kd = m.diffuse.unwrap_or([0.5; 3]);
            let texture = m
                .diffuse_texture
                .filter(|t| !t.is_empty())
                .and_then(|name| {
                    let file = base.join(name.replace('\\', "/"));
                    let tex = read_texture(&file);
                    if tex.is_none() {
                        report.warn(Warning::MissingTexture { path: file });
                    }
                    tex
                });
            Material {
                base_color: [kd[0], kd[1], kd[2], 1.0],
                texture,
            }
        })
        .collect();
    let mut default_material = None;

    let mut mesh = Mesh {
        positions: Vec::new(),
        uvs: None,
        colors: None,
        triangles: Vec::new(),
        tri_material: Vec::new(),
        materials: Vec::new(),
    };
    let any_uvs = models.iter().any(|m| !m.mesh.texcoords.is_empty());
    let mut uvs = Vec::new();
    for model in &models {
        let m = &model.mesh;
        let offset = mesh.positions.len() as u32;
        let n = m.positions.len() / 3;
        mesh.positions.extend(
            m.positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| Vec3::from(*p)),
        );
        if any_uvs {
            if m.texcoords.len() == n * 2 {
                // OBJ's v origin is bottom-left; every loader stores top-left.
                uvs.extend(
                    m.texcoords
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|t| Vec2::new(t[0], 1.0 - t[1])),
                );
            } else {
                uvs.extend(std::iter::repeat_n(Vec2::ZERO, n));
            }
        }
        let material = match m.material_id.filter(|&i| i < materials.len()) {
            Some(i) => i as u32,
            None => *default_material.get_or_insert_with(|| {
                materials.push(Material {
                    base_color: DEFAULT_GRAY,
                    texture: None,
                });
                (materials.len() - 1) as u32
            }),
        };
        for tri in m.indices.as_chunks::<3>().0 {
            mesh.triangles.push(tri.map(|i| i + offset));
            mesh.tri_material.push(material);
        }
    }
    mesh.uvs = any_uvs.then_some(uvs);
    mesh.materials = materials;
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{CollectReport, NoReport, Warning};
    use glam::Vec2;
    use std::fs;

    #[path = "../../../../tests/common/mod.rs"]
    #[allow(clippy::duplicate_mod)]
    mod common;

    #[test]
    fn obj_cube_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = common::write_cube_obj(dir.path(), true);
        let mesh = load_obj(&path, &NoReport).unwrap();
        assert!(mesh.positions.len() >= 8);
        assert_eq!(mesh.triangles.len(), 12);
        assert_eq!(mesh.tri_material.len(), 12);
        assert_eq!(mesh.materials.len(), 1);
        let tex = mesh.materials[0].texture.as_ref().expect("texture");
        assert_eq!((tex.width, tex.height), (2, 2));
        assert_eq!(mesh.uvs.as_ref().unwrap().len(), mesh.positions.len());
    }

    #[test]
    fn obj_v_is_flipped() {
        let dir = tempfile::tempdir().unwrap();
        // 1x2 texture: top row red, bottom row green.
        common::write_png(
            &dir.path().join("tex.png"),
            1,
            2,
            &[[255, 0, 0, 255], [0, 255, 0, 255]],
        );
        fs::write(
            dir.path().join("t.mtl"),
            "newmtl m\nKd 1 1 1\nmap_Kd tex.png\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("t.obj"),
            "mtllib t.mtl\nusemtl m\nv 0 0 0\nv 1 0 0\nv 0 1 0\n\
             vt 0 0.9\nvt 1 0.9\nvt 0 0.9\nf 1/1 2/2 3/3\n",
        )
        .unwrap();
        let mesh = load_obj(&dir.path().join("t.obj"), &NoReport).unwrap();
        let tex = mesh.materials[0].texture.as_ref().unwrap();
        let uv: Vec2 = mesh.uvs.as_ref().unwrap()[0];
        // OBJ v = 0.9 is near the top of the image, so red must dominate.
        let c = tex.sample_bilinear(uv);
        assert!(c[0] > 0.5 && c[0] > c[1] + 0.3, "{c:?}");
    }

    #[test]
    fn obj_missing_texture_warns() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("m.mtl"),
            "newmtl m\nKd 0.2 0.4 0.6\nmap_Kd nope.png\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("m.obj"),
            "mtllib m.mtl\nusemtl m\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nf 1/1 2/2 3/3\n",
        )
        .unwrap();
        let report = CollectReport::default();
        let mesh = load_obj(&dir.path().join("m.obj"), &report).unwrap();
        assert!(report
            .warnings()
            .iter()
            .any(|w| matches!(w, Warning::MissingTexture { .. })));
        assert!(mesh.materials[0].texture.is_none());
        assert_eq!(mesh.materials[0].base_color, [0.2, 0.4, 0.6, 1.0]);
    }
}
