use std::collections::HashMap;
use std::io;
use std::time::Duration;

use hxweb_gl::{Act, Area, Blend, Code, Look, Mips, Picture, Stream};
use wgpu::{
    AddressMode, BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingResource, BindingType, BlendComponent, BlendFactor, BlendOperation, BlendState,
    BufferBinding, BufferBindingType, BufferDescriptor, BufferUsages, Color, ColorTargetState, ColorWrites,
    CommandEncoder, CompareFunction, DepthBiasState, DepthStencilState, Extent3d, Face, FilterMode, FragmentState,
    FrontFace, IndexFormat, LoadOp, MapMode, MipmapFilterMode, MultisampleState, Operations,
    PipelineCompilationOptions, PipelineLayoutDescriptor, PollType, PrimitiveState, PrimitiveTopology, RenderPass,
    RenderPassColorAttachment, RenderPassDepthStencilAttachment, RenderPassDescriptor, RenderPipeline,
    RenderPipelineDescriptor, SamplerBindingType, SamplerDescriptor, ShaderModule, ShaderModuleDescriptor,
    ShaderSource, ShaderStages, StencilState, StoreOp, TexelCopyBufferInfo, TexelCopyBufferLayout,
    TexelCopyTextureInfo, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureView, TextureViewDescriptor, TextureViewDimension, VertexAttribute, VertexBufferLayout, VertexFormat,
    VertexState, VertexStepMode,
};

use crate::painter::Painter;

const COLOR: TextureFormat = TextureFormat::Rgba8Unorm;
const DEPTH: TextureFormat = TextureFormat::Depth24Plus;
const SAMPLES: u32 = 4;
const SLOT: usize = 16;
const CUBE_FACES: u32 = 6;
const ALIGNMENT: usize = 256;
const MAX_WAIT: Duration = Duration::from_secs(5);
const WIPE: &str = "
struct Wipe { color: vec4f, depth: vec4f }
@group(0) @binding(0) var<uniform> wipe: Wipe;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, wipe.depth.x, 1.0);
}
@fragment fn fs() -> @location(0) vec4f { return wipe.color; }
";

#[derive(Clone, PartialEq, Eq, Hash)]
struct Shape {
    blend: Option<Blend>,
    channels: u8,
    culls: Option<(bool, bool)>,
    depth: Option<u8>,
    writes_depth: bool,
    has_lines: bool,
    streams: Vec<(u32, u32, u8)>,
}

struct Program {
    module: ShaderModule,
    layout: BindGroupLayout,
    samplers: u32,
    cubes: u32,
    slots: u32,
    pipelines: HashMap<Shape, RenderPipeline>,
}

struct Canvas {
    width: u32,
    height: u32,
    many: TextureView,
    depth: TextureView,
    flat: wgpu::Texture,
    readback: wgpu::Buffer,
    is_fresh: bool,
}

struct Picked {
    is_cube: bool,
    view: TextureView,
    sampler: wgpu::Sampler,
}

struct Surface {
    wraps: (u8, u8),
    smooth: (bool, bool),
    mips: Mips,
    is_cube: bool,
}

#[derive(Default)]
pub struct Stage {
    canvas: Option<Canvas>,
    keeps: bool,
    is_opaque: bool,
    buffers: HashMap<u32, wgpu::Buffer>,
    textures: HashMap<u32, Picked>,
    programs: HashMap<u32, Program>,
    wipe: Option<Program>,
}

struct Step {
    pipeline: RenderPipeline,
    group: BindGroup,
    buffers: Vec<wgpu::Buffer>,
    offsets: Vec<u64>,
    order: Option<wgpu::Buffer>,
    range: std::ops::Range<u32>,
    view: Area,
    depth_range: (f32, f32),
    scissor: Option<Area>,
    blend_color: [f32; 4],
}

enum Work {
    Clear(Option<[f32; 4]>, Option<f32>),
    Draw(Box<Step>),
}

const fn size_of(width: u32, height: u32) -> Extent3d {
    Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

fn color_of([r, g, b, a]: [f32; 4]) -> Color {
    let [r, g, b, a] = [r, g, b, a].map(|v| f64::from(v.clamp(0.0, 1.0)));
    Color { r, g, b, a }
}

fn factor(code: u8, is_alpha: bool) -> BlendFactor {
    match code {
        0 => BlendFactor::Zero,
        1 => BlendFactor::One,
        2 => BlendFactor::Src,
        3 => BlendFactor::OneMinusSrc,
        4 => BlendFactor::SrcAlpha,
        5 => BlendFactor::OneMinusSrcAlpha,
        6 => BlendFactor::DstAlpha,
        7 => BlendFactor::OneMinusDstAlpha,
        8 => BlendFactor::Dst,
        9 => BlendFactor::OneMinusDst,
        10 if is_alpha => BlendFactor::One,
        10 => BlendFactor::SrcAlphaSaturated,
        11 | 13 => BlendFactor::Constant,
        _ => BlendFactor::OneMinusConstant,
    }
}

fn component((from, into, kind): (u8, u8, u8), is_alpha: bool) -> BlendComponent {
    BlendComponent {
        src_factor: factor(from, is_alpha),
        dst_factor: factor(into, is_alpha),
        operation: match kind {
            0 => BlendOperation::Add,
            1 => BlendOperation::Subtract,
            _ => BlendOperation::ReverseSubtract,
        },
    }
}

const fn compare(test: Option<u8>) -> CompareFunction {
    match test {
        Some(0) => CompareFunction::Never,
        Some(1) => CompareFunction::Less,
        Some(2) => CompareFunction::Equal,
        Some(3) => CompareFunction::LessEqual,
        Some(4) => CompareFunction::Greater,
        Some(5) => CompareFunction::NotEqual,
        Some(6) => CompareFunction::GreaterEqual,
        _ => CompareFunction::Always,
    }
}

const fn address(wrap: u8) -> AddressMode {
    match wrap {
        0 => AddressMode::Repeat,
        1 => AddressMode::MirrorRepeat,
        _ => AddressMode::ClampToEdge,
    }
}

const fn shape_of(is_cube: bool) -> TextureViewDimension {
    if is_cube {
        TextureViewDimension::Cube
    } else {
        TextureViewDimension::D2
    }
}

fn mixed(texels: [u32; 4]) -> u32 {
    let low = texels.iter().map(|t| t & 0x00ff_00ff).sum::<u32>() + 0x0002_0002;
    let high = texels.iter().map(|t| t >> 8 & 0x00ff_00ff).sum::<u32>() + 0x0002_0002;
    low >> 2 & 0x00ff_00ff | (high >> 2 & 0x00ff_00ff) << 8
}

fn halved(pixels: &[u32], (width, height): (usize, usize)) -> Vec<u32> {
    let (wide, tall) = ((width / 2).max(1), (height / 2).max(1));
    let mut out = Vec::with_capacity(pixels.len() / 4 + 1);
    for face in pixels.chunks_exact(width * height) {
        for y in 0..tall {
            let upper = &face[2 * y * width..][..width];
            let lower = &face[(2 * y + 1).min(height - 1) * width..][..width];
            out.extend((0..wide).map(|x| {
                let (left, right) = (2 * x, (2 * x + 1).min(width - 1));
                mixed([upper[left], upper[right], lower[left], lower[right]])
            }));
        }
    }
    out
}

const fn filter(is_smooth: bool) -> FilterMode {
    if is_smooth {
        FilterMode::Linear
    } else {
        FilterMode::Nearest
    }
}

impl Program {
    fn new(painter: &Painter, code: &Code) -> Self {
        let module = painter.device.create_shader_module(ShaderModuleDescriptor {
            label: None,
            source: ShaderSource::Wgsl(code.text.as_str().into()),
        });
        let entry = |binding: u32, ty: BindingType| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let samplers = code.samplers.min(SLOT as u32);
        let mut entries = vec![entry(
            0,
            BindingType::Buffer {
                ty: BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
        )];
        for i in 0..samplers {
            let texture = BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: true },
                view_dimension: shape_of(code.cubes >> i & 1 == 1),
                multisampled: false,
            };
            entries.push(entry(1 + 2 * i, texture));
            entries.push(entry(2 + 2 * i, BindingType::Sampler(SamplerBindingType::Filtering)));
        }
        let layout = painter.device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &entries,
        });
        Self {
            module,
            layout,
            samplers,
            cubes: code.cubes,
            slots: code.slots,
            pipelines: HashMap::new(),
        }
    }

    fn pipeline(&mut self, painter: &Painter, shape: Shape) -> RenderPipeline {
        if let Some(known) = self.pipelines.get(&shape) {
            return known.clone();
        }
        let layout = painter.device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&self.layout)],
            immediate_size: 0,
        });
        let attributes: Vec<[VertexAttribute; 1]> = shape
            .streams
            .iter()
            .map(|(location, _, size)| {
                let format = match size {
                    1 => VertexFormat::Float32,
                    2 => VertexFormat::Float32x2,
                    3 => VertexFormat::Float32x3,
                    _ => VertexFormat::Float32x4,
                };
                [VertexAttribute {
                    format,
                    offset: 0,
                    shader_location: *location,
                }]
            })
            .collect();
        let buffers: Vec<Option<VertexBufferLayout>> = shape
            .streams
            .iter()
            .zip(&attributes)
            .map(|((_, stride, _), attributes)| {
                Some(VertexBufferLayout {
                    array_stride: u64::from(*stride),
                    step_mode: VertexStepMode::Vertex,
                    attributes,
                })
            })
            .collect();
        let blend = shape.blend.map(|b| BlendState {
            color: component(b.color, false),
            alpha: component(b.alpha, true),
        });
        let made = painter.device.create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: VertexState {
                module: &self.module,
                entry_point: Some("vs"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &buffers,
            },
            primitive: PrimitiveState {
                topology: match shape.has_lines {
                    true => PrimitiveTopology::LineList,
                    false => PrimitiveTopology::TriangleList,
                },
                front_face: match shape.culls {
                    Some((false, _)) => FrontFace::Cw,
                    _ => FrontFace::Ccw,
                },
                cull_mode: shape
                    .culls
                    .map(|(_, is_back)| if is_back { Face::Back } else { Face::Front }),
                ..PrimitiveState::default()
            },
            depth_stencil: Some(DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(shape.writes_depth && shape.depth.is_some()),
                depth_compare: Some(compare(shape.depth)),
                stencil: StencilState::default(),
                bias: DepthBiasState::default(),
            }),
            multisample: MultisampleState {
                count: SAMPLES,
                ..MultisampleState::default()
            },
            fragment: Some(FragmentState {
                module: &self.module,
                entry_point: Some("fs"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: COLOR,
                    blend,
                    write_mask: ColorWrites::from_bits_truncate(u32::from(shape.channels)),
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        self.pipelines.insert(shape, made.clone());
        made
    }
}

impl Canvas {
    fn new(painter: &Painter, width: u32, height: u32) -> Self {
        let make = |format: TextureFormat, sample_count: u32, usage: TextureUsages| {
            painter.device.create_texture(&TextureDescriptor {
                label: None,
                size: size_of(width, height),
                mip_level_count: 1,
                sample_count,
                dimension: TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let target = TextureUsages::RENDER_ATTACHMENT;
        let view = TextureViewDescriptor::default();
        let line = (width as usize * 4).next_multiple_of(ALIGNMENT);
        Self {
            width,
            height,
            many: make(COLOR, SAMPLES, target).create_view(&view),
            depth: make(DEPTH, SAMPLES, target).create_view(&view),
            flat: make(COLOR, 1, target | TextureUsages::COPY_SRC),
            readback: painter.device.create_buffer(&BufferDescriptor {
                label: None,
                size: line as u64 * u64::from(height),
                usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            is_fresh: true,
        }
    }

    fn pass(&self, encoder: &mut CommandEncoder, color: LoadOp<Color>, depth: LoadOp<f32>) -> RenderPass<'static> {
        let flat = self.flat.create_view(&TextureViewDescriptor::default());
        let pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &self.many,
                depth_slice: None,
                resolve_target: Some(&flat),
                ops: Operations {
                    load: color,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: &self.depth,
                depth_ops: Some(Operations {
                    load: depth,
                    store: StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.forget_lifetime()
    }

    fn limit(&self, area: Area) -> Option<(u32, u32, u32, u32)> {
        let (width, height) = (i64::from(self.width), i64::from(self.height));
        let left = i64::from(area.x).clamp(0, width);
        let right = (i64::from(area.x) + i64::from(area.width)).clamp(left, width);
        let bottom = (height - i64::from(area.y)).clamp(0, height);
        let top = (height - i64::from(area.y) - i64::from(area.height)).clamp(0, bottom);
        let sides = [left, top, right - left, bottom - top].map(|v| v as u32);
        (sides[2] > 0 && sides[3] > 0).then_some((sides[0], sides[1], sides[2], sides[3]))
    }

    fn draw(&self, pass: &mut RenderPass<'static>, step: &Step) {
        let whole = (0, 0, self.width, self.height);
        let Some((x, y, width, height)) = step.scissor.map_or(Some(whole), |s| self.limit(s)) else {
            return;
        };
        let view = step.view;
        if view.width <= 0 || view.height <= 0 {
            return;
        }
        let top = self.height as f32 - view.y as f32 - view.height as f32;
        let (near, far) = step.depth_range;
        pass.set_pipeline(&step.pipeline);
        pass.set_bind_group(0, &step.group, &[]);
        pass.set_scissor_rect(x, y, width, height);
        pass.set_viewport(view.x as f32, top, view.width as f32, view.height as f32, near, far);
        pass.set_blend_constant(color_of(step.blend_color));
        for (slot, (buffer, offset)) in step.buffers.iter().zip(&step.offsets).enumerate() {
            pass.set_vertex_buffer(slot as u32, buffer.slice(*offset..));
        }
        match &step.order {
            Some(order) => {
                pass.set_index_buffer(order.slice(..), IndexFormat::Uint32);
                pass.draw_indexed(step.range.clone(), 0, 0..1);
            }
            None => pass.draw(step.range.clone(), 0..1),
        }
    }
}

fn bytes_of(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn buffer_with(painter: &Painter, words: &[u32], usage: BufferUsages) -> wgpu::Buffer {
    let bytes = bytes_of(words);
    let buffer = painter.device.create_buffer(&BufferDescriptor {
        label: None,
        size: bytes.len().max(SLOT) as u64,
        usage: usage | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    painter.queue.write_buffer(&buffer, 0, &bytes);
    buffer
}

impl Stage {
    fn begin(&mut self, painter: &Painter, width: u32, height: u32) {
        let most = painter.device.limits().max_texture_dimension_2d;
        let (width, height) = (width.clamp(1, most), height.clamp(1, most));
        let is_same = self
            .canvas
            .as_ref()
            .is_some_and(|c| (c.width, c.height) == (width, height));
        match self.canvas.as_mut().filter(|_| is_same) {
            Some(canvas) => canvas.is_fresh |= !self.keeps,
            None => self.canvas = Some(Canvas::new(painter, width, height)),
        }
    }

    fn add_texture(&mut self, painter: &Painter, id: u32, size: (u32, u32), mut pixels: Vec<u32>, look: &Surface) {
        let (width, height) = size;
        let layers = if look.is_cube { CUBE_FACES } else { 1 };
        let most = painter.device.limits().max_texture_dimension_2d;
        let is_wrong = width == 0 || height == 0 || width.max(height) > most || look.is_cube && width != height;
        if is_wrong || pixels.len() != width as usize * height as usize * layers as usize {
            return;
        }
        let levels = match look.mips {
            Mips::Off => 1,
            _ => width.max(height).ilog2() + 1,
        };
        let texture = painter.device.create_texture(&TextureDescriptor {
            label: None,
            size: Extent3d {
                width,
                height,
                depth_or_array_layers: layers,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: COLOR,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let (mut wide, mut tall) = size;
        for level in 0..levels {
            if level > 0 {
                pixels = halved(&pixels, (wide as usize, tall as usize));
                (wide, tall) = ((wide / 2).max(1), (tall / 2).max(1));
            }
            let lines = TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(wide * 4),
                rows_per_image: Some(tall),
            };
            let target = TexelCopyTextureInfo {
                mip_level: level,
                ..texture.as_image_copy()
            };
            let part = Extent3d {
                width: wide,
                height: tall,
                depth_or_array_layers: layers,
            };
            painter.queue.write_texture(target, &bytes_of(&pixels), lines, part);
        }
        let sampler = painter.device.create_sampler(&SamplerDescriptor {
            address_mode_u: address(look.wraps.0),
            address_mode_v: address(look.wraps.1),
            mag_filter: filter(look.smooth.0),
            min_filter: filter(look.smooth.1),
            mipmap_filter: match look.mips {
                Mips::Smooth => MipmapFilterMode::Linear,
                _ => MipmapFilterMode::Nearest,
            },
            ..SamplerDescriptor::default()
        });
        let view = texture.create_view(&TextureViewDescriptor {
            dimension: Some(shape_of(look.is_cube)),
            ..TextureViewDescriptor::default()
        });
        let is_cube = look.is_cube;
        self.textures.insert(id, Picked { is_cube, view, sampler });
    }

    fn wipe(
        &mut self,
        painter: &Painter,
        color: Option<[f32; 4]>,
        depth: Option<f32>,
        area: Option<Area>,
        channels: u8,
    ) -> Option<Work> {
        let canvas = self.canvas.as_ref()?;
        let program = self.wipe.get_or_insert_with(|| {
            let code = Code {
                text: WIPE.into(),
                slots: 2,
                samplers: 0,
                cubes: 0,
            };
            Program::new(painter, &code)
        });
        let shape = Shape {
            blend: None,
            channels: if color.is_some() { channels } else { 0 },
            culls: None,
            depth: depth.map(|_| 7),
            writes_depth: true,
            has_lines: false,
            streams: Vec::new(),
        };
        let pipeline = program.pipeline(painter, shape);
        let mut words = color.unwrap_or_default().map(f32::to_bits).to_vec();
        words.extend([depth.unwrap_or(0.0).to_bits(), 0, 0, 0]);
        let buffer = buffer_with(painter, &words, BufferUsages::UNIFORM);
        let group = painter.device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &program.layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        Some(Work::Draw(Box::new(Step {
            pipeline,
            group,
            buffers: Vec::new(),
            offsets: Vec::new(),
            order: None,
            range: 0..3,
            view: Area {
                x: 0,
                y: 0,
                width: canvas.width as i32,
                height: canvas.height as i32,
            },
            depth_range: (0.0, 1.0),
            scissor: area,
            blend_color: [0.0; 4],
        })))
    }

    fn step(
        &mut self,
        painter: &Painter,
        program: u32,
        streams: &[Stream],
        order: Option<u32>,
        range: std::ops::Range<u32>,
        has_lines: bool,
        (uniforms, offset): (&wgpu::Buffer, usize),
        textures: &[u32],
        look: &Look,
    ) -> Option<Work> {
        let program = self.programs.get_mut(&program)?;
        let shape = Shape {
            blend: look.blend,
            channels: look.channels,
            culls: look.culls,
            depth: look.depth,
            writes_depth: look.writes_depth,
            has_lines,
            streams: streams.iter().map(|s| (s.location, s.stride, s.size)).collect(),
        };
        let pipeline = program.pipeline(painter, shape);
        let buffers: Option<Vec<wgpu::Buffer>> = streams.iter().map(|s| self.buffers.get(&s.buffer).cloned()).collect();
        let buffers = buffers?;
        let offsets: Vec<u64> = streams.iter().map(|s| u64::from(s.offset)).collect();
        if buffers.iter().zip(&offsets).any(|(b, offset)| *offset >= b.size()) {
            return None;
        }
        let order = match order {
            Some(order) => Some(self.buffers.get(&order)?.clone()),
            None => None,
        };
        let mut entries = vec![BindGroupEntry {
            binding: 0,
            resource: BindingResource::Buffer(BufferBinding {
                buffer: uniforms,
                offset: offset as u64,
                size: std::num::NonZeroU64::new(u64::from(program.slots) * SLOT as u64),
            }),
        }];
        if textures.len() < program.samplers as usize {
            return None;
        }
        for (i, id) in textures.iter().take(program.samplers as usize).enumerate() {
            let is_cube = program.cubes >> i & 1 == 1;
            let picked = self.textures.get(id).filter(|p| p.is_cube == is_cube)?;
            entries.push(BindGroupEntry {
                binding: 1 + 2 * i as u32,
                resource: BindingResource::TextureView(&picked.view),
            });
            entries.push(BindGroupEntry {
                binding: 2 + 2 * i as u32,
                resource: BindingResource::Sampler(&picked.sampler),
            });
        }
        let group = painter.device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &program.layout,
            entries: &entries,
        });
        Some(Work::Draw(Box::new(Step {
            pipeline,
            group,
            buffers,
            offsets,
            order,
            range,
            view: look.view,
            depth_range: look.depth_range,
            scissor: look.scissor,
            blend_color: look.blend_color,
        })))
    }

    pub fn run(&mut self, painter: &Painter, acts: Vec<Act>) {
        let mut words: Vec<u32> = Vec::new();
        for act in &acts {
            if let Act::Draw { uniforms, .. } = act {
                words.resize(words.len().next_multiple_of(ALIGNMENT / 4), 0);
                words.extend(uniforms);
            }
        }
        let shared = buffer_with(painter, &words, BufferUsages::UNIFORM);
        let mut used = 0;
        let mut works = Vec::new();
        for act in acts {
            match act {
                Act::Begin {
                    width,
                    height,
                    keeps,
                    is_opaque,
                } => {
                    (self.keeps, self.is_opaque) = (keeps, is_opaque);
                    self.begin(painter, width, height);
                }
                Act::Buffer { id, words } => {
                    let usage = BufferUsages::VERTEX | BufferUsages::INDEX;
                    self.buffers.insert(id, buffer_with(painter, &words, usage));
                }
                Act::Texture {
                    id,
                    width,
                    height,
                    pixels,
                    wraps,
                    smooth,
                    mips,
                    is_cube,
                } => {
                    let look = Surface {
                        wraps,
                        smooth,
                        mips,
                        is_cube,
                    };
                    self.add_texture(painter, id, (width, height), pixels, &look);
                }
                Act::Program { id, code } => {
                    self.programs.insert(id, Program::new(painter, &code));
                }
                Act::Forget { id } => {
                    self.buffers.remove(&id);
                    self.textures.remove(&id);
                    self.programs.remove(&id);
                }
                Act::Clear {
                    color,
                    depth,
                    area,
                    channels,
                } => works.extend(match area.is_none() && channels == 15 {
                    true => Some(Work::Clear(color, depth)),
                    false => self.wipe(painter, color, depth, area, channels),
                }),
                Act::Draw {
                    program,
                    streams,
                    order,
                    first,
                    count,
                    has_lines,
                    uniforms,
                    textures,
                    look,
                } => {
                    let offset = used;
                    used = (used + uniforms.len() * 4).next_multiple_of(ALIGNMENT);
                    let range = first..first.saturating_add(count);
                    let place = (&shared, offset);
                    works.extend(self.step(
                        painter, program, &streams, order, range, has_lines, place, &textures, &look,
                    ));
                }
            }
        }
        self.submit(painter, &works);
    }

    fn submit(&mut self, painter: &Painter, works: &[Work]) {
        let Some(canvas) = &mut self.canvas else {
            return;
        };
        let is_fresh = std::mem::take(&mut canvas.is_fresh);
        let mut color = if is_fresh {
            LoadOp::Clear(Color::TRANSPARENT)
        } else {
            LoadOp::Load
        };
        let mut depth = if is_fresh { LoadOp::Clear(1.0) } else { LoadOp::Load };
        let mut encoder = painter.device.create_command_encoder(&Default::default());
        let mut pass: Option<RenderPass<'static>> = None;
        for work in works {
            match work {
                Work::Clear(new_color, new_depth) => {
                    if pass.take().is_some() {
                        (color, depth) = (LoadOp::Load, LoadOp::Load);
                    }
                    if let Some(new) = new_color {
                        color = LoadOp::Clear(color_of(*new));
                    }
                    if let Some(new) = new_depth {
                        depth = LoadOp::Clear(*new);
                    }
                }
                Work::Draw(step) => {
                    let pass = pass.get_or_insert_with(|| canvas.pass(&mut encoder, color, depth));
                    canvas.draw(pass, step);
                }
            }
        }
        if pass.is_none() {
            pass = Some(canvas.pass(&mut encoder, color, depth));
        }
        drop(pass);
        painter.queue.submit([encoder.finish()]);
    }

    pub fn picture(&self, painter: &Painter) -> io::Result<Option<Picture>> {
        let Some(canvas) = &self.canvas else {
            return Ok(None);
        };
        let line = (canvas.width as usize * 4).next_multiple_of(ALIGNMENT);
        let mut encoder = painter.device.create_command_encoder(&Default::default());
        let target = TexelCopyBufferInfo {
            buffer: &canvas.readback,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(line as u32),
                rows_per_image: None,
            },
        };
        encoder.copy_texture_to_buffer(
            canvas.flat.as_image_copy(),
            target,
            size_of(canvas.width, canvas.height),
        );
        let index = painter.queue.submit([encoder.finish()]);
        canvas.readback.map_async(MapMode::Read, .., |_| {});
        let wait = PollType::Wait {
            submission_index: index,
            timeout: Some(MAX_WAIT),
        };
        painter.device.poll(wait).map_err(io::Error::other)?;
        let bytes = canvas.readback.get_mapped_range(..).map_err(io::Error::other)?;
        let mut pixels = Vec::with_capacity(canvas.width as usize * canvas.height as usize);
        for row in bytes.chunks_exact(line) {
            pixels.extend(
                row[..canvas.width as usize * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|[r, g, b, a]| {
                        let a = if self.is_opaque { 255 } else { *a };
                        u32::from_be_bytes([a, (*r).min(a), (*g).min(a), (*b).min(a)])
                    }),
            );
        }
        drop(bytes);
        canvas.readback.unmap();
        Ok(Some(Picture {
            width: canvas.width,
            height: canvas.height,
            is_opaque: self.is_opaque,
            pixels,
        }))
    }
}
