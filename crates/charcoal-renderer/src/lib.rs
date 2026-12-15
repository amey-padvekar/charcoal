//! Charcoal renderer over wgpu.
//!
//! M1 scope: clear the screen and draw coloured squares in a 2D world view.
//! The lit scene pass and the glyph passes (ADR-0001 D4) replace the square
//! drawing in M2. wgpu types stay inside this crate.

use std::fmt::Debug;

use bytemuck::{Pod, Zeroable};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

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

/// A solid square in world units.
#[derive(Debug, Clone, Copy)]
pub struct Square {
    pub center: [f32; 2],
    pub half_size: f32,
    /// Linear RGBA.
    pub color: [f32; 4],
}

/// Everything needed to draw one frame.
pub struct Frame<'a> {
    /// Linear RGBA.
    pub clear: [f32; 4],
    /// Half the visible world height, in world units, centred on the origin.
    pub view_half_height: f32,
    pub squares: &'a [Square],
}

/// Per-instance GPU data, in clip space.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct QuadInstance {
    center: [f32; 2],
    half_size: [f32; 2],
    color: [f32; 4],
}

pub struct Renderer<W: RenderTarget> {
    window: W,
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    quads: wgpu::Buffer,
    quad_capacity: usize,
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

        let pipeline = quad_pipeline(&device, config.format);
        let quad_capacity = 16;
        let quads = quad_buffer(&device, quad_capacity);

        Ok(Self {
            window,
            instance,
            surface,
            adapter,
            device,
            queue,
            config,
            pipeline,
            quads,
            quad_capacity,
        })
    }

    /// Call when the window's drawable size changes. Zero sizes (minimized) are ignored.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    /// Draws and presents one frame. Frames the window cannot show right now
    /// (occluded, timed out, outdated) are skipped, not reported as errors.
    pub fn render(&mut self, frame: &Frame) -> Result<(), RenderError> {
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

        let instances = to_clip_space(frame, self.config.width, self.config.height);
        if instances.len() > self.quad_capacity {
            self.quad_capacity = instances.len().next_power_of_two();
            self.quads = quad_buffer(&self.device, self.quad_capacity);
        }
        self.queue
            .write_buffer(&self.quads, 0, bytemuck::cast_slice(&instances));

        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        {
            let [r, g, b, a] = frame.clear.map(f64::from);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if !instances.is_empty() {
                pass.set_pipeline(&self.pipeline);
                pass.set_vertex_buffer(0, self.quads.slice(..));
                pass.draw(0..4, 0..instances.len() as u32);
            }
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(texture);
        Ok(())
    }
}

/// World units to clip space: y up, origin at the centre, aspect preserved.
fn to_clip_space(frame: &Frame, width: u32, height: u32) -> Vec<QuadInstance> {
    let aspect = width.max(1) as f32 / height.max(1) as f32;
    let sy = 1.0 / frame.view_half_height;
    let sx = sy / aspect;
    frame
        .squares
        .iter()
        .map(|s| QuadInstance {
            center: [s.center[0] * sx, s.center[1] * sy],
            half_size: [s.half_size * sx, s.half_size * sy],
            color: s.color,
        })
        .collect()
}

fn quad_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("quad instances"),
        size: (capacity * size_of::<QuadInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn quad_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("quad.wgsl"));
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("quad layout"),
        bind_group_layouts: &[],
        immediate_size: 0,
    });
    let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("quad pipeline"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<QuadInstance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &attributes,
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_space_keeps_squares_square_and_y_up() {
        let squares = [Square {
            center: [3.0, 6.0],
            half_size: 1.0,
            color: [1.0; 4],
        }];
        let frame = Frame {
            clear: [0.0; 4],
            view_half_height: 6.0,
            squares: &squares,
        };
        // 2:1 window: x shrinks by half relative to y.
        let q = to_clip_space(&frame, 800, 400)[0];
        assert_eq!(q.center, [0.25, 1.0]);
        assert_eq!(q.half_size, [1.0 / 12.0, 1.0 / 6.0]);
    }
}
