//! Draws the meshed chunks with wgpu inside egui's render pass (an
//! `egui_wgpu` paint callback). One vertex/index buffer pair per chunk; the
//! atlas texture and the camera uniform are shared.

use super::atlas::Atlas;
use super::camera::aabb_visible;
use super::mesher::{face_axes, Quad, SIDE};
use bytemuck::{Pod, Zeroable};
use eframe::egui;
use eframe::egui_wgpu::{self, wgpu, wgpu::util::DeviceExt};
use glam::{IVec3, Mat4, Vec3};
use std::collections::HashMap;

/// Preview face limit; chunks past it are not uploaded (export unaffected).
pub const MAX_FACES: u64 = 12_000_000;
/// No block is highlighted.
pub const NO_HIGHLIGHT: u32 = u32::MAX;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub slot: [f32; 4],
    pub shade: f32,
    pub block: u32,
}

/// Unit-cube corners of each face, counter-clockwise seen from outside, in
/// the global face order (+X, -X, +Y, -Y, +Z, -Z).
const CORNERS: [[[f32; 3]; 4]; 6] = [
    [[1., 0., 0.], [1., 1., 0.], [1., 1., 1.], [1., 0., 1.]],
    [[0., 0., 0.], [0., 0., 1.], [0., 1., 1.], [0., 1., 0.]],
    [[0., 1., 0.], [0., 1., 1.], [1., 1., 1.], [1., 1., 0.]],
    [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]],
    [[0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]],
    [[0., 0., 0.], [0., 1., 0.], [1., 1., 0.], [1., 0., 0.]],
];
/// Light per face: top brightest, bottom darkest (like the game).
const SHADE: [f32; 6] = [0.8, 0.8, 1.0, 0.5, 0.6, 0.6];

/// Corners of the planes of a plant, counter-clockwise seen from the side
/// they face: two diagonals, each facing both ways.
const CROSS_CORNERS: [[[f32; 3]; 4]; 4] = [
    [[0., 0., 0.], [1., 0., 1.], [1., 1., 1.], [0., 1., 0.]],
    [[0., 0., 0.], [0., 1., 0.], [1., 1., 1.], [1., 0., 1.]],
    [[1., 0., 0.], [0., 0., 1.], [0., 1., 1.], [1., 1., 0.]],
    [[1., 0., 0.], [1., 1., 0.], [0., 1., 1.], [0., 0., 1.]],
];
/// Texture coordinates of the corners above: the first plane of each pair
/// runs bottom-left, bottom-right, top-right, top-left.
const CROSS_UVS: [[[f32; 2]; 4]; 4] = [
    [[0., 1.], [1., 1.], [1., 0.], [0., 0.]],
    [[0., 1.], [0., 0.], [1., 0.], [1., 1.]],
    [[0., 1.], [1., 1.], [1., 0.], [0., 0.]],
    [[0., 1.], [0., 0.], [1., 0.], [1., 1.]],
];
const CROSS_SHADE: f32 = 0.9;

/// The four vertices of a quad (draw as triangles 0-1-2 and 0-2-3).
pub fn quad_vertices(q: &Quad, uv: [f32; 4]) -> [Vertex; 4] {
    let base = q.cell.as_vec3();
    let slot = [uv[0], uv[1], uv[2] - uv[0], uv[3] - uv[1]];
    if q.face >= 6 {
        let plane = (q.face - 6) as usize;
        return std::array::from_fn(|i| {
            let c = CROSS_CORNERS[plane][i];
            Vertex {
                pos: [base.x + c[0], base.y + c[1], base.z + c[2]],
                uv: CROSS_UVS[plane][i],
                slot,
                shade: CROSS_SHADE,
                block: q.block,
            }
        });
    }
    let face = q.face as usize;
    let scale = f32::from(q.scale.max(1));
    let (lo, extent) = if q.span == [1, 1] && q.scale <= 1 {
        let lo = Vec3::from(q.min.map(f32::from)) / 16.0;
        let hi = Vec3::from(q.max.map(f32::from)) / 16.0;
        (lo, hi - lo)
    } else {
        let (_, u, v) = face_axes(q.face);
        let mut ext = [scale; 3];
        ext[u] = f32::from(q.span[0]) * scale;
        ext[v] = f32::from(q.span[1]) * scale;
        (Vec3::ZERO, Vec3::from(ext))
    };
    let y_top = if q.span == [1, 1] && q.scale <= 1 {
        1.0
    } else {
        extent.y
    };
    CORNERS[face].map(|c| {
        let p = lo + Vec3::from(c) * extent;
        // LOD quads (scale > 1) signal the shader via negative UV to sample
        // the 1 px mip (average tile colour) instead of repeating the tile.
        let uv_out = if q.scale > 1 {
            [-1.0, -1.0]
        } else {
            // Texture coordinates in block units: sides keep the texture's top up,
            // and a box smaller than the cell shows the part of the texture it covers.
            let (s, t) = match face {
                0 | 1 => (p.z, y_top - p.y),
                4 | 5 => (p.x, y_top - p.y),
                _ => (p.x, p.z),
            };
            [s, t]
        };
        Vertex {
            pos: (base + p).into(),
            uv: uv_out,
            slot,
            shade: SHADE[face],
            block: q.block,
        }
    })
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    highlight: u32,
    max_mip: f32,
    _pad: [u32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upload {
    Reuse,
    Grow(u64),
}

pub fn plan_upload(capacity: u64, needed: u64) -> Upload {
    if needed <= capacity {
        Upload::Reuse
    } else {
        Upload::Grow(needed.next_power_of_two())
    }
}

struct ChunkBuffers {
    vertices: wgpu::Buffer,
    v_cap: u64,
    indices: wgpu::Buffer,
    i_cap: u64,
    index_count: u32,
    faces: u64,
    min: Vec3,
    max: Vec3,
}

/// Triangles of the original model drawn at most (more are skipped evenly).
pub const MAX_OVERLAY_TRIANGLES: usize = 1_000_000;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct OverlayVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
}

/// Flat-shaded vertices for `triangles`, keeping every n-th one when there
/// are more than `max`.
pub fn overlay_vertices(triangles: &[[Vec3; 3]], max: usize) -> Vec<OverlayVertex> {
    let step = triangles.len().div_ceil(max.max(1)).max(1);
    triangles
        .iter()
        .step_by(step)
        .flat_map(|t| {
            let normal = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
            t.map(|p| OverlayVertex {
                pos: p.into(),
                normal: normal.into(),
            })
        })
        .collect()
}

const OVERLAY_SHADER: &str = r#"
struct Uniforms {
    view_proj: mat4x4<f32>,
    highlight: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
};

@vertex
fn vs(@location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>) -> VOut {
    var out: VOut;
    out.pos = u.view_proj * vec4<f32>(pos, 1.0);
    out.normal = normal;
    return out;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

@fragment
fn fs(in: VOut) -> @location(0) vec4<f32> {
    let light = normalize(vec3<f32>(0.4, 0.9, 0.3));
    let shade = 0.45 + 0.55 * abs(dot(normalize(in.normal), light));
    let c = vec3<f32>(0.25, 0.6, 1.0) * shade;
    return vec4<f32>(OUTPUT, 0.4);
}
"#;

const SHADER: &str = r#"
struct Uniforms {
    view_proj: mat4x4<f32>,
    highlight: u32,
    max_mip: f32,
    pad1: u32,
    pad2: u32,
};
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(1) @binding(0) var atlas: texture_2d<f32>;
@group(1) @binding(1) var atlas_sampler: sampler;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) slot: vec4<f32>,
    @location(2) shade: f32,
    @location(3) @interpolate(flat) block: u32,
};

@vertex
fn vs(@location(0) pos: vec3<f32>, @location(1) uv: vec2<f32>,
      @location(2) slot: vec4<f32>, @location(3) shade: f32,
      @location(4) block: u32) -> VOut {
    var out: VOut;
    out.pos = u.view_proj * vec4<f32>(pos, 1.0);
    out.uv = uv;
    out.slot = slot;
    out.shade = shade;
    out.block = block;
    return out;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

@fragment
fn fs(in: VOut) -> @location(0) vec4<f32> {
    let ddx = dpdx(in.uv) * in.slot.zw;
    let ddy = dpdy(in.uv) * in.slot.zw;
    var texel: vec4<f32>;
    if (in.uv.x < 0.0) {
        let center = in.slot.xy + 0.5 * in.slot.zw;
        texel = textureSampleLevel(atlas, atlas_sampler, center, u.max_mip);
    } else {
        let local = fract(in.uv);
        let tex = in.slot.xy + local * in.slot.zw;
        texel = textureSampleGrad(atlas, atlas_sampler, tex, ddx, ddy);
    }
    // Plants and leaves have holes: cut them out.
    if (texel.a < 0.5) {
        discard;
    }
    var c = texel.rgb * in.shade;
    if (in.block == u.highlight) {
        c = mix(c, vec3<f32>(1.0, 0.85, 0.1), 0.5);
    }
    return vec4<f32>(OUTPUT, 1.0);
}
"#;

/// GPU state of the preview, kept in egui-wgpu's callback resources.
pub struct SceneResources {
    pipeline: wgpu::RenderPipeline,
    overlay_pipeline: wgpu::RenderPipeline,
    overlay: Option<(wgpu::Buffer, u32)>,
    uniforms: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    atlas_layout: wgpu::BindGroupLayout,
    atlas_group: Option<wgpu::BindGroup>,
    max_mip: f32,
    chunks: HashMap<IVec3, ChunkBuffers>,
    faces: u64,
}

impl SceneResources {
    pub fn new(rs: &egui_wgpu::RenderState) -> Self {
        let device = &rs.device;
        // The atlas holds sRGB bytes sampled as plain unorm, so shading
        // happens on gamma-encoded values; convert only for sRGB targets.
        let output = if rs.target_format.is_srgb() {
            "to_linear(c)"
        } else {
            "c"
        };
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cantera scene"),
            source: wgpu::ShaderSource::Wgsl(SHADER.replace("OUTPUT", output).into()),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cantera uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let atlas_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cantera atlas"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cantera scene"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&atlas_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cantera scene"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3,
                        1 => Float32x2,
                        2 => Float32x4,
                        3 => Float32,
                        4 => Uint32
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24Plus,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(rs.target_format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let overlay_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cantera overlay"),
            source: wgpu::ShaderSource::Wgsl(OVERLAY_SHADER.replace("OUTPUT", output).into()),
        });
        let overlay_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cantera overlay"),
            bind_group_layouts: &[Some(&uniform_layout)],
            immediate_size: 0,
        });
        let overlay_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cantera overlay"),
            layout: Some(&overlay_layout),
            vertex: wgpu::VertexState {
                module: &overlay_shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<OverlayVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24Plus,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &overlay_shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: rs.target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cantera uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cantera uniforms"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        SceneResources {
            pipeline,
            overlay_pipeline,
            overlay: None,
            uniforms,
            uniform_group,
            atlas_layout,
            atlas_group: None,
            max_mip: 0.0,
            chunks: HashMap::new(),
            faces: 0,
        }
    }

    pub fn set_atlas(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, atlas: &Atlas) {
        let size = wgpu::Extent3d {
            width: atlas.side,
            height: atlas.side,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cantera atlas"),
            size,
            mip_level_count: atlas.levels(),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, rgba) in std::iter::once(&atlas.rgba).chain(&atlas.mips).enumerate() {
            let side = atlas.side >> level;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(side * 4),
                    rows_per_image: Some(side),
                },
                wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
        }
        let view = texture.create_view(&Default::default());
        // Sharp pixels up close, blended mip levels far away.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cantera atlas"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        self.max_mip = atlas.levels().saturating_sub(1) as f32;
        self.atlas_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cantera atlas"),
            layout: &self.atlas_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        }));
    }

    /// Replaces a chunk's mesh, reusing GPU buffers when they already have
    /// enough capacity. Returns `false` (and drops the chunk) when uploading
    /// it would pass [`MAX_FACES`].
    pub fn set_chunk(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        chunk: IVec3,
        quads: &[Quad],
        uv: impl Fn(&Quad) -> [f32; 4],
    ) -> bool {
        let old_faces = self.chunks.get(&chunk).map_or(0, |c| c.faces);
        if quads.is_empty() {
            if let Some(old) = self.chunks.remove(&chunk) {
                self.faces -= old.faces;
            }
            return true;
        }
        let faces = quads.len() as u64;
        if self.faces - old_faces + faces > MAX_FACES {
            if let Some(old) = self.chunks.remove(&chunk) {
                self.faces -= old.faces;
            }
            return false;
        }
        let vertices: Vec<Vertex> = quads.iter().flat_map(|q| quad_vertices(q, uv(q))).collect();
        let indices: Vec<u32> = (0..quads.len() as u32)
            .flat_map(|i| [0, 1, 2, 0, 2, 3].map(|k| i * 4 + k))
            .collect();
        let v_bytes = bytemuck::cast_slice::<Vertex, u8>(&vertices);
        let i_bytes = bytemuck::cast_slice::<u32, u8>(&indices);
        let index_count = indices.len() as u32;
        let min = (chunk * SIDE).as_vec3();
        let max = ((chunk + IVec3::ONE) * SIDE).as_vec3();

        if let Some(existing) = self.chunks.get_mut(&chunk) {
            if let Upload::Grow(cap) = plan_upload(existing.v_cap, v_bytes.len() as u64) {
                existing.vertices = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("cantera chunk vertices"),
                    size: cap,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                existing.v_cap = cap;
            }
            queue.write_buffer(&existing.vertices, 0, v_bytes);

            if let Upload::Grow(cap) = plan_upload(existing.i_cap, i_bytes.len() as u64) {
                existing.indices = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("cantera chunk indices"),
                    size: cap,
                    usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                existing.i_cap = cap;
            }
            queue.write_buffer(&existing.indices, 0, i_bytes);

            self.faces = self.faces - existing.faces + faces;
            existing.index_count = index_count;
            existing.faces = faces;
            existing.min = min;
            existing.max = max;
        } else {
            let v_cap = (v_bytes.len() as u64).next_power_of_two();
            let v_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cantera chunk vertices"),
                size: v_cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&v_buf, 0, v_bytes);

            let i_cap = (i_bytes.len() as u64).next_power_of_two();
            let i_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cantera chunk indices"),
                size: i_cap,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&i_buf, 0, i_bytes);

            self.chunks.insert(
                chunk,
                ChunkBuffers {
                    vertices: v_buf,
                    v_cap,
                    indices: i_buf,
                    i_cap,
                    index_count,
                    faces,
                    min,
                    max,
                },
            );
            self.faces += faces;
        }
        true
    }

    /// Sets (or, with `None`, removes) the model drawn over the blocks.
    pub fn set_overlay(&mut self, device: &wgpu::Device, triangles: Option<&[[Vec3; 3]]>) {
        self.overlay = triangles
            .map(|t| overlay_vertices(t, MAX_OVERLAY_TRIANGLES))
            .filter(|v| !v.is_empty())
            .map(|v| {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("cantera overlay"),
                    contents: bytemuck::cast_slice(&v),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                (buffer, v.len() as u32)
            });
    }

    pub fn clear_chunks(&mut self) {
        self.chunks.clear();
        self.faces = 0;
    }

    pub fn face_count(&self) -> u64 {
        self.faces
    }
}

/// Per-frame camera and highlight for the paint callback.
pub struct SceneCallback {
    pub view_proj: Mat4,
    pub highlight: u32,
    /// Draw the original model over the blocks.
    pub show_overlay: bool,
}

impl egui_wgpu::CallbackTrait for SceneCallback {
    fn prepare(
        &self,
        _device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(scene) = resources.get::<SceneResources>() {
            let u = Uniforms {
                view_proj: self.view_proj.to_cols_array_2d(),
                highlight: self.highlight,
                max_mip: scene.max_mip,
                _pad: [0; 2],
            };
            queue.write_buffer(&scene.uniforms, 0, bytemuck::bytes_of(&u));
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(scene) = resources.get::<SceneResources>() else {
            return;
        };
        let Some(atlas) = &scene.atlas_group else {
            return;
        };
        pass.set_pipeline(&scene.pipeline);
        pass.set_bind_group(0, &scene.uniform_group, &[]);
        pass.set_bind_group(1, atlas, &[]);
        for chunk in scene.chunks.values() {
            if !aabb_visible(self.view_proj, chunk.min, chunk.max) {
                continue;
            }
            pass.set_vertex_buffer(0, chunk.vertices.slice(..));
            pass.set_index_buffer(chunk.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..chunk.index_count, 0, 0..1);
        }
        if let (true, Some((vertices, count))) = (self.show_overlay, &scene.overlay) {
            pass.set_pipeline(&scene.overlay_pipeline);
            pass.set_bind_group(0, &scene.uniform_group, &[]);
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.draw(0..*count, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::mesher::FACE_DIRS;
    #[test]
    fn shader_is_valid_wgsl() {
        use wgpu::naga;
        for output in ["c", "to_linear(c)"] {
            let source = SHADER.replace("OUTPUT", output);
            let module = naga::front::wgsl::parse_str(&source).expect("parses");
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .expect("validates");
        }
    }

    #[test]
    fn overlay_shader_is_valid_wgsl() {
        use wgpu::naga;
        for output in ["c", "to_linear(c)"] {
            let source = OVERLAY_SHADER.replace("OUTPUT", output);
            let module = naga::front::wgsl::parse_str(&source).expect("parses");
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .expect("validates");
        }
    }

    #[test]
    fn overlay_vertices_are_flat_shaded_triangles() {
        let t = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let v = overlay_vertices(&[t], 10);
        assert_eq!(v.len(), 3);
        assert!(v.iter().all(|v| v.normal == [0.0, 0.0, 1.0]));
        assert_eq!(v[1].pos, [1.0, 0.0, 0.0]);
        // A degenerate triangle has no normal but must not produce NaN.
        let flat = overlay_vertices(&[[Vec3::ZERO; 3]], 10);
        assert!(flat.iter().all(|v| v.normal == [0.0; 3]));
    }

    #[test]
    fn overlay_keeps_at_most_the_limit_spread_evenly() {
        let tris: Vec<[Vec3; 3]> = (0..10)
            .map(|i| [Vec3::splat(i as f32), Vec3::X, Vec3::Y])
            .collect();
        let v = overlay_vertices(&tris, 4);
        assert!(v.len() / 3 <= 4);
        assert_eq!(v[0].pos, [0.0; 3], "starts with the first triangle");
        assert!(overlay_vertices(&[], 4).is_empty());
        assert_eq!(
            overlay_vertices(&tris, 0).len() / 3,
            1,
            "a zero limit still draws one"
        );
    }

    #[test]
    fn a_half_box_shows_half_the_texture() {
        // Top half of the cell: the side faces cover the upper part of the
        // texture, the top keeps its full area.
        let q = Quad::boxed(IVec3::ZERO, 0, 1, ([0, 8, 0], [16, 16, 16]));
        let v = quad_vertices(&q, [0.0, 0.0, 1.0, 1.0]);
        let ts: Vec<f32> = v.iter().map(|v| v.uv[1]).collect();
        assert!(ts.iter().all(|t| *t <= 0.5 + 1e-6), "{ts:?}");
        let ys: Vec<f32> = v.iter().map(|v| v.pos[1]).collect();
        assert!(ys.iter().all(|y| *y >= 0.5 - 1e-6));
        let bottom_half = Quad::boxed(IVec3::ZERO, 0, 1, ([0, 0, 0], [16, 8, 16]));
        let v = quad_vertices(&bottom_half, [0.0, 0.0, 1.0, 1.0]);
        assert!(v.iter().all(|v| v.uv[1] >= 0.5 - 1e-6));
        let top = Quad::boxed(IVec3::ZERO, 2, 1, ([0, 0, 0], [16, 8, 16]));
        let v = quad_vertices(&top, [0.0, 0.0, 1.0, 1.0]);
        assert!(v.iter().all(|v| (v.pos[1] - 0.5).abs() < 1e-6));
    }

    #[test]
    fn a_box_face_points_outward_from_the_box() {
        let q = Quad::boxed(IVec3::ZERO, 1, 1, ([4, 0, 4], [12, 16, 12]));
        let p: Vec<Vec3> = quad_vertices(&q, [0.0, 0.0, 1.0, 1.0])
            .iter()
            .map(|v| Vec3::from(v.pos))
            .collect();
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
        assert!(n.abs_diff_eq(Vec3::NEG_X, 1e-6));
        assert!(
            p.iter().all(|c| (c.x - 0.25).abs() < 1e-6),
            "the -X face is at x = 4/16"
        );
    }

    #[test]
    fn plant_planes_are_flat_cover_the_cell_and_face_opposite_ways() {
        let planes: Vec<Vec<Vec3>> = (6..=9u8)
            .map(|face| {
                let q = Quad::boxed(IVec3::ZERO, face, 1, ([0; 3], [16; 3]));
                quad_vertices(&q, [0.0, 0.0, 1.0, 1.0])
                    .iter()
                    .map(|v| Vec3::from(v.pos))
                    .collect()
            })
            .collect();
        let normal = |p: &[Vec3]| (p[1] - p[0]).cross(p[2] - p[0]).normalize();
        for p in &planes {
            // Coplanar: the fourth corner lies in the plane of the other three.
            assert!((p[3] - p[0]).dot(normal(p)).abs() < 1e-6);
            let n2 = (p[2] - p[0]).cross(p[3] - p[0]).normalize();
            assert!(n2.abs_diff_eq(normal(p), 1e-6), "both triangles agree");
            assert!(normal(p).y.abs() < 1e-6, "planes stand upright");
        }
        assert!(normal(&planes[0]).abs_diff_eq(-normal(&planes[1]), 1e-6));
        assert!(normal(&planes[2]).abs_diff_eq(-normal(&planes[3]), 1e-6));
        // The two diagonals are perpendicular.
        assert!(normal(&planes[0]).dot(normal(&planes[2])).abs() < 1e-6);
    }

    #[test]
    fn quad_vertices_face_outward() {
        let cell = IVec3::new(3, 4, 5);
        let shades = [0.8, 0.8, 1.0, 0.5, 0.6, 0.6];
        for face in 0..6u8 {
            let q = Quad::cube_face(cell, face, 9);
            let v = quad_vertices(&q, [0.0, 0.0, 1.0, 1.0]);
            let p: Vec<Vec3> = v.iter().map(|v| Vec3::from(v.pos)).collect();
            let normal = FACE_DIRS[face as usize].as_vec3();
            let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
            assert!(n.abs_diff_eq(normal, 1e-6), "face {face}: {n}");
            // Second triangle of the quad (0, 2, 3) faces the same way.
            let n2 = (p[2] - p[0]).cross(p[3] - p[0]).normalize();
            assert!(n2.abs_diff_eq(normal, 1e-6), "face {face}");
            let center = cell.as_vec3() + Vec3::splat(0.5);
            for corner in &p {
                assert!(
                    (*corner - center).dot(normal) - 0.5 == 0.0,
                    "on the {face} side"
                );
                assert!(
                    ((*corner - center).abs() - Vec3::splat(0.5))
                        .abs()
                        .max_element()
                        < 1e-6
                );
            }
            assert!(v
                .iter()
                .all(|v| v.shade == shades[face as usize] && v.block == 9));
            let mut uvs: Vec<[f32; 2]> = v.iter().map(|v| v.uv).collect();
            uvs.sort_by(|a, b| a.partial_cmp(b).unwrap());
            assert_eq!(uvs, [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]]);
        }
    }

    #[test]
    fn merged_quad_uv_repeats_and_keeps_slot() {
        // +Y face: d=1, u=Z(2), v=X(0); span=[3, 2] means 3 along Z, 2 along X.
        let q = Quad::merged_cube_face(IVec3::new(1, 2, 3), 2, 7, [3, 2], 1);
        let v = quad_vertices(&q, [0.25, 0.5, 0.5, 0.75]);
        for vert in &v {
            assert_eq!(vert.slot, [0.25, 0.5, 0.25, 0.25]);
            assert!((vert.pos[1] - 3.0).abs() < 1e-6);
        }
        let mut uvs: Vec<[f32; 2]> = v.iter().map(|v| v.uv).collect();
        uvs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(uvs, [[0.0, 0.0], [0.0, 3.0], [2.0, 0.0], [2.0, 3.0]]);
    }

    #[test]
    fn plan_upload_reuses_or_grows_to_pow2() {
        assert_eq!(plan_upload(1024, 1000), Upload::Reuse);
        assert_eq!(plan_upload(1024, 1024), Upload::Reuse);
        assert_eq!(plan_upload(1024, 1025), Upload::Grow(2048));
        assert_eq!(plan_upload(0, 100), Upload::Grow(128));
    }
}
