//! GPU side of the renderer, shared by the window and headless front ends.
//!
//! Lit look: shadow pass, then the scene pass straight into the output.
//! Glyph look (TS_ENGINE_LOOK.md §3, classic style): shadow pass, the scene
//! pass into small cell-grid targets (lit colour plus normal and material),
//! the CELL pass (one glyph code and colour per cell), then the GLYPH pass
//! that draws the atlas at full resolution. Debug lines go on top of either.

use bytemuck::{Pod, Zeroable};

use crate::glyph::{self, Atlas, GlyphMaterial};
use crate::{Instance, Look, MeshData, MeshId, Scene, Vertex};

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SCENE_COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const AUX_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const CELL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Shadow map side in texels. 2048 over a ~20 m arena is about 1 cm per texel.
const SHADOW_SIZE: u32 = 2048;
/// Cell size in device pixels: 4 CSS px wide at DPR 2, height/width 1.75
/// (the spec's 1.8 rounded to whole pixels).
// shortcut: fixed device-pixel cells; scale by the window's DPR when DPR-1 screens matter.
pub const CELL_W: u32 = 8;
pub const CELL_H: u32 = 14;
/// Scene samples per cell, across and down; `cells.wgsl` has the same numbers.
const SAMPLES: [u32; 2] = [4, 6];
/// Edge shapes in the uniform table.
const MAX_EDGES: usize = 16;
/// Material slots in the uniform table (spec: at most 64).
const MAX_MATERIALS: usize = 64;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub(crate) struct LineVertex {
    position: [f32; 3],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct InstanceRaw {
    model: [[f32; 4]; 4],
    color: [f32; 4],
    material: u32,
    _pad: [u32; 3],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    light_view_proj: [[f32; 4]; 4],
    light_dir: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct GlyphGlobals {
    clear: [f32; 4],
    /// cols, rows, cell_w, cell_h.
    grid: [u32; 4],
    /// near, far, 1 for a perspective camera, unused.
    depth: [f32; 4],
    /// edge shape count, unused, unused, unused.
    misc: [u32; 4],
    /// Per material: ramp start, ramp length, flags (1 character, 2 effect, 4 edges), exposure.
    materials: [[f32; 4]; MAX_MATERIALS],
    /// Per material: background share, unused, unused, unused.
    tones: [[f32; 4]; MAX_MATERIALS],
    /// `Atlas::edge_shapes`: six shares, the glyph code, unused.
    edges: [[f32; 8]; MAX_EDGES],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct UiGlobals {
    /// cols, rows, cell_w, cell_h.
    grid: [u32; 4],
    bg: [f32; 4],
}

/// Background behind HUD text: darker than any arena colour, so text reads.
const UI_BG: [f32; 4] = [0.004, 0.005, 0.01, 1.0];

/// HUD cells, one texel per UI cell, rebuilt when the output size changes.
struct UiTarget {
    cols: u32,
    rows: u32,
    cells: wgpu::Texture,
    bind: wgpu::BindGroup,
}

impl UiTarget {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        globals: &wgpu::Buffer,
        atlas: &wgpu::TextureView,
        (cell_w, cell_h): (u32, u32),
        width: u32,
        height: u32,
    ) -> Self {
        let cols = width.div_ceil(cell_w).max(1);
        let rows = height.div_ceil(cell_h).max(1);
        let cells = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hud cells"),
            size: wgpu::Extent3d {
                width: cols,
                height: rows,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = cells.create_view(&wgpu::TextureViewDescriptor::default());
        let bind = bind(
            device,
            layout,
            &[
                globals.as_entire_binding(),
                wgpu::BindingResource::TextureView(&view),
                wgpu::BindingResource::TextureView(atlas),
            ],
        );
        Self {
            cols,
            rows,
            cells,
            bind,
        }
    }
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    count: u32,
}

/// Cell-grid targets, rebuilt when the output size changes.
struct Grid {
    cols: u32,
    rows: u32,
    scene_color: wgpu::TextureView,
    aux: wgpu::TextureView,
    depth: wgpu::TextureView,
    cells: wgpu::Texture,
    cells_view: wgpu::TextureView,
    /// Colour behind each cell's glyph.
    backs: wgpu::TextureView,
    cell_bind: wgpu::BindGroup,
    glyph_bind: wgpu::BindGroup,
}

pub(crate) struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    width: u32,
    height: u32,
    depth: wgpu::TextureView,
    lit_pipeline: wgpu::RenderPipeline,
    glyph_scene_pipeline: wgpu::RenderPipeline,
    glyph_scene_clear_pipeline: wgpu::RenderPipeline,
    shadow_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,
    cell_pipeline: wgpu::RenderPipeline,
    glyph_pipeline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    globals_bind: wgpu::BindGroup,
    shadow_map: wgpu::TextureView,
    shadow_bind: wgpu::BindGroup,
    glyph_globals: wgpu::Buffer,
    glyph_layout: wgpu::BindGroupLayout,
    cell_layout: wgpu::BindGroupLayout,
    atlas: Atlas,
    atlas_view: wgpu::TextureView,
    meshes: Vec<GpuMesh>,
    instances: wgpu::Buffer,
    instance_capacity: usize,
    lines: wgpu::Buffer,
    line_capacity: usize,
    grid: Grid,
    ui_pipeline: wgpu::RenderPipeline,
    ui_globals: wgpu::Buffer,
    /// UI cell size in pixels; `ui_atlas` is drawn at this size.
    ui_cell: (u32, u32),
    ui_atlas: wgpu::TextureView,
    ui: UiTarget,
}

impl Gpu {
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        materials: &[GlyphMaterial],
    ) -> Self {
        assert!(materials.len() < MAX_MATERIALS, "too many glyph materials");
        let globals = buffer(
            &device,
            "globals",
            size_of::<Globals>(),
            wgpu::BufferUsages::UNIFORM,
        );
        let globals_layout = layout(
            &device,
            "globals layout",
            &[uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT)],
        );
        let globals_bind = bind(&device, &globals_layout, &[globals.as_entire_binding()]);

        let shadow_map = depth_view(&device, SHADOW_SIZE, SHADOW_SIZE, true);
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_layout = layout(
            &device,
            "shadow layout",
            &[
                texture_entry(0, wgpu::TextureSampleType::Depth),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        );
        let shadow_bind = bind(
            &device,
            &shadow_layout,
            &[
                wgpu::BindingResource::TextureView(&shadow_map),
                wgpu::BindingResource::Sampler(&shadow_sampler),
            ],
        );

        let scene = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
        let lit_groups = [Some(&globals_layout), Some(&shadow_layout)];
        let lit_pipeline = mesh_pipeline(&device, &scene, &lit_groups, Pass::Lit(format));
        let glyph_scene_pipeline = mesh_pipeline(&device, &scene, &lit_groups, Pass::GlyphOpaque);
        let glyph_scene_clear_pipeline =
            mesh_pipeline(&device, &scene, &lit_groups, Pass::GlyphTranslucent);
        let shadow_pipeline =
            mesh_pipeline(&device, &scene, &[Some(&globals_layout)], Pass::Shadow);
        let line_pipeline = line_pipeline(&device, &globals_layout, format);

        let glyph_globals = buffer(
            &device,
            "glyph globals",
            size_of::<GlyphGlobals>(),
            wgpu::BufferUsages::UNIFORM,
        );
        let glyph_layout = layout(
            &device,
            "glyph layout",
            &[
                uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                texture_entry(1, wgpu::TextureSampleType::Float { filterable: false }),
                texture_entry(2, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        );
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let cell_layout = layout(
            &device,
            "cell layout",
            &[
                uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                texture_entry(1, float),
                texture_entry(2, float),
                // Scene depth in the CELL pass, backgrounds in the GLYPH pass.
                texture_entry(3, float),
            ],
        );
        let cells = device.create_shader_module(wgpu::include_wgsl!("cells.wgsl"));
        let cell_targets = [CELL_FORMAT, SCENE_COLOR_FORMAT];
        let cell_pipeline =
            fullscreen_pipeline(&device, &cells, &cell_layout, &cell_targets, "cell");
        let glyph_pipeline = fullscreen_pipeline(&device, &cells, &cell_layout, &[format], "glyph");

        let atlas = Atlas::new(CELL_W, CELL_H, materials);
        let atlas_view = atlas_texture(&device, &queue, &atlas);
        let mut table = [[0.0; 4]; MAX_MATERIALS];
        let mut tones = [[0.0; 4]; MAX_MATERIALS];
        let mut edges = [[0.0; 8]; MAX_EDGES];
        assert!(atlas.edge_shapes.len() <= MAX_EDGES, "too many edge shapes");
        for (to, (shape, code)) in edges.iter_mut().zip(&atlas.edge_shapes) {
            to[..6].copy_from_slice(shape);
            to[6] = f32::from(*code);
        }
        let fallback = GlyphMaterial {
            ramp: String::new(),
            character: false,
            edges: false,
            background: 0.0,
            effect: false,
            exposure: 1.0,
        };
        for (i, m) in std::iter::once(&fallback).chain(materials).enumerate() {
            let (start, len) = atlas.ramps[i];
            table[i] = [
                f32::from(start),
                f32::from(len),
                f32::from(u8::from(m.character) | u8::from(m.effect) << 1 | u8::from(m.edges) << 2),
                m.exposure,
            ];
            tones[i][0] = m.background;
        }
        queue.write_buffer(
            &glyph_globals,
            0,
            bytemuck::bytes_of(&GlyphGlobals {
                clear: [0.0; 4],
                grid: [0; 4],
                depth: [0.0; 4],
                misc: [atlas.edge_shapes.len() as u32, 0, 0, 0],
                materials: table,
                tones,
                edges,
            }),
        );

        let grid = Grid::new(
            &device,
            &cell_layout,
            &glyph_globals,
            &atlas_view,
            width,
            height,
        );
        let ui_globals = buffer(
            &device,
            "hud globals",
            size_of::<UiGlobals>(),
            wgpu::BufferUsages::UNIFORM,
        );
        let ui_shader = device.create_shader_module(wgpu::include_wgsl!("ui.wgsl"));
        let ui_pipeline = fullscreen_pipeline(&device, &ui_shader, &glyph_layout, &[format], "ui");
        let ui_cell = glyph::ui_cell(width, height);
        let ui_atlas = atlas_texture(&device, &queue, &Atlas::ui(ui_cell.0, ui_cell.1));
        let ui = UiTarget::new(
            &device,
            &glyph_layout,
            &ui_globals,
            &ui_atlas,
            ui_cell,
            width,
            height,
        );
        Self {
            ui_pipeline,
            ui_globals,
            ui_cell,
            ui_atlas,
            ui,
            depth: depth_view(&device, width, height, false),
            lines: vertex_buffer::<LineVertex>(&device, "lines", 64),
            line_capacity: 64,
            instances: vertex_buffer::<InstanceRaw>(&device, "instances", 16),
            instance_capacity: 16,
            device,
            queue,
            width,
            height,
            lit_pipeline,
            glyph_scene_pipeline,
            glyph_scene_clear_pipeline,
            shadow_pipeline,
            line_pipeline,
            cell_pipeline,
            glyph_pipeline,
            globals,
            globals_bind,
            shadow_map,
            shadow_bind,
            glyph_globals,
            glyph_layout,
            cell_layout,
            atlas,
            atlas_view,
            meshes: Vec::new(),
            grid,
        }
    }

    pub fn atlas(&self) -> &Atlas {
        &self.atlas
    }

    pub fn grid_size(&self) -> (u32, u32) {
        (self.grid.cols, self.grid.rows)
    }

    pub fn ui_size(&self) -> (u32, u32) {
        (self.ui.cols, self.ui.rows)
    }

    pub fn add_mesh(&mut self, mesh: &MeshData) -> MeshId {
        let vertices =
            vertex_buffer::<Vertex>(&self.device, "mesh vertices", mesh.vertices.len().max(1));
        self.queue
            .write_buffer(&vertices, 0, bytemuck::cast_slice(&mesh.vertices));
        self.meshes.push(GpuMesh {
            vertices,
            count: mesh.vertices.len() as u32,
        });
        MeshId(self.meshes.len() - 1)
    }

    /// Call when the output size changes; zero sizes are ignored.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 || (width, height) == (self.width, self.height) {
            return;
        }
        self.width = width;
        self.height = height;
        self.depth = depth_view(&self.device, width, height, false);
        self.grid = Grid::new(
            &self.device,
            &self.cell_layout,
            &self.glyph_globals,
            &self.atlas_view,
            width,
            height,
        );
        let ui_cell = glyph::ui_cell(width, height);
        if ui_cell != self.ui_cell {
            self.ui_cell = ui_cell;
            let atlas = Atlas::ui(ui_cell.0, ui_cell.1);
            self.ui_atlas = atlas_texture(&self.device, &self.queue, &atlas);
        }
        self.ui = UiTarget::new(
            &self.device,
            &self.glyph_layout,
            &self.ui_globals,
            &self.ui_atlas,
            ui_cell,
            width,
            height,
        );
    }

    /// Encodes every pass of `scene` into `output`. Returns the encoder so
    /// callers can append readbacks before submitting.
    ///
    /// # Panics
    /// If an instance names a mesh or glyph material that does not exist.
    pub fn encode(&mut self, scene: &Scene, output: &wgpu::TextureView) -> wgpu::CommandEncoder {
        let glyph = scene.look == Look::Glyph;
        // The glyph grid overhangs the output by less than a cell; frame the grid, not the output.
        let aspect = if glyph {
            (self.grid.cols * CELL_W) as f32 / (self.grid.rows * CELL_H) as f32
        } else {
            self.width as f32 / self.height as f32
        };
        let globals = Globals {
            view_proj: scene.camera.view_proj(aspect).to_cols_array_2d(),
            light_view_proj: scene.sun.view_proj().to_cols_array_2d(),
            light_dir: scene.sun.dir.extend(0.0).to_array(),
        };
        self.queue
            .write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        if glyph {
            let grid = [self.grid.cols, self.grid.rows, CELL_W, CELL_H];
            self.queue
                .write_buffer(&self.glyph_globals, 0, bytemuck::bytes_of(&scene.clear));
            self.queue
                .write_buffer(&self.glyph_globals, 16, bytemuck::cast_slice(&grid));
            self.queue.write_buffer(
                &self.glyph_globals,
                32,
                bytemuck::bytes_of(&scene.camera.depth_range()),
            );
        }

        let (order, opaque) = draw_order(scene);
        let raw: Vec<InstanceRaw> = order
            .iter()
            .map(|&i| {
                let inst = &scene.instances[i];
                assert!(
                    usize::from(inst.material.0) < self.atlas.ramps.len(),
                    "unknown glyph material"
                );
                InstanceRaw {
                    model: inst.transform.to_cols_array_2d(),
                    color: inst.color,
                    material: u32::from(inst.material.0),
                    _pad: [0; 3],
                }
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

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        {
            let mut pass = begin(&mut encoder, "shadow pass", &[], Some(&self.shadow_map));
            pass.set_pipeline(&self.shadow_pipeline);
            pass.set_bind_group(0, &self.globals_bind, &[]);
            self.draw_instances(&mut pass, scene, &order, 0..order.len());
        }
        let [r, g, b, a] = scene.clear.map(f64::from);
        let clear = wgpu::Color { r, g, b, a };
        if glyph {
            // Aux clears to material 255: nothing here.
            let none = wgpu::Color {
                r: 0.5,
                g: 0.5,
                b: 0.5,
                a: 1.0,
            };
            {
                let targets = [
                    color_attachment(&self.grid.scene_color, Some(clear)),
                    color_attachment(&self.grid.aux, Some(none)),
                ];
                let mut pass = begin(
                    &mut encoder,
                    "glyph scene pass",
                    &targets,
                    Some(&self.grid.depth),
                );
                pass.set_bind_group(0, &self.globals_bind, &[]);
                pass.set_bind_group(1, &self.shadow_bind, &[]);
                pass.set_pipeline(&self.glyph_scene_pipeline);
                self.draw_instances(&mut pass, scene, &order, 0..opaque);
                // Translucent instances blend their colour but keep the aux of what is behind.
                pass.set_pipeline(&self.glyph_scene_clear_pipeline);
                self.draw_instances(&mut pass, scene, &order, opaque..order.len());
            }
            {
                let targets = [
                    color_attachment(&self.grid.cells_view, None),
                    color_attachment(&self.grid.backs, None),
                ];
                let mut pass = begin(&mut encoder, "cell pass", &targets, None);
                pass.set_pipeline(&self.cell_pipeline);
                pass.set_bind_group(0, &self.grid.cell_bind, &[]);
                pass.draw(0..3, 0..1);
            }
            {
                let targets = [color_attachment(output, Some(clear))];
                let mut pass = begin(&mut encoder, "glyph pass", &targets, None);
                pass.set_pipeline(&self.glyph_pipeline);
                pass.set_bind_group(0, &self.grid.glyph_bind, &[]);
                pass.draw(0..3, 0..1);
            }
        } else {
            let targets = [color_attachment(output, Some(clear))];
            let mut pass = begin(&mut encoder, "scene pass", &targets, Some(&self.depth));
            pass.set_pipeline(&self.lit_pipeline);
            pass.set_bind_group(0, &self.globals_bind, &[]);
            pass.set_bind_group(1, &self.shadow_bind, &[]);
            self.draw_instances(&mut pass, scene, &order, 0..order.len());
        }
        if !line_vertices.is_empty() {
            let targets = [color_attachment(output, None)];
            let mut pass = begin(&mut encoder, "line pass", &targets, None);
            pass.set_pipeline(&self.line_pipeline);
            pass.set_bind_group(0, &self.globals_bind, &[]);
            pass.set_vertex_buffer(0, self.lines.slice(..));
            pass.draw(0..line_vertices.len() as u32, 0..1);
        }
        if !scene.text.is_empty() {
            let (cols, rows) = self.ui_size();
            self.queue.write_buffer(
                &self.ui_globals,
                0,
                bytemuck::bytes_of(&UiGlobals {
                    grid: [cols, rows, self.ui_cell.0, self.ui_cell.1],
                    bg: UI_BG,
                }),
            );
            let cells = glyph::ui_layout(cols, rows, scene.text);
            self.queue.write_texture(
                self.ui.cells.as_image_copy(),
                bytemuck::cast_slice(&cells),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(cols * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: cols,
                    height: rows,
                    depth_or_array_layers: 1,
                },
            );
            let targets = [color_attachment(output, None)];
            let mut pass = begin(&mut encoder, "hud pass", &targets, None);
            pass.set_pipeline(&self.ui_pipeline);
            pass.set_bind_group(0, &self.ui.bind, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder
    }

    /// Appends a copy of the cell grid to `encoder`; returns the buffer and its row stride.
    pub fn copy_cells(&self, encoder: &mut wgpu::CommandEncoder) -> (wgpu::Buffer, u32) {
        let stride = (self.grid.cols * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let out = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cell readback"),
            size: u64::from(stride * self.grid.rows),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            self.grid.cells.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &out,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: self.grid.cols,
                height: self.grid.rows,
                depth_or_array_layers: 1,
            },
        );
        (out, stride)
    }

    /// Draws `order[range]`; slot k of the instance buffer holds `order[k]`.
    fn draw_instances(
        &self,
        pass: &mut wgpu::RenderPass,
        scene: &Scene,
        order: &[usize],
        range: std::ops::Range<usize>,
    ) {
        pass.set_vertex_buffer(1, self.instances.slice(..));
        // shortcut: one draw call per instance; batch by mesh when scenes grow past a few hundred.
        for slot in range {
            let mesh = &self.meshes[scene.instances[order[slot]].mesh.0];
            let slot = slot as u32;
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.draw(0..mesh.count, slot..slot + 1);
        }
    }
}

impl Grid {
    fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        globals: &wgpu::Buffer,
        atlas: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let cols = width.div_ceil(CELL_W).max(1);
        let rows = height.div_ceil(CELL_H).max(1);
        let (sw, sh) = (cols * SAMPLES[0], rows * SAMPLES[1]);
        let target = |label, format, w, h| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let scene_color = view(&target("scene colour", SCENE_COLOR_FORMAT, sw, sh));
        let aux = view(&target("scene aux", AUX_FORMAT, sw, sh));
        let cells = target("cells", CELL_FORMAT, cols, rows);
        let cells_view = view(&cells);
        let backs = view(&target("cell backgrounds", SCENE_COLOR_FORMAT, cols, rows));
        let depth = depth_view(device, sw, sh, true);
        let cell_bind = bind(
            device,
            layout,
            &[
                globals.as_entire_binding(),
                wgpu::BindingResource::TextureView(&scene_color),
                wgpu::BindingResource::TextureView(&aux),
                wgpu::BindingResource::TextureView(&depth),
            ],
        );
        let glyph_bind = bind(
            device,
            layout,
            &[
                globals.as_entire_binding(),
                wgpu::BindingResource::TextureView(&cells_view),
                wgpu::BindingResource::TextureView(atlas),
                wgpu::BindingResource::TextureView(&backs),
            ],
        );
        Self {
            cols,
            rows,
            depth,
            backs,
            scene_color,
            aux,
            cells,
            cells_view,
            cell_bind,
            glyph_bind,
        }
    }
}

/// Opaque instances in scene order, then translucent ones farthest first;
/// also returns how many are opaque.
pub(crate) fn draw_order(scene: &Scene) -> (Vec<usize>, usize) {
    let view = scene.camera.view();
    // View space looks down -Z: smaller z is farther away.
    let depth = |i: usize| {
        view.transform_point3(scene.instances[i].transform.w_axis.truncate())
            .z
    };
    let (mut order, mut clear): (Vec<usize>, Vec<usize>) =
        (0..scene.instances.len()).partition(|&i| is_opaque(&scene.instances[i]));
    let opaque = order.len();
    clear.sort_by(|&a, &b| depth(a).total_cmp(&depth(b)));
    order.extend(clear);
    (order, opaque)
}

fn is_opaque(i: &Instance) -> bool {
    i.color[3] >= 1.0
}

enum Pass {
    Lit(wgpu::TextureFormat),
    GlyphOpaque,
    GlyphTranslucent,
    Shadow,
}

fn mesh_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    bind_groups: &[Option<&wgpu::BindGroupLayout>],
    pass: Pass,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("mesh layout"),
        bind_group_layouts: bind_groups,
        immediate_size: 0,
    });
    let blend = |format| {
        Some(wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })
    };
    let aux = |write_mask| {
        Some(wgpu::ColorTargetState {
            format: AUX_FORMAT,
            blend: None,
            write_mask,
        })
    };
    let (vs, fs, targets) = match pass {
        Pass::Lit(format) => ("vs_main", Some("fs_main"), vec![blend(format)]),
        Pass::GlyphOpaque => (
            "vs_main",
            Some("fs_glyph"),
            vec![blend(SCENE_COLOR_FORMAT), aux(wgpu::ColorWrites::ALL)],
        ),
        Pass::GlyphTranslucent => (
            "vs_main",
            Some("fs_glyph"),
            vec![blend(SCENE_COLOR_FORMAT), aux(wgpu::ColorWrites::empty())],
        ),
        Pass::Shadow => ("vs_shadow", None, vec![]),
    };
    let shadow = fs.is_none();
    let vertex = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
    let instance = wgpu::vertex_attr_array![
        2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Uint32
    ];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vs),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vs),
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
        fragment: fs.map(|entry| wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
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
        // Its own pass without depth: an x-ray overlay.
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

/// A full-screen triangle pipeline from `cells.wgsl`: entry points `fs_<name>`.
fn fullscreen_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    group: &wgpu::BindGroupLayout,
    formats: &[wgpu::TextureFormat],
    name: &str,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(name),
        bind_group_layouts: &[Some(group)],
        immediate_size: 0,
    });
    let fs = format!("fs_{name}");
    let targets: Vec<_> = formats
        .iter()
        .map(|&format| {
            Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })
        })
        .collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(name),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_fullscreen"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(&fs),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn begin<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    label: &str,
    color: &[Option<wgpu::RenderPassColorAttachment>],
    depth: Option<&wgpu::TextureView>,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: color,
        depth_stencil_attachment: depth.map(|view| wgpu::RenderPassDepthStencilAttachment {
            view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// Clears to `clear`, or keeps what is there when `None`.
fn color_attachment(
    view: &wgpu::TextureView,
    clear: Option<wgpu::Color>,
) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load: clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
            store: wgpu::StoreOp::Store,
        },
    })
}

fn atlas_texture(device: &wgpu::Device, queue: &wgpu::Queue, atlas: &Atlas) -> wgpu::TextureView {
    let size = wgpu::Extent3d {
        width: atlas.width(),
        height: atlas.cell_h,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("glyph atlas"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        texture.as_image_copy(),
        &atlas.pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(atlas.width()),
            rows_per_image: None,
        },
        size,
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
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

fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: usize,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn vertex_buffer<T>(device: &wgpu::Device, label: &str, capacity: usize) -> wgpu::Buffer {
    buffer(
        device,
        label,
        capacity * size_of::<T>(),
        wgpu::BufferUsages::VERTEX,
    )
}

fn layout(
    device: &wgpu::Device,
    label: &str,
    entries: &[wgpu::BindGroupLayoutEntry],
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries,
    })
}

/// A bind group whose entries are numbered 0.. in order.
fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    resources: &[wgpu::BindingResource],
) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry> = resources
        .iter()
        .enumerate()
        .map(|(i, resource)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &entries,
    })
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}
