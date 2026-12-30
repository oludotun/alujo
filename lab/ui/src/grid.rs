use super::*;
pub struct Grid {
    pipeline: RenderPipeline,
    data: Buffer,
    bindings: BindGroup,
}
impl Grid {
    pub fn new(device: &Device) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("timeline and piano roll"),
            source: ShaderSource::Wgsl(include_str!("grid.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                targets: &[Some(FORMAT.into())],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let data = device.create_buffer(&BufferDescriptor {
            label: None,
            size: 16,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bindings = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[BindGroupEntry {
                binding: 0,
                resource: data.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            data,
            bindings,
        }
    }
    pub fn render(&self, queue: &Queue, pass: &mut RenderPass<'_>, f: &Frame, scale: f32) {
        let mut bytes = [0; 16];
        bytes[..4].copy_from_slice(&f.zoom.to_le_bytes());
        bytes[4..8].copy_from_slice(&f.scroll.to_le_bytes());
        queue.write_buffer(&self.data, 0, &bytes);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bindings, &[]);
        let px = |n: u32| (n as f32 * scale) as u32;
        pass.set_scissor_rect(px(96), px(32), px(W - 96), px(H - 32));
        pass.draw(0..6, 0..12000);
        pass.set_scissor_rect(0, 0, px(W), px(H));
    }
}
