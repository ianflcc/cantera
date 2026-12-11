//! Coordinate help drawn on the picture: a grid with its numbers and the
//! three axes, so whoever looks at it (a person or an agent) can say where
//! to fix something.

use crate::raster::Image;
use crate::view::Camera;
use cantera_world::IBox;
use glam::Vec3;

const GLYPHS: [[u8; 5]; 11] = [
    [0b111, 0b101, 0b101, 0b101, 0b111], // 0
    [0b010, 0b110, 0b010, 0b010, 0b111], // 1
    [0b111, 0b001, 0b111, 0b100, 0b111], // 2
    [0b111, 0b001, 0b111, 0b001, 0b111], // 3
    [0b101, 0b101, 0b111, 0b001, 0b001], // 4
    [0b111, 0b100, 0b111, 0b001, 0b111], // 5
    [0b111, 0b100, 0b111, 0b101, 0b111], // 6
    [0b111, 0b001, 0b001, 0b001, 0b001], // 7
    [0b111, 0b101, 0b111, 0b101, 0b111], // 8
    [0b111, 0b101, 0b111, 0b001, 0b111], // 9
    [0b000, 0b000, 0b111, 0b000, 0b000], // -
];

/// Draws `text` (digits and `-`) with its top-left corner at `(x, y)`.
pub fn text(img: &mut Image, x: i32, y: i32, text: &str, scale: i32, color: [u8; 4]) {
    let mut cx = x;
    for ch in text.chars() {
        let g = match ch {
            '0'..='9' => GLYPHS[ch as usize - '0' as usize],
            '-' => GLYPHS[10],
            _ => {
                cx += 4 * scale;
                continue;
            }
        };
        for (row, bits) in g.iter().enumerate() {
            for col in 0..3 {
                if bits >> (2 - col) & 1 == 1 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            img.put(cx + col * scale + dx, y + row as i32 * scale + dy, color);
                        }
                    }
                }
            }
        }
        cx += 4 * scale;
    }
}

fn line(img: &mut Image, a: (f32, f32), b: (f32, f32), color: [u8; 4]) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let steps = dx.abs().max(dy.abs()).ceil().clamp(1.0, 20_000.0) as i32;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        img.put(
            (a.0 + dx * t).round() as i32,
            (a.1 + dy * t).round() as i32,
            color,
        );
    }
}

/// A step between grid lines that keeps them at least `min_px` apart.
pub fn grid_step(pixels_per_block: f32, min_px: f32) -> i32 {
    let want = (min_px / pixels_per_block.max(1e-3)).ceil().max(1.0) as i32;
    for s in [1, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 4096, 16384] {
        if s >= want {
            return s;
        }
    }
    65536
}

/// Lines along x and z on the plane `y`, with the coordinate written at the
/// picture's edge when the camera looks straight down.
pub fn grid(img: &mut Image, cam: &Camera, bounds: &IBox, y: f32, labels: bool) {
    let step = grid_step(
        cam.pixels_per_block * (img.width as f32 / cam.width as f32),
        48.0,
    );
    let color = [255, 255, 255, 70];
    let strong = [255, 255, 255, 140];
    let scale = (img.width as i32 / 400).clamp(1, 4);
    let first = |lo: i32| lo.div_euclid(step) * step;
    let (x0, x1) = (bounds.min.x, bounds.max.x + 1);
    let (z0, z1) = (bounds.min.z, bounds.max.z + 1);
    let f = img.width as f32 / cam.width as f32;
    let to_img = |p: Vec3| cam.project(p).map(|(x, y, _)| (x * f, y * f));
    let mut x = first(x0);
    while x <= x1 {
        if x >= x0 {
            if let (Some(a), Some(b)) = (
                to_img(Vec3::new(x as f32, y, z0 as f32)),
                to_img(Vec3::new(x as f32, y, z1 as f32)),
            ) {
                line(img, a, b, if x % (step * 4) == 0 { strong } else { color });
                if labels {
                    text(
                        img,
                        a.0 as i32 + 2,
                        a.1 as i32 + 2,
                        &x.to_string(),
                        scale,
                        [255, 255, 255, 220],
                    );
                }
            }
        }
        x += step;
    }
    let mut z = first(z0);
    while z <= z1 {
        if z >= z0 {
            if let (Some(a), Some(b)) = (
                to_img(Vec3::new(x0 as f32, y, z as f32)),
                to_img(Vec3::new(x1 as f32, y, z as f32)),
            ) {
                line(img, a, b, if z % (step * 4) == 0 { strong } else { color });
                if labels {
                    text(
                        img,
                        a.0 as i32 + 2,
                        a.1 as i32 + 2,
                        &z.to_string(),
                        scale,
                        [255, 255, 255, 220],
                    );
                }
            }
        }
        z += step;
    }
}

/// X (red), Y (green) and Z (blue) from `origin`, `len` blocks long.
pub fn axes(img: &mut Image, cam: &Camera, origin: Vec3, len: f32) {
    let f = img.width as f32 / cam.width as f32;
    let proj = |p: Vec3| cam.project(p).map(|(x, y, _)| (x * f, y * f));
    let Some(o) = proj(origin) else { return };
    for (dir, color) in [
        (Vec3::X, [235, 64, 52, 255]),
        (Vec3::Y, [76, 190, 80, 255]),
        (Vec3::Z, [66, 120, 235, 255]),
    ] {
        if let Some(e) = proj(origin + dir * len) {
            line(img, o, e, color);
            line(img, (o.0 + 1.0, o.1), (e.0 + 1.0, e.1), color);
        }
    }
}
