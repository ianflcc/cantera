//! The wgpu path: draws the meshed quads into an offscreen texture and reads
//! the pixels back. No window or surface is involved, so it works from a
//! script, a server or a CI job as long as some adapter exists (a real GPU
//! or the driver's software one).

use crate::mesh::Quad;
use crate::raster::Image;
use crate::scene::Scene;
use crate::view::Camera;
use crate::Options;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use std::panic::{catch_unwind, AssertUnwindSafe};
use wgpu::util::DeviceExt;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Quads per buffer, to stay far below the device's buffer size limit.
const CHUNK_QUADS: usize = 1 << 20;

const SHADER: &str = "
struct Uniforms { view_proj: mat4x4<f32> };
@group(0) @binding(0) var<uniform> u: Uniforms;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs(@location(0) p: vec3<f32>, @location(1) c: vec4<f32>, @location(2) face: u32) -> Out {
    var shade = array<f32, 6>(0.72, 0.72, 1.0, 0.5, 0.86, 0.86);
    var o: Out;
    o.pos = u.view_proj * vec4<f32>(p, 1.0);
    o.color = vec4<f32>(c.rgb * shade[face], c.a);
    return o;
}

@fragment
fn fs(i: Out) -> @location(0) vec4<f32> {
    return i.color;
}
";

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 3],
    rgba: [u8; 4],
    face: u32,
}

struct Context {
    device: wgpu::Device,
    queue: wgpu::Queue,
    opaque: wgpu::RenderPipeline,
    clear: wgpu::RenderPipeline,
    uniform_layout: wgpu::BindGroupLayout,
    max_side: u32,
    info: String,
}

struct Chunk {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
}

struct Cached {
    version: u64,
    region: Option<[i32; 6]>,
    chunks: Vec<Chunk>,
    clear_quads: Vec<Quad>,
}

#[derive(Default)]
pub struct GpuState {
    context: Option<Result<Context, String>>,
    cached: Option<Cached>,
}

fn vertices(quads: &[&Quad]) -> Vec<Vertex> {
    let mut out = Vec::with_capacity(quads.len() * 4);
    for q in quads {
        for c in q.corners() {
            out.push(Vertex {
                pos: c,
                rgba: q.rgba,
                face: u32::from(q.face),
            });
        }
    }
    out
}

fn quad_indices(n: usize, order: impl Iterator<Item = usize>) -> Vec<u32> {
    let mut out = Vec::with_capacity(n * 6);
    for q in order {
        let b = (q * 4) as u32;
        out.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    out
}

fn create_context() -> Result<Context, String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let request = |fallback: bool| {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: fallback,
            apply_limit_buckets: false,
        }))
    };
    let adapter = request(false)
        .or_else(|_| request(true))
        .map_err(|e| format!("no graphics adapter found ({e})"))?;
    let info = adapter.get_info();
    let (device, queue) = pollster::block_on(
        adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("cantera render"),
            required_limits: wgpu::Limits::downlevel_defaults()
                .using_resolution(adapter.limits())
                .using_alignment(adapter.limits()),
            ..Default::default()
        }),
    )
    .map_err(|e| format!("could not open the adapter {}: {e}", info.name))?;
    let max_side = device.limits().max_texture_dimension_2d;
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("cantera render"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("cantera uniforms"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("cantera render"),
        bind_group_layouts: &[Some(&uniform_layout)],
        immediate_size: 0,
    });
    let make = |blend: Option<wgpu::BlendState>, depth_write: bool| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cantera render"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Unorm8x4, 2 => Uint32
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: FORMAT,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let opaque = make(None, true);
    let clear = make(Some(wgpu::BlendState::ALPHA_BLENDING), false);
    Ok(Context {
        device,
        queue,
        opaque,
        clear,
        uniform_layout,
        max_side,
        info: format!("{} ({:?})", info.name, info.device_type),
    })
}

fn upload(ctx: &Context, quads: &[&Quad]) -> Vec<Chunk> {
    quads
        .chunks(CHUNK_QUADS)
        .map(|part| {
            let v = vertices(part);
            let i = quad_indices(part.len(), 0..part.len());
            Chunk {
                vertices: ctx
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("cantera vertices"),
                        contents: bytemuck::cast_slice(&v),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
                indices: ctx
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("cantera indices"),
                        contents: bytemuck::cast_slice(&i),
                        usage: wgpu::BufferUsages::INDEX,
                    }),
                index_count: i.len() as u32,
            }
        })
        .collect()
}

impl GpuState {
    /// Description of the adapter in use, once one was opened.
    pub fn adapter(&self) -> Option<&str> {
        match &self.context {
            Some(Ok(c)) => Some(&c.info),
            _ => None,
        }
    }

    pub fn render(
        &mut self,
        scene: &Scene,
        quads: &[&Quad],
        cam: &Camera,
        opts: &Options,
    ) -> Result<Image, String> {
        // A driver that misbehaves can panic inside wgpu; the caller falls
        // back to the CPU instead of taking the whole process down.
        catch_unwind(AssertUnwindSafe(|| {
            self.render_inner(scene, quads, cam, opts)
        }))
        .unwrap_or_else(|_| {
            self.context = Some(Err("the graphics driver failed".into()));
            self.cached = None;
            Err("the graphics driver failed".into())
        })
    }

    fn render_inner(
        &mut self,
        scene: &Scene,
        quads: &[&Quad],
        cam: &Camera,
        opts: &Options,
    ) -> Result<Image, String> {
        if self.context.is_none() {
            self.context = Some(create_context());
        }
        let ctx = match self.context.as_ref().unwrap() {
            Ok(c) => c,
            Err(e) => return Err(e.clone()),
        };
        // Whole pixels per side after supersampling must fit the texture limit.
        let mut ssaa = opts.ssaa.clamp(1, 4);
        while ssaa > 1 && (opts.width * ssaa > ctx.max_side || opts.height * ssaa > ctx.max_side) {
            ssaa -= 1;
        }
        if opts.width > ctx.max_side || opts.height > ctx.max_side {
            return Err(format!(
                "{}x{} is larger than this adapter's {} pixel limit",
                opts.width, opts.height, ctx.max_side
            ));
        }
        let (w, h) = (opts.width * ssaa, opts.height * ssaa);

        let key = opts
            .region
            .map(|r| [r.min.x, r.min.y, r.min.z, r.max.x, r.max.y, r.max.z]);
        let fresh = self
            .cached
            .as_ref()
            .is_some_and(|c| c.version == scene.version() && c.region == key);
        if !fresh {
            let (opaque, clear): (Vec<&Quad>, Vec<&Quad>) =
                quads.iter().copied().partition(|q| !q.is_clear());
            self.cached = Some(Cached {
                version: scene.version(),
                region: key,
                chunks: upload(ctx, &opaque),
                clear_quads: clear.into_iter().copied().collect(),
            });
        }
        let cached = self.cached.as_ref().unwrap();

        // See-through quads go far to near, rebuilt for this camera.
        let depth_of = |q: &Quad| {
            let p = Vec3::from_array(q.corners()[0]);
            if cam.ortho {
                (p - cam.eye).dot(cam.forward)
            } else {
                (p - cam.eye).length()
            }
        };
        let mut order: Vec<usize> = (0..cached.clear_quads.len()).collect();
        order.sort_by(|a, b| {
            depth_of(&cached.clear_quads[*b]).total_cmp(&depth_of(&cached.clear_quads[*a]))
        });
        let clear_refs: Vec<&Quad> = cached.clear_quads.iter().collect();
        let clear_vertices = vertices(&clear_refs);
        let clear_indices = quad_indices(order.len(), order.iter().copied());

        let device = &ctx.device;
        let extent = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cantera color"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cantera depth"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let matrix = cam.view_proj.to_cols_array();
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("cantera uniforms"),
            contents: bytemuck::cast_slice(&matrix),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cantera uniforms"),
            layout: &ctx.uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let clear_buffers = (!order.is_empty()).then(|| {
            (
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("cantera clear vertices"),
                    contents: bytemuck::cast_slice(&clear_vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                }),
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("cantera clear indices"),
                    contents: bytemuck::cast_slice(&clear_indices),
                    usage: wgpu::BufferUsages::INDEX,
                }),
            )
        });

        let row_bytes = w * 4;
        let padded = row_bytes.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cantera readback"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let bg = opts.background.map(|c| f64::from(c) / 255.0);
        let color_view = color.create_view(&Default::default());
        let depth_view = depth.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cantera scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: bg[0],
                            g: bg[1],
                            b: bg[2],
                            a: bg[3],
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &group, &[]);
            pass.set_pipeline(&ctx.opaque);
            for chunk in &cached.chunks {
                pass.set_vertex_buffer(0, chunk.vertices.slice(..));
                pass.set_index_buffer(chunk.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..chunk.index_count, 0, 0..1);
            }
            if let Some((v, i)) = &clear_buffers {
                pass.set_pipeline(&ctx.clear);
                pass.set_vertex_buffer(0, v.slice(..));
                pass.set_index_buffer(i.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..clear_indices.len() as u32, 0, 0..1);
            }
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            extent,
        );
        ctx.queue.submit([encoder.finish()]);

        let (tx, rx) = std::sync::mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("the GPU did not finish: {e}"))?;
        rx.recv()
            .map_err(|_| "the GPU readback was dropped".to_string())?
            .map_err(|e| format!("could not read the picture back: {e}"))?;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        {
            let mapped = readback
                .slice(..)
                .get_mapped_range()
                .map_err(|e| format!("could not read the picture back: {e}"))?;
            for row in mapped.chunks(padded as usize) {
                rgba.extend_from_slice(&row[..row_bytes as usize]);
            }
        }
        readback.unmap();
        let big = Image {
            width: w,
            height: h,
            rgba,
        };
        Ok(if ssaa > 1 { big.downsample(ssaa) } else { big })
    }
}
