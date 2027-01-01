#![forbid(unsafe_code)]
use alujo_desktop::{gpu, live, piano::Piano, shared};
use alujo_studio::{model::*, store::Store};
use alujo_time::PPQ;
use eframe::egui::{Key, *};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
mod settings;
use settings::*;
mod edit;
use edit::*;
mod timeline;
use timeline::Timeline;
mod browser;
use browser::Browser;
mod agent_access;
mod assistant_panel;
mod controls;
mod devices;
mod mixer;
mod models;
mod plugin_panel;
mod shell;
mod versions;
use mixer::Mix;
mod audio_edit;
mod checks;
mod commands;
mod comments;
mod delivery;
mod inputs;
mod library;

const BAR: i64 = 4 * PPQ;
const BACK: Color32 = Color32::from_rgb(14, 16, 19);
const WELL: Color32 = Color32::from_rgb(20, 22, 26);
const DARK: Color32 = Color32::from_rgb(27, 29, 34);
const PANEL: Color32 = Color32::from_rgb(34, 37, 43);
const EDGE: Color32 = Color32::from_rgb(57, 62, 72);
const MINT: Color32 = Color32::from_rgb(106, 227, 191);
const FG: Color32 = Color32::from_rgb(241, 242, 244);
const DIM: Color32 = Color32::from_rgb(171, 181, 199);
const RED: Color32 = Color32::from_rgb(252, 115, 123);
fn color(i: usize) -> Color32 {
    let [r, g, b] = [
        [255, 140, 105],
        [241, 190, 100],
        [194, 153, 255],
        [91, 223, 193],
        [112, 181, 255],
        [232, 140, 196],
        [142, 160, 255],
        [158, 171, 185],
    ][i % 8];
    Color32::from_rgb(r, g, b)
}
fn text(ui: &Ui, pos: Pos2, s: &str, size: f32, col: Color32) {
    ui.painter()
        .text(pos, Align2::LEFT_CENTER, s, FontId::proportional(size), col);
}
fn style(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    for (file, name) in [
        ("C:/Windows/Fonts/segoeui.ttf", "Segoe"),
        ("C:/Windows/Fonts/seguisym.ttf", "Symbols"),
        ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "DejaVu"),
        (
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "Arial Unicode",
        ),
    ] {
        if let Ok(bytes) = std::fs::read(file) {
            fonts
                .font_data
                .insert(name.into(), FontData::from_owned(bytes).into());
            let family = fonts.families.get_mut(&FontFamily::Proportional).unwrap();
            if name == "Segoe" {
                family.insert(0, name.into())
            } else {
                family.push(name.into())
            }
        }
    }
    ctx.set_fonts(fonts);
    let mut v = Visuals::dark();
    v.panel_fill = DARK;
    v.window_fill = PANEL;
    v.extreme_bg_color = WELL;
    v.override_text_color = Some(FG);
    v.selection.bg_fill = Color32::from_rgb(40, 77, 72);
    v.selection.stroke = Stroke::new(1., MINT);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1., EDGE);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(43, 47, 55);
    v.widgets.inactive.bg_fill = EDGE;
    v.widgets.hovered.bg_stroke = Stroke::new(1., MINT);
    v.widgets.active.bg_fill = MINT;
    v.hyperlink_color = MINT;
    v.slider_trailing_fill = true;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(5., 4.);
        s.spacing.button_padding = vec2(7., 3.);
        s.spacing.interact_size.y = 22.;
        s.spacing.slider_width = 96.;
        s.animation_time = 0.08;
    });
}
struct App {
    assistant: assistant_panel::Panel,
    agent_access: agent_access::Panel,
    versions: versions::Panel,
    feedback: comments::Panel,
    models: models::Panel,
    plugins: plugin_panel::Panel,
    media: library::Media,
    audio_edit: audio_edit::EditorState,
    recorder: inputs::PanelState,
    delivery: delivery::Delivery,
    prefs: Prefs,
    last_saved: Prefs,
    client: shared::Client,
    root: PathBuf,
    track: String,
    clip: String,
    selected: BTreeSet<String>,
    time: Timeline,
    piano: Piano,
    piano_base: Option<u64>,
    browser: Browser,
    mix: Mix,
    device: String,
    message: String,
    author: String,
    version: String,
    layout_name: String,
    palette: bool,
    query: String,
    settings: bool,
    remap: Option<String>,
    recovery: bool,
    connected_once: bool,
    step_key: u8,
    section_key: String,
    section_at: i64,
    move_tempo: bool,
    pattern: bool,
    closing: Option<Instant>,
    capture: Option<PathBuf>,
    captured: Arc<std::sync::atomic::AtomicBool>,
    frames: u64,
}
impl App {
    fn new(root: PathBuf, mut prefs: Prefs) -> Self {
        let client = shared::Client::new(&root);
        let last_saved = prefs.clone();
        prefs.remember(root.clone());
        Self {
            prefs,
            models: Default::default(),
            assistant: Default::default(),
            agent_access: Default::default(),
            versions: Default::default(),
            feedback: Default::default(),
            plugins: plugin_panel::Panel::load(),
            media: Default::default(),
            audio_edit: Default::default(),
            recorder: inputs::PanelState::new(&root),
            delivery: Default::default(),
            last_saved,
            client,
            root,
            track: String::new(),
            clip: String::new(),
            selected: Default::default(),
            time: Timeline {
                span: 16.,
                grid: PPQ / 4,
                ..Default::default()
            },
            piano: Piano::default(),
            piano_base: None,
            browser: Browser::default(),
            mix: Mix::default(),
            device: String::new(),
            message: "Double-click an empty lane to create a clip or a clip to edit notes.".into(),
            author: String::new(),
            version: String::new(),
            layout_name: String::new(),
            palette: false,
            query: String::new(),
            settings: false,
            remap: None,
            recovery: false,
            connected_once: false,
            step_key: 60,
            section_key: String::new(),
            section_at: 0,
            move_tempo: true,
            pattern: false,
            closing: None,
            capture: std::env::var_os("ALUJO_CAPTURE").map(PathBuf::from),
            captured: Default::default(),
            frames: 0,
        }
    }
    fn tick(&self) -> i64 {
        self.client.status["tick"].as_i64().unwrap_or(0)
    }
    fn save_layout(&mut self) {
        if self.last_saved != self.prefs {
            match self.prefs.save(&home()) {
                Ok(()) => self.last_saved = self.prefs.clone(),
                Err(e) => self.message = format!("Could not save preferences. {e}"),
            }
        }
    }
    fn switch(&mut self, path: PathBuf, create: bool) {
        if self.recorder.busy() {
            self.message = "Stop recording before switching projects.".into();
            return;
        }
        if self.client.pending > 0
            || self.delivery.busy()
            || self.media.busy()
            || self.plugins.busy()
        {
            self.message = "Finishing edits. Please try again shortly.".into();
            return;
        }
        if create && let Err(e) = Store::create(&path, blank()) {
            self.message = e.to_string();
            return;
        }
        if !path.join("ops.jsonl").is_file() {
            self.message = "Choose a project folder containing ops.jsonl.".into();
            return;
        }
        self.client.command(json!({"op":"stop"}));
        self.save_layout();
        *self = Self::new(path, self.prefs.clone());
    }
    fn poll(&mut self, ctx: &Context) {
        self.recorder.poll(
            &self.root,
            &self.client.status,
            self.client
                .connected
                .then_some(self.client.project.as_ref()),
        );
        if ctx.input(|i| i.viewport().close_requested()) && self.recorder.busy() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.recorder.stop();
            self.message = "Finishing the take. Review the saved files before closing.".into();
        }
        self.client.poll();
        self.plugin_updates();
        self.delivery.poll(&mut self.message);
        self.latch();
        if !self.client.connected {
            self.connected_once = false
        }
        if self.client.connected && !self.connected_once {
            self.recovery = !self.client.warnings.is_empty();
            self.connected_once = true;
            self.client.command(json!({"op":"disconnect_grace","seconds":self.prefs.disconnect_grace.unwrap_or(2).min(60)}));
            if let Some(id) = tracks(&self.client.project).first() {
                self.pick_track(id)
            }
            if self.client.project.end_tick() > 32 * BAR {
                self.time.span = 32.
            }
        }
        if !self.track.is_empty()
            && self.track != "master"
            && !self.client.project.tracks.contains_key(&self.track)
            && self.client.pending == 0
        {
            if let Some(id) = tracks(&self.client.project).first() {
                self.pick_track(id)
            } else {
                self.track.clear();
                self.clip.clear();
                self.selected.clear()
            }
        }
        if self.client.pending == 0
            && !self.clip.is_empty()
            && !self.client.project.clips.contains_key(&self.clip)
        {
            self.clip.clear();
            self.selected.clear()
        }
        if let Some(c) = self.client.project.clips.get(&self.clip) {
            self.track = c.track.clone()
        }
        if let Some(e) = self.client.error.take() {
            self.message = e
        }
        if ctx.input(|i| i.viewport().close_requested())
            && (self.client.pending > 0
                || self.delivery.busy()
                || self.media.busy()
                || self.plugins.busy())
            && self.closing.is_none()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.closing = Some(Instant::now());
        }
        if self.closing.is_some()
            && self.client.pending == 0
            && !self.delivery.busy()
            && !self.media.busy()
            && !self.plugins.busy()
            && !self.recorder.busy()
        {
            ctx.send_viewport_cmd(ViewportCommand::Close)
        }
        if !ctx.input(|i| i.pointer.any_down()) {
            self.save_layout()
        }
        ctx.request_repaint_after(Duration::from_millis(
            if self.client.status["playing"] == true {
                15
            } else {
                40
            },
        ));
    }
    fn screenshot(&mut self, ctx: &Context) {
        if self.captured.load(std::sync::atomic::Ordering::Acquire) {
            ctx.send_viewport_cmd(ViewportCommand::Close)
        }
        if !self.connected_once {
            return;
        }
        self.frames += 1;
        if self.frames < 12 {
            return;
        }
        if let Some(path) = self.capture.take() {
            let done = self.captured.clone();
            ctx.request_screenshot(move |img| {
                let file = std::fs::File::create_new(path).expect("new screenshot file");
                let mut enc = png::Encoder::new(file, img.width() as u32, img.height() as u32);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut out = enc.write_header().unwrap();
                out.write_image_data(
                    &img.pixels()
                        .iter()
                        .flat_map(|p| p.to_array())
                        .collect::<Vec<_>>(),
                )
                .unwrap();
                out.finish().unwrap();
                done.store(true, std::sync::atomic::Ordering::Release);
            })
        }
    }
}
impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.shortcuts(&ctx);
        self.shell(ui);
        self.dialogs(&ctx);
        self.screenshot(&ctx);
    }
    fn on_exit(&mut self) {
        self.save_layout()
    }
}
fn main() {
    let mut args = std::env::args_os().skip(1);
    let first = args.next().map(PathBuf::from);
    if first.as_deref() == Some(Path::new("--access")) {
        let args: Vec<_> = args.map(|s| s.to_string_lossy().into_owned()).collect();
        match alujo_cli::access::command(&args) {
            Ok(reply) => println!("{reply}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1)
            }
        }
        return;
    }
    if first.as_deref() == Some(Path::new(alujo_ai::WORKER_FLAG)) {
        if args.next().is_some() || alujo_ai::serve().is_err() {
            std::process::exit(1);
        }
        return;
    }
    if first.as_deref() == Some(Path::new("--audio-build")) {
        println!(
            "{}",
            json!({"version":env!("CARGO_PKG_VERSION"),"asio":cfg!(all(windows,feature="asio")),"rt_audit":cfg!(feature="rt-audit")})
        );
        return;
    }
    if first.as_deref() == Some(Path::new("--plugin-report")) {
        let trusted = PathBuf::from(args.next().expect("trusted folder"));
        let output = PathBuf::from(args.next().expect("report directory"));
        if let Err(e) = alujo_desktop::plugins::repeat::report(&trusted, &output) {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return;
    }
    if first.as_deref() == Some(Path::new("--plugin-ui-check")) {
        checks::plugin(
            &PathBuf::from(args.next().expect("empty directory")),
            PathBuf::from(args.next().expect("trusted gain fixture")),
        );
        return;
    }
    if first.as_deref() == Some(Path::new("--ui-check")) {
        let dir = PathBuf::from(args.next().expect("empty test directory"));
        match args.next().as_deref().and_then(|s| s.to_str()) {
            Some("--comments-only") => checks::comments(&dir),
            Some("--assistant-only") => checks::assistant(
                &dir,
                args.next().unwrap().to_str().unwrap().parse().unwrap(),
            ),
            None => checks::run(&dir),
            _ => panic!("Unknown UI check"),
        }
        return;
    }
    if let Some(flag @ ("--engine" | "--connect")) = first.as_deref().and_then(|p| p.to_str()) {
        let root = PathBuf::from(args.next().expect("project directory"));
        if let Err(e) = if flag == "--engine" {
            shared::serve(&root)
        } else if args.next().as_deref() == Some(std::ffi::OsStr::new("--mcp")) {
            shared::mcp(&root)
        } else {
            shared::agent(&root)
        } {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return;
    }
    if let Err(e) = start(first) {
        eprintln!("Alujo failed to start. {e}");
        std::process::exit(1)
    }
}
fn start(first: Option<PathBuf>) -> Result<(), Box<dyn std::error::Error>> {
    let dir = home();
    std::fs::create_dir_all(&dir)?;
    let prefs = Prefs::load(&dir);
    let path = first
        .or_else(|| {
            prefs
                .recent
                .iter()
                .find(|d| d.join("ops.jsonl").is_file())
                .cloned()
        })
        .unwrap_or_else(|| dir.join("Projects").join("First beat"));
    if !path.join("ops.jsonl").is_file() {
        Store::create(&path, blank())?;
    }
    let root = path.canonicalize()?;
    std::panic::set_hook(Box::new(|e| {
        let location = e
            .location()
            .map(|l| {
                format!(
                    "{} line {}",
                    Path::new(l.file())
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy(),
                    l.line()
                )
            })
            .unwrap_or_default();
        let _ = std::fs::write(
            home().join("last-crash.txt"),
            format!(
                "Alujo {} · {} · {location}",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS
            ),
        );
        eprintln!("{e}");
    }));
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("Alujo   ·   Graphite Studio")
            .with_inner_size([1410., 850.])
            .with_min_inner_size([880., 580.])
            .with_maximized(std::env::var_os("ALUJO_CAPTURE").is_none()),
        ..Default::default()
    };
    eframe::run_native(
        "Alujo",
        options,
        Box::new(move |cc| {
            style(&cc.egui_ctx);
            cc.egui_ctx.set_zoom_factor(prefs.layout.zoom);
            gpu::init(cc.wgpu_render_state.as_ref().expect("wgpu renderer"));
            Ok(Box::new(App::new(root, prefs)))
        }),
    )?;
    Ok(())
}
