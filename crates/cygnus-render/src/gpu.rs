//! Draws scenes on the graphics processor.

use crate::scene::{Cull, Depth, Scene, Step, Style, Vertex, CAP};
use crate::view::Flat;
use cygnus_core::math::Matrix4;
use cygnus_geometry::vector::Bounds;
use std::collections::HashMap;
use std::future::Future;
use std::ops::Range;
use std::task::{Context, Poll, Waker};
use wgpu::util::DeviceExt;

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// The number that shaders know as the shape taken away to look inside.
const CUT: u32 = 0xffff_fff0;
/// Size of `Node` in the shaders.
const NODE: u64 = 12;
/// More than this for the surfaces of products, and the image is drawn in strips.
const MOST_NODES: u64 = (256 << 20) / NODE;

/// Everything in one image.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub size: [u32; 2],
    pub scene: &'a Scene,
    /// The steps of the scene, or those to look inside.
    pub steps: &'a [Step],
    /// What to take away, or nothing.
    pub cut: &'a [Vertex],
    /// From the design to the image.
    pub clip: Matrix4,
    pub normals: Matrix4,
    pub edges: bool,
    pub studio: bool,
    /// Drawn with twice the width and height that comes out, for smooth edges.
    pub fine: bool,
    /// Behind everything.
    pub background: &'a [Flat],
    /// Can be hidden by the design.
    pub lines: &'a [Flat],
    /// In front of everything.
    pub overlay: &'a [Flat],
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Pipeline {
    Surface(Style),
    Line,
    Overlay,
    Record,
    Resolve,
    Shrink,
}

impl Frame<'_> {
    /// The width and height that come out.
    fn shown(&self) -> [u32; 2] {
        if self.fine { self.size.map(|x| x / 2) } else { self.size }
    }
}

/// Where a frame goes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Image,
    /// The layer given at the start.
    Screen,
}

struct Screen {
    surface: wgpu::Surface<'static>,
    size: [u32; 2],
}

pub struct Gpu {
    /// Of all images. What a screen shows has blue first.
    format: wgpu::TextureFormat,
    screen: Option<Screen>,
    /// The last scene drawn, by its number.
    vertices: Option<(u64, wgpu::Buffer)>,
    /// Of the last frame.
    depth: Option<wgpu::Texture>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    limits: wgpu::Limits,
    shaders: wgpu::ShaderModule,
    view_layout: wgpu::BindGroupLayout,
    lists_layout: wgpu::BindGroupLayout,
    large_layout: wgpu::BindGroupLayout,
    /// What products needed the last time, so that less is set aside.
    nodes: u64,
    pipelines: HashMap<Pipeline, wgpu::RenderPipeline>,
}

/// These futures only wait for something in a browser.
fn wait<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(v) = future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            return v;
        }
        std::thread::yield_now();
    }
}

fn vertex_bytes(vertices: &[Vertex]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vertices.len() * size_of::<Vertex>());
    for v in vertices {
        v.position.iter().chain(&v.normal).for_each(|x| out.extend(x.to_le_bytes()));
        out.extend(v.color);
        out.extend(v.sides);
    }
    out
}

fn flat_bytes<'a>(corners: impl Iterator<Item = &'a Flat>) -> Vec<u8> {
    corners.flat_map(|c| c.position.into_iter().chain(c.color)).flat_map(f32::to_le_bytes).collect()
}

fn columns(m: &Matrix4) -> impl Iterator<Item = f32> + '_ {
    (0..4).flat_map(|column| m.map(|row| row[column] as f32))
}

/// Left, top, width and height in pixels.
type Rect = [u32; 4];

/// The part of the image where something within the bounds can be.
fn covered(bounds: &Bounds, clip: &Matrix4, [width, height]: [u32; 2]) -> Rect {
    let size = [width as f64, height as f64];
    let (mut min, mut max) = (size, [0.0f64; 2]);
    for i in 0..8 {
        let p: [f64; 3] = std::array::from_fn(|j| if i >> j & 1 == 0 { bounds.min[j] } else { bounds.max[j] });
        let at = |r: [f64; 4]| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3];
        let w = at(clip[3]);
        if !(w > 0.0) {
            return [0, 0, width, height];
        }
        let place = [(at(clip[0]) / w + 1.0) / 2.0 * size[0], (1.0 - at(clip[1]) / w) / 2.0 * size[1]];
        for j in 0..2 {
            min[j] = min[j].min(place[j]);
            max[j] = max[j].max(place[j]);
        }
    }
    let low = |j: usize| (min[j] - 1.0).clamp(0.0, size[j]) as u32;
    let high = |j: usize| (max[j] + 2.0).clamp(0.0, size[j]) as u32;
    [low(0), low(1), high(0).saturating_sub(low(0)), high(1).saturating_sub(low(1))]
}

/// A rectangle without the rows outside a strip.
fn within([x, y, w, h]: Rect, rows: &Range<u32>) -> Rect {
    let (top, bottom) = (y.max(rows.start), (y + h).min(rows.end));
    [x, top, w, bottom.saturating_sub(top)]
}

impl Gpu {
    /// Can show frames in a layer if there is one.
    ///
    /// # Safety
    /// The layer must be a `CAMetalLayer` that lives at least as long as this.
    pub unsafe fn new(layer: Option<*mut std::ffi::c_void>) -> Result<Gpu, String> {
        let mut instance = wgpu::InstanceDescriptor::new_without_display_handle();
        instance.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(instance);
        let surface = match layer {
            #[cfg(target_vendor = "apple")]
            Some(l) => Some(instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(l))),
            _ => None,
        };
        let surface = surface.transpose().map_err(|e| e.to_string())?;
        let adapter = wait(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface.as_ref(),
            ..Default::default()
        }));
        let adapter = adapter.map_err(|e| e.to_string())?;
        let limits = adapter.limits();
        let descriptor = wgpu::DeviceDescriptor { required_limits: limits.clone(), ..Default::default() };
        let (device, queue) = wait(adapter.request_device(&descriptor)).map_err(|e| e.to_string())?;
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("view"),
            entries: &[entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, wgpu::BufferBindingType::Uniform)],
        });
        let storage = wgpu::BufferBindingType::Storage { read_only: false };
        let lists_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lists"),
            entries: &[0, 1, 2].map(|i| entry(i, wgpu::ShaderStages::FRAGMENT, storage)),
        });
        let large_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("large"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let shaders = device.create_shader_module(wgpu::include_wgsl!("shaders.wgsl"));
        Ok(Gpu {
            format: if surface.is_some() { wgpu::TextureFormat::Bgra8Unorm } else { wgpu::TextureFormat::Rgba8Unorm },
            screen: surface.map(|surface| Screen { surface, size: [0; 2] }),
            vertices: None,
            depth: None,
            device,
            queue,
            limits,
            shaders,
            view_layout,
            lists_layout,
            large_layout,
            nodes: 0,
            pipelines: HashMap::new(),
        })
    }

    pub fn name(&self) -> String {
        let i = self.device.adapter_info();
        format!("{} ({})", i.name, i.backend)
    }

    /// The next texture to show, or nothing while the layer cannot be seen.
    fn next_on_screen(&mut self, [width, height]: [u32; 2]) -> Result<Option<wgpu::SurfaceTexture>, String> {
        use wgpu::CurrentSurfaceTexture as Next;
        let Some(screen) = &mut self.screen else { return Err("there is no layer to draw in".into()) };
        for _ in 0..2 {
            if screen.size != [width, height] {
                screen.surface.configure(&self.device, &wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_DST,
                    format: self.format,
                    color_space: Default::default(),
                    width,
                    height,
                    present_mode: wgpu::PresentMode::Fifo,
                    desired_maximum_frame_latency: 2,
                    alpha_mode: wgpu::CompositeAlphaMode::Auto,
                    view_formats: Vec::new(),
                });
                screen.size = [width, height];
            }
            match screen.surface.get_current_texture() {
                Next::Success(t) | Next::Suboptimal(t) => return Ok(Some(t)),
                Next::Timeout | Next::Occluded => return Ok(None),
                Next::Outdated | Next::Lost | Next::Validation => screen.size = [0; 2],
            }
        }
        Err("the window's surface was lost".into())
    }

    fn create(&self, kind: Pipeline) -> wgpu::RenderPipeline {
        let (vertex, fragment) = match kind {
            Pipeline::Surface(_) => ("surface_corner", "surface"),
            Pipeline::Line | Pipeline::Overlay => ("flat_corner", "flat_pixel"),
            Pipeline::Record => ("shape_corner", "record"),
            Pipeline::Resolve => ("everywhere", "resolve"),
            Pipeline::Shrink => ("everywhere", "shrink"),
        };
        let lists = matches!(kind, Pipeline::Record | Pipeline::Resolve);
        let first = if kind == Pipeline::Shrink { &self.large_layout } else { &self.view_layout };
        let groups = [Some(first), Some(&self.lists_layout)];
        let layout = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &groups[..1 + lists as usize],
            immediate_size: 0,
        });
        let surface = wgpu::VertexBufferLayout {
            array_stride: size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4, 3 => Unorm8x4],
        };
        let place = wgpu::VertexBufferLayout { attributes: &surface.attributes[..1], ..surface.clone() };
        let flat = wgpu::VertexBufferLayout {
            array_stride: 28,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
        };
        let (buffers, compare, write) = match kind {
            Pipeline::Surface(s) => {
                let compare = match s.depth {
                    Depth::Less => wgpu::CompareFunction::Less,
                    Depth::LessEqual => wgpu::CompareFunction::LessEqual,
                    Depth::Equal => wgpu::CompareFunction::Equal,
                };
                (vec![Some(surface)], compare, s.write)
            }
            Pipeline::Line => (vec![Some(flat)], wgpu::CompareFunction::Less, true),
            Pipeline::Overlay => (vec![Some(flat)], wgpu::CompareFunction::Always, false),
            Pipeline::Record => (vec![Some(place)], wgpu::CompareFunction::Always, false),
            Pipeline::Resolve => (vec![], wgpu::CompareFunction::Less, true),
            Pipeline::Shrink => (vec![], wgpu::CompareFunction::Always, false),
        };
        let cull_mode = match kind {
            Pipeline::Surface(Style { cull: Cull::Front, .. }) => Some(wgpu::Face::Front),
            Pipeline::Surface(Style { cull: Cull::Back, .. }) => Some(wgpu::Face::Back),
            _ => None,
        };
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fragment),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &self.shaders,
                entry_point: Some(vertex),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            primitive: wgpu::PrimitiveState { cull_mode, ..Default::default() },
            depth_stencil: (kind != Pipeline::Shrink).then(|| wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(write),
                depth_compare: Some(compare),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &self.shaders,
                entry_point: Some(fragment),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.format,
                    blend: (kind != Pipeline::Shrink).then_some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: if lists { wgpu::ColorWrites::empty() } else { wgpu::ColorWrites::ALL },
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    /// Creates what the frame needs. This is what takes most time for one image.
    fn prepare(&mut self, frame: &Frame) {
        let mut needed = Vec::new();
        if frame.fine {
            needed.push(Pipeline::Shrink);
        }
        if !(frame.background.is_empty() && frame.overlay.is_empty()) {
            needed.push(Pipeline::Overlay);
        }
        if !frame.lines.is_empty() {
            needed.push(Pipeline::Line);
        }
        for step in frame.steps {
            match step {
                Step::Draw(_, style) => needed.push(Pipeline::Surface(*style)),
                Step::Cap => needed.push(Pipeline::Surface(CAP)),
                Step::Product { .. } => needed.extend([Pipeline::Record, Pipeline::Resolve]),
            }
        }
        for kind in needed {
            if !self.pipelines.contains_key(&kind) {
                self.pipelines.insert(kind, self.create(kind));
            }
        }
    }

    /// The colours of all pixels from the top left, or none if they are shown.
    pub fn draw(&mut self, frame: &Frame, output: Output) -> Result<Vec<[u8; 4]>, String> {
        let [width, height] = frame.size;
        let most = self.limits.max_texture_dimension_2d;
        let pixels = width as u64 * height as u64;
        if width == 0 || height == 0 || width > most || height > most
            || pixels * 4 > self.limits.max_storage_buffer_binding_size
        {
            return Err(format!("the image size must be between 1,1 and {most},{most}"));
        }
        self.prepare(frame);
        if self.vertices.as_ref().is_none_or(|v| v.0 != frame.scene.number) {
            let contents = vertex_bytes(&frame.scene.vertices);
            let contents = if contents.is_empty() { vec![0; 32] } else { contents };
            let usage = wgpu::BufferUsages::VERTEX;
            let descriptor = wgpu::util::BufferInitDescriptor { label: None, contents: &contents, usage };
            self.vertices = Some((frame.scene.number, self.device.create_buffer_init(&descriptor)));
        }
        let shown = match output {
            Output::Image => None,
            Output::Screen => match self.next_on_screen(frame.shown())? {
                Some(t) => Some(t),
                None => return Ok(Vec::new()),
            },
        };
        let bounds = |s: &Step| matches!(s, Step::Product { .. });
        let any = frame.steps.iter().any(bounds);
        // A little more than the last time, as the design is usually seen from nearly the same place.
        let likely = if self.nodes > 0 { self.nodes + self.nodes / 4 } else { pixels * 4 };
        let mut nodes = if any { likely.clamp(1 << 16, MOST_NODES) } else { 1 };
        let mut strips = 1;
        loop {
            let (image, needed) = self.attempt(frame, nodes, strips, shown.as_ref())?;
            if any && strips == 1 {
                self.nodes = needed;
            }
            if needed <= nodes {
                if let Some(t) = shown {
                    self.queue.present(t);
                }
                return Ok(image);
            }
            // Strips can differ, so this may take several attempts.
            if needed <= MOST_NODES {
                nodes = needed;
            } else if strips < height {
                nodes = MOST_NODES;
                strips = (strips * needed.div_ceil(MOST_NODES) as u32).min(height);
            } else {
                return Err("the design has too many surfaces behind each other".into());
            }
        }
    }

    /// Also returns the number of nodes the largest product needed.
    fn attempt(
        &mut self, frame: &Frame, nodes: u64, strips: u32, shown: Option<&wgpu::SurfaceTexture>,
    ) -> Result<(Vec<[u8; 4]>, u64), String> {
        let [width, height] = frame.size;
        let device = &self.device;
        let texture = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let color = texture(self.format, wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING);
        let depth = texture(DEPTH, wgpu::TextureUsages::COPY_SRC);
        let (color_view, depth_view) = (color.create_view(&Default::default()), depth.create_view(&Default::default()));
        let buffer = |size: u64, usage| {
            device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false })
        };
        let filled = |contents: &[u8], usage| {
            // Empty buffers cannot be bound.
            let contents = if contents.is_empty() { &[0; 32] } else { contents };
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: None, contents, usage })
        };
        let Some((_, vertices)) = &self.vertices else { return Err("no scene".into()) };
        let flat = [frame.background, frame.lines, frame.overlay];
        let flats = filled(&flat_bytes(flat.into_iter().flatten()), wgpu::BufferUsages::VERTEX);

        let cut = filled(&vertex_bytes(frame.cut), wgpu::BufferUsages::VERTEX);

        let mut view: Vec<u8> = columns(&frame.clip).chain(columns(&frame.normals)).flat_map(f32::to_le_bytes).collect();
        view.extend([frame.edges as u32, width, nodes as u32, frame.studio as u32].into_iter().flat_map(u32::to_le_bytes));
        let view = filled(&view, wgpu::BufferUsages::UNIFORM);
        let storage = wgpu::BufferUsages::STORAGE;
        let first = buffer(width as u64 * height as u64 * 4, storage);
        let lists = buffer(nodes * NODE, storage);
        let counter = buffer(8, storage | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST);
        let group = |layout, buffers: &[&wgpu::Buffer]| {
            let entries: Vec<_> = buffers.iter().enumerate().map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            }).collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout, entries: &entries })
        };
        let view_group = group(&self.view_layout, &[&view]);
        let lists_group = group(&self.lists_layout, &[&first, &lists, &counter]);

        let mut encoder = device.create_command_encoder(&Default::default());
        let begin = |encoder: &mut wgpu::CommandEncoder, clear: bool| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if clear { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: if clear { wgpu::LoadOp::Clear(1.0) } else { wgpu::LoadOp::Load },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &view_group, &[]);
            pass.forget_lifetime()
        };
        let flat = |pass: &mut wgpu::RenderPass, kind: Pipeline, corners: Range<usize>| {
            if !corners.is_empty() {
                pass.set_pipeline(&self.pipelines[&kind]);
                pass.set_vertex_buffer(0, flats.slice(..));
                pass.draw(corners.start as u32..corners.end as u32, 0..1);
            }
        };
        let (a, b) = (frame.background.len(), frame.background.len() + frame.lines.len());

        let mut pass = begin(&mut encoder, true);
        flat(&mut pass, Pipeline::Overlay, 0..a);
        flat(&mut pass, Pipeline::Line, a..b);
        pass.set_vertex_buffer(0, vertices.slice(..));
        for strip in 0..strips {
            let row = |strip: u32| (strip as u64 * height as u64 / strips as u64) as u32;
            let rows = row(strip)..row(strip + 1);
            let scissor = |pass: &mut wgpu::RenderPass, [x, y, w, h]: Rect| pass.set_scissor_rect(x, y, w, h);
            let everything = within([0, 0, width, height], &rows);
            scissor(&mut pass, everything);
            // Nothing of a product outside its bounds is visible.
            let mut empty = false;
            for step in frame.steps {
                match step {
                    Step::Draw(range, style) => {
                        if style.depth != Depth::Equal {
                            empty = false;
                            scissor(&mut pass, everything);
                        }
                        if !empty {
                            pass.set_pipeline(&self.pipelines[&Pipeline::Surface(*style)]);
                            pass.draw(range.clone(), 0..1);
                        }
                    }
                    Step::Cap if empty => {}
                    Step::Cap => {
                        pass.set_pipeline(&self.pipelines[&Pipeline::Surface(CAP)]);
                        pass.set_vertex_buffer(0, cut.slice(..));
                        pass.draw(0..frame.cut.len() as u32, 0..1);
                        pass.set_vertex_buffer(0, vertices.slice(..));
                    }
                    Step::Product { shapes, positive, bounds } => {
                        let rect = within(covered(bounds, &frame.clip, frame.size), &rows);
                        empty = rect[2] == 0 || rect[3] == 0;
                        if empty {
                            continue;
                        }
                        drop(pass);
                        encoder.clear_buffer(&counter, 0, Some(4));
                        pass = begin(&mut encoder, false);
                        scissor(&mut pass, rect);
                        pass.set_bind_group(1, &lists_group, &[]);
                        pass.set_vertex_buffer(0, vertices.slice(..));
                        pass.set_pipeline(&self.pipelines[&Pipeline::Record]);
                        for (i, range) in shapes.iter().enumerate() {
                            pass.draw(range.clone(), i as u32..i as u32 + 1);
                        }
                        if !frame.cut.is_empty() {
                            pass.set_vertex_buffer(0, cut.slice(..));
                            pass.draw(0..frame.cut.len() as u32, CUT..CUT + 1);
                        }
                        drop(pass);
                        pass = begin(&mut encoder, false);
                        scissor(&mut pass, rect);
                        pass.set_bind_group(1, &lists_group, &[]);
                        pass.set_pipeline(&self.pipelines[&Pipeline::Resolve]);
                        pass.draw(0..3, *positive..*positive + 1);
                        pass.set_vertex_buffer(0, vertices.slice(..));
                    }
                }
            }
        }
        pass.set_scissor_rect(0, 0, width, height);
        flat(&mut pass, Pipeline::Overlay, b..b + frame.overlay.len());
        drop(pass);

        // Straight to the screen, or into another texture to copy from.
        let [width, height] = frame.shown();
        let small = (frame.fine && shown.is_none()).then(|| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        });
        if let Some(target) = small.as_ref().or(shown.map(|t| &t.texture)).filter(|_| frame.fine) {
            let large = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.large_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&color_view) }],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.create_view(&Default::default()),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &large, &[]);
            pass.set_pipeline(&self.pipelines[&Pipeline::Shrink]);
            pass.draw(0..3, 0..1);
        }
        let color = small.unwrap_or(color);

        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let size = if shown.is_some() { 0 } else { row as u64 * height as u64 };
        let result = buffer(size + 8, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        match shown {
            Some(_) if frame.fine => {}
            Some(t) => {
                encoder.copy_texture_to_texture(color.as_image_copy(), t.texture.as_image_copy(), color.size());
            }
            None => encoder.copy_texture_to_buffer(
                color.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &result,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
                },
                color.size(),
            ),
        }
        encoder.copy_buffer_to_buffer(&counter, 0, &result, size, 8);
        self.queue.submit([encoder.finish()]);
        let data = self.contents(&result)?;
        let most = data[size as usize + 4..].iter().rev().fold(0, |n, b| n << 8 | *b as u64);
        let (rows, _) = data[..size as usize].as_chunks::<4>();
        let mut image: Vec<_> = rows.chunks(row as usize / 4).flat_map(|r| &r[..width as usize]).copied().collect();
        if self.format == wgpu::TextureFormat::Bgra8Unorm {
            image.iter_mut().for_each(|p| p.swap(0, 2));
        }
        self.depth = Some(depth);
        Ok((image, most))
    }

    fn contents(&self, buffer: &wgpu::Buffer) -> Result<Vec<u8>, String> {
        let (done, ready) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            // The receiver waits below.
            let _ = done.send(r);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
        ready.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        Ok(buffer.get_mapped_range(..).map_err(|e| e.to_string())?.to_vec())
    }

    /// Whether an image can be drawn with twice its size.
    pub fn can_be_fine(&self, [width, height]: [u32; 2]) -> bool {
        width.max(height) <= self.limits.max_texture_dimension_2d / 2
            && width as u64 * height as u64 * 16 <= self.limits.max_storage_buffer_binding_size
    }

    /// The width of the last frame as it was drawn.
    pub fn drawn_width(&self) -> Option<u32> {
        self.depth.as_ref().map(|d| d.width())
    }

    /// How far away the last frame is at a pixel, from 0 to 1. Nothing is there at 1.
    pub fn depth(&self, [x, y]: [u32; 2]) -> Result<f32, String> {
        let Some(depth) = self.depth.as_ref().filter(|d| x < d.width() && y < d.height()) else { return Ok(1.0) };
        let row = (depth.width() * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: row as u64 * depth.height() as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        // Depths can only be copied as a whole.
        encoder.copy_texture_to_buffer(
            depth.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            depth.size(),
        );
        self.queue.submit([encoder.finish()]);
        let at = (y * row + x * 4) as usize;
        let data = self.contents(&buffer)?;
        Ok(f32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Content, Cut, CUT as CUT_COLOR};
    use crate::scheme::Scheme;
    use cygnus_core::math::IDENTITY;
    use cygnus_geometry::csg::{Leaf, Object, Preview, Product};
    use cygnus_geometry::mesh::Builder;
    use std::rc::Rc;

    /// A box from the front (z = 0) to the back (z = 1) of the image.
    fn block(min: [f64; 3], max: [f64; 3]) -> Object {
        let at = |i: usize| -> [f64; 3] { std::array::from_fn(|j| if i >> j & 1 == 0 { min[j] } else { max[j] }) };
        let mut b = Builder::default();
        for f in [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]] {
            b.add_points(&f.map(at));
        }
        let bounds = Bounds { min, max };
        let leaf = Leaf { node: None, mesh: Rc::new(b.build()), flat: false, matrix: IDENTITY, color: [-1.0; 4], bounds };
        Object { leaf: Rc::new(leaf), highlight: false }
    }

    #[test]
    fn cutout_shows_inside() {
        let products = vec![Product {
            intersections: vec![block([-1.0, -1.0, 0.2], [1.0, 1.0, 0.8])],
            subtractions: vec![block([-1.0, -1.0, 0.1], [0.0, 1.0, 0.5]), block([-1.0, -1.0, 0.4], [0.0, 0.0, 0.9])],
        }];
        let preview = Preview { products, ..Default::default() };
        let scheme = Scheme::default();
        let Ok(scene) = Scene::new(&Content::Preview(&preview), &scheme) else { panic!("no warnings expected") };
        let mut gpu = unsafe { Gpu::new(None) }.unwrap();
        let mut frame = Frame {
            size: [16, 16],
            scene: &scene,
            steps: &scene.steps,
            cut: &[],
            clip: IDENTITY,
            normals: IDENTITY,
            edges: false,
            studio: false,
            fine: false,
            background: &[],
            lines: &[],
            overlay: &[],
        };
        let image = gpu.draw(&frame, Output::Image).unwrap();
        // Everything faces the viewer, so the light is the same everywhere.
        let lit = |c: [f32; 4]| c.map(|x| (x * (0.2 + 1.0 / 3f32.sqrt()) * 255.0) as i32);
        let near = |p: [u8; 4], c: [i32; 4]| (0..3).all(|i| (p[i] as i32 - c[i]).abs() <= 2);
        assert!(near(image[4 * 16 + 12], lit(scheme.face)), "in front {:?}", image[4 * 16 + 12]);
        assert!(near(image[4 * 16 + 4], lit(scheme.cutout)), "pocket {:?}", image[4 * 16 + 4]);
        assert_eq!(image[12 * 16 + 4][..3], [0; 3], "both together make a hole");
        // Lists that do not fit give the same image in several attempts.
        let (_, needed) = gpu.attempt(&frame, 1, 1, None).unwrap();
        assert!(needed > 16 * 16 * 2);
        assert_eq!(gpu.attempt(&frame, needed, 3, None).unwrap().0, image);
        // Drawn finer, the same comes out, except at borders.
        (frame.size, frame.fine) = ([32, 32], true);
        let fine = gpu.draw(&frame, Output::Image).unwrap();
        assert_eq!(fine.len(), 16 * 16);
        for at in [4 * 16 + 12, 4 * 16 + 4, 12 * 16 + 4] {
            assert_eq!(fine[at], image[at]);
        }
        // Without its front the inside is seen, in one colour. Below the viewer is inside of
        // what is taken away.
        (frame.size, frame.fine) = ([16, 16], false);
        for min in [0.0, -5.0] {
            let mut cut = scene.cut_box(&Cut { axis: 2, at: 0.6, upper: true });
            cut.iter_mut().for_each(|v| v.position[2] = if v.position[2] < 0.5 { min } else { 0.6 });
            // This image is a mirrored one.
            cut.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
            let steps = scene.cut_steps();
            let frame = Frame { steps: &steps, cut: &cut, ..frame };
            let image = gpu.draw(&frame, Output::Image).unwrap();
            assert!(near(image[4 * 16 + 12], CUT_COLOR.map(|x| (x * 255.0) as i32)), "cut {:?} {min}", image[4 * 16 + 12]);
            assert_eq!(image[12 * 16 + 4][..3], [0; 3], "a hole stays one");
        }
        frame.size = [1 << 20, 1];
        assert!(gpu.draw(&frame, Output::Image).is_err());
    }
}
