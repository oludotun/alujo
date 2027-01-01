//! Render the committed revision on a worker while the editor stays available.
use super::*;
use alujo_studio::{audio, export};
use std::thread::{self, JoinHandle};

#[derive(Default)]
pub struct Delivery {
    pub open: bool,
    pub delete: Option<(String, u64)>,
    settings: export::Settings,
    job: Option<JoinHandle<alujo_studio::Result<PathBuf>>>,
}
impl Delivery {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn modal(&self) -> bool {
        self.open || self.delete.is_some()
    }
    pub fn cancel(&mut self) {
        self.open = false;
        self.delete = None;
    }
    pub fn poll(&mut self, message: &mut String) {
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            *message = match self.job.take().unwrap().join() {
                Ok(Ok(path)) => format!("Exported {}", path.display()),
                Ok(Err(e)) => format!("Export failed. {e}"),
                Err(_) => "Export worker stopped.".to_string(),
            };
        }
    }
}
fn render(
    project: &Project,
    root: &Path,
    settings: &export::Settings,
    dest: PathBuf,
) -> alujo_studio::Result<PathBuf> {
    let _fp = alujo_dsp::environment::AudioFp::enter();
    // Protect source files, including when a parent directory is a link.
    let parent = dest
        .parent()
        .ok_or_else(|| alujo_studio::Error::new("E_IO", "export", "Missing folder"))?
        .canonicalize()?;
    for dir in ["originals", "assets", "receipts"] {
        if root
            .join(dir)
            .canonicalize()
            .is_ok_and(|p| parent.starts_with(p))
        {
            return Err(alujo_studio::Error::new(
                "E_PERMISSION",
                "export",
                "Choose a folder outside the project's source files",
            ));
        }
    }
    let printed = alujo_desktop::plugins::freeze_all(root, project)?;
    let mut mix = export::render_selection(root, &printed, settings)?;
    if let Some(lufs) = settings.lufs {
        audio::normalize(project.sample_rate, &mut mix.master, lufs, settings.tp)?;
    }
    export::publish_master(&printed, settings, &dest, &mix.master)?;
    Ok(dest)
}
impl App {
    pub fn delivery_dialogs(&mut self, ctx: &Context) {
        if let Some((id, base)) = self.delivery.delete.clone() {
            let Some(t) = self.client.project.tracks.get(&id) else {
                self.delivery.delete = None;
                return;
            };
            let name = t.name.clone();
            let count = self
                .client
                .project
                .clips
                .values()
                .filter(|c| c.track == id)
                .count();
            let mut remove = false;
            let mut cancel = false;
            Modal::new(Id::unique("track deletion")).show(ctx, |ui| {
                ui.heading(format!("Delete {name}?"));
                ui.label(format!(
                    "Remove {count} clips, the device chain, automation and sends."
                ));
                ui.label("Dependent outputs return to Master. You can undo this edit.");
                ui.horizontal(|ui| {
                    cancel = ui.button("Cancel").clicked();
                    remove = ui.button("Delete track").clicked();
                });
            });
            if remove || cancel {
                self.delivery.delete = None;
            }
            if remove {
                self.submit_at(
                    "track_delete",
                    base,
                    vec![json!({"op":"track.delete","id":id,"cascade":true})],
                );
            }
        }
        if !self.delivery.open {
            return;
        }
        let mut start = false;
        let options = &mut self.delivery.settings;
        let mut cancel = false;
        Modal::new(Id::unique("export song")).show(ctx, |ui| {
            ui.heading("Export song");
            ui.label(format!(
                "Stereo master   ·   {} Hz   ·   revision {}",
                self.client.project.sample_rate, self.client.revision
            ));
            ui.horizontal(|ui| {
                for key in ["wav", "flac", "aiff"] {
                    if ui
                        .selectable_value(&mut options.format, key.into(), key.to_uppercase())
                        .changed()
                        && key == "flac"
                    {
                        options.bits = options.bits.min(24);
                    }
                }
            });
            ui.horizontal(|ui| {
                for n in [16, 24, 32] {
                    if n != 32 || options.format != "flac" {
                        ui.selectable_value(&mut options.bits, n, format!("{n} bit"));
                    }
                }
            });
            ui.checkbox(&mut options.verified,"Verified bundle · freeze effects and include project, master and receipt");
            ui.weak("Active plug-ins are printed before rendering. Missing or failed effects stop export.");
            ui.weak("Each output includes a source disclosure beside the audio file.");
            let ready=alujo_studio::credentials::signer_ready();
            ui.add_enabled(ready || options.c2pa,Checkbox::new(&mut options.c2pa,"Sign detached C2PA credential"));
            if !ready{
                ui.weak("Set ALUJO_C2PA_PYTHON, ALUJO_C2PA_CERT and ALUJO_C2PA_KEY before starting Alujo to sign.");
            }
            let mut normalize = options.lufs.is_some();
            if ui.checkbox(&mut normalize, "Normalise loudness").changed() {
                options.lufs = normalize.then_some(-14.);
            }
            if let Some(lufs) = &mut options.lufs {
                ui.add(Slider::new(lufs, -36.0..=-6.0).text("LUFS"));
                ui.add(Slider::new(&mut options.tp, -6.0..=0.).text("dBTP ceiling"));
            }
            ui.separator();
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                start = ui
                    .add_enabled((!options.c2pa || ready) && self.client.pending == 0 && !self.plugins.busy() && self.delivery.job.is_none(), Button::new("Choose location…"))
                    .clicked();
            });
        });
        if cancel {
            self.delivery.open = false;
        }
        if !start {
            return;
        }
        if options.verified {
            let Some(parent) = rfd::FileDialog::new()
                .set_title("Parent folder for new verified bundle")
                .pick_folder()
            else {
                return;
            };
            let path = parent.join(format!("Alujo-{}", fresh("export")));
            let root = self.root.clone();
            let p = self.client.project.clone();
            let settings = options.clone();
            self.delivery.open = false;
            self.message = "Printing effects and verifying bundle…".into();
            self.delivery.job = Some(thread::spawn(move || {
                let printed = alujo_desktop::plugins::freeze_all(&root, &p)?;
                library::verified(&root, printed, &path, &settings)?;
                Ok(path)
            }));
            return;
        }
        let ext = &options.format;
        let Some(mut path) = rfd::FileDialog::new()
            .set_title("Export song")
            .add_filter(ext.to_uppercase(), &[ext])
            .set_file_name(format!("Master.{ext}"))
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension(ext);
        }
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            self.message = format!("Choose a filename ending in .{ext}");
            self.delivery.open = false;
            return;
        }
        let options = options.clone();
        let project = self.client.project.clone();
        let root = self.root.clone();
        self.delivery.open = false;
        self.message = format!("Exporting revision {}…", self.client.revision);
        self.delivery.job = Some(thread::spawn(move || {
            render(&project, &root, &options, path)
        }));
    }
}
#[test]
fn export_committed_mix_while_project_is_open() {
    let root = std::env::temp_dir().join(fresh("export"));
    let p = alujo_studio::song::generate(112, 2, 1, 24000).unwrap();
    let store = Store::create(&root, p.clone()).unwrap();
    let mix = alujo_studio::engine::render(&p, &root, false).unwrap();
    for format in ["wav", "flac", "aiff"] {
        let opt = export::Settings {
            format: format.into(),
            ..Default::default()
        };
        let dest = root.join(format!("mix.{format}"));
        render(&p, &root, &opt, dest.clone()).unwrap();
        let (rate, pcm) = audio::read(&dest).unwrap();
        assert_eq!(rate, p.sample_rate);
        assert_eq!(pcm, audio::quantize(&mix.master, opt.bits, p.seed).unwrap());
        assert!(render(&p, &root, &opt, root.join("assets").join("mix.wav")).is_err());
    }
    drop(store);
    std::fs::remove_dir_all(&root).unwrap();
}
