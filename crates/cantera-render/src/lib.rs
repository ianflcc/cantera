//! Renders cantera worlds to pictures without a window: greedy-meshed
//! sections (re-meshed only where they changed), an orthographic or
//! perspective camera, and either the GPU or a software fallback.

mod gpu;
mod look;
mod mesh;
mod overlay;
mod raster;
mod scene;
mod slice;
mod view;

pub use look::{look, Look};
pub use mesh::{mesh_section, Mesh, Quad, MAX_LOD, SHADE};
pub use raster::Image;
pub use scene::{touches, Scene, Update};
pub use slice::slice_image;
pub use view::{camera, Camera, Side, View};

use cantera_world::{IBox, World};
use glam::IVec3;

#[derive(Debug)]
pub enum RenderError {
    /// The world (or the chosen region) has nothing to draw.
    Empty,
    /// The size is zero or too big.
    BadSize(String),
    /// A GPU was demanded and could not be used.
    NoGpu(String),
    Png(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::Empty => write!(f, "nothing to render: the world has no blocks there"),
            RenderError::BadSize(s) => write!(f, "{s}"),
            RenderError::NoGpu(s) => write!(f, "no usable GPU: {s}"),
            RenderError::Png(s) => write!(f, "could not encode the PNG: {s}"),
        }
    }
}

impl std::error::Error for RenderError {}

/// Which engine draws the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    /// The GPU when there is one (hardware or the driver's software
    /// adapter), else the CPU rasterizer.
    #[default]
    Auto,
    Gpu,
    Cpu,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub width: u32,
    pub height: u32,
    pub view: View,
    /// Frame (and keep only) this part of the world.
    pub region: Option<IBox>,
    pub background: [u8; 4],
    /// Draw coordinate lines and numbers.
    pub grid: bool,
    /// Draw the x/y/z axes from the minimum corner.
    pub axes: bool,
    pub backend: Backend,
    /// Anti-aliasing: samples per pixel side (1, 2 or 4).
    pub ssaa: u32,
    /// Pick coarser meshes for far or small things.
    pub lod: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            width: 1024,
            height: 768,
            view: View::default(),
            region: None,
            background: [24, 28, 38, 255],
            grid: false,
            axes: false,
            backend: Backend::Auto,
            ssaa: 2,
            lod: true,
        }
    }
}

/// A finished picture and how it was made.
pub struct Rendered {
    pub image: Image,
    /// `"gpu"` or `"cpu"`.
    pub backend: &'static str,
    pub quads: usize,
    pub meshed_sections: usize,
}

pub const MAX_SIDE: u32 = 16384;

pub(crate) fn check_size(w: u32, h: u32) -> Result<(), RenderError> {
    if w == 0 || h == 0 {
        return Err(RenderError::BadSize(format!(
            "the picture must be at least 1x1, got {w}x{h}"
        )));
    }
    if w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > 100_000_000 {
        return Err(RenderError::BadSize(format!(
            "{w}x{h} is too big; the limit is {MAX_SIDE} per side and 100 megapixels"
        )));
    }
    Ok(())
}

/// Keeps meshes (and GPU buffers) between renders, so drawing a world again
/// after a small edit only re-meshes what changed.
#[derive(Default)]
pub struct Renderer {
    scene: Scene,
    gpu: gpu::GpuState,
}

impl Renderer {
    pub fn new() -> Self {
        Renderer::default()
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// The graphics adapter in use, once a GPU render has opened one.
    pub fn adapter(&self) -> Option<&str> {
        self.gpu.adapter()
    }

    pub fn render(&mut self, world: &mut World, opts: &Options) -> Result<Rendered, RenderError> {
        check_size(opts.width, opts.height)?;
        let bounds = match (opts.region, world.bounds()) {
            (Some(r), _) => r,
            (None, Some(b)) => b,
            (None, None) => return Err(RenderError::Empty),
        };
        let cam = camera(&opts.view, &bounds, opts.width, opts.height);
        let lod_of = |key: IVec3| -> u8 {
            if !opts.lod {
                return 0;
            }
            let centre = (key * 16 + IVec3::splat(8)).as_vec3();
            let ppb = if cam.ortho {
                cam.pixels_per_block
            } else {
                cam.focal_px / (centre - cam.eye).length().max(1.0)
            };
            let ppb = ppb * opts.ssaa.max(1) as f32;
            if ppb >= 1.5 {
                0
            } else {
                ((1.5 / ppb.max(1e-4)).log2().floor() as i64).clamp(0, i64::from(MAX_LOD)) as u8
            }
        };
        let update = self.scene.update(world, &lod_of);
        let quads: Vec<&Quad> = self.scene.quads(opts.region).collect();
        if quads.is_empty() {
            return Err(RenderError::Empty);
        }
        let (mut image, used) = match opts.backend {
            Backend::Cpu => (
                raster::render_cpu(&quads, &cam, opts.background, opts.ssaa),
                "cpu",
            ),
            Backend::Gpu | Backend::Auto => {
                match self.gpu.render(&self.scene, &quads, &cam, opts) {
                    Ok(img) => (img, "gpu"),
                    Err(e) if opts.backend == Backend::Gpu => return Err(RenderError::NoGpu(e)),
                    Err(_) => (
                        raster::render_cpu(&quads, &cam, opts.background, opts.ssaa),
                        "cpu",
                    ),
                }
            }
        };
        if opts.grid {
            let top = matches!(opts.view, View::Top);
            overlay::grid(&mut image, &cam, &bounds, bounds.min.y as f32, top);
        }
        if opts.axes {
            let len = (bounds.size().max_element() as f32 / 4.0).clamp(2.0, 64.0);
            overlay::axes(&mut image, &cam, bounds.min.as_vec3(), len);
        }
        Ok(Rendered {
            image,
            backend: used,
            quads: quads.len(),
            meshed_sections: update.meshed,
        })
    }
}

/// Renders `world` once, without keeping anything.
pub fn render(world: &mut World, opts: &Options) -> Result<Rendered, RenderError> {
    Renderer::new().render(world, opts)
}

/// Writes `image` as a PNG file, replacing any earlier file only when done.
pub fn save_png(image: &Image, path: &std::path::Path) -> Result<(), RenderError> {
    let bytes = image
        .to_png()
        .map_err(|e| RenderError::Png(e.to_string()))?;
    let tmp = path.with_extension("png.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| RenderError::Png(format!("{}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        RenderError::Png(format!("{}: {e}", path.display()))
    })
}
