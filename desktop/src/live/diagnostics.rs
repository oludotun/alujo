use super::*;
use eframe::egui::{self, Ui};
fn number(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or(0.)
}
/// Produce an allowlisted summary, never raw error strings, project names,
/// absolute paths or file metadata.
pub fn report(s: &Value) -> String {
    let safe = |key: &str| {
        s[key]
            .as_str()
            .filter(|n| {
                !n.replace("S/PDIF", "SPDIF")
                    .contains(['\\', '/', '\n', '\r'])
            })
            .unwrap_or("Output")
    };
    let mut text = format!(
        "Alujo audio diagnostics\n{}\n{} Hz · {} frames observed · {} requested · {} queued target\nRender {:.1}% · peak {} µs/128 · callback peak {} µs (60 s)\nLatency estimate {:.2} ms (device {:.2}, queue {:.2}, effects {:.2})\nCallbacks {} · frames {} · callback allocations {}\nUnderruns {} · missed deadlines {} · driver errors {}\n",
        safe("device"),
        s["rate"],
        s["buffer"],
        s["requested_frames"],
        s["queue_target"],
        number(s, "load"),
        s["peak_us"],
        s["callback_us"],
        number(s, "latency_ms"),
        number(s, "device_ms"),
        number(s, "queue_ms"),
        number(s, "graph_ms"),
        s["callbacks"],
        s["frames"],
        s["allocations"]
            .as_u64()
            .map_or_else(|| "audit off".to_owned(), |x| x.to_string()),
        s["underruns"],
        s["missed"],
        s["driver_errors"]
    );
    text += &format!(
        "DSP allocations {} · late render packets {} · disk dropouts {}\n",
        s["dsp_allocations"]
            .as_u64()
            .map_or_else(|| "audit off".to_owned(), |x| x.to_string()),
        s["render_overruns"],
        s["disk_dropouts"].as_u64().unwrap_or(0)
    );
    for row in s["incidents"].as_array().into_iter().flatten() {
        text += &format!(
            "{:.1}s  {} ×{}  {}\n",
            number(row, "time_s"),
            row["reason"].as_str().unwrap_or(""),
            row["count"],
            row["device"].as_str().unwrap_or("")
        );
    }
    text
}
pub fn diagnostics(ui: &mut Ui, s: &Value) -> Option<Value> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_label("Audio output")
            .selected_text(s["choice"].as_str().unwrap_or("System default"))
            .show_ui(ui, |ui| {
                for v in s["devices"].as_array().into_iter().flatten() {
                    if ui
                        .selectable_label(*v == s["choice"], v.as_str().unwrap_or("Device"))
                        .clicked()
                    {
                        action = Some(json!({"op":"device","name":v}));
                    }
                }
            });
        let idle = s["playing"] != true && s["preview"] != true;
        if ui
            .add_enabled(idle, egui::Button::new("Refresh devices"))
            .clicked()
        {
            action = Some(json!({"op":"devices"}))
        }
        #[cfg(all(windows, feature = "asio"))]
        if ui
            .add_enabled(idle, egui::Button::new("Scan ASIO"))
            .on_hover_text("Load installed ASIO drivers while stopped")
            .clicked()
        {
            action = Some(json!({"op":"devices","asio":true}));
        }
        let frames = s["requested_frames"].as_u64().unwrap_or(128);
        ui.add_enabled_ui(idle, |ui| {
            egui::ComboBox::from_label("Buffer")
                .selected_text(format!("{frames} frames"))
                .show_ui(ui, |ui| {
                    for n in [128, 256, 512, 1024] {
                        if ui
                            .selectable_label(n == frames, format!("{n} frames"))
                            .clicked()
                        {
                            action = Some(json!({"op":"device","name":s["choice"],"frames":n}));
                        }
                    }
                });
        })
        .response
        .on_hover_text(
            "Stop playback to change the buffer. The device may choose a different size.",
        );
        if ui.button("Copy report").clicked() {
            ui.ctx().copy_text(report(s));
        }
    });
    if let Some(msg) = s["error"].as_str().filter(|x| !x.is_empty()) {
        ui.colored_label(egui::Color32::LIGHT_RED, msg);
    }
    if s["choice"].as_str().is_some_and(output::is_dedicated) {
        ui.label("This driver can interrupt audio from other apps. Stop to release the output.");
        if s["driver_open"] == true
            && s["choice"]
                .as_str()
                .is_some_and(|x| x.starts_with("WASAPI exclusive"))
        {
            if let Some(us) = s["stream_latency_us"].as_u64().filter(|v| *v > 0) {
                ui.label(format!(
                    "WASAPI stream latency {:.2} ms · estimate uses at least one device period.",
                    us as f64 / 1000.
                ));
            } else {
                ui.label("WASAPI did not report stream latency. Device estimate uses one period.");
            }
        }
    }
    ui.label(report(s));
    for group in ["meters", "inserts"] {
        ui.separator();
        ui.strong(if group == "meters" {
            "Track load, including devices"
        } else {
            "Device load"
        });
        for (k, v) in s[group].as_object().into_iter().flatten() {
            let load = number(v, "load") as f32;
            ui.add(egui::ProgressBar::new((load / 100.).min(1.)).text(format!(
                "{k}  {}  {load:.2}%",
                v["kind"].as_str().unwrap_or("")
            )));
        }
    }
    action
}
#[test]
fn report_excludes_file_and_project_details() {
    let r = report(
        &json!({"device":"D:\\private\\home","error":"/home/project/foo","tracks":["my-song"]}),
    );
    assert!(!r.contains("private") && !r.contains("home") && !r.contains("my-song"));
    assert!(report(&json!({"device":"WASAPI · Speakers via S/PDIF"})).contains("WASAPI"));
}
