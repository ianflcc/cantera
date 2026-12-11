//! Placeholder until the wgpu path lands: reports no adapter.

use crate::mesh::Quad;
use crate::raster::Image;
use crate::scene::Scene;
use crate::view::Camera;
use crate::Options;

#[derive(Default)]
pub struct GpuState;

impl GpuState {
    pub fn render(
        &mut self,
        _scene: &Scene,
        _quads: &[&Quad],
        _cam: &Camera,
        _opts: &Options,
    ) -> Result<Image, String> {
        Err("the GPU path is not built yet".into())
    }
}
