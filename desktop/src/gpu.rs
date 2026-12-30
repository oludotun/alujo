//! One instanced draw per dense region. Rectangles use logical points until upload.
use eframe::{
    egui::{self, Color32, Rect},
    egui_wgpu as backend,
    wgpu::{self, util::DeviceExt},
};
use std::{
    collections::VecDeque,
    sync::{Arc, OnceLock},
};

const SHADER: &str = r#"
struct Out {
    @builtin(position) pos: vec4f,
    @location(0) color: vec4f,
}
@vertex fn vs(@location(0) bounds:vec4f, @location(1) tint:vec4f, @builtin(vertex_index) i:u32) -> Out {
    let corner=vec2f(f32(i & 1u), f32(i >> 1u));
    return Out(vec4f(mix(bounds.xy,bounds.zw,corner),0,1),tint);
}
@fragment fn fs(v:Out)->@location(0) vec4f {return v.color;}
"#;

// Cache immutable buffers per renderer. A draw submitted by one viewport
// cannot overwrite a still-pending draw in another. Matching vertex bytes
// include all positions after clipping and all colours. The callback sets
// its own viewport, so identical normalized geometry can be shared safely.
const CACHE_BYTES: usize = 8 * 1024 * 1024;
#[derive(Default)]
struct Geometry {
    recent: VecDeque<(Arc<Vec<u8>>, wgpu::Buffer)>,
    used: usize,
}
impl Geometry {
    fn upload(&mut self, device: &wgpu::Device, vertices: &Arc<Vec<u8>>) -> wgpu::Buffer {
        if let Some(index) = self.recent.iter().position(|(blob, _)| blob == vertices) {
            let hit = self.recent.remove(index).unwrap();
            let buffer = hit.1.clone();
            self.recent.push_front(hit);
            return buffer;
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Alujo geometry"),
            contents: vertices,
            usage: wgpu::BufferUsages::VERTEX,
        });
        if vertices.capacity() <= CACHE_BYTES {
            self.used += vertices.capacity();
            self.recent.push_front((vertices.clone(), buffer.clone()));
            while self.used > CACHE_BYTES || self.recent.len() > 24 {
                self.used -= self.recent.pop_back().unwrap().0.capacity();
            }
        }
        buffer
    }
}
struct Pipeline(wgpu::RenderPipeline, Geometry);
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
        .insert(Pipeline(pipeline, Geometry::default()));
}
struct Batch {
    data: Arc<Vec<u8>>,
    buffer: OnceLock<wgpu::Buffer>,
}
impl backend::CallbackTrait for Batch {
    fn prepare(
        &self,
        device: &wgpu::Device,
        _: &wgpu::Queue,
        _: &backend::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut backend::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(p) = resources.get_mut::<Pipeline>() {
            self.buffer.get_or_init(|| p.1.upload(device, &self.data));
        }
        Vec::new()
    }
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &backend::CallbackResources,
    ) {
        if let (Some(p), Some(buffer)) = (resources.get::<Pipeline>(), self.buffer.get()) {
            pass.set_pipeline(&p.0);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..4, 0..(self.data.len() / 20) as u32);
        }
    }
}
pub fn rects(ui: &egui::Ui, area: Rect, rects: Vec<(Rect, Color32)>) {
    let area = area.intersect(ui.clip_rect());
    if !area.is_positive() {
        return;
    }
    let mut data = Vec::with_capacity(rects.len() * 20);
    for (r, c) in rects {
        let r = r.intersect(area);
        if !r.is_positive() {
            continue;
        }
        for p in [r.min, r.max] {
            let v = (p - area.min) / area.size();
            data.extend_from_slice(&(v.x * 2. - 1.).to_le_bytes());
            data.extend_from_slice(&(1. - v.y * 2.).to_le_bytes());
        }
        data.extend_from_slice(&c.to_array());
    }
    if !data.is_empty() {
        ui.painter().add(backend::Callback::new_paint_callback(
            area,
            Batch {
                data: Arc::new(data),
                buffer: OnceLock::new(),
            },
        ));
    }
}

#[test]
#[ignore = "needs a wgpu adapter"]
fn unchanged_geometry_reuses_exact_vertex_buffer() {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, _queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let mut geometry = Geometry::default();
    let layer = |n| Arc::new(vec![n; 20 * 10_000]);
    let a = geometry.upload(&device, &layer(1));
    let b = geometry.upload(&device, &layer(2));
    assert_ne!(a, b);
    // A freshly built Vec with identical packed geometry is a cache hit,
    // including after drawing a different layer in a second viewport.
    assert_eq!(a, geometry.upload(&device, &layer(1)));
    let mut altered = layer(1);
    *Arc::make_mut(&mut altered).last_mut().unwrap() = 255;
    assert_ne!(a, geometry.upload(&device, &altered));
    assert_eq!(3, geometry.recent.len());
    for i in 3..50 {
        geometry.upload(&device, &layer(i));
    }
    assert_eq!(24, geometry.recent.len());
    assert!(geometry.used <= CACHE_BYTES);
    assert_ne!(a, geometry.upload(&device, &layer(1)));
    assert_eq!(a.size(), 200_000);
}
