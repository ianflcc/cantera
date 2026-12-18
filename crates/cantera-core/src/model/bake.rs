use super::{
    json::Element,
    resolve::{texture_path, ModelRef, ResolvedModel},
    BakedModel, BakedQuad, Face,
};
use glam::{Mat3, Vec3};
use std::sync::Arc;

const FACES: [(Face, &str); 6] = [
    (Face::East, "east"),
    (Face::West, "west"),
    (Face::Up, "up"),
    (Face::Down, "down"),
    (Face::South, "south"),
    (Face::North, "north"),
];

fn direction(face: Face) -> Vec3 {
    match face {
        Face::East => Vec3::X,
        Face::West => Vec3::NEG_X,
        Face::Up => Vec3::Y,
        Face::Down => Vec3::NEG_Y,
        Face::South => Vec3::Z,
        Face::North => Vec3::NEG_Z,
    }
}
fn face_from_vector(v: Vec3) -> Face {
    FACES
        .iter()
        .map(|(f, _)| *f)
        .max_by(|a, b| direction(*a).dot(v).total_cmp(&direction(*b).dot(v)))
        .unwrap()
}
fn vertices(face: Face, from: Vec3, to: Vec3) -> [Vec3; 4] {
    let (x, y, z) = (from.x, from.y, from.z);
    let (xx, yy, zz) = (to.x, to.y, to.z);
    match face {
        Face::North => [[xx, yy, z], [x, yy, z], [x, y, z], [xx, y, z]],
        Face::South => [[x, yy, zz], [xx, yy, zz], [xx, y, zz], [x, y, zz]],
        Face::West => [[x, yy, z], [x, yy, zz], [x, y, zz], [x, y, z]],
        Face::East => [[xx, yy, zz], [xx, yy, z], [xx, y, z], [xx, y, zz]],
        Face::Up => [[x, yy, z], [xx, yy, z], [xx, yy, zz], [x, yy, zz]],
        Face::Down => [[x, y, zz], [xx, y, zz], [xx, y, z], [x, y, z]],
    }
    .map(Vec3::from_array)
}
fn default_uv(face: Face, a: Vec3, b: Vec3) -> [f32; 4] {
    match face {
        Face::Down => [a.x, 1. - b.z, b.x, 1. - a.z],
        Face::Up => [a.x, a.z, b.x, b.z],
        Face::North => [1. - b.x, 1. - b.y, 1. - a.x, 1. - a.y],
        Face::South => [a.x, 1. - b.y, b.x, 1. - a.y],
        Face::West => [a.z, 1. - b.y, b.z, 1. - a.y],
        Face::East => [1. - b.z, 1. - b.y, 1. - a.z, 1. - a.y],
    }
}
fn face_name(name: &str) -> Option<Face> {
    FACES.iter().find(|(_, n)| *n == name).map(|(f, _)| *f)
}
fn covers(element: &Element, face: Face) -> bool {
    let a = element.from;
    let b = element.to;
    match face {
        Face::East => b[0] == 16. && a[1] <= 0. && b[1] >= 16. && a[2] <= 0. && b[2] >= 16.,
        Face::West => a[0] == 0. && a[1] <= 0. && b[1] >= 16. && a[2] <= 0. && b[2] >= 16.,
        Face::Up => b[1] == 16. && a[0] <= 0. && b[0] >= 16. && a[2] <= 0. && b[2] >= 16.,
        Face::Down => a[1] == 0. && a[0] <= 0. && b[0] >= 16. && a[2] <= 0. && b[2] >= 16.,
        Face::South => b[2] == 16. && a[0] <= 0. && b[0] >= 16. && a[1] <= 0. && b[1] >= 16.,
        Face::North => a[2] == 0. && a[0] <= 0. && b[0] >= 16. && a[1] <= 0. && b[1] >= 16.,
    }
}
pub(crate) fn bake(parts: &[(ModelRef, impl std::borrow::Borrow<ResolvedModel>)]) -> BakedModel {
    let mut result = BakedModel {
        quads: Vec::new(),
        boxes: Vec::new(),
        occludes: [false; 6],
        full_cube: false,
        translucent_hint: false,
    };
    for (reference, model) in parts {
        let model = model.borrow();
        let transform = Mat3::from_rotation_y(-(reference.y as f32).to_radians())
            * Mat3::from_rotation_x((reference.x as f32).to_radians());
        for element in &model.elements {
            let a = Vec3::from_array(element.from) / 16.;
            let b = Vec3::from_array(element.to) / 16.;
            let (rotation, origin, scale) = if let Some(r) = &element.rotation {
                let (axis, angle) = match (r.axis.as_deref(), r.angle) {
                    (Some("x"), Some(angle)) => (Vec3::X, angle),
                    (Some("y"), Some(angle)) => (Vec3::Y, angle),
                    (Some(_), Some(angle)) => (Vec3::Z, angle),
                    _ => (Vec3::ZERO, 0.),
                };
                let mut rotation = if axis == Vec3::ZERO {
                    Mat3::IDENTITY
                } else {
                    Mat3::from_axis_angle(axis, angle.to_radians())
                };
                for (axis, angle) in [(Vec3::X, r.x), (Vec3::Y, r.y), (Vec3::Z, r.z)] {
                    if let Some(angle) = angle {
                        rotation *= Mat3::from_axis_angle(axis, angle.to_radians());
                    }
                }
                let factor = if r.rescale {
                    1. / angle.to_radians().cos()
                } else {
                    1.
                };
                (
                    rotation,
                    Vec3::from_array(r.origin) / 16.,
                    Vec3::splat(factor) + axis * (1. - factor),
                )
            } else {
                (Mat3::IDENTITY, Vec3::ZERO, Vec3::ONE)
            };
            let point = |v: Vec3| {
                transform * (origin + rotation * ((v - origin) * scale) - Vec3::splat(0.5))
                    + Vec3::splat(0.5)
            };
            let base = point(a);
            result.boxes.push([
                base.to_array(),
                (point(Vec3::new(b.x, a.y, a.z)) - base).to_array(),
                (point(Vec3::new(a.x, b.y, a.z)) - base).to_array(),
                (point(Vec3::new(a.x, a.y, b.z)) - base).to_array(),
            ]);
            for (face, name) in FACES {
                let Some(data) = element.faces.get(name) else {
                    continue;
                };
                let positions = vertices(face, a, b).map(|v| {
                    transform * (origin + rotation * ((v - origin) * scale) - Vec3::splat(0.5))
                        + Vec3::splat(0.5)
                });
                let normal = (transform * rotation * direction(face)).normalize();
                let cull = data
                    .cullface
                    .as_deref()
                    .and_then(face_name)
                    .map(|f| face_from_vector(transform * direction(f)));
                if cull.is_none() {
                    result.translucent_hint = true;
                }
                let bounds = data
                    .uv
                    .map(|uv| uv.map(|v| v / 16.))
                    .unwrap_or_else(|| default_uv(face, a, b));
                let [u0, v0, u1, v1] = bounds;
                let mut uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
                uv.rotate_left((usize::from(data.rotation) / 90) % 4);
                if reference.uvlock {
                    let target = face_from_vector(transform * direction(face));
                    let canonical = vertices(target, Vec3::ZERO, Vec3::ONE);
                    let center = positions.iter().copied().sum::<Vec3>() / 4.;
                    let first = positions[0] - center;
                    let idx = canonical
                        .iter()
                        .position(|v| {
                            (*v - Vec3::splat(0.5)).dot(first) > first.length_squared() - 1e-4
                        })
                        .unwrap_or(0);
                    uv.rotate_left(idx);
                }
                result.quads.push(BakedQuad {
                    pos: positions.map(|v| v.to_array()),
                    uv,
                    texture: Arc::from(
                        texture_path(&model.textures, &data.texture)
                            .unwrap_or_else(|| data.texture.clone()),
                    ),
                    tint: data.tintindex,
                    cull,
                    normal: normal.to_array(),
                    shade: element.shade,
                    layer: super::RenderLayer::Solid,
                });
                if element.rotation.is_none()
                    && covers(element, face)
                    && data.cullface.as_deref() == Some(name)
                {
                    result.occludes[face_from_vector(transform * direction(face)).index()] = true;
                }
            }
        }
    }
    result.full_cube = if let [(_, model)] = parts {
        matches!(model.borrow().elements.as_slice(), [e]
            if e.from == [0.; 3] && e.to == [16.; 3] && e.rotation.is_none())
            && result.occludes == [true; 6]
            && !result.translucent_hint
    } else {
        false
    };
    result
}

#[cfg(test)]
mod tests {
    use super::bake;
    use crate::model::{
        json,
        resolve::{ModelRef, ResolvedModel},
        Face,
    };
    use proptest::prelude::*;

    fn part(from: [f32; 3], to: [f32; 3]) -> (ModelRef, ResolvedModel) {
        let mut faces = std::collections::HashMap::new();
        for name in ["east", "west", "up", "down", "south", "north"] {
            faces.insert(
                name.to_owned(),
                json::ElementFace {
                    uv: None,
                    texture: "#all".into(),
                    rotation: 0,
                    cullface: Some(name.into()),
                    tintindex: None,
                },
            );
        }
        (
            ModelRef {
                model: "test".into(),
                x: 0,
                y: 0,
                uvlock: false,
            },
            ResolvedModel {
                elements: vec![json::Element {
                    from,
                    to,
                    rotation: None,
                    shade: true,
                    faces,
                }],
                textures: [("all".into(), "block/test".into())].into_iter().collect(),
                ambient_occlusion: true,
                builtin: None,
                render_type: None,
            },
        )
    }
    #[test]
    fn cube_all_bakes_six_culled_faces() {
        let result = bake(&[part([0.; 3], [16.; 3])]);
        assert_eq!(result.quads.len(), 6);
        assert!(result.full_cube);
        assert_eq!(result.occludes, [true; 6]);
        for f in [
            Face::East,
            Face::West,
            Face::Up,
            Face::Down,
            Face::South,
            Face::North,
        ] {
            assert!(result.quads.iter().any(|q| q.cull == Some(f)));
        }
    }
    #[test]
    fn slab_bottom_not_full() {
        let result = bake(&[part([0.; 3], [16., 8., 16.])]);
        assert!(!result.full_cube);
        assert!(result.occludes[Face::Down.index()]);
        assert!(!result.occludes[Face::Up.index()]);
    }
    #[test]
    fn y90_rotates_faces_and_cull() {
        let mut p = part([0.; 3], [16.; 3]);
        p.0.y = 90;
        let result = bake(&[p]);
        let q = result
            .quads
            .iter()
            .find(|q| q.cull == Some(Face::East))
            .unwrap();
        assert!((q.normal[0] - 1.).abs() < 1e-5);
    }
    #[test]
    fn uvlock_keeps_uv_world_aligned() {
        let a = bake(&[part([0.; 3], [16.; 3])]);
        let mut p = part([0.; 3], [16.; 3]);
        p.0.y = 90;
        p.0.uvlock = true;
        let b = bake(&[p]);
        let uv_at = |m: &crate::model::BakedModel| {
            let q = m.quads.iter().find(|q| q.cull == Some(Face::Up)).unwrap();
            let mut v: Vec<_> = q
                .pos
                .iter()
                .zip(q.uv)
                .map(|(p, uv)| (p[0].round() as i32, p[2].round() as i32, uv))
                .collect();
            v.sort_by_key(|x| (x.0, x.1));
            v
        };
        assert_eq!(uv_at(&a), uv_at(&b));
    }
    #[test]
    fn face_rotation_90_shifts_uv() {
        let a = bake(&[part([0.; 3], [16.; 3])]);
        let mut p = part([0.; 3], [16.; 3]);
        p.1.elements[0].faces.get_mut("north").unwrap().rotation = 90;
        let b = bake(&[p]);
        let qa = a
            .quads
            .iter()
            .find(|q| q.cull == Some(Face::North))
            .unwrap();
        let qb = b
            .quads
            .iter()
            .find(|q| q.cull == Some(Face::North))
            .unwrap();
        for i in 0..4 {
            assert_eq!(qb.uv[i], qa.uv[(i + 1) % 4]);
        }
    }
    #[test]
    fn default_uv_from_element_bounds() {
        let result = bake(&[part([2., 0., 0.], [14., 16., 16.])]);
        let q = result
            .quads
            .iter()
            .find(|q| q.cull == Some(Face::North))
            .unwrap();
        assert!(q
            .uv
            .iter()
            .all(|uv| uv[0] == 2. / 16. || uv[0] == 14. / 16.));
    }
    #[test]
    fn multipart_concatenates() {
        let result = bake(&[
            part([6., 0., 6.], [10., 16., 10.]),
            part([7., 6., 0.], [9., 9., 8.]),
        ]);
        assert_eq!(result.quads.len(), 12);
        assert!(!result.full_cube);
    }
    proptest! {
        #[test]
        fn baked_quads_stay_in_cell(a in 0u8..=16, b in 0u8..=16, axis in 0usize..3, angle in 0usize..5, rescale in any::<bool>(), x in 0u16..4, y in 0u16..4) {
            let lo = a.min(b) as f32; let hi = a.max(b) as f32;
            let mut p = part([lo;3], [hi;3]);
            p.0.x = x*90; p.0.y = y*90;
            p.1.elements[0].rotation = Some(json::Rotation { origin: [8.;3], axis: Some(["x","y","z"][axis].into()), angle: Some([-45., -22.5, 0., 22.5, 45.][angle]), x: None, y: None, z: None, rescale });
            let a = bake(std::slice::from_ref(&p)); let b = bake(&[p]);
            prop_assert_eq!(&a, &b);
            for q in &a.quads { for v in q.pos { for c in v { prop_assert!((-0.5-1e-5..=1.5+1e-5).contains(&c)); } } let n = q.normal.iter().map(|x| x*x).sum::<f32>().sqrt(); prop_assert!((n-1.).abs()<1e-4); if !rescale { let d = q.pos[0].iter().zip(q.pos[1]).map(|(a,b)| (a-b)*(a-b)).sum::<f32>().sqrt(); prop_assert!((d-(hi-lo)/16.).abs()<1e-4); } }
        }
    }
}
