//! Manual input and accessibility experiment, independent of the timed GPU loop.
use super::*;
use eframe::egui;
use slint::{Timer, TimerMode};

slint::slint! {
    #[edition = "1.19"]
    import {Button,LineEdit,VerticalBox,Slider} from "std-widgets.slint";
    export component Inspect inherits Window {
        title:"Alujo · Slint input check";
        width:380px; height:320px;
        in-out property <int> track:1;
        in-out property <int> clip-index:1;
        in-out property <int> note:1;
        in-out property <float> scroll:0;
        in-out property <float> zoom:1;
        in-out property <float> selection:50;
        VerticalBox {
            Button { text:"Track " + root.track; clicked=>{root.track=mod(root.track,100)+1;} }
            Button { text:"Clip " + root.clip-index; clicked=>{root.clip-index=mod(root.clip-index,2000)+1;} }
            Button { text:"Note " + root.note; clicked=>{root.note=mod(root.note,10000)+1;} }
            LineEdit {placeholder-text:"Rename track"; accessible-label:"Rename track";}
            Slider {minimum:0; maximum:240;value <=> root.scroll;accessible-label:"Scroll";}
            Slider {minimum:1; maximum:1.5;value <=> root.zoom;accessible-label:"Zoom";}
            Slider {minimum:0; maximum:300;value <=> root.selection;accessible-label:"Selection width";}
        }
    }
}

pub fn slint_native() {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::default())
        .select()
        .unwrap();
    let screen = Screen::new().unwrap();
    let panel = Inspect::new().unwrap();
    panel.show().unwrap();
    let weak = screen.as_weak();
    let controls = panel.as_weak();
    let timer = Timer::default();
    let start = Instant::now();
    timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        if let (Some(view), Some(input)) = (weak.upgrade(), controls.upgrade()) {
            view.set_zoom(input.get_zoom());
            view.set_offset(input.get_scroll());
            view.set_selection(input.get_selection());
            view.set_tick((start.elapsed().as_secs_f32() * 60.) as i32);
        }
    });
    screen.run().unwrap();
}

struct Manual {
    frame: Frame,
    names: [usize; 3],
    edit: String,
    start: Instant,
}
impl eframe::App for Manual {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // eframe 0.38 initializes AccessKit on the root viewport. Keep
        // interactive controls there and paint the timeline in the child.
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical(|ui| {
                for (i, (label, count)) in [("Track", 100), ("Clip", 2000), ("Note", 10000)]
                    .into_iter()
                    .enumerate()
                {
                    if ui.button(format!("{label} {}", self.names[i])).clicked() {
                        self.names[i] = self.names[i] % count + 1;
                    }
                }
                let title = ui.label("Rename track");
                ui.text_edit_singleline(&mut self.edit)
                    .labelled_by(title.id);
                ui.add(egui::Slider::new(&mut self.frame.scroll, 0.0..=240.).text("Scroll"));
                ui.add(egui::Slider::new(&mut self.frame.zoom, 1.0..=1.5).text("Zoom"));
                ui.add(
                    egui::Slider::new(&mut self.frame.selection, 0.0..=300.)
                        .text("Selection width"),
                );
            });
        });
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("Timeline"),
            egui::ViewportBuilder::default()
                .with_title("Alujo · egui timeline")
                .with_inner_size([1280., 800.])
                .with_active(false),
            |ui, _| {
                if ui.input(|i| i.viewport().close_requested()) {
                    ui.ctx()
                        .send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                }
                let delta = ui.input(|i| i.smooth_scroll_delta);
                self.frame.scroll = (self.frame.scroll - delta.x - delta.y).clamp(0., 240.);
                self.frame.tick = (self.start.elapsed().as_secs_f32() * 60.) as i32;
                super::paint(ui, &self.frame, false);
            },
        );
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}
pub fn egui_native() {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([380., 320.]),
        ..Default::default()
    };
    eframe::run_native(
        "Alujo · egui input check",
        options,
        Box::new(|_| {
            Ok(Box::new(Manual {
                frame: script(0),
                names: [1; 3],
                edit: String::new(),
                start: Instant::now(),
            }))
        }),
    )
    .unwrap();
}
