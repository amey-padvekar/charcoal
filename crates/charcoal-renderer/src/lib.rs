//! Charcoal renderer over wgpu.
//!
//! M2 scope: a lit 3D scene pass (flat-shaded meshes, one directional light,
//! depth buffer) seen through an orthographic isometric camera. The glyph
//! passes (ADR-0001 D4) come later and read this pass's output.
//!
//! The game uploads meshes once with [`Renderer::add_mesh`], then hands the
//! renderer a [`Scene`] snapshot every frame; it never touches GPU resources.
//! wgpu types stay inside this crate.

use std::fmt::Debug;

use bytemuck::{Pod, Zeroable};
use charcoal_math::camera::rh::{proj::directx::orthographic, view::look_at_mat4};
use charcoal_math::{Mat4, Vec2, Vec3};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Shadow map side in texels. 2048 over a ~20 m arena is about 1 cm per texel.
const SHADOW_SIZE: u32 = 2048;

/// Something the renderer can draw into: in practice, the platform window.
pub trait RenderTarget:
    HasWindowHandle + HasDisplayHandle + Debug + Clone + Send + Sync + 'static
{
}
impl<T: HasWindowHandle + HasDisplayHandle + Debug + Clone + Send + Sync + 'static> RenderTarget
    for T
{
}

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("could not create a surface for the window: {0}")]
    Surface(#[from] wgpu::CreateSurfaceError),
    #[error("no suitable GPU adapter: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("could not open the GPU device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("the window surface is not supported by this GPU")]
    UnsupportedSurface,
    #[error("GPU validation error while acquiring a frame")]
    Validation,
}

/// Flat-shaded triangle mesh data, ready to upload.
#[derive(Debug, Clone, PartialEq)]
pub struct MeshData {
    vertices: Vec<Vertex>,
}

impl MeshData {
    /// Builds a mesh from convex planar polygons. Each face lists its corners
    /// counter-clockwise as seen from outside; its normal follows from that
    /// winding. Faces with fewer than 3 corners are skipped.
    pub fn from_faces(faces: &[&[Vec3]]) -> Self {
        let mut vertices = Vec::new();
        for face in faces.iter().filter(|f| f.len() >= 3) {
            let normal = (face[1] - face[0])
                .cross(face[2] - face[0])
                .normalize_or_zero()
                .to_array();
            // Triangle fan from the first corner.
            for pair in face[1..].windows(2) {
                for p in [face[0], pair[0], pair[1]] {
                    vertices.push(Vertex {
                        position: p.to_array(),
                        normal,
                    });
                }
            }
        }
        Self { vertices }
    }

    /// Every vertex position, three per triangle.
    pub fn positions(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.vertices.iter().map(|v| Vec3::from(v.position))
    }

    pub fn triangle_count(&self) -> usize {
        self.vertices.len() / 3
    }
}

/// A mesh uploaded with [`Renderer::add_mesh`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeshId(usize);

/// One placed, coloured mesh.
#[derive(Debug, Clone, Copy)]
pub struct Instance {
    pub mesh: MeshId,
    /// Model to world. Rotation and translation only: normals are not
    /// corrected for scale.
    pub transform: Mat4,
    /// Linear RGBA.
    pub color: [f32; 4],
}

/// Orthographic camera looking down at `target` from a fixed yaw and pitch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrthoCamera {
    pub target: Vec3,
    /// Rotation of the eye about +Y, in radians; 0 puts the eye on +Z.
    pub yaw: f32,
    /// Elevation of the eye above the ground plane, in radians.
    pub pitch: f32,
    /// Smallest visible half width and half height, in world units at the
    /// target. The renderer widens one of them to match the window's aspect.
    pub half_size: Vec2,
}

impl OrthoCamera {
    /// Classic isometric elevation, atan(1 / sqrt 2): the three axes foreshorten equally.
    pub const ISO_PITCH: f32 = 0.615_479_7;
    /// Classic isometric yaw: the eye sits on the diagonal between +X and +Z.
    pub const ISO_YAW: f32 = std::f32::consts::FRAC_PI_4;

    /// Eye distance from the target. Orthographic, so it only bounds depth.
    const DISTANCE: f32 = 50.0;
    const NEAR: f32 = 1.0;
    const FAR: f32 = 100.0;

    /// World to view space (right-handed, looking down -Z, +Y up on screen).
    pub fn view(&self) -> Mat4 {
        let eye = self.target + self.toward_eye() * Self::DISTANCE;
        look_at_mat4(eye, self.target, Vec3::Y)
    }

    /// Unit vector from the scene toward the eye; the same for every point.
    pub fn toward_eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, sp, cy * cp)
    }

    /// World to clip space for a viewport of `aspect` = width / height.
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let Vec2 { x: mut w, y: mut h } = self.half_size;
        if w > h * aspect {
            h = w / aspect;
        } else {
            w = h * aspect;
        }
        // DirectX depth convention (0..1), which wgpu uses.
        orthographic(-w, w, -h, h, Self::NEAR, Self::FAR) * self.view()
    }
}

/// The directional light, and the world region it casts shadows over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sun {
    /// Direction the light travels, world space.
    pub dir: Vec3,
    /// Centre and radius of a sphere holding every shadow caster and
    /// receiver. Outside it surfaces are lit and cast nothing.
    pub shadow_center: Vec3,
    pub shadow_radius: f32,
}

impl Sun {
    /// World to the shadow map's clip space: an orthographic box around the
    /// shadow sphere, looking along the light.
    pub fn view_proj(&self) -> Mat4 {
        let dir = self.dir.normalize();
        // Any up works unless it is parallel to the light.
        let up = if dir.cross(Vec3::Y).length_squared() < 1e-6 {
            Vec3::Z
        } else {
            Vec3::Y
        };
        let r = self.shadow_radius;
        let eye = self.shadow_center - dir * 2.0 * r;
        orthographic(-r, r, -r, r, r, 3.0 * r) * look_at_mat4(eye, self.shadow_center, up)
    }
}

/// A debug line segment, drawn over everything (no depth test).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub a: Vec3,
    pub b: Vec3,
    /// Linear RGBA.
    pub color: [f32; 4],
}

/// Everything needed to draw one frame.
pub struct Scene<'a> {
    /// Linear RGBA.
    pub clear: [f32; 4],
    pub camera: OrthoCamera,
    pub sun: Sun,
    /// Instances with alpha below 1 are drawn after the opaque ones,
    /// farthest first, so what is behind them shows through.
    pub instances: &'a [Instance],
    pub lines: &'a [Line],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct LineVertex {
    position: [f32; 3],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct InstanceRaw {
    model: [[f32; 4]; 4],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    light_view_proj: [[f32; 4]; 4],
    light_dir: [f32; 4],
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    count: u32,
}

pub struct Renderer<W: RenderTarget> {
    window: W,
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    depth: wgpu::TextureView,
    pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    lines: wgpu::Buffer,
    line_capacity: usize,
    shadow_map: wgpu::TextureView,
    shadow_bind: wgpu::BindGroup,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    meshes: Vec<GpuMesh>,
    instances: wgpu::Buffer,
    instance_capacity: usize,
}

impl<W: RenderTarget> Renderer<W> {
    /// Opens the GPU and prepares to draw into `window` at `width` x `height` pixels.
    pub fn new(window: W, width: u32, height: u32) -> Result<Self, RenderError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle(
            Box::new(window.clone()),
        ));
        let surface = instance.create_surface(window.clone())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
        let info = adapter.get_info();
        tracing::info!(adapter = %info.name, backend = ?info.backend, "GPU adapter selected");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("charcoal device"),
                ..Default::default()
            }))?;

        let config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or(RenderError::UnsupportedSurface)?;
        surface.configure(&device, &config);
        let depth = depth_view(&device, config.width, config.height, false);

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals layout"),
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
        let globals_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });

        let shadow_map = depth_view(&device, SHADOW_SIZE, SHADOW_SIZE, true);
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let shadow_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow"),
            layout: &shadow_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&shadow_map),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });
        let pipeline = mesh_pipeline(
            &device,
            &[Some(&globals_layout), Some(&shadow_layout)],
            Some(config.format),
        );
        let shadow_pipeline = mesh_pipeline(&device, &[Some(&globals_layout)], None);
        let line_pipeline = line_pipeline(&device, &globals_layout, config.format);
        let line_capacity = 64;
        let lines = vertex_buffer::<LineVertex>(&device, "lines", line_capacity);
        let instance_capacity = 16;
        let instances = vertex_buffer::<InstanceRaw>(&device, "instances", instance_capacity);

        Ok(Self {
            window,
            instance,
            surface,
            adapter,
            device,
            queue,
            config,
            depth,
            pipeline,
            shadow_pipeline,
            line_pipeline,
            lines,
            line_capacity,
            shadow_map,
            shadow_bind,
            globals,
            globals_bind,
            meshes: Vec::new(),
            instances,
            instance_capacity,
        })
    }

    /// Uploads a mesh for later frames to draw.
    pub fn add_mesh(&mut self, mesh: &MeshData) -> MeshId {
        let vertices = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mesh vertices"),
            size: (mesh.vertices.len().max(1) * size_of::<Vertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&vertices, 0, bytemuck::cast_slice(&mesh.vertices));
        self.meshes.push(GpuMesh {
            vertices,
            count: mesh.vertices.len() as u32,
        });
        MeshId(self.meshes.len() - 1)
    }

    /// Call when the window's drawable size changes. Zero sizes (minimized) are ignored.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.depth = depth_view(&self.device, width, height, false);
    }

    /// Draws and presents one frame. Frames the window cannot show right now
    /// (occluded, timed out, outdated) are skipped, not reported as errors.
    ///
    /// # Panics
    /// If an instance names a mesh that this renderer did not create.
    pub fn render(&mut self, scene: &Scene) -> Result<(), RenderError> {
        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => t,
            wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                // Draw this one; reconfigure before the next.
                self.surface.configure(&self.device, &self.config);
                t
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                tracing::warn!("surface lost; recreating");
                self.surface = self.instance.create_surface(self.window.clone())?;
                if !self
                    .surface
                    .get_capabilities(&self.adapter)
                    .formats
                    .contains(&self.config.format)
                {
                    return Err(RenderError::UnsupportedSurface);
                }
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => return Err(RenderError::Validation),
        };

        let aspect = self.config.width as f32 / self.config.height as f32;
        let globals = Globals {
            view_proj: scene.camera.view_proj(aspect).to_cols_array_2d(),
            light_view_proj: scene.sun.view_proj().to_cols_array_2d(),
            light_dir: scene.sun.dir.extend(0.0).to_array(),
        };
        self.queue
            .write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));

        let order = draw_order(scene);
        let raw: Vec<InstanceRaw> = order
            .iter()
            .map(|&i| InstanceRaw {
                model: scene.instances[i].transform.to_cols_array_2d(),
                color: scene.instances[i].color,
            })
            .collect();
        if raw.len() > self.instance_capacity {
            self.instance_capacity = raw.len().next_power_of_two();
            self.instances =
                vertex_buffer::<InstanceRaw>(&self.device, "instances", self.instance_capacity);
        }
        self.queue
            .write_buffer(&self.instances, 0, bytemuck::cast_slice(&raw));

        let line_vertices: Vec<LineVertex> = scene
            .lines
            .iter()
            .flat_map(|l| {
                [l.a, l.b].map(|p| LineVertex {
                    position: p.to_array(),
                    color: l.color,
                })
            })
            .collect();
        if line_vertices.len() > self.line_capacity {
            self.line_capacity = line_vertices.len().next_power_of_two();
            self.lines = vertex_buffer::<LineVertex>(&self.device, "lines", self.line_capacity);
        }
        self.queue
            .write_buffer(&self.lines, 0, bytemuck::cast_slice(&line_vertices));

        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_map,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.shadow_pipeline);
            pass.set_bind_group(0, &self.globals_bind, &[]);
            self.draw_instances(&mut pass, scene, &order);
        }
        {
            let [r, g, b, a] = scene.clear.map(f64::from);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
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
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.globals_bind, &[]);
            pass.set_bind_group(1, &self.shadow_bind, &[]);
            self.draw_instances(&mut pass, scene, &order);
            if !line_vertices.is_empty() {
                pass.set_pipeline(&self.line_pipeline);
                pass.set_vertex_buffer(0, self.lines.slice(..));
                pass.draw(0..line_vertices.len() as u32, 0..1);
            }
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(texture);
        Ok(())
    }

    /// Draws `scene.instances` in `order`; slot k of the instance buffer holds `order[k]`.
    fn draw_instances(&self, pass: &mut wgpu::RenderPass, scene: &Scene, order: &[usize]) {
        pass.set_vertex_buffer(1, self.instances.slice(..));
        // shortcut: one draw call per instance; batch by mesh when scenes grow past a few hundred.
        for (slot, &i) in order.iter().enumerate() {
            let mesh = &self.meshes[scene.instances[i].mesh.0];
            let index = slot as u32;
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.draw(0..mesh.count, index..index + 1);
        }
    }
}

fn depth_view(device: &wgpu::Device, width: u32, height: u32, sampled: bool) -> wgpu::TextureView {
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
    if sampled {
        usage |= wgpu::TextureUsages::TEXTURE_BINDING;
    }
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// Opaque instances in scene order, then translucent ones farthest first.
fn draw_order(scene: &Scene) -> Vec<usize> {
    let view = scene.camera.view();
    // View space looks down -Z: smaller z is farther away.
    let depth = |i: usize| {
        view.transform_point3(scene.instances[i].transform.w_axis.truncate())
            .z
    };
    let (mut order, mut clear): (Vec<usize>, Vec<usize>) =
        (0..scene.instances.len()).partition(|&i| scene.instances[i].color[3] >= 1.0);
    clear.sort_by(|&a, &b| depth(a).total_cmp(&depth(b)));
    order.extend(clear);
    order
}

fn vertex_buffer<T>(device: &wgpu::Device, label: &str, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (capacity * size_of::<T>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn line_pipeline(
    device: &wgpu::Device,
    globals: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("lines.wgsl"));
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("line layout"),
        bind_group_layouts: &[Some(globals)],
        immediate_size: 0,
    });
    let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("line pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<LineVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::LineList,
            ..Default::default()
        },
        // Same depth attachment as the scene pass, but lines ignore it: an x-ray overlay.
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// The lit pipeline when `color` is given, else the depth-only shadow pipeline.
fn mesh_pipeline(
    device: &wgpu::Device,
    bind_groups: &[Option<&wgpu::BindGroupLayout>],
    color: Option<wgpu::TextureFormat>,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("mesh layout"),
        bind_group_layouts: bind_groups,
        immediate_size: 0,
    });
    let shadow = color.is_none();
    let targets = color.map(|format| {
        [Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })]
    });
    let vertex = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
    let instance = wgpu::vertex_attr_array![
        2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4
    ];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if shadow {
            "shadow pipeline"
        } else {
            "scene pipeline"
        }),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some(if shadow { "vs_shadow" } else { "vs_main" }),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &vertex,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<InstanceRaw>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &instance,
                }),
            ],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            // Push shadow depths back so lit faces do not shadow themselves (acne).
            bias: if shadow {
                wgpu::DepthBiasState {
                    constant: 2,
                    slope_scale: 2.0,
                    clamp: 0.0,
                }
            } else {
                Default::default()
            },
        }),
        multisample: Default::default(),
        fragment: targets.as_ref().map(|targets| wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iso(half_size: Vec2) -> OrthoCamera {
        OrthoCamera {
            target: Vec3::ZERO,
            yaw: OrthoCamera::ISO_YAW,
            pitch: OrthoCamera::ISO_PITCH,
            half_size,
        }
    }

    fn clip(m: Mat4, p: Vec3) -> Vec3 {
        m.project_point3(p)
    }

    #[test]
    fn quad_face_becomes_two_triangles_with_outward_normal() {
        let up = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
        ];
        let mesh = MeshData::from_faces(&[&up, &up[..2]]);
        assert_eq!(mesh.triangle_count(), 2, "degenerate face is skipped");
        assert!(mesh.vertices.iter().all(|v| v.normal == [0.0, 1.0, 0.0]));
    }

    #[test]
    fn iso_camera_puts_target_in_centre_and_up_on_top() {
        let m = iso(Vec2::splat(5.0)).view_proj(1.0);
        let c = clip(m, Vec3::ZERO);
        assert!(c.x.abs() < 1e-5 && c.y.abs() < 1e-5);
        assert!(c.z > 0.0 && c.z < 1.0, "target within depth range");
        assert!(clip(m, Vec3::Y).y > 0.0, "world up is screen up");
        // The eye sits on +X+Z, so +X goes right and +Z goes left on screen.
        assert!(clip(m, Vec3::X).x > 0.0 && clip(m, Vec3::Z).x < 0.0);
        // Nearer to the eye is smaller depth.
        assert!(clip(m, Vec3::new(1.0, 1.0, 1.0)).z < c.z);
    }

    #[test]
    fn translucent_instances_draw_last_farthest_first() {
        let at = |x: f32, alpha: f32| Instance {
            mesh: MeshId(0),
            transform: Mat4::from_translation(Vec3::new(x, 0.0, x)),
            color: [1.0, 1.0, 1.0, alpha],
        };
        // The iso eye sits on +X+Z, so a larger x and z is nearer.
        let instances = [
            at(0.0, 0.3),
            at(1.0, 1.0),
            at(-2.0, 0.3),
            at(2.0, 0.3),
            at(3.0, 1.0),
        ];
        let scene = Scene {
            clear: [0.0; 4],
            camera: iso(Vec2::ONE),
            sun: Sun {
                dir: Vec3::NEG_Y,
                shadow_center: Vec3::ZERO,
                shadow_radius: 1.0,
            },
            instances: &instances,
            lines: &[],
        };
        assert_eq!(draw_order(&scene), vec![1, 4, 2, 0, 3]);
    }

    #[test]
    fn sun_box_holds_the_shadow_sphere() {
        for dir in [Vec3::new(-0.5, -1.0, -0.25), Vec3::NEG_Y] {
            let sun = Sun {
                dir,
                shadow_center: Vec3::new(1.0, 1.0, 0.0),
                shadow_radius: 10.0,
            };
            let m = sun.view_proj();
            let toward_light = sun.shadow_center - dir.normalize() * 10.0;
            let away = sun.shadow_center + dir.normalize() * 10.0;
            let (near, far) = (clip(m, toward_light), clip(m, away));
            assert!(
                near.z >= -1e-5 && far.z <= 1.0 + 1e-5,
                "{dir}: sphere fits in depth"
            );
            assert!(near.z < far.z, "{dir}: depth grows along the light");
            for side in [Vec3::X, Vec3::Z] {
                let p = clip(
                    m,
                    sun.shadow_center + side.reject_from(dir).normalize() * 10.0,
                );
                assert!(
                    p.x.abs() <= 1.0 + 1e-5 && p.y.abs() <= 1.0 + 1e-5,
                    "{dir}: fits sideways"
                );
            }
        }
    }

    #[test]
    fn view_widens_to_fit_aspect_without_cropping() {
        let cam = iso(Vec2::new(4.0, 2.0));
        let right = Vec3::new(1.0, 0.0, -1.0).normalize() * 4.0; // screen-right, 4 units
        let up = cam.view().inverse().transform_vector3(Vec3::Y) * 2.0; // screen-up, 2 units
        // Wide window: height is the limit, so width grows and nothing is cut.
        for aspect in [1.0, 2.0, 4.0] {
            let m = cam.view_proj(aspect);
            assert!(clip(m, right).x <= 1.0 + 1e-5, "aspect {aspect}");
            assert!(clip(m, up).y <= 1.0 + 1e-5, "aspect {aspect}");
        }
        // Exactly the requested height at aspect 2.
        assert!((clip(cam.view_proj(2.0), up).y - 1.0).abs() < 1e-5);
    }
}
