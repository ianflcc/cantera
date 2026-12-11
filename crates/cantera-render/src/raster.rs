//! A software rasterizer over the same quads the GPU draws: slower, but it
//! needs no graphics adapter at all and gives the same picture.

use crate::mesh::{Quad, SHADE};
use crate::view::Camera;
use glam::{Vec3, Vec4};
use rayon::prelude::*;

/// An RGBA picture, row 0 at the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn new(width: u32, height: u32, fill: [u8; 4]) -> Self {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            rgba.extend_from_slice(&fill);
        }
        Image {
            width,
            height,
            rgba,
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        self.rgba[i..i + 4].try_into().unwrap()
    }

    pub fn put(&mut self, x: i32, y: i32, c: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let i = ((y as u32 * self.width + x as u32) * 4) as usize;
        let a = u32::from(c[3]);
        for k in 0..3 {
            let d = u32::from(self.rgba[i + k]);
            self.rgba[i + k] = ((u32::from(c[k]) * a + d * (255 - a) + 127) / 255) as u8;
        }
        self.rgba[i + 3] = 255;
    }

    /// Averages `factor` x `factor` blocks of pixels into one.
    pub fn downsample(&self, factor: u32) -> Image {
        if factor <= 1 {
            return self.clone();
        }
        let (w, h) = (self.width / factor, self.height / factor);
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 4];
                for j in 0..factor {
                    for i in 0..factor {
                        let p = self.pixel(x * factor + i, y * factor + j);
                        for k in 0..4 {
                            sum[k] += u32::from(p[k]);
                        }
                    }
                }
                let n = factor * factor;
                out.extend(sum.iter().map(|s| ((s + n / 2) / n) as u8));
            }
        }
        Image {
            width: w,
            height: h,
            rgba: out,
        }
    }

    /// PNG bytes.
    pub fn to_png(&self) -> Result<Vec<u8>, png::EncodingError> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.width, self.height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()?.write_image_data(&self.rgba)?;
        }
        Ok(out)
    }
}

/// A triangle in pixel coordinates with depth.
#[derive(Clone, Copy)]
struct Tri {
    p: [[f32; 3]; 3],
    rgba: [u8; 4],
    y_min: f32,
    y_max: f32,
}

fn shaded(q: &Quad) -> [u8; 4] {
    let s = SHADE[usize::from(q.face)];
    [
        (f32::from(q.rgba[0]) * s).round() as u8,
        (f32::from(q.rgba[1]) * s).round() as u8,
        (f32::from(q.rgba[2]) * s).round() as u8,
        q.rgba[3],
    ]
}

fn facing_camera(q: &Quad, cam: &Camera) -> bool {
    let n = match q.face {
        0 => Vec3::X,
        1 => Vec3::NEG_X,
        2 => Vec3::Y,
        3 => Vec3::NEG_Y,
        4 => Vec3::Z,
        _ => Vec3::NEG_Z,
    };
    if cam.ortho {
        n.dot(cam.forward) < 0.0
    } else {
        let c = q.corners()[0];
        n.dot(cam.eye - Vec3::from_array(c)) > 0.0
    }
}

/// Clip-space polygon cut against the near plane (z >= 0 in the 0..1 depth
/// convention); for a perspective camera that also drops what is behind it.
fn clip_near(poly: &[Vec4]) -> Vec<Vec4> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (ain, bin) = (a.z >= 0.0, b.z >= 0.0);
        if ain {
            out.push(a);
        }
        if ain != bin {
            let t = a.z / (a.z - b.z);
            out.push(a + (b - a) * t);
        }
    }
    out
}

fn triangles(quads: &[&Quad], cam: &Camera, scale: f32) -> Vec<Tri> {
    let (w, h) = (cam.width as f32 * scale, cam.height as f32 * scale);
    quads
        .par_iter()
        .flat_map_iter(|q| {
            let mut out = Vec::new();
            if !facing_camera(q, cam) {
                return out.into_iter();
            }
            let clip: Vec<Vec4> = q
                .corners()
                .iter()
                .map(|c| cam.view_proj * Vec4::new(c[0], c[1], c[2], 1.0))
                .collect();
            let poly = clip_near(&clip);
            if poly.len() < 3 {
                return out.into_iter();
            }
            let pts: Vec<[f32; 3]> = poly
                .iter()
                .map(|c| {
                    let n = c.truncate() / c.w;
                    [(n.x * 0.5 + 0.5) * w, (1.0 - (n.y * 0.5 + 0.5)) * h, n.z]
                })
                .collect();
            let rgba = shaded(q);
            for i in 1..pts.len() - 1 {
                let p = [pts[0], pts[i], pts[i + 1]];
                let ys = [p[0][1], p[1][1], p[2][1]];
                out.push(Tri {
                    p,
                    rgba,
                    y_min: ys.iter().cloned().fold(f32::MAX, f32::min),
                    y_max: ys.iter().cloned().fold(f32::MIN, f32::max),
                });
            }
            out.into_iter()
        })
        .collect()
}

/// Draws one triangle into a band of rows `[y0, y1)`.
fn draw(
    t: &Tri,
    width: usize,
    y0: usize,
    y1: usize,
    color: &mut [u8],
    depth: &mut [f32],
    blend: bool,
) {
    let [a, b, c] = t.p;
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area.abs() < 1e-9 {
        return;
    }
    let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
    let max_x = (a[0].max(b[0]).max(c[0]).ceil().max(0.0) as usize).min(width.saturating_sub(1));
    let min_y = (t.y_min.floor().max(y0 as f32)) as usize;
    let max_y = (t.y_max.ceil().min(y1 as f32 - 1.0).max(0.0)) as usize;
    if min_y > max_y || min_x > max_x {
        return;
    }
    let inv = 1.0 / area;
    let eps = -1e-4;
    for y in min_y..=max_y.min(y1.saturating_sub(1)) {
        let py = y as f32 + 0.5;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let w0 = ((b[0] - px) * (c[1] - py) - (b[1] - py) * (c[0] - px)) * inv;
            let w1 = ((c[0] - px) * (a[1] - py) - (c[1] - py) * (a[0] - px)) * inv;
            let w2 = 1.0 - w0 - w1;
            if w0 < eps || w1 < eps || w2 < eps {
                continue;
            }
            let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
            if !(0.0..=1.0).contains(&z) {
                continue;
            }
            let i = (y - y0) * width + x;
            if z > depth[i] {
                continue;
            }
            let o = i * 4;
            if blend {
                let al = u32::from(t.rgba[3]);
                for k in 0..3 {
                    let d = u32::from(color[o + k]);
                    color[o + k] = ((u32::from(t.rgba[k]) * al + d * (255 - al) + 127) / 255) as u8;
                }
            } else {
                depth[i] = z;
                color[o..o + 3].copy_from_slice(&t.rgba[..3]);
            }
        }
    }
}

/// Renders `quads` from `cam` into a `cam.width` x `cam.height` picture,
/// drawing at `ssaa` times the size and averaging down for smooth edges.
pub fn render_cpu(quads: &[&Quad], cam: &Camera, background: [u8; 4], ssaa: u32) -> Image {
    let ssaa = ssaa.clamp(1, 4);
    let scale = ssaa as f32;
    let (w, h) = ((cam.width * ssaa) as usize, (cam.height * ssaa) as usize);
    let (opaque, clear): (Vec<&Quad>, Vec<&Quad>) =
        quads.iter().copied().partition(|q| !q.is_clear());
    let opaque_tris = triangles(&opaque, cam, scale);
    // Far to near, so each see-through face tints what is behind it.
    let mut clear_sorted = clear;
    let depth_of = |q: &Quad| {
        let c = q.corners()[0];
        (cam.view_proj * Vec4::new(c[0], c[1], c[2], 1.0)).w
    };
    clear_sorted.sort_by(|a, b| depth_of(b).total_cmp(&depth_of(a)));
    let clear_tris = triangles(&clear_sorted, cam, scale);
    let rows = (h / (rayon::current_num_threads() * 4)).max(8);
    let mut color = vec![0u8; w * h * 4];
    for px in color.as_chunks_mut::<4>().0 {
        *px = background;
    }
    color
        .par_chunks_mut(w * 4 * rows)
        .enumerate()
        .for_each(|(band, chunk)| {
            let y0 = band * rows;
            let n = chunk.len() / (w * 4);
            let y1 = y0 + n;
            let mut depth = vec![f32::MAX; w * n];
            for t in opaque_tris
                .iter()
                .filter(|t| t.y_max >= y0 as f32 && t.y_min <= y1 as f32)
            {
                draw(t, w, y0, y1, chunk, &mut depth, false);
            }
            for t in clear_tris
                .iter()
                .filter(|t| t.y_max >= y0 as f32 && t.y_min <= y1 as f32)
            {
                draw(t, w, y0, y1, chunk, &mut depth, true);
            }
        });
    let mut big = Image {
        width: w as u32,
        height: h as u32,
        rgba: color,
    };
    // Opaque background pixels stay as given; alpha comes from the fill.
    if ssaa > 1 {
        big = big.downsample(ssaa);
    }
    big
}
