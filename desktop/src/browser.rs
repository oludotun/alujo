//! Project sounds, factory instruments and a local file catalogue.
//! Tags, stars, collections and folder choices belong to workspace settings.
use super::*;
mod index;
use index::{Index, Scan};

#[derive(Default, Clone, Copy, PartialEq)]
enum Source {
    #[default]
    Project,
    Synth,
    Drums,
    Files,
    Favorites,
    Collection,
}

#[derive(Clone)]
struct Sound {
    name: String,
    subtitle: String,
    key: String,
    track: Option<String>,
    file: Option<PathBuf>,
    tint: Color32,
    drum: bool,
}
impl Sound {
    fn file(path: &str, i: usize) -> Self {
        let p = Path::new(path);
        let subtitle = p
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_uppercase();
        Self {
            name: p.file_stem().unwrap_or_default().to_string_lossy().into(),
            subtitle,
            key: path.into(),
            track: None,
            file: Some(p.into()),
            tint: color(i),
            drum: false,
        }
    }
    fn audio(&self) -> bool {
        self.file.is_some()
            && index::AUDIO
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&self.subtitle))
    }
    fn preview(&self, tonic: u8, speed: f64) -> Value {
        let key = if self.drum { 36 } else { 60 + tonic };
        if let Some(file) = &self.file {
            json!({"op":"preview","path":file,"speed":speed})
        } else if let Some(id) = &self.track {
            json!({"op":"audition","track":id,"key":key,"velocity":0.76})
        } else {
            json!({"op":"audition","preset":self.name,"kind":if self.drum{"drums"}else{"synth"},"key":key,"velocity":0.76})
        }
    }
}
#[derive(Default)]
pub struct Browser {
    source: Source,
    query: String,
    collection: String,
    new_collection: String,
    selected: Option<Sound>,
    last_track: String,
    bank: Arc<Vec<Sound>>,
    project: std::sync::Weak<Project>,
    refresh: bool,
    scanned: bool,
    scan: Option<Scan>,
    index: Arc<Index>,
    filter: Option<index::Results>,
    hits: Vec<usize>,
    mode: u8,
}

fn library(p: &Project, root: &Path) -> Vec<Sound> {
    let mut results = Vec::new();
    let mut assets = BTreeMap::new();
    for c in p.clips.values() {
        if let Some(a) = p.contents.get(&c.content).and_then(|s| s.asset.as_deref()) {
            assets.entry(c.track.as_str()).or_insert(a);
        }
    }
    for (i, id) in tracks(p).into_iter().enumerate() {
        let t = &p.tracks[&id];
        let device = t.chain.first().and_then(|d| p.devices.get(d));
        let drum = device.is_some_and(|d| d.kind == "drums");
        if !matches!(t.kind.as_str(), "instrument" | "midi" | "audio") {
            continue;
        }
        let preset = device.and_then(|d| d.preset.as_deref());
        let asset = assets.get(id.as_str());
        let file = asset.map(|a| root.join("assets").join(format!("{a}.wav")));
        let name = preset.unwrap_or(&t.name).to_owned();
        let subtitle = if file.is_some() {
            "WAV".into()
        } else {
            format!("{} · {}", t.name, if drum { "Drums" } else { "Synth" })
        };
        results.push(Sound {
            key: format!("track:{}:{id}", p.id),
            track: Some(id),
            name,
            subtitle,
            tint: color(i),
            drum,
            file,
        });
    }
    for drum in [false, true] {
        let presets = if drum {
            alujo_studio::engine::kits()
        } else {
            alujo_studio::engine::presets()
        };
        for (i, name) in presets.into_iter().enumerate() {
            results.push(Sound {
                key: format!("preset:{name}"),
                name,
                subtitle: if drum { "Drum kit" } else { "Synth" }.into(),
                track: None,
                file: None,
                tint: color(i + 2),
                drum,
            });
        }
    }
    results
}
fn tempo_at(points: &[Tempo], tick: i64) -> f64 {
    let i = points.partition_point(|t| t.at <= tick).saturating_sub(1);
    let Some(current) = points.get(i) else {
        return 120.;
    };
    if current.linear
        && let Some(next) = points.get(i + 1)
    {
        let fraction = (tick - current.at) as f64 / (next.at - current.at) as f64;
        current.bpm.as_bpm() + (next.bpm.as_bpm() - current.bpm.as_bpm()) * fraction.clamp(0., 1.)
    } else {
        current.bpm.as_bpm()
    }
}

fn metadata(name: &str) -> (Option<f64>, Option<i32>) {
    let mut bpm = None;
    let mut key = None;
    let tokens: Vec<_> = name
        .split(|c: char| !c.is_alphanumeric() && !matches!(c, '#' | '♭' | '♯'))
        .filter(|s| !s.is_empty())
        .collect();
    for (i, t) in tokens.iter().enumerate() {
        let t = t.to_ascii_lowercase();
        let tempo = t.strip_suffix("bpm").or_else(|| {
            tokens
                .get(i + 1)
                .filter(|s| s.eq_ignore_ascii_case("bpm"))
                .map(|_| t.as_str())
        });
        if let Some(speed) = tempo
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|x| (10.0..=999.0).contains(x))
        {
            bpm = Some(speed)
        }
        let tone = t
            .strip_suffix("min")
            .or_else(|| t.strip_suffix("maj"))
            .or_else(|| t.strip_suffix('m'))
            .unwrap_or(&t);
        let mut chars = tone.chars();
        let note = match chars.next() {
            Some('c') => 0,
            Some('d') => 2,
            Some('e') => 4,
            Some('f') => 5,
            Some('g') => 7,
            Some('a') => 9,
            Some('b') => 11,
            _ => continue,
        };
        let accidental = match chars.as_str() {
            "" => 0,
            "#" | "♯" => 1,
            "b" | "♭" => -1,
            _ => continue,
        };
        key = Some((note + accidental + 12) % 12);
    }
    (bpm, key)
}
fn rate(mode: u8, name: &str, bpm: f64, tonic: u8) -> Option<f64> {
    let (speed, key) = metadata(name);
    match mode {
        1 => Some(bpm / speed?).filter(|r| (0.125..=8.).contains(r)),
        2 => Some(2f64.powf(f64::from((i32::from(tonic) - key? + 6).rem_euclid(12) - 6) / 12.)),
        _ => Some(1.),
    }
}
fn toggle(set: &mut BTreeSet<String>, key: &str) {
    if !set.remove(key) {
        set.insert(key.to_owned());
    }
}
fn star_icon(paint: &Painter, c: Pos2, tint: Color32, filled: bool) {
    let points: Vec<_> = (0..10)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::PI / 5. - std::f32::consts::FRAC_PI_2;
            c + Vec2::angled(angle) * if i % 2 == 0 { 6.5 } else { 3.3 }
        })
        .collect();
    if filled {
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            paint.add(Shape::convex_polygon(vec![*a, *b, c], tint, Stroke::NONE));
        }
    }
    paint.add(Shape::closed_line(points, Stroke::new(1.2, tint)));
}
fn category(ui: &mut Ui, source: Source, title: &str, count: usize, on: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(
            Role::Button,
            ui.is_enabled(),
            on,
            format!("{title} · {count}"),
        )
    });
    let p = ui.painter();
    let c = r.left_center() + vec2(14., 0.);
    let tint = if on {
        MINT
    } else if response.hovered() || response.has_focus() {
        FG
    } else {
        DIM
    };
    let stroke = Stroke::new(1.25, tint);
    if on || response.hovered() || response.has_focus() {
        p.rect_filled(
            r,
            4,
            if on {
                Color32::from_rgb(39, 57, 57)
            } else {
                PANEL
            },
        );
    }
    if response.has_focus() {
        p.rect_stroke(r, 4, Stroke::new(1., MINT), StrokeKind::Inside);
    }
    let line = |x, y, a, b| {
        p.line_segment([c + vec2(x, y), c + vec2(a, b)], stroke);
    };
    match source {
        Source::Project => {
            for (i, h) in [2., 4., 7., 3., 5., 2.].into_iter().enumerate() {
                let x = i as f32 * 2.5 - 6.;
                line(x, -h, x, h);
            }
        }
        Source::Synth => {
            p.rect_stroke(
                Rect::from_center_size(c, vec2(14., 11.)),
                1,
                stroke,
                StrokeKind::Middle,
            );
            for x in [-3.5, 0., 3.5] {
                line(x, -5., x, 5.);
            }
            for x in [-3.5, 3.5] {
                p.rect_filled(
                    Rect::from_center_size(c + vec2(x, -3.), vec2(3., 6.)),
                    0,
                    tint,
                );
            }
        }
        Source::Drums => {
            line(-6., -7., -1., -3.);
            line(6., -7., 1., -3.);
            line(-6., -2., 6., -2.);
            line(-6., 5., 6., 5.);
            for x in [-6., 0., 6.] {
                line(x, -2., x, 5.);
            }
        }
        Source::Files => {
            p.add(Shape::closed_line(
                [
                    (-7., -5.),
                    (-2., -5.),
                    (0., -3.),
                    (7., -3.),
                    (7., 5.),
                    (-7., 5.),
                ]
                .map(|(x, y)| c + vec2(x, y))
                .to_vec(),
                stroke,
            ));
        }
        Source::Favorites => star_icon(p, c, tint, on),
        Source::Collection => {}
    }
    p.text(
        c + vec2(15., 0.),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(12.),
        tint,
    );
    p.text(
        r.right_center() - vec2(8., 0.),
        Align2::RIGHT_CENTER,
        count,
        FontId::proportional(11.),
        tint,
    );
    response
}
fn display_name(s: &Sound) -> String {
    let mut name = s.name.clone();
    if s.file.is_none()
        && let Some(initial) = name.get_mut(..1)
    {
        initial.make_ascii_uppercase()
    }
    name
}
fn row(ui: &mut Ui, s: &Sound, active: bool, starred: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 38.), Sense::click());
    r.widget_info(|| {
        WidgetInfo::selected(
            Role::Button,
            ui.is_enabled(),
            active,
            format!("{} {}", s.name, s.subtitle),
        )
    });
    let paint = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if active || r.hovered() || r.has_focus() {
        paint.rect_filled(
            rect,
            4,
            if active {
                Color32::from_rgb(46, 54, 62)
            } else {
                PANEL
            },
        );
        paint.rect_filled(
            Rect::from_min_size(rect.min, vec2(2., rect.height())),
            2,
            if r.has_focus() { MINT } else { s.tint },
        );
    }
    let x = rect.left() + 8.;
    let y = rect.center().y;
    // Contour thumbnails distinguish instruments even when their colours match.
    let tile = Rect::from_min_size(pos2(x, y - 14.), vec2(28., 28.));
    paint.rect_filled(tile, 5, WELL);
    let icon = paint.with_clip_rect(tile.intersect(ui.clip_rect()));
    let phase = f32::from(s.name.bytes().next().unwrap_or(1) % 8);
    for j in 0..11 {
        let points = (0..=14)
            .map(|k| {
                let t = k as f32 * 2.;
                pos2(
                    x + t,
                    y - 14. + j as f32 * 3. + (t * 0.25 + phase).sin() * 3.5,
                )
            })
            .collect();
        icon.add(Shape::line(points, Stroke::new(1., s.tint)));
    }
    let label = paint.with_clip_rect(rect.shrink2(vec2(15., 0.)).intersect(ui.clip_rect()));
    label.text(
        pos2(x + 36., y - 7.),
        Align2::LEFT_CENTER,
        display_name(s),
        FontId::proportional(13.),
        FG,
    );
    label.text(
        pos2(x + 36., y + 8.),
        Align2::LEFT_CENTER,
        &s.subtitle,
        FontId::proportional(11.),
        DIM,
    );
    if starred {
        star_icon(&paint, pos2(rect.right() - 9., y), MINT, true);
    }
    r.on_hover_text(s.file.as_ref().map_or_else(
        || format!("Select {} · double-click to preview", s.name),
        |p| p.display().to_string(),
    ))
}

impl Browser {
    fn rescan(&mut self, prefs: &Prefs) {
        self.scanned = true;
        self.scan = Some(Scan::run(prefs.folders.clone()));
    }
    fn folders(&mut self, ui: &mut Ui, prefs: &mut Prefs) {
        ui.menu_button("Folders", |ui| {
            ui.set_max_width(288.);
            if ui.button("Add sample folder…").clicked() {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    prefs.folders.insert(dir);
                    self.source = Source::Files;
                    self.refresh = true;
                    self.rescan(prefs)
                }
                ui.close();
            }
            if ui.button("Refresh file index").clicked() {
                self.rescan(prefs);
                ui.close()
            }
            let mut remove = None;
            for folder in &prefs.folders {
                if ui
                    .button(format!("Remove {}", folder.display()))
                    .on_hover_text("Stop indexing. Files stay on disk.")
                    .clicked()
                {
                    remove = Some(folder.clone())
                }
            }
            if let Some(dir) = remove {
                prefs.folders.remove(&dir);
                self.rescan(prefs);
                ui.close()
            }
        });
    }
    fn collections(&mut self, ui: &mut Ui, prefs: &mut Prefs) {
        ui.menu_button("Collections", |ui| {
            ui.set_max_width(215.);
            ui.label("New collection");
            let field = ui.text_edit_singleline(&mut self.new_collection);
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "New collection name"));
            let name = self.new_collection.trim();
            if ui
                .add_enabled(!name.is_empty(), Button::new("Create"))
                .clicked()
                || (!name.is_empty()
                    && field.lost_focus()
                    && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter)))
            {
                let list = prefs.collections.entry(name.to_string()).or_default();
                if let Some(s) = &self.selected {
                    list.insert(s.key.clone());
                }
                self.new_collection.clear();
            }
            if let Some(s) = &self.selected {
                ui.label(format!("Include {}", s.name));
            }
            let mut remove = None;
            for (name, items) in &mut prefs.collections {
                ui.push_id(name, |ui| {
                    ui.horizontal(|ui| {
                        if let Some(s) = &self.selected {
                            let mut include = items.contains(&s.key);
                            let label = format!("Include {} in {name}", s.name);
                            let r = ui.checkbox(&mut include, "").on_hover_text(&label);
                            r.widget_info(|| {
                                WidgetInfo::selected(Role::CheckBox, true, include, &label)
                            });
                            if r.changed() {
                                toggle(items, &s.key);
                                self.refresh = true;
                            }
                        }
                        if ui.button(name).clicked() {
                            self.source = Source::Collection;
                            self.collection = name.clone();
                            self.refresh = true;
                            ui.close();
                        }
                        let label = format!("Delete collection {name}");
                        let remove_button = ui.small_button("×").on_hover_text(&label);
                        remove_button
                            .widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
                        if remove_button.clicked() {
                            remove = Some(name.clone())
                        }
                    });
                });
            }
            if let Some(name) = remove {
                prefs.collections.remove(&name);
                if self.collection == name {
                    self.source = Source::Project;
                    self.refresh = true;
                }
            }
        });
    }
    fn list(&mut self, ui: &mut Ui, prefs: &mut Prefs, bank: &[Sound]) -> Option<(Sound, bool)> {
        let mut clicked = None;
        if !self.scanned && !prefs.folders.is_empty() {
            self.rescan(prefs)
        }
        if let Some(index) = self.scan.as_ref().and_then(Scan::finish) {
            self.scan = None;
            self.index = Arc::new(index);
            self.hits.clear();
            self.refresh = true;
        }
        let query = ui.add_sized(
            [ui.available_width(), 28.],
            TextEdit::singleline(&mut self.query).hint_text("Find a sound or tag…"),
        );
        query.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Find a sound or tag"));
        self.refresh |= query.changed();
        ui.horizontal(|ui| {
            self.folders(ui, prefs);
            self.collections(ui, prefs);
        });
        for (src, label) in [
            (Source::Project, "Project sounds"),
            (Source::Synth, "Synths"),
            (Source::Drums, "Drum kits"),
            (Source::Files, "Files"),
            (Source::Favorites, "Favourites"),
        ] {
            let on = self.source == src;
            let count = match src {
                Source::Files => self.index.paths.len(),
                Source::Favorites => prefs.stars.len(),
                Source::Project => bank.iter().filter(|s| s.track.is_some()).count(),
                Source::Drums => bank.iter().filter(|s| s.track.is_none() && s.drum).count(),
                Source::Synth => bank.iter().filter(|s| s.track.is_none() && !s.drum).count(),
                Source::Collection => 0,
            };
            if category(ui, src, label, count, on).clicked() {
                self.source = src;
                self.query.clear();
                self.refresh = true;
            }
        }
        if let Some(scan) = &self.scan {
            ui.label(format!("Indexing · {} files", scan.count()));
        } else if self.index.errors > 0 {
            ui.label(format!("Skipped {} unreadable items", self.index.errors));
        }
        let q = self.query.trim().to_lowercase();
        let limited = match self.source {
            Source::Favorites => Some(&prefs.stars),
            Source::Collection => prefs.collections.get(&self.collection),
            _ => None,
        };
        let show_files = limited.is_some() || self.source == Source::Files || !q.is_empty();
        if self.refresh {
            self.filter = None;
            self.hits.clear();
            if show_files {
                self.filter = Some(index::filter(
                    self.index.clone(),
                    q.clone(),
                    prefs.tags.clone(),
                    limited.cloned(),
                ));
            }
            self.refresh = false;
        }
        if let Some(hits) = self.filter.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.hits = hits;
            self.filter = None;
        }
        let bank: Vec<_> = bank
            .iter()
            .filter(|s| {
                if let Some(limit) = limited {
                    if !limit.contains(&s.key) {
                        return false;
                    }
                } else if q.is_empty()
                    && !match self.source {
                        Source::Project => s.track.is_some(),
                        Source::Synth => s.track.is_none() && !s.drum,
                        Source::Drums => s.track.is_none() && s.drum,
                        _ => false,
                    }
                {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                let words = format!(
                    "{} {} {}",
                    s.name,
                    s.subtitle,
                    prefs.tags.get(&s.key).map_or("", String::as_str)
                )
                .to_lowercase();
                q.split_whitespace().all(|t| words.contains(t))
            })
            .collect();
        let n = bank.len() + if show_files { self.hits.len() } else { 0 };
        ui.separator();
        let header = if self.source == Source::Collection {
            self.collection.as_str()
        } else if !q.is_empty() {
            "Results"
        } else {
            "Sounds"
        };
        ui.label(
            RichText::new(format!("{}    {n}", header.to_uppercase()))
                .color(DIM)
                .size(10.),
        );
        if n == 0 && self.filter.is_none() {
            if self.source == Source::Files && self.index.paths.is_empty() {
                if ui.button("Add a folder…").clicked()
                    && let Some(folder) = rfd::FileDialog::new().pick_folder()
                {
                    prefs.folders.insert(folder);
                    self.rescan(prefs)
                }
            } else {
                ui.label("No matching sounds");
            }
        }
        let height = (ui.available_height()
            - if self.selected.as_ref().is_some_and(Sound::audio) {
                162.
            } else {
                116.
            })
        .max(44.);
        ScrollArea::vertical()
            .id_salt(("library", &q, self.source as u8, &self.collection))
            .max_height(height)
            .auto_shrink([false, false])
            .show_rows(ui, 38., n, |ui, rows| {
                for i in rows {
                    let entry;
                    let s = if i < bank.len() {
                        bank[i]
                    } else {
                        let j = self.hits[i - bank.len()];
                        entry = Sound::file(&self.index.paths[j], j);
                        &entry
                    };
                    let r = row(
                        ui,
                        s,
                        self.selected.as_ref().is_some_and(|sel| sel.key == s.key),
                        prefs.stars.contains(&s.key),
                    );
                    if r.clicked() {
                        self.selected = Some(s.clone());
                        clicked = Some((s.clone(), r.double_clicked()));
                    }
                }
            });
        clicked
    }
}

impl App {
    pub fn browser(&mut self, ui: &mut Ui) {
        let b = &mut self.browser;
        let changed = !b.project.ptr_eq(&Arc::downgrade(&self.client.project));
        if changed {
            b.project = Arc::downgrade(&self.client.project);
            b.bank = Arc::new(library(&self.client.project, &self.root));
        }
        let bank = b.bank.clone();
        if self.track != b.last_track
            || (changed && b.selected.as_ref().is_some_and(|s| s.track.is_some()))
        {
            b.last_track = self.track.clone();
            b.selected = bank
                .iter()
                .find(|s| s.track.as_ref() == Some(&self.track))
                .cloned();
        }
        let clicked = b.list(ui, &mut self.prefs, &bank);
        let mut audition = false;
        if let Some((s, double)) = clicked {
            if let Some(id) = &s.track {
                self.pick_track(id)
            }
            audition = double;
        }
        let tick = self.tick();
        let p = &self.client.project;
        let bpm = tempo_at(&p.tempo, tick);
        let tonic = p
            .keys
            .iter()
            .rev()
            .find(|k| k.at <= tick)
            .map_or(0, |k| k.tonic);
        let b = &mut self.browser;
        let Some(s) = b.selected.clone() else { return };
        ui.separator();
        ui.horizontal(|ui| {
            let star = self.prefs.stars.contains(&s.key);
            let (rect, response) = ui.allocate_exact_size(vec2(24., 24.), Sense::click());
            response.widget_info(|| {
                WidgetInfo::selected(Role::Button, true, star, format!("Favourite {}", s.name))
            });
            if response.has_focus() || response.hovered() {
                ui.painter().rect_filled(rect, 4, EDGE);
            }
            star_icon(
                ui.painter(),
                rect.center(),
                if star { MINT } else { DIM },
                star,
            );
            if response.on_hover_text("Toggle favourite").clicked() {
                toggle(&mut self.prefs.stars, &s.key);
                b.refresh = true;
            }
            ui.add(Label::new(RichText::new(display_name(&s)).strong()).truncate());
        });
        let mut tags = self.prefs.tags.get(&s.key).cloned().unwrap_or_default();
        let edit = ui.add(
            TextEdit::singleline(&mut tags)
                .hint_text("Tags · warm 120bpm Am")
                .desired_width(f32::INFINITY),
        );
        edit.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Sound tags"));
        if edit.changed() {
            if tags.is_empty() {
                self.prefs.tags.remove(&s.key);
            } else {
                self.prefs.tags.insert(s.key.clone(), tags.clone());
            }
            b.refresh = true;
        }
        if s.audio() {
            ui.horizontal(|ui| {
                for (v, name) in ["Original", "Tempo", "Key"].into_iter().enumerate() {
                    ui.selectable_value(&mut b.mode, v as u8, name);
                }
            })
            .response
            .on_hover_text(
                "Tempo preserves pitch using spectral stretch. Key changes playback speed.",
            );
        }
        let speed = if s.audio() {
            rate(b.mode, &format!("{} {tags}", s.name), bpm, tonic)
        } else {
            Some(1.)
        };
        if speed.is_none() {
            ui.small(if b.mode == 1 {
                "Add a tempo tag e.g. 120bpm"
            } else {
                "Add a key tag e.g. Am"
            });
        }
        let previewable = s.audio() || s.file.is_none();
        let mut add = false;
        ui.horizontal(|ui| {
            let playing = self.client.status["preview"] == true;
            if ui
                .add_enabled(
                    playing || previewable && speed.is_some(),
                    Button::new(
                        RichText::new(if playing { "Stop" } else { "Preview" }).color(MINT),
                    ),
                )
                .clicked()
            {
                if playing {
                    self.client.command(json!({"op":"stop_preview"}))
                } else {
                    audition = true;
                }
            }
            if s.track.is_none() {
                add = ui
                    .button(if s.file.is_some() {
                        "Import"
                    } else {
                        "+ Add track"
                    })
                    .clicked()
            }
        });
        if audition
            && previewable
            && let Some(speed) = speed
        {
            let mut cmd = s.preview(tonic, speed);
            if b.mode == 1 && s.audio() {
                cmd["stretch"] = json!(true);
            }
            self.client.command(cmd)
        }
        if add {
            if let Some(path) = &s.file {
                self.client.import(path)
            } else {
                self.new_track(&s.name, "instrument")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching_uses_bpm_or_nearest_pitch_and_accepts_tag_overrides() {
        let ramp = [
            Tempo {
                linear: true,
                ..Default::default()
            },
            Tempo {
                at: 3840,
                bpm: alujo_time::MicroBpm::from_bpm(160.),
                linear: false,
                ..Default::default()
            },
        ];
        assert_eq!(tempo_at(&ramp, 1920), 140.);
        assert_eq!(tempo_at(&ramp, 5000), 160.);
        assert_eq!(metadata("kit_112BPM_G#m"), (Some(112.), Some(8)));
        assert_eq!(metadata("chord Bb min 80 bpm"), (Some(80.), Some(10)));
        assert_eq!(rate(1, "122bpm 100bpm", 120., 0), Some(1.2));
        assert_eq!(rate(2, "Bm", 120., 0), Some(2f64.powf(1. / 12.)));
        assert_eq!(rate(1, "unknown", 120., 0), None);
        assert_eq!(rate(0, "unknown", 120., 0), Some(1.));
    }
}
