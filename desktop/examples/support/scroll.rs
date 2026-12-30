//! Offscreen stress view for the desktop renderer and 50-track audio soak.
//! It exercises the production instancing code, not the full window manager.
use alujo_desktop::gpu;
use eframe::{
    egui::{self, Color32, Rect, pos2, vec2},
    egui_wgpu::{RenderState, Renderer, ScreenDescriptor},
    wgpu::*,
};
use std::{sync::Arc, time::Instant};

pub struct Scroll {
    state: RenderState,
    ctx: egui::Context,
    view: TextureView,
    pub times: Vec<u64>,
}
impl Scroll {
    pub fn new() -> Self {
        let instance = Instance::default();
        let available_adapters = pollster::block_on(instance.enumerate_adapters(Backends::all()));
        let adapter = available_adapters
            .iter()
            .find(|a| a.get_info().device_type == DeviceType::IntegratedGpu)
            .or_else(|| available_adapters.first())
            .expect("No GPU available")
            .clone();
        let info = adapter.get_info();
        eprintln!(
            "Offscreen GPU {} {:?} {:?}",
            info.name, info.device_type, info.backend
        );
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let target_format = TextureFormat::Rgba8Unorm;
        let target = device.create_texture(&TextureDescriptor {
            label: None,
            size: Extent3d {
                width: 1280,
                height: 800,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: target_format,
            usage: TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let renderer = Arc::new(egui::epaint::mutex::RwLock::new(Renderer::new(
            &device,
            target_format,
            Default::default(),
        )));
        let state = RenderState {
            adapter,
            available_adapters,
            instance,
            device,
            queue,
            target_format,
            renderer,
        };
        gpu::init(&state);
        let mut s = Self {
            state,
            ctx: egui::Context::default(),
            view,
            times: Vec::new(),
        };
        for _ in 0..12 {
            s.draw()
        }
        s.times.clear();
        s
    }
    pub fn draw(&mut self) {
        let started = Instant::now();
        let state = &self.state;
        let t = (self.times.len() % 3600) as f32 / 60.;
        let scroll = 120. * (1. + t.sin());
        let zoom = 1.25 + 0.25 * (0.7 * t).sin();
        let area = Rect::from_min_size(pos2(0., 0.), vec2(1280., 800.));
        let input = egui::RawInput {
            screen_rect: Some(area),
            ..Default::default()
        };
        let output = self.ctx.run_ui(input, |ui| {
            let mut shapes = Vec::with_capacity(12050);
            let mut add =
                |x, y, w, h, c| shapes.push((Rect::from_min_size(pos2(x, y), vec2(w, h)), c));
            for track in 0..50 {
                let y = 32. + track as f32 * 8.;
                add(
                    4.,
                    y,
                    (t * 60. + track as f32 * 7.) % 90.,
                    6.,
                    Color32::LIGHT_GREEN,
                );
                for j in 0..40 {
                    let x = 96. + j as f32 * 29.5 * zoom - scroll;
                    add(x, y, 28. * zoom, 6., Color32::LIGHT_BLUE);
                }
            }
            for j in 0..10000 {
                let x = 96. + (j % 125) as f32 * 9.45 * zoom - scroll;
                let y = 470. + ((j / 125 + j * 17) % 80) as f32 * 4.;
                add(x, y, 7. * zoom, 3., Color32::GOLD);
            }
            gpu::rects(ui, area, shapes);
            ui.label("Alujo   /   50 tracks     ·     2,000 clips     ·     10,000 notes");
        });
        let jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        let mut renderer = state.renderer.write();
        for (id, deltas) in &output.textures_delta.set {
            for d in deltas {
                renderer.update_texture(&state.device, &state.queue, *id, d);
            }
        }
        let mut enc = state.device.create_command_encoder(&Default::default());
        let screen = ScreenDescriptor {
            size_in_pixels: [1280, 800],
            pixels_per_point: 1.,
        };
        let extra = renderer.update_buffers(&state.device, &state.queue, &mut enc, &jobs, &screen);
        let pass = enc.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &self.view,
                resolve_target: None,
                depth_slice: None,
                ops: Operations {
                    load: LoadOp::Clear(Color::BLACK),
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
        state.queue.submit(extra.into_iter().chain([enc.finish()]));
        for id in &output.textures_delta.free {
            renderer.free_texture(id);
        }
        state.device.poll(PollType::wait_indefinitely()).unwrap();
        self.times.push(started.elapsed().as_micros() as u64);
    }
    pub fn p99(&self) -> u64 {
        let mut times = self.times.clone();
        let k = (times.len() * 99).div_ceil(100).saturating_sub(1);
        *times.select_nth_unstable(k).1
    }
}
