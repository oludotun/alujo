//! Persistent world-space rectangles. Each layer packs its instances once,
//! then uses a transform uniform or a compact row texture for dense grids.
mod scene;
use eframe::{
    egui::{self, Color32, Pos2, Rect, Vec2},
    egui_wgpu as backend,
    wgpu::{self, util::DeviceExt},
};
pub(crate) use scene::{Cached, Scene};
use std::sync::{Arc, OnceLock};

const SHADER: &str = r#"
struct Transform {
    origin_scale: vec4f,
    adjust_min: vec4f,
    clip_scale: vec4f,
}
@group(0) @binding(0) var<uniform> tr: Transform;
struct Out {
    @builtin(position) pos: vec4f,
    @location(0) color: vec4f,
}
@vertex fn vs(@location(0) bounds:vec4f, @location(1) tint:vec4f, @builtin(vertex_index) i:u32) -> Out {
    let corner=vec2f(f32(i & 1u), f32(i >> 1u));
    let origin=tr.origin_scale.xy+bounds.xy*tr.origin_scale.zw;
    let size=max((bounds.zw-bounds.xy)*tr.origin_scale.zw+tr.adjust_min.xy,tr.adjust_min.zw);
    let clip=(origin+corner*size)*tr.clip_scale.xy+vec2f(-1.,1.);
    return Out(vec4f(clip,0,1),tint);
}
@fragment fn fs(v:Out)->@location(0) vec4f {return v.color;}
"#;

struct Uniform {
    buffer: wgpu::Buffer,
    bind: wgpu::BindGroup,
}
struct Pipeline(wgpu::RenderPipeline, Vec<Arc<Uniform>>);
impl Pipeline {
    // Never overwrite a transform still referenced by a callback in this
    // frame or a child viewport. Queue writes are ordered after prior submits.
    fn uniform(&mut self, device: &wgpu::Device) -> Arc<Uniform> {
        if let Some(slot) = self.1.iter().find(|slot| Arc::strong_count(slot) == 1) {
            return slot.clone();
        }
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Alujo viewport transform"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.0.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        let slot = Arc::new(Uniform { buffer, bind });
        self.1.push(slot.clone());
        slot
    }
}
pub fn init(state: &backend::RenderState) {
    use wgpu::*;
    let device = &state.device;
    let shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some("Alujo tracks"),
        source: ShaderSource::Wgsl(SHADER.into()),
    });
    let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("Alujo clip, meter and note instances"),
        layout: None,
        vertex: VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(VertexBufferLayout {
                array_stride: 20,
                step_mode: VertexStepMode::Instance,
                attributes: &vertex_attr_array![0=>Float32x4,1=>Unorm8x4],
            })],
        },
        fragment: Some(FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(ColorTargetState {
                format: state.target_format,
                blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: ColorWrites::ALL,
            })],
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    state
        .renderer
        .write()
        .callback_resources
        .insert(Pipeline(pipeline, Vec::new()));
}

struct Instances {
    bytes: Vec<u8>,
    buffer: OnceLock<wgpu::Buffer>,
}
#[derive(Clone)]
pub struct Layer(Arc<Instances>);
impl Layer {
    pub fn new(rects: Vec<(Rect, Color32)>) -> Self {
        let mut bytes = Vec::with_capacity(rects.len() * 20);
        for (r, c) in rects {
            for x in [r.min.x, r.min.y, r.max.x, r.max.y] {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
            bytes.extend_from_slice(&c.to_array());
        }
        Self(Arc::new(Instances {
            bytes,
            buffer: OnceLock::new(),
        }))
    }
    fn upload(&self, device: &wgpu::Device) -> &wgpu::Buffer {
        self.0.buffer.get_or_init(|| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Alujo world-space instances"),
                contents: &self.0.bytes,
                usage: wgpu::BufferUsages::VERTEX,
            })
        })
    }
    fn transform(area: Rect, origin: Pos2, scale: Vec2, style: [f32; 4]) -> [u8; 48] {
        let rel = origin - area.min;
        let floats = [
            rel.x,
            rel.y,
            scale.x,
            scale.y,
            style[0],
            style[1],
            style[2],
            style[3],
            2. / area.width(),
            -2. / area.height(),
            0.,
            0.,
        ];
        let mut bytes = [0; 48];
        for (dest, v) in bytes.chunks_exact_mut(4).zip(floats) {
            dest.copy_from_slice(&v.to_le_bytes());
        }
        bytes
    }
    /// Style specifies additional width/height and minimum width/height,
    /// all in screen points. The viewport clips partial notes without changing bytes.
    pub fn draw(&self, ui: &egui::Ui, area: Rect, origin: Pos2, scale: Vec2, style: [f32; 4]) {
        let area = area.intersect(ui.clip_rect());
        if !area.is_positive() || self.0.bytes.is_empty() {
            return;
        }
        ui.painter().add(backend::Callback::new_paint_callback(
            area,
            Batch {
                layer: self.clone(),
                transform: Self::transform(area, origin, scale, style),
                uniform: OnceLock::new(),
            },
        ));
    }
}
struct Batch {
    layer: Layer,
    transform: [u8; 48],
    uniform: OnceLock<Arc<Uniform>>,
}
impl backend::CallbackTrait for Batch {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &backend::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut backend::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(p) = resources.get_mut::<Pipeline>() {
            self.layer.upload(device);
            let uniform = self.uniform.get_or_init(|| p.uniform(device));
            queue.write_buffer(&uniform.buffer, 0, &self.transform);
        }
        Vec::new()
    }
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &backend::CallbackResources,
    ) {
        if let (Some(p), Some(buffer), Some(uniform)) = (
            resources.get::<Pipeline>(),
            self.layer.0.buffer.get(),
            self.uniform.get(),
        ) {
            pass.set_pipeline(&p.0);
            pass.set_bind_group(0, &uniform.bind, &[]);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..4, 0..(self.layer.0.bytes.len() / 20) as u32);
        }
    }
}

/// Small, transient controls and meters share egui's streaming mesh. Large
/// note, pattern and waveform layers retain their own persistent buffers.
pub fn rects(ui: &egui::Ui, area: Rect, rects: Vec<(Rect, Color32)>) {
    if rects.is_empty() {
        return;
    }
    let mut mesh = egui::Mesh::default();
    for (rect, color) in rects {
        let clipped = rect.intersect(area);
        if clipped.is_positive() {
            mesh.add_colored_rect(clipped, color);
        }
    }
    if !mesh.is_empty() {
        ui.painter_at(area).add(mesh);
    }
}

#[test]
#[ignore = "needs a wgpu adapter"]
fn unchanged_geometry_reuses_exact_vertex_buffer() {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, _queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let r = Rect::from_min_size(Pos2::ZERO, Vec2::new(10., 20.));
    let layer = Layer::new(vec![(r, Color32::WHITE); 10000]);
    let original = layer.upload(&device);
    assert_eq!(original.size(), 200_000);
    for step in 1..120 {
        let view = Layer::transform(
            r,
            Pos2::new(step as f32, -1.),
            Vec2::splat(step as f32),
            [0.; 4],
        );
        assert_ne!(
            view,
            Layer::transform(r, Pos2::ZERO, Vec2::splat(1.), [0.; 4])
        );
        assert_eq!(*original, *layer.clone().upload(&device));
    }
    assert_ne!(
        *original,
        *Layer::new(vec![(r, Color32::RED); 10000]).upload(&device)
    );
}
