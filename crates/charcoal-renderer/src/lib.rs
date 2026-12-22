//! Charcoal renderer over wgpu.
//!
//! M2 scope: a lit 3D scene pass (flat-shaded meshes, one shadowed
//! directional light) seen through an orthographic isometric camera, and the
//! glyph look built on it (ADR-0001 D4, classic style of TS_ENGINE_LOOK.md):
//! the scene is rendered small, then drawn as one coloured glyph per cell.
//! [`Headless`] renders without a window and reads the cell grid back for
//! snapshot tests.
//!
//! The game uploads meshes once with [`Renderer::add_mesh`], then hands the
//! renderer a [`Scene`] snapshot every frame; it never touches GPU resources.
//! wgpu types stay inside this crate.

use std::fmt::Debug;

use bytemuck::{Pod, Zeroable};
use charcoal_math::camera::rh::{
    proj::directx::{orthographic, perspective},
    view::look_at_mat4,
};
use charcoal_math::{Mat4, Vec2, Vec3};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

mod glyph;
mod gpu;

pub use glyph::GlyphMaterial;
use gpu::Gpu;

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
    /// Glyph material for the glyph look.
    pub material: MaterialId,
}

/// A glyph material: index into the list given to the renderer, plus one;
/// [`MaterialId::UNASSIGNED`] uses a plain brightness ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MaterialId(pub u8);

impl MaterialId {
    pub const UNASSIGNED: Self = Self(0);
}

/// How the scene reaches the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    /// The lit scene pass at full resolution.
    Lit,
    /// The lit scene, drawn as a grid of coloured glyphs.
    #[default]
    Glyph,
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

    /// The ray (start and unit direction) through a spot on screen, `at`
    /// being 0..1 from the left and from the top.
    pub fn ray(&self, at: [f32; 2], aspect: f32) -> (Vec3, Vec3) {
        let back = self.view_proj(aspect).inverse();
        let near = back.project_point3(Vec3::new(2.0 * at[0] - 1.0, 1.0 - 2.0 * at[1], 0.0));
        (near, -self.toward_eye())
    }
}

/// Perspective camera at `eye`, looking at `target`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PerspectiveCamera {
    pub eye: Vec3,
    pub target: Vec3,
    /// Vertical field of view, in radians.
    pub fov_y: f32,
}

impl PerspectiveCamera {
    /// 70 degrees.
    pub const DEFAULT_FOV_Y: f32 = 1.221_730_5;
    const NEAR: f32 = 0.05;
    const FAR: f32 = 100.0;

    /// World to view space. Looking straight up or down, or at the eye
    /// itself, still gives a valid view.
    pub fn view(&self) -> Mat4 {
        let dir = (self.target - self.eye)
            .try_normalize()
            .unwrap_or(Vec3::NEG_Z);
        let up = if dir.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
        look_at_mat4(self.eye, self.eye + dir, up)
    }

    /// World to clip space for a viewport of `aspect` = width / height.
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        perspective(self.fov_y, aspect, Self::NEAR, Self::FAR) * self.view()
    }
}

/// What a [`Scene`] is seen through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Camera {
    Ortho(OrthoCamera),
    Perspective(PerspectiveCamera),
}

impl Camera {
    pub(crate) fn view(&self) -> Mat4 {
        match self {
            Camera::Ortho(c) => c.view(),
            Camera::Perspective(c) => c.view(),
        }
    }

    /// Near and far planes, and 1 for perspective, to turn depth into metres.
    pub(crate) fn depth_range(&self) -> [f32; 4] {
        match self {
            Camera::Ortho(_) => [OrthoCamera::NEAR, OrthoCamera::FAR, 0.0, 0.0],
            Camera::Perspective(_) => [PerspectiveCamera::NEAR, PerspectiveCamera::FAR, 1.0, 0.0],
        }
    }

    pub(crate) fn view_proj(&self, aspect: f32) -> Mat4 {
        match self {
            Camera::Ortho(c) => c.view_proj(aspect),
            Camera::Perspective(c) => c.view_proj(aspect),
        }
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
    pub camera: Camera,
    pub sun: Sun,
    pub look: Look,
    /// Instances with alpha below 1 are drawn after the opaque ones,
    /// farthest first, so what is behind them shows through.
    pub instances: &'a [Instance],
    pub lines: &'a [Line],
    /// HUD text, drawn in cells over everything in both looks.
    pub text: &'a [Text],
}

/// HUD text drawn in cells over the frame (TS_ENGINE_LOOK.md §9), on an
/// opaque background so it reads over anything. Negative `col` and `row`
/// count from the right and bottom edges (-1 is the last cell).
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub col: i32,
    pub row: i32,
    pub text: String,
    /// Linear RGBA; alpha is ignored.
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
}

/// The glyph grid read back from the GPU: one code per cell, row-major.
#[derive(Debug, Clone, PartialEq)]
pub struct CellGrid {
    pub cols: u32,
    pub rows: u32,
    /// The character each cell shows; ' ' where nothing was drawn.
    pub chars: Vec<char>,
}

impl CellGrid {
    /// One line per row.
    pub fn text(&self) -> String {
        self.chars
            .chunks(self.cols as usize)
            .map(|row| row.iter().collect::<String>() + "\n")
            .collect()
    }
}

pub struct Renderer<W: RenderTarget> {
    window: W,
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
}

impl<W: RenderTarget> Renderer<W> {
    /// Opens the GPU and prepares to draw into `window` at `width` x `height`
    /// pixels. `materials` become [`MaterialId`] 1, 2, ... for the glyph look.
    pub fn new(
        window: W,
        width: u32,
        height: u32,
        materials: &[GlyphMaterial],
    ) -> Result<Self, RenderError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_with_display_handle(
            Box::new(window.clone()),
        ));
        let surface = instance.create_surface(window.clone())?;
        let (adapter, device, queue) = open(&instance, Some(&surface))?;
        let config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or(RenderError::UnsupportedSurface)?;
        surface.configure(&device, &config);
        let gpu = Gpu::new(
            device,
            queue,
            config.format,
            config.width,
            config.height,
            materials,
        );
        Ok(Self {
            window,
            instance,
            surface,
            adapter,
            config,
            gpu,
        })
    }

    /// Uploads a mesh for later frames to draw.
    pub fn add_mesh(&mut self, mesh: &MeshData) -> MeshId {
        self.gpu.add_mesh(mesh)
    }

    /// Columns and rows of the UI cells that [`Text`] positions refer to.
    /// UI cells scale with the output, unlike the glyph look's.
    pub fn ui_size(&self) -> (u32, u32) {
        self.gpu.ui_size()
    }

    /// Vsync is on by default. Off, frames present as fast as they render,
    /// which shows the real frame cost (and may tear).
    pub fn set_vsync(&mut self, on: bool) {
        self.config.present_mode = if on {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        self.surface.configure(&self.gpu.device, &self.config);
    }

    /// Call when the window's drawable size changes. Zero sizes (minimized) are ignored.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.gpu.device, &self.config);
        self.gpu.resize(width, height);
    }

    /// Draws and presents one frame; returns whether it was presented.
    /// Frames the window cannot show right now (occluded, timed out,
    /// outdated, surface lost) are skipped, not reported as errors. A skipped
    /// frame does not wait for vsync, so the caller should pace itself.
    ///
    /// # Panics
    /// If an instance names a mesh or glyph material this renderer did not create.
    pub fn render(&mut self, scene: &Scene) -> Result<bool, RenderError> {
        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => t,
            wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                // Draw this one; reconfigure before the next.
                self.surface.configure(&self.gpu.device, &self.config);
                t
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.gpu.device, &self.config);
                return Ok(false);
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
                self.surface.configure(&self.gpu.device, &self.config);
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Validation => return Err(RenderError::Validation),
        };
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let encoder = self.gpu.encode(scene, &view);
        self.gpu.queue.submit([encoder.finish()]);
        self.gpu.queue.present(texture);
        Ok(true)
    }
}

/// Renders off-screen, without a window, and reads the glyph grid back.
pub struct Headless {
    gpu: Gpu,
    output: wgpu::TextureView,
}

impl Headless {
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

    /// Opens any GPU, software adapters included. Fails when there is none.
    pub fn new(width: u32, height: u32, materials: &[GlyphMaterial]) -> Result<Self, RenderError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let (_, device, queue) = open(&instance, None)?;
        let output = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("headless output"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: Self::FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let gpu = Gpu::new(device, queue, Self::FORMAT, width, height, materials);
        Ok(Self { gpu, output })
    }

    pub fn add_mesh(&mut self, mesh: &MeshData) -> MeshId {
        self.gpu.add_mesh(mesh)
    }

    /// Renders `scene` in the glyph look and returns the cell grid.
    pub fn cells(&mut self, scene: &Scene) -> CellGrid {
        let scene = Scene {
            look: Look::Glyph,
            ..*scene
        };
        let mut encoder = self.gpu.encode(&scene, &self.output);
        let (buffer, stride) = self.gpu.copy_cells(&mut encoder);
        self.gpu.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| {
            r.expect("cell readback maps");
        });
        self.gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("GPU finishes the frame");
        let bytes = buffer
            .slice(..)
            .get_mapped_range()
            .expect("cell readback is mapped");
        let (cols, rows) = self.gpu.grid_size();
        let codes = &self.gpu.atlas().codes;
        let chars = (0..rows as usize)
            .flat_map(|y| {
                let row = &bytes[y * stride as usize..][..cols as usize * 4];
                row.chunks(4)
                    .map(|px| codes.get(usize::from(px[3])).copied().unwrap_or(' '))
                    .collect::<Vec<_>>()
            })
            .collect();
        CellGrid { cols, rows, chars }
    }
}

fn open(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), RenderError> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: surface,
        ..Default::default()
    }))?;
    let info = adapter.get_info();
    tracing::info!(adapter = %info.name, backend = ?info.backend, "GPU adapter selected");
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("charcoal device"),
        ..Default::default()
    }))?;
    Ok((adapter, device, queue))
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
    fn perspective_shrinks_with_distance_and_survives_odd_targets() {
        let mut c = PerspectiveCamera {
            eye: Vec3::ZERO,
            target: Vec3::NEG_Z,
            fov_y: PerspectiveCamera::DEFAULT_FOV_Y,
        };
        let near = clip(c.view_proj(1.0), Vec3::new(1.0, 0.0, -2.0));
        let far = clip(c.view_proj(1.0), Vec3::new(1.0, 0.0, -8.0));
        assert!((near.x - 4.0 * far.x).abs() < 1e-4, "{near} {far}");
        assert!(0.0 < near.z && near.z < far.z && far.z < 1.0);
        for target in [Vec3::ZERO, Vec3::Y, Vec3::NEG_Y] {
            c.target = target;
            assert!(c.view_proj(1.6).is_finite(), "{target}");
        }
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
            material: MaterialId::UNASSIGNED,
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
            camera: Camera::Ortho(iso(Vec2::ONE)),
            sun: Sun {
                dir: Vec3::NEG_Y,
                shadow_center: Vec3::ZERO,
                shadow_radius: 1.0,
            },
            look: Look::Lit,
            instances: &instances,
            lines: &[],
            text: &[],
        };
        assert_eq!(gpu::draw_order(&scene), (vec![1, 4, 2, 0, 3], 2));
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
