//! A flat map of one layer, drawn straight from the blocks without meshing
//! or a GPU: what a plan drawing of a floor looks like.

use crate::look::look;
use crate::overlay;
use crate::raster::Image;
use crate::view::{camera, View};
use crate::RenderError;
use cantera_world::{IBox, World};
use glam::{IVec3, Vec3};
use rayon::prelude::*;

/// The blocks at height `y` seen from above, `width` x `height` pixels.
/// `region` limits the x/z area drawn (default: everything the world has at
/// any height).
pub fn slice_image(
    world: &World,
    y: i32,
    region: Option<IBox>,
    width: u32,
    height: u32,
    background: [u8; 4],
    grid: bool,
) -> Result<Image, RenderError> {
    crate::check_size(width, height)?;
    let area = match (region, world.bounds()) {
        (Some(r), _) => r,
        (None, Some(b)) => b,
        (None, None) => return Err(RenderError::Empty),
    };
    let layer = IBox::new(
        IVec3::new(area.min.x, y, area.min.z),
        IVec3::new(area.max.x, y, area.max.z),
    );
    let cam = camera(&View::Top, &layer, width, height);
    let inv = cam.view_proj.inverse();
    let ppb = cam.pixels_per_block;
    let (w, h) = (width as usize, height as usize);
    let mut rgba = vec![0u8; w * h * 4];
    rgba.par_chunks_mut(w * 4)
        .enumerate()
        .for_each(|(py, row)| {
            for px in 0..w {
                let ndc = Vec3::new(
                    (px as f32 + 0.5) / w as f32 * 2.0 - 1.0,
                    1.0 - (py as f32 + 0.5) / h as f32 * 2.0,
                    0.5,
                );
                let p = inv.project_point3(ndc);
                let (fx, fz) = (p.x.floor(), p.z.floor());
                let cell = IVec3::new(fx as i32, y, fz as i32);
                let inside = cell.x >= area.min.x
                    && cell.x <= area.max.x
                    && cell.z >= area.min.z
                    && cell.z <= area.max.z;
                let mut c = background;
                if inside {
                    let l = look(world.get(cell));
                    if !l.invisible {
                        let mut rgb = l.rgb.map(f32::from);
                        // Thin dark lines between blocks once they are big enough.
                        if ppb >= 8.0 {
                            let (ux, uz) = (p.x - fx, p.z - fz);
                            let edge = 1.0 / ppb;
                            if ux < edge || uz < edge {
                                rgb = rgb.map(|v| v * 0.82);
                            }
                        }
                        let a = f32::from(l.alpha) / 255.0;
                        for k in 0..3 {
                            c[k] =
                                (rgb[k] * a + f32::from(background[k]) * (1.0 - a)).round() as u8;
                        }
                    }
                }
                row[px * 4..px * 4 + 4].copy_from_slice(&c);
            }
        });
    let mut img = Image {
        width,
        height,
        rgba,
    };
    if grid {
        overlay::grid(&mut img, &cam, &layer, y as f32, true);
    }
    Ok(img)
}
