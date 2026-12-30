//! Offscreen experiment. Measure the work submitted for a frame through GPU
//! completion, excluding the timer that paces the next scripted input.
use eframe::wgpu::*;
use slint::{
    ComponentHandle,
    platform::{
        Platform, Renderer as SlintRenderer, WindowAdapter, femtovg_renderer::FemtoVGWGPURenderer,
    },
};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

const W: u32 = 1280;
const H: u32 = 800;
const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
struct Gpu {
    scale: f32,
    instance: Instance,
    device: Device,
    queue: Queue,
    target: Texture,
}
impl Gpu {
    fn new(kind: &str, scale: f32) -> Self {
        let instance = Instance::default();
        let adapters = pollster::block_on(instance.enumerate_adapters(Backends::all()));
        let adapter = adapters
            .into_iter()
            .find(|a| format!("{:?}", a.get_info().device_type).eq_ignore_ascii_case(kind))
            .expect("requested GPU unavailable");
        let info = adapter.get_info();
        println!("{} {:?} {:?}", info.name, info.device_type, info.backend);
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let target = device.create_texture(&TextureDescriptor {
            label: None,
            size: Extent3d {
                width: (W as f32 * scale) as u32,
                height: (H as f32 * scale) as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::COPY_SRC
                | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        Self {
            scale,
            instance,
            device,
            queue,
            target,
        }
    }
}
impl Gpu {
    // Read back one frame before timing. All widths have 256-byte aligned rows.
    fn capture(&self, path: &str) {
        let (w, h) = (self.target.width(), self.target.height());
        let buf = self.device.create_buffer(&BufferDescriptor {
            label: None,
            size: (w * h * 4) as u64,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut cmd = self.device.create_command_encoder(&Default::default());
        cmd.copy_texture_to_buffer(
            self.target.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &buf,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
            },
            self.target.size(),
        );
        self.queue.submit([cmd.finish()]);
        let slice = buf.slice(..);
        slice.map_async(MapMode::Read, |r| r.unwrap());
        self.device.poll(PollType::wait_indefinitely()).unwrap();
        let bytes = slice.get_mapped_range().unwrap();
        let mut png = png::Encoder::new(std::fs::File::create_new(path).unwrap(), w, h);
        png.set_color(png::ColorType::Rgba);
        png.write_header()
            .unwrap()
            .write_image_data(&bytes)
            .unwrap();
    }
}
struct Frame {
    zoom: f32,
    scroll: f32,
    selection: f32,
    tick: i32,
}
fn script(n: usize) -> Frame {
    let tick = (n % 3600) as i32;
    let t = tick as f32 / 60.;
    Frame {
        zoom: 1.25 + 0.25 * (0.7 * t).sin(),
        scroll: 120. * (1. + t.sin()),
        selection: 50. + 200. * (t * 0.4).cos().abs(),
        tick,
    }
}

slint::slint! {
    #[edition = "1.19"]
    export component Screen inherits Window {
        width:1280px; height:800px; background:#121b28;
        in property<float> zoom;
        in property<float> offset;
        in property<float> selection;
        in property<int> tick;
        Text {x:12px; y:6px; text:"Alujo    /    Arrangement";color:#e0eef8;font-size:14px;}
        for row in 100: Rectangle {
            x:6px;y:32px+row*4px;height:3px;width:mod(root.tick+row*13,100)*0.8px;background:rgb(101,234,192);
            accessible-role:progress-indicator; accessible-label:"Track " + (row+1);
        }
        Rectangle {x:96px;y:32px;width:1184px;height:400px;clip:true;
            for clip in 2000: Rectangle {
                height:3px;width:57px*root.zoom; x:mod(clip,20)*59px*root.zoom - root.offset*1px;
                y:floor(clip/20)*4px;background:#23608c;
                accessible-role:button;accessible-label:"Clip " + clip;
                Path {width:parent.width;height:3px;stroke:#82dcfb;stroke-width:1px;
                    commands:"M0 1L8 0L16 3L24 1L32 2L40 0L48 2L57 1";}
            }
        }
        Text {x:12px; y:443px; text:"Piano roll";color:#e0eef8;font-size:14px;}
        Rectangle {x:96px;y:470px;width:1184px;height:330px;clip:true;
            for note in 10000: Rectangle {
                x:mod(note,125)*9.45px*root.zoom - root.offset*1px;
                y:mod(floor(note/125)+note*17,80)*4px;
                width:7px*root.zoom;height:3px;background:#ffb765;
                accessible-role:button;accessible-label:"Note " + note;
            }
            Rectangle { x:202px; y:48px;width:root.selection*1px;height:109px;background:rgba(85,142,229,0.267); }
        }
    }
}
struct Surface {
    size: slint::PhysicalSize,
    window: slint::Window,
    renderer: FemtoVGWGPURenderer,
}
impl WindowAdapter for Surface {
    fn window(&self) -> &slint::Window {
        &self.window
    }
    fn size(&self) -> slint::PhysicalSize {
        self.size
    }
    fn renderer(&self) -> &dyn SlintRenderer {
        &self.renderer
    }
}
struct PlatformImpl(Rc<Surface>);
impl Platform for PlatformImpl {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}
fn slint_draw(g: &Gpu) -> impl FnMut(Frame) + '_ {
    let renderer =
        FemtoVGWGPURenderer::new(g.instance.clone(), g.device.clone(), g.queue.clone()).unwrap();
    let surface: Rc<Surface> = Rc::new_cyclic(|weak: &std::rc::Weak<Surface>| Surface {
        size: slint::PhysicalSize::new(g.target.width(), g.target.height()),
        window: slint::Window::new(weak.clone()),
        renderer,
    });
    slint::platform::set_platform(Box::new(PlatformImpl(surface.clone()))).unwrap();
    let screen = Screen::new().unwrap();
    screen.show().unwrap();
    screen
        .window()
        .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
            scale_factor: g.scale,
        });
    screen
        .window()
        .dispatch_event(slint::platform::WindowEvent::Resized {
            size: slint::LogicalSize::new(W as f32, H as f32),
        });
    move |f| {
        screen.set_zoom(f.zoom);
        screen.set_offset(f.scroll);
        screen.set_selection(f.selection);
        screen.set_tick(f.tick);
        slint::platform::update_timers_and_animations();
        surface.renderer.render_to_texture(&g.target).unwrap();
    }
}

mod grid;
mod inspect;
fn paint(ui: &mut eframe::egui::Ui, f: &Frame, direct: bool) {
    use eframe::egui::{self, Color32, Rect, pos2, vec2};
    let p = ui.painter();
    for (y, title) in [(6., "Alujo    /    Arrangement"), (443., "Piano roll")] {
        p.text(
            pos2(12., y),
            egui::Align2::LEFT_TOP,
            title,
            egui::FontId::proportional(14.),
            Color32::WHITE,
        );
    }
    for row in 0..100 {
        let w = ((f.tick + row * 13) % 100) as f32 * 0.8;
        p.rect_filled(
            Rect::from_min_size(pos2(6., 32. + row as f32 * 4.), vec2(w, 3.)),
            0.,
            Color32::from_rgb(101, 234, 192),
        );
    }
    let p = p.with_clip_rect(Rect::from_min_max(pos2(96., 32.), pos2(1280., 800.)));
    if !direct {
        for clip in 0..2000 {
            let x = 96. + (clip % 20) as f32 * 59. * f.zoom - f.scroll;
            let y = 32. + (clip / 20) as f32 * 4.;
            p.rect_filled(
                Rect::from_min_size(pos2(x, y), vec2(57. * f.zoom, 3.)),
                0.,
                Color32::from_rgb(35, 96, 140),
            );
            let points = [1., 0., 3., 1., 2., 0., 2., 1.]
                .into_iter()
                .enumerate()
                .map(|(i, h)| pos2(x + i as f32 * 57. / 7. * f.zoom, y + h))
                .collect();
            p.add(egui::Shape::line(
                points,
                egui::Stroke::new(1., Color32::from_rgb(130, 220, 251)),
            ));
        }
        for note in 0..10000 {
            let x = 96. + (note % 125) as f32 * 9.45 * f.zoom - f.scroll;
            let y = 470. + ((note / 125 + note * 17) % 80) as f32 * 4.;
            p.rect_filled(
                Rect::from_min_size(pos2(x, y), vec2(7. * f.zoom, 3.)),
                0.,
                Color32::from_rgb(255, 183, 101),
            );
        }
    }
    p.rect_filled(
        Rect::from_min_size(pos2(298., 518.), vec2(f.selection, 109.)),
        0.,
        Color32::from_rgba_unmultiplied(85, 142, 229, 68),
    );
}

fn egui_draw(g: &Gpu, direct: bool) -> impl FnMut(Frame) + '_ {
    use eframe::{
        egui::{self, Rect, pos2, vec2},
        egui_wgpu,
    };
    let ctx = egui::Context::default();
    let grid = direct.then(|| grid::Grid::new(&g.device));
    let mut renderer = egui_wgpu::Renderer::new(&g.device, FORMAT, Default::default());
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [g.target.width(), g.target.height()],
        pixels_per_point: g.scale,
    };
    move |f| {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(W as f32, H as f32))),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(g.scale);
        let output = ctx.run_ui(input, |ui| paint(ui, &f, direct));
        let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
        for (id, delta) in &output.textures_delta.set {
            for d in delta {
                renderer.update_texture(&g.device, &g.queue, *id, d);
            }
        }
        let mut encoder = g.device.create_command_encoder(&Default::default());
        let extra = renderer.update_buffers(&g.device, &g.queue, &mut encoder, &jobs, &screen);
        let view = g.target.create_view(&Default::default());
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: Operations {
                    load: LoadOp::Clear(Color {
                        r: 0.07,
                        g: 0.106,
                        b: 0.157,
                        a: 1.,
                    }),
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        if let Some(ref grid) = grid {
            grid.render(&g.queue, &mut pass, &f, g.scale);
        }
        renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
        g.queue.submit(extra.into_iter().chain([encoder.finish()]));
        for id in &output.textures_delta.free {
            renderer.free_texture(id);
        }
    }
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.get(2).map(String::as_str) == Some("inspect") {
        return match args[1].as_str() {
            "egui" => inspect::egui_native(),
            "slint" => inspect::slint_native(),
            _ => panic!("egui|slint inspect"),
        };
    }
    assert!(
        args.len() == 4 || args.len() == 6,
        "egui|slint|hybrid IntegratedGpu|DiscreteGpu seconds [scale output.png]"
    );
    let scale = args.get(4).map(|s| s.parse().unwrap()).unwrap_or(1.);
    assert!([1., 1.5, 2.].contains(&scale));
    let g = Gpu::new(&args[2], scale);
    let mut draw: Box<dyn FnMut(Frame)> = match args[1].as_str() {
        "egui" => Box::new(egui_draw(&g, false)),
        "hybrid" => Box::new(egui_draw(&g, true)),
        "slint" => Box::new(slint_draw(&g)),
        _ => panic!("unknown toolkit"),
    };
    let duration = Duration::from_secs(args[3].parse().unwrap());
    assert!(!duration.is_zero(), "duration must be positive");
    let mut times = Vec::new();
    for i in 0..12 {
        draw(script(i));
        g.device.poll(PollType::wait_indefinitely()).unwrap();
    }
    if let Some(path) = args.get(5) {
        g.capture(path);
    }
    let start = Instant::now();
    while start.elapsed() < duration {
        let tick = (start.elapsed().as_secs_f64() * 60.) as usize;
        let t = Instant::now();
        draw(script(tick));
        g.device.poll(PollType::wait_indefinitely()).unwrap();
        times.push(t.elapsed().as_secs_f64() * 1e3);
        let next = Duration::from_secs_f64((tick + 1) as f64 / 60.);
        std::thread::sleep(next.saturating_sub(start.elapsed()));
    }
    times.sort_by(f64::total_cmp);
    let n = times.len();
    println!(
        "{} elapsed={:.2}s n={n} p50={:.3}ms p99={:.3}ms max={:.3}ms",
        args[1],
        start.elapsed().as_secs_f64(),
        times[n / 2],
        times[(99 * n).div_ceil(100) - 1],
        times[n - 1]
    );
}

#[test]
fn scripted_inputs_cycle_and_stay_in_range() {
    for tick in 0..3600 {
        let f = script(tick);
        assert!((1.0..=1.5).contains(&f.zoom));
        assert!((0.0..=240.).contains(&f.scroll));
        assert!((50.0..=250.).contains(&f.selection));
        assert_eq!(f.tick, script(tick + 3600).tick);
    }
}
