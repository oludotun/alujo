//! ZBook P2-11 check. Run separately from ordinary, display-free CI.
use alujo_desktop::{gpu, piano::Piano};
use alujo_studio::model::{Clip, Content, Note, Project, Track};
use alujo_time::PPQ;
use eframe::{
    egui::{self, Color32, Pos2, Rect, vec2},
    egui_wgpu,
    wgpu::*,
};
use std::time::{Duration, Instant};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
const MINT: Color32 = Color32::from_rgb(106, 227, 191);

fn project() -> Project {
    let mut p = Project::default();
    p.tracks.insert("trk_keys".into(), Track::default());
    let notes = (0..10000)
        .map(|i| {
            let n = Note {
                key: 48 + (i % 20) as u8,
                at: i / 20 * PPQ / 8,
                length: PPQ / 8,
                velocity: 0.4 + 0.06 * (i % 10) as f64,
                ..Default::default()
            };
            (format!("not_{i}"), n)
        })
        .collect();
    p.contents.insert(
        "cnt_keys".into(),
        Content {
            notes,
            ..Default::default()
        },
    );
    p.clips.insert(
        "clp_keys".into(),
        Clip {
            track: "trk_keys".into(),
            content: "cnt_keys".into(),
            length: 64 * PPQ,
            ..Default::default()
        },
    );
    p.validate().unwrap();
    p
}

fn verify(state: &egui_wgpu::RenderState, target: &Texture) {
    let bytes = state.device.create_buffer(&BufferDescriptor {
        label: Some("offscreen readback"),
        size: u64::from(WIDTH * HEIGHT * 4),
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut cmd = state.device.create_command_encoder(&Default::default());
    cmd.copy_texture_to_buffer(
        target.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &bytes,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WIDTH * 4),
                rows_per_image: Some(HEIGHT),
            },
        },
        target.size(),
    );
    state.queue.submit([cmd.finish()]);
    let slice = bytes.slice(..);
    slice.map_async(MapMode::Read, |r| r.unwrap());
    state.device.poll(PollType::wait_indefinitely()).unwrap();
    let pixels = slice.get_mapped_range().unwrap();
    if let Some(file) = std::env::var_os("ALUJO_PIANO_PNG") {
        let mut enc = png::Encoder::new(std::fs::File::create_new(file).unwrap(), WIDTH, HEIGHT);
        enc.set_color(png::ColorType::Rgba);
        enc.write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
    let painted = pixels
        .chunks_exact(4)
        .filter(|p| *p == MINT.to_array())
        .count();
    assert!(
        painted >= 90_000,
        "Missing GPU note instances, found {painted} mint pixels"
    );
}

#[test]
#[ignore = "requires an integrated GPU and an idle window for timing"]
fn notes_to_gpu_completion() {
    let p = project();
    let instance = Instance::default();
    let available_adapters = pollster::block_on(instance.enumerate_adapters(Backends::all()));
    let adapter = available_adapters
        .iter()
        .find(|a| a.get_info().device_type == DeviceType::IntegratedGpu)
        .expect("No integrated GPU found")
        .clone();
    let info = adapter.get_info();
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let target = device.create_texture(&TextureDescriptor {
        label: Some("P2-11"),
        size: Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let renderer = egui_wgpu::Renderer::new(&device, FORMAT, Default::default());
    let state = egui_wgpu::RenderState {
        adapter,
        available_adapters,
        instance,
        device,
        queue,
        target_format: FORMAT,
        renderer: std::sync::Arc::new(egui::mutex::RwLock::new(renderer)),
    };
    gpu::init(&state);
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [WIDTH, HEIGHT],
        pixels_per_point: 1.,
    };
    let view = target.create_view(&Default::default());
    let ctx = egui::Context::default();
    let mut roll = Piano::default();
    let scroll = std::env::var_os("ALUJO_PIANO_SCROLL").is_some();
    let mut draw = |index: usize| {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(WIDTH as f32, HEIGHT as f32),
            )),
            ..Default::default()
        };
        if scroll {
            let dir = if index % 240 < 120 { 1. } else { -1. };
            input.events.extend([
                egui::Event::PointerMoved(egui::pos2(640., 400.)),
                egui::Event::Zoom(1.0 + 0.008 * dir),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Trackpad,
                    delta: vec2(-4. * dir, 0.),
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let tick = (index as i64 * PPQ / 30) % (64 * PPQ);
                roll.sync(0, tick, true);
                roll.show(ui, &p, "clp_keys", MINT, tick);
            });
        });
        let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
        let mut renderer = state.renderer.write();
        let device = &state.device;
        let queue = &state.queue;
        for (id, deltas) in &output.textures_delta.set {
            for delta in deltas {
                renderer.update_texture(device, queue, *id, delta);
            }
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        let extra = renderer.update_buffers(device, queue, &mut encoder, &jobs, &screen);
        let pass = encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &view,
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
        queue.submit(extra.into_iter().chain([encoder.finish()]));
        for id in &output.textures_delta.free {
            renderer.free_texture(id);
        }
        device.poll(PollType::wait_indefinitely()).unwrap();
    };
    for i in 0..12 {
        draw(i);
    }
    verify(&state, &target);
    let duration = Duration::from_secs(
        std::env::var("ALUJO_PIANO_SECONDS").map_or(300, |s| s.parse::<u64>().unwrap().max(1)),
    );
    println!(
        "Piano roll 10,000 notes {WIDTH}x{HEIGHT}, {} {:?}, {} s",
        info.name,
        info.backend,
        duration.as_secs()
    );
    let mut times = vec![];
    let start = Instant::now();
    let step = Duration::from_secs_f64(1. / 60.);
    let mut next = start;
    while start.elapsed() < duration {
        let before = Instant::now();
        draw(times.len());
        times.push(before.elapsed().as_micros());
        next += step;
        if next < Instant::now() {
            next = Instant::now()
        } else {
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
    }
    times.sort_unstable();
    let p99 = times[times.len() * 99 / 100];
    println!(
        "{} frames, median {} us, p99 {p99} us, maximum {} us",
        times.len(),
        times[times.len() / 2],
        times.last().unwrap()
    );
    assert!(p99 < 8000, "P2-11 frame budget missed");
}
