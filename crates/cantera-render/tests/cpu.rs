//! End-to-end checks of the software path: pictures of small worlds whose
//! pixels can be predicted.

use cantera_render::*;
use cantera_world::{mix, BlockId, Cuboid, IBox, Pattern, World};
use glam::{IVec3, Vec3};

fn block(n: &str) -> BlockId {
    BlockId::parse(n).unwrap()
}

fn world_of(boxes: &[(IVec3, IVec3, &str)]) -> World {
    let mut w = World::new();
    for (a, b, n) in boxes {
        w.fill(&Cuboid(IBox::new(*a, *b)), &Pattern::Block(block(n)));
    }
    w
}

fn cpu(view: View) -> Options {
    Options {
        width: 200,
        height: 200,
        view,
        backend: Backend::Cpu,
        ssaa: 1,
        background: [10, 20, 30, 255],
        ..Options::default()
    }
}

fn shaded(name: &str, face: usize) -> [u8; 3] {
    let l = look(block(name));
    let s = SHADE[face];
    l.rgb.map(|c| (f32::from(c) * s).round() as u8)
}

fn close(a: [u8; 4], b: [u8; 3], tol: i32) -> bool {
    (0..3).all(|i| (i32::from(a[i]) - i32::from(b[i])).abs() <= tol)
}

#[test]
fn top_view_of_a_cube_is_its_top_color_with_background_around() {
    let mut w = world_of(&[(IVec3::ZERO, IVec3::splat(9), "stone")]);
    let r = render(&mut w, &cpu(View::Top)).unwrap();
    assert_eq!(r.backend, "cpu");
    assert_eq!((r.image.width, r.image.height), (200, 200));
    assert!(close(r.image.pixel(100, 100), shaded("stone", 2), 1));
    // The box fills the picture (square box, square picture), so shrink it
    // with a wide picture and look at the margin.
    let wide = Options {
        width: 400,
        ..cpu(View::Top)
    };
    let r = render(&mut w, &wide).unwrap();
    assert_eq!(r.image.pixel(2, 100), [10, 20, 30, 255]);
    assert!(close(r.image.pixel(200, 100), shaded("stone", 2), 1));
}

#[test]
fn iso_view_shows_three_faces_with_three_shades() {
    let mut w = world_of(&[(IVec3::ZERO, IVec3::splat(9), "stone")]);
    let r = render(&mut w, &cpu(View::Iso { corner: 0 })).unwrap();
    let mut colors = std::collections::HashSet::new();
    for y in 0..200 {
        for x in 0..200 {
            let p = r.image.pixel(x, y);
            if p != [10, 20, 30, 255] {
                colors.insert(p);
            }
        }
    }
    assert_eq!(colors.len(), 3, "{colors:?}");
    assert!(colors.contains(&[
        shaded("stone", 2)[0],
        shaded("stone", 2)[1],
        shaded("stone", 2)[2],
        255
    ]));
}

#[test]
fn nearer_things_hide_farther_ones() {
    // A red wall in front of a blue one, seen from the south.
    let mut w = world_of(&[
        (IVec3::new(0, 0, 0), IVec3::new(9, 9, 0), "blue_concrete"),
        (IVec3::new(0, 0, 5), IVec3::new(9, 9, 5), "red_concrete"),
    ]);
    let r = render(&mut w, &cpu(View::Side(Side::South))).unwrap();
    assert!(close(r.image.pixel(100, 100), shaded("red_concrete", 4), 1));
    let r = render(&mut w, &cpu(View::Side(Side::North))).unwrap();
    assert!(close(
        r.image.pixel(100, 100),
        shaded("blue_concrete", 5),
        1
    ));
}

#[test]
fn glass_tints_what_is_behind_it() {
    let mut w = world_of(&[
        (IVec3::new(0, 0, 0), IVec3::new(9, 9, 0), "red_concrete"),
        (IVec3::new(0, 0, 3), IVec3::new(9, 9, 3), "glass"),
    ]);
    let seen = render(&mut w, &cpu(View::Side(Side::South))).unwrap();
    let plain = {
        let mut p = world_of(&[(IVec3::new(0, 0, 0), IVec3::new(9, 9, 0), "red_concrete")]);
        render(&mut p, &cpu(View::Side(Side::South))).unwrap()
    };
    let (a, b) = (seen.image.pixel(100, 100), plain.image.pixel(100, 100));
    assert_ne!(a, b);
    // Still mostly red, but pulled toward the glass color.
    assert!(a[0] > a[1] && a[0] > a[2]);
    assert!(a[1] > b[1] || a[2] > b[2]);
}

#[test]
fn region_zoom_frames_the_region_and_hides_the_rest() {
    let mut w = world_of(&[
        (IVec3::new(0, 0, 0), IVec3::new(9, 4, 9), "stone"),
        (IVec3::new(40, 0, 0), IVec3::new(49, 4, 9), "gold_block"),
    ]);
    let all = render(&mut w, &cpu(View::Top)).unwrap();
    let zoom = render(
        &mut w,
        &Options {
            region: Some(IBox::new(IVec3::new(0, 0, 0), IVec3::new(9, 4, 9))),
            ..cpu(View::Top)
        },
    )
    .unwrap();
    assert!(zoom.quads < all.quads);
    // The zoomed picture is all stone; the wide one is not.
    assert!(close(zoom.image.pixel(100, 100), shaded("stone", 2), 1));
    assert!(close(zoom.image.pixel(5, 5), shaded("stone", 2), 1));
    assert!(!close(all.image.pixel(190, 100), shaded("stone", 2), 20));
}

#[test]
fn a_perspective_camera_sees_the_target_in_the_middle() {
    let mut w = world_of(&[(IVec3::ZERO, IVec3::splat(9), "lapis_block")]);
    let r = render(
        &mut w,
        &cpu(View::Free {
            eye: Vec3::new(30.0, 25.0, 30.0),
            target: Vec3::new(5.0, 5.0, 5.0),
            fov_deg: 45.0,
        }),
    )
    .unwrap();
    assert_ne!(r.image.pixel(100, 100), [10, 20, 30, 255]);
    assert_eq!(r.image.pixel(2, 2), [10, 20, 30, 255]);
    // An eye inside the cube must not crash and shows no far side artifacts.
    let inside = render(
        &mut w,
        &cpu(View::Free {
            eye: Vec3::new(5.0, 5.0, 5.0),
            target: Vec3::new(30.0, 5.0, 5.0),
            fov_deg: 60.0,
        }),
    );
    assert!(inside.is_ok());
}

#[test]
fn supersampling_smooths_edges_without_changing_size() {
    let mut w = world_of(&[(IVec3::ZERO, IVec3::splat(9), "stone")]);
    let one = render(&mut w, &cpu(View::Iso { corner: 1 })).unwrap();
    let four = render(
        &mut w,
        &Options {
            ssaa: 2,
            ..cpu(View::Iso { corner: 1 })
        },
    )
    .unwrap();
    assert_eq!(one.image.width, four.image.width);
    let distinct = |i: &Image| {
        let mut s = std::collections::HashSet::new();
        for y in 0..i.height {
            for x in 0..i.width {
                s.insert(i.pixel(x, y));
            }
        }
        s.len()
    };
    assert!(distinct(&four.image) > distinct(&one.image));
}

#[test]
fn errors_are_clear() {
    let mut empty = World::new();
    assert!(matches!(
        render(&mut empty, &cpu(View::Top)),
        Err(RenderError::Empty)
    ));
    let mut w = world_of(&[(IVec3::ZERO, IVec3::ONE, "stone")]);
    let bad = Options {
        width: 0,
        ..cpu(View::Top)
    };
    assert!(matches!(render(&mut w, &bad), Err(RenderError::BadSize(_))));
    let huge = Options {
        width: 50_000,
        ..cpu(View::Top)
    };
    assert!(matches!(
        render(&mut w, &huge),
        Err(RenderError::BadSize(_))
    ));
    // A region with nothing in it.
    let none = Options {
        region: Some(IBox::new(IVec3::splat(500), IVec3::splat(510))),
        ..cpu(View::Top)
    };
    assert!(matches!(render(&mut w, &none), Err(RenderError::Empty)));
}

#[test]
fn png_roundtrips_to_the_same_pixels() {
    let mut w = world_of(&[(IVec3::ZERO, IVec3::splat(5), "oak_planks")]);
    let r = render(&mut w, &cpu(View::Iso { corner: 0 })).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.png");
    save_png(&r.image, &path).unwrap();
    assert!(!dir.path().join("x.png.tmp").exists());
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (200, 200));
    assert_eq!(&buf[..info.buffer_size()], &r.image.rgba[..]);
}

#[test]
fn grid_and_axes_add_marks_without_changing_the_scene_size() {
    let mut w = world_of(&[(IVec3::new(-20, 0, -20), IVec3::new(60, 3, 60), "stone")]);
    let plain = render(&mut w, &cpu(View::Top)).unwrap();
    let marked = render(
        &mut w,
        &Options {
            grid: true,
            axes: true,
            ..cpu(View::Top)
        },
    )
    .unwrap();
    assert_ne!(plain.image, marked.image);
    assert_eq!(plain.quads, marked.quads);
    // Axis colors appear.
    let mut red = false;
    for y in 0..200 {
        for x in 0..200 {
            red |= marked.image.pixel(x, y) == [235, 64, 52, 255];
        }
    }
    assert!(red);
}

#[test]
fn slice_shows_one_layer() {
    let mut w = World::new();
    w.fill(
        &Cuboid(IBox::new(IVec3::new(0, 0, 0), IVec3::new(9, 0, 9))),
        &Pattern::Block(block("stone")),
    );
    w.fill(
        &Cuboid(IBox::new(IVec3::new(0, 1, 0), IVec3::new(4, 1, 9))),
        &Pattern::Block(block("gold_block")),
    );
    let bg = [0, 0, 0, 255];
    let l0 = slice_image(&w, 0, None, 100, 100, bg, false).unwrap();
    let l1 = slice_image(&w, 1, None, 100, 100, bg, false).unwrap();
    let stone = look(block("stone")).rgb;
    let gold = look(block("gold_block")).rgb;
    assert!(close(l0.pixel(75, 55), stone, 1) && close(l0.pixel(25, 55), stone, 1));
    assert!(close(l1.pixel(25, 55), gold, 1));
    assert_eq!(l1.pixel(75, 55), bg, "air at that height is background");
    let none = slice_image(&World::new(), 0, None, 10, 10, bg, false);
    assert!(matches!(none, Err(RenderError::Empty)));
}

#[test]
fn rerendering_after_an_edit_meshes_only_what_changed() {
    let mut w = world_of(&[(IVec3::new(0, 0, 0), IVec3::new(63, 15, 63), "stone")]);
    let mut r = Renderer::new();
    let first = r.render(&mut w, &cpu(View::Top)).unwrap();
    assert_eq!(first.meshed_sections, 16);
    w.set(IVec3::new(5, 15, 5), block("gold_block"));
    let again = r.render(&mut w, &cpu(View::Top)).unwrap();
    assert!(again.meshed_sections <= 4, "{}", again.meshed_sections);
    assert_ne!(first.image, again.image);
    let same = r.render(&mut w, &cpu(View::Top)).unwrap();
    assert_eq!(same.meshed_sections, 0);
    assert_eq!(again.image, same.image);
}

#[test]
fn far_views_use_coarser_meshes_and_stay_recognisable() {
    // A speckled slab: lots of single-block rectangles up close.
    let mut w = World::new();
    w.fill(
        &Cuboid(IBox::new(IVec3::ZERO, IVec3::new(255, 15, 255))),
        &mix(&[(block("stone"), 3), (block("dirt"), 1)], 7).unwrap(),
    );
    let small = Options {
        width: 64,
        height: 64,
        ..cpu(View::Top)
    };
    let fine = render(
        &mut w,
        &Options {
            lod: false,
            ..small.clone()
        },
    )
    .unwrap();
    let coarse = render(&mut w, &small).unwrap();
    assert!(coarse.quads < fine.quads);
    // Same overall look (a coarse cell shows its most common block, so a 3:1 mix drifts a little).
    let mean = |i: &Image| {
        let mut s = [0u64; 3];
        for p in i.rgba.as_chunks::<4>().0 {
            for k in 0..3 {
                s[k] += u64::from(p[k]);
            }
        }
        s.map(|v| v as f64 / (i.width * i.height) as f64)
    };
    let (a, b) = (mean(&fine.image), mean(&coarse.image));
    for k in 0..3 {
        assert!((a[k] - b[k]).abs() < 20.0, "{a:?} vs {b:?}");
    }
}
