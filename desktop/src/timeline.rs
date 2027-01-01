use super::*;

pub struct Drag {
    base: u64,
    source: Arc<Project>,
    ids: BTreeSet<String>,
    action: Action,
    dt: i64,
    dy: i32,
}
#[derive(Default)]
pub struct Timeline {
    pub drag: Option<Drag>,
    pub offset: f32,
    pub span: f32,
    pub knife: bool,
    pub follow: bool,
    pub grid: i64,
    pub marquee: Option<Pos2>,
    pub peaks: Peaks,
    pub previews: BTreeMap<String, (Color32, gpu::Layer)>,
    pub preview_revision: u64,
}
type Pair = (f32, f32);
type Levels = [Vec<Pair>; 3];
#[derive(Default)]
pub struct Peaks {
    ready: BTreeMap<String, Levels>,
    pending: BTreeMap<String, std::sync::mpsc::Receiver<Levels>>,
}
fn read_peaks(path: &Path) -> alujo_studio::Result<Levels> {
    let mut reader = alujo_studio::audio::ClipReader::open(path)?;
    let mut pos = 0;
    let mut out = Levels::default();
    // Align chunks to all three resolutions (64, 512, 4096 frames).
    let mut block = vec![[0.; 2]; 16384];
    while pos < reader.frames() {
        let n = reader.read(pos, &mut block)?;
        for (dst, part) in out.iter_mut().zip(levels(&block[..n])) {
            dst.extend(part);
        }
        pos += n as u64;
    }
    Ok(out)
}

fn levels(pcm: &[[f32; 2]]) -> Levels {
    let mut coarse = Vec::new();
    let mut layer = pcm
        .chunks(64)
        .map(|s| {
            s.iter()
                .flatten()
                .fold((0f32, 0f32), |(x, y), &v| (x.min(v), y.max(v)))
        })
        .collect::<Vec<_>>();
    for _ in 0..2 {
        let next = layer
            .chunks(8)
            .map(|s| {
                s.iter()
                    .fold((0f32, 0f32), |(x, y), &(a, b)| (x.min(a), y.max(b)))
            })
            .collect();
        coarse.push(layer);
        layer = next;
    }
    [coarse.remove(0), coarse.remove(0), layer]
}
fn clip_peaks(p: &Project, root: &Path, id: &str) -> alujo_studio::Result<Levels> {
    let mut reader = alujo_kernel::engine::ClipReader::open(p, root, id)?;
    // Bound peak memory for pathological multi-hour loops.
    if reader.frames() > 268_435_456 {
        return Ok(Levels::default());
    }
    let mut out = Levels::default();
    let mut buf = vec![[0.; 2]; 16384];
    for start in (0..reader.frames()).step_by(buf.len()) {
        let n = reader.read(start, &mut buf)?;
        for (dst, part) in out.iter_mut().zip(levels(&buf[..n])) {
            dst.extend(part);
        }
    }
    Ok(out)
}
impl Peaks {
    fn samples(
        &mut self,
        root: &Path,
        key: &str,
        processed: Option<(Arc<Project>, String)>,
    ) -> Option<&Levels> {
        self.pending.retain(|k, rx| match rx.try_recv() {
            Ok(data) => {
                self.ready.insert(k.clone(), data);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        // The GPU layer owns the finished geometry. Bound peak storage across
        // edits even when a small number of source files are very long.
        if self.ready.len() > 256
            || self.ready.values().flatten().map(Vec::len).sum::<usize>() > 16_777_216
        {
            self.ready.retain(|name, _| name == key);
        }
        if !self.ready.contains_key(key)
            && !self.pending.contains_key(key)
            && self.pending.len() < 2
        {
            let root = root.to_owned();
            let name = key.to_owned();
            let (tx, rx) = std::sync::mpsc::channel();
            self.pending.insert(key.into(), rx);
            std::thread::spawn(move || {
                let data = if let Some((p, id)) = processed {
                    clip_peaks(&p, &root, &id)
                } else {
                    read_peaks(&root.join("assets").join(format!("{name}.wav")))
                };
                let _ = tx.send(data.unwrap_or_default());
            });
        }
        self.ready.get(key)
    }
}
// Match studio::engine::events. Clip trims are timeline ticks converted
// through the tempo map before applying the transposed playback rate.
fn source_window(
    map: &alujo_time::TempoMap,
    c: &Clip,
    d: &Content,
    frames: usize,
    tick: i64,
    until: i64,
) -> std::ops::Range<usize> {
    let frame = |t| map.frame_at(alujo_time::Tick(t)).0;
    let mut base = c.at - c.offset;
    let mut stop = until.min(c.at + c.length);
    if let Some(period) = c.loop_ticks {
        base += (tick - base).div_euclid(period) * period;
        stop = stop.min(base + period);
    }
    let begin = base.max(c.at);
    let shift = c.elapsed_in(map, begin, d.frame_locked())
        - c.audio.as_ref().map_or(0, |a| i64::from(a.delay));
    let rate = 2f64.powf(c.transpose as f64 / 12.);
    let offset = |t| ((shift + frame(t) - frame(begin)).max(0) as f64 * rate) as usize;
    let a = offset(tick);
    let b = offset(stop).max(a.saturating_add(1));
    let start = d.start_frame;
    let end = d.end_frame.unwrap_or(frames).min(frames);
    if d.reverse {
        end.saturating_sub(b).max(start)..end.saturating_sub(a).max(start)
    } else {
        start.saturating_add(a).min(end)..start.saturating_add(b).min(end)
    }
}

fn waveform(
    map: &alujo_time::TempoMap,
    c: &Clip,
    d: &Content,
    frames: usize,
    peaks: &Levels,
    shade: Color32,
    processed: bool,
) -> gpu::Layer {
    // Bounded per clip, independent of current zoom and scroll. The coarser
    // levels cover broad windows without skipping transients between columns.
    let mut out = Vec::new();
    let count = peaks[0].len().clamp(1, 8192) as i64;
    let step = (c.length + count - 1) / count;
    let mut x = 0;
    while x < c.length {
        let mut x1 = (x + step).min(c.length);
        if let Some(period) = c.loop_ticks.filter(|&len| len >= step) {
            x1 = x1.min(x + period - (x + c.offset) % period);
        }
        let window = if processed {
            let local = |dt| {
                (map.frame_at(alujo_time::Tick(c.at + dt)).0
                    - map.frame_at(alujo_time::Tick(c.at)).0) as usize
            };
            local(x)..local(x1)
        } else {
            source_window(map, c, d, frames, c.at + x, c.at + x1)
        };
        let (layer, size) = match window.len() {
            0..=4095 => (0, 64),
            4096..=32767 => (1, 512),
            _ => (2, 4096),
        };
        if !window.is_empty() {
            let (lo, hi) = peaks[layer]
                .get(window.start / size..window.end.div_ceil(size))
                .unwrap_or_default()
                .iter()
                .fold((0f32, 0f32), |(a, b), &(l, h)| (a.min(l), b.max(h)));
            out.push((
                Rect::from_min_max(
                    pos2(x as f32, (1. - hi) * 0.5),
                    pos2(x1 as f32, (1. - lo) * 0.5),
                ),
                shade,
            ));
        }
        x = x1;
    }
    gpu::Layer::new(out)
}
pub fn draw_pattern(
    out: &mut Vec<(Rect, Color32)>,
    r: Rect,
    view: Rect,
    c: &Clip,
    content: &Content,
    col: Color32,
) {
    let Some(low) = content.notes.values().map(|n| n.key).min() else {
        return;
    };
    let high = content.notes.values().map(|n| n.key).max().unwrap();
    let unit = r.width() / c.length as f32;
    let period = c.loop_ticks.unwrap_or(c.length).max(1);
    let cycle_w = period as f32 * unit;
    if cycle_w < 0.8 && c.loop_ticks.is_some() {
        out.push((r.shrink2(vec2(0., r.height() * 0.35)), col));
        return;
    }
    let start = (((view.left() - r.left()).max(0.) / unit) as i64 + c.offset) / period;
    let first = if c.loop_ticks.is_some() { start } else { 0 };
    let last = if c.loop_ticks.is_some() {
        (c.offset + c.length - 1) / period
    } else {
        0
    };
    let mut budget = 250_000usize;
    for i in first..=last {
        let Some(left) = budget.checked_sub(content.notes.len()) else {
            break;
        };
        budget = left;
        let origin = r.left() + (period * i - c.offset) as f32 * unit;
        if origin > view.right() {
            break;
        }
        for n in content.notes.values() {
            let x = origin + unit * n.at as f32;
            let y =
                r.top() + (high - n.key) as f32 / (high - low).max(1) as f32 * (r.height() - 2.);
            let b =
                Rect::from_min_size(pos2(x, y), vec2((unit * n.length as f32 - 0.6).max(1.), 2.))
                    .intersect(r)
                    .intersect(view);
            if b.is_positive() {
                out.push((b, if n.mute { DIM } else { col }))
            }
        }
    }
}
pub fn snap(delta: f32, grid: i64, ignore: bool) -> i64 {
    let g = if ignore { 1 } else { grid.max(1) };
    (delta / g as f32).round() as i64 * g
}
pub fn zoom(t: &mut Timeline, factor: f32, anchor: f32) {
    let next = (t.span / factor).clamp(1., 512.);
    t.offset = (t.offset + anchor * (t.span - next)).max(0.);
    t.span = next;
}
impl App {
    pub fn timeline(&mut self, ui: &mut Ui) {
        let p = self.client.project.clone();
        let rows = tracks(&p);
        ui.horizontal(|ui| {
            if ui.button("Audio edits").clicked() {
                self.audio_edit.open = true;
            }
            let open = p.pins.values().filter(|pin| !pin.resolved).count();
            if ui.button(format!("Comments · {open}")).clicked() {
                self.open_comments()
            }
            ui.separator();
            ui.selectable_value(&mut self.time.knife, false, "Select");
            ui.selectable_value(&mut self.time.knife, true, "Split");
            if ui.button("+ Clip").clicked() {
                self.run("clip")
            }
            ui.menu_button("+ Track", |ui| {
                for (name, kind) in [
                    ("Instrument", "instrument"),
                    ("Drums", "instrument"),
                    ("Audio", "audio"),
                    ("Group", "group"),
                    ("Return", "return"),
                    ("MIDI", "midi"),
                ] {
                    if ui.button(name).clicked() {
                        self.new_track(
                            match name {
                                "Instrument" | "MIDI" => "keys",
                                "Drums" => "studio",
                                _ => name,
                            },
                            kind,
                        );
                        ui.close()
                    }
                }
            });
            ui.menu_button("Track", |ui| {
                for id in ["track_properties", "track_up", "track_down", "track_delete"] {
                    let c = COMMANDS.iter().find(|c| c.id == id).unwrap();
                    if ui
                        .add_enabled(self.enabled(id), Button::new(c.title))
                        .clicked()
                    {
                        self.run(id);
                        ui.close();
                    }
                }
            });
            ComboBox::from_id_salt("snap")
                .selected_text(format!("Snap  1/{}", BAR / self.time.grid))
                .show_ui(ui, |ui| {
                    for n in [1, 2, 4, 8, 12, 16, 24, 32, 64] {
                        ui.selectable_value(&mut self.time.grid, BAR / n, format!("1/{n}"));
                    }
                })
                .response
                .widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, "Playlist snap grid"));
            ui.toggle_value(&mut self.time.follow, "Follow");
            for (id, name) in [
                ("structure", "Sections"),
                ("out", "−"),
                ("in", "+"),
                ("fit", "Fit"),
            ] {
                self.button(ui, id, name, false);
            }
        });
        let tick = self.tick();
        let head = if ui.available_width() > 810. {
            183.
        } else {
            143.
        };
        let width = (ui.available_width() - head - 12.).max(50.);
        let view_left = ui.cursor().left() + head;
        let area = ui.available_rect_before_wrap();
        let (zoom_delta, dx, pos) = ui.input(|i| {
            (
                i.zoom_delta(),
                i.smooth_scroll_delta.x,
                i.pointer.hover_pos(),
            )
        });
        if let Some(mouse) = pos.filter(|v| area.contains(*v)) {
            zoom(
                &mut self.time,
                zoom_delta,
                ((mouse.x - view_left) / width).clamp(0., 1.),
            );
            self.time.offset = (self.time.offset - dx / width * self.time.span).max(0.);
        }
        // Viewport units are whole notes. Meter determines the grid, not the time scale.
        let bar = BAR;
        let scale = width / self.time.span / bar as f32;
        if self.time.follow && self.client.status["playing"] == true {
            self.time.offset = (tick as f32 / bar as f32 - self.time.span * 0.35).max(0.);
        }
        let start = self.time.offset * bar as f32;
        let to_x = |t: i64| view_left + (t as f32 - start) * scale;
        let to_tick = |x: f32| ((x - view_left) / scale + start).max(0.);
        let (r, _) = ui.allocate_exact_size(vec2(head + width, 44.), Sense::hover());
        let ruler = Rect::from_min_max(pos2(view_left, r.top()), r.max);
        let rp = ui.painter().with_clip_rect(ruler.intersect(ui.clip_rect()));
        rp.rect_filled(ruler, 0, WELL);
        text(
            ui,
            pos2(r.left() + 7., r.center().y),
            &format!("TRACKS    {}", rows.len()),
            11.,
            DIM,
        );
        for (i, (_, s)) in p.sections.iter().enumerate() {
            let b = Rect::from_min_max(
                pos2(to_x(s.at), r.top()),
                pos2(to_x(s.at + s.length), r.top() + 21.),
            )
            .intersect(ruler);
            if b.is_positive() {
                rp.rect_filled(b, 0, PANEL.lerp_to_gamma(color(i), 0.19));
                rp.rect_filled(Rect::from_min_size(b.min, vec2(2., 21.)), 0, color(i));
                rp.with_clip_rect(b.intersect(ui.clip_rect())).text(
                    b.left_center() + vec2(6., 0.),
                    Align2::LEFT_CENTER,
                    &s.name,
                    FontId::proportional(12.),
                    FG,
                );
            }
        }
        let mut lines = Vec::new();
        let (mut n, mut at, _) = p.bar_at(start as i64);
        let mut label_x = ruler.left() - 42.;
        while at <= to_tick(ruler.right()) as i64 {
            let x = to_x(at);
            lines.push((n, x));
            if x >= label_x + 41. && x >= ruler.left() - 0.5 {
                rp.text(
                    pos2(x + 3., r.top() + 24.),
                    Align2::LEFT_TOP,
                    (n + 1).to_string(),
                    FontId::monospace(11.),
                    DIM,
                );
                label_x = x;
            }
            n += 1;
            at += p.bar_at(at).2.max(1);
        }
        let mut pinned = BTreeSet::new();
        for pin in p.pins.values().filter(|v| !v.resolved) {
            if let Some(location) = alujo_studio::comments::locate(&p, pin) {
                if let Some(track) = location.track {
                    pinned.insert(track);
                }
                if let Some(tick) = location.tick
                    && !location.outside
                {
                    rp.circle_filled(pos2(to_x(tick) + 3., r.top() + 22.), 3., comments::AMBER);
                }
            }
        }
        for m in p.markers.values() {
            rp.text(
                pos2(to_x(m.at), r.bottom()),
                Align2::LEFT_BOTTOM,
                format!("◆ {}", m.name),
                FontId::proportional(10.),
                MINT,
            );
        }
        let ruler_resp = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag());
        if (ruler_resp.clicked() || ruler_resp.dragged())
            && let Some(pos) = ruler_resp.interact_pointer_pos()
        {
            self.client
                .command(json!({"op":"locate","tick":snap(to_tick(pos.x),self.time.grid,ui.input(|i|i.modifiers.alt))}))
        }
        let h = ((ui.available_height() - 21.) / rows.len().max(1) as f32).clamp(38., 66.);
        let mods = ui.input(|i| i.modifiers);
        let avail = ui.available_height();
        let mut boxes = vec![];
        if self.time.preview_revision != self.client.revision {
            self.time.previews.clear();
            self.time.preview_revision = self.client.revision;
        }
        let mut tempo = None;
        ScrollArea::vertical()
            .id_salt("lanes")
            .max_height((avail - 21.).max(35.))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                for (n, id) in rows.iter().enumerate() {
                    let t = &p.tracks[id];
                    let col = color(n);
                    let (r, _) = ui.allocate_exact_size(vec2(width + head, h), Sense::hover());
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let y = r.top();
                    let hr = Rect::from_min_max(r.min, pos2(view_left, r.bottom() - 1.));
                    let row = Rect::from_min_max(pos2(view_left, y), r.max - vec2(0., 1.));
                    let selected = self.track == *id;
                    let paint = ui.painter();
                    paint.rect_filled(
                        hr,
                        0,
                        if selected {
                            PANEL.lerp_to_gamma(col, 0.14)
                        } else {
                            PANEL
                        },
                    );
                    paint.rect_filled(Rect::from_min_size(hr.min, vec2(3., hr.height())), 0, col);
                    if pinned.contains(id) {
                        paint.circle_filled(hr.left_top() + vec2(6., 9.), 3., comments::AMBER);
                    }
                    let name = hr.shrink2(vec2(9., 1.)).with_max_x(hr.right() - 62.);
                    let pen = paint.with_clip_rect(name.intersect(ui.clip_rect()));
                    pen.text(
                        name.left_top() + vec2(1., 5.),
                        Align2::LEFT_TOP,
                        &t.name,
                        FontId::proportional(13.),
                        FG,
                    );
                    pen.text(
                        name.left_bottom() - vec2(0., 4.),
                        Align2::LEFT_BOTTOM,
                        t.chain
                            .first()
                            .and_then(|key| p.devices[key].preset.as_deref())
                            .unwrap_or(if t.role.is_empty() { &t.kind } else { &t.role }),
                        FontId::proportional(10.),
                        DIM,
                    );
                    let title = ui
                        .interact(name, ui.scope_id().with(("track", id)), Sense::click())
                        .on_hover_text(&t.name);
                    title.widget_info(|| {
                        WidgetInfo::labeled(Role::Button, true, format!("Select track {}", t.name))
                    });
                    if title.clicked() {
                        self.pick_track(id)
                    }
                    for (i, (what, flag, short)) in [("mute", t.mute, "M"), ("solo", t.solo, "S")]
                        .iter()
                        .enumerate()
                    {
                        let b = Rect::from_center_size(
                            pos2(hr.right() - 47. + i as f32 * 23., hr.center().y),
                            vec2(21., 21.),
                        );
                        if ui
                            .place(b, Button::new(*short).selected(*flag))
                            .on_hover_text(format!("{what} {}", t.name))
                            .clicked()
                        {
                            self.update_track(id, json!({(*what):!*flag}))
                        }
                    }
                    let peak = self.client.status["meters"][id]["peak"]
                        .as_f64()
                        .unwrap_or(0.)
                        .clamp(0., 1.) as f32;
                    let meter = Rect::from_min_max(
                        pos2(hr.right() - 9., y + 5.),
                        pos2(hr.right() - 5., r.bottom() - 5.),
                    );
                    ui.painter().rect_filled(meter, 1, WELL);
                    ui.painter().rect_filled(
                        meter.with_min_y(meter.bottom() - peak * meter.height()),
                        1,
                        MINT,
                    );
                    let pen = ui.painter().with_clip_rect(row.intersect(ui.clip_rect()));
                    pen.rect_filled(row, 0, if selected { PANEL } else { WELL });
                    let mut instances = vec![];
                    let mut labels = vec![];
                    let mut previews = vec![];
                    for &(x, bx) in &lines {
                        instances.push((
                            Rect::from_min_size(pos2(bx, y), vec2(1., h)),
                            if x % 4 == 0 { EDGE } else { DARK },
                        ));
                    }
                    let mut hit = None;
                    for (cid, c) in p.clips.iter().filter(|(_, c)| c.track == *id) {
                        let full = Rect::from_min_max(
                            pos2(to_x(c.at), y + 3.),
                            pos2(to_x(c.at + c.length) - 1., r.bottom() - 3.),
                        );
                        if !full.intersects(row) {
                            continue;
                        }
                        let b = full.intersect(row);
                        if !b.is_positive() {
                            continue;
                        }
                        boxes.push((cid.clone(), b));
                        let sel = self.selected.contains(cid);
                        let linked = p
                            .clips
                            .get(&self.clip)
                            .is_some_and(|v| v.content == c.content && cid != &self.clip);
                        let shade = if c.mute || t.mute { DIM } else { col };
                        instances.push((
                            b,
                            if sel || linked {
                                shade
                            } else {
                                WELL.lerp_to_gamma(shade, 0.45)
                            },
                        ));
                        instances.push((
                            b.shrink(1.),
                            WELL.lerp_to_gamma(shade, if sel { 0.32 } else { 0.18 }),
                        ));
                        instances.push((
                            b.shrink(1.).with_max_y(b.top() + 15.),
                            if sel {
                                shade
                            } else {
                                PANEL.lerp_to_gamma(shade, 0.31)
                            },
                        ));
                        let cr = full.shrink2(vec2(2., 3.)).with_min_y(full.top() + 17.);
                        let content = &p.contents[&c.content];
                        if cr.is_positive() {
                            let wave = content.asset.is_some();
                            let cache = &mut self.time.previews;
                            if cache.get(cid).is_none_or(|(tint, _)| *tint != shade) {
                                let layer = if let Some(asset) = &content.asset {
                                    let processed = content.warp.is_some()
                                        || c.fade_in > 0
                                        || c.fade_out > 0
                                        || c.gain_db != 0.
                                        || c.audio.as_ref().is_some_and(|a| {
                                            a.invert || a.delay > 0 || !a.line.is_empty()
                                        });
                                    let key = if processed {
                                        format!("clip/{}/{cid}", self.time.preview_revision)
                                    } else {
                                        asset.clone()
                                    };
                                    self.time
                                        .peaks
                                        .samples(
                                            &self.root,
                                            &key,
                                            processed.then(|| (p.clone(), cid.clone())),
                                        )
                                        .and_then(|peaks| {
                                            let map = tempo
                                                .get_or_insert_with(|| p.tempo_map().ok())
                                                .as_ref()?;
                                            Some(waveform(
                                                map,
                                                c,
                                                content,
                                                p.assets.get(asset)?.frames,
                                                peaks,
                                                shade,
                                                processed,
                                            ))
                                        })
                                } else {
                                    let mut notes = vec![];
                                    let world =
                                        Rect::from_min_size(Pos2::ZERO, vec2(c.length as f32, 48.));
                                    draw_pattern(&mut notes, world, world, c, content, shade);
                                    Some(gpu::Layer::new(notes))
                                };
                                if let Some(layer) = layer {
                                    // A viewport can scroll past thousands of clips.
                                    // Discard off-screen geometry before retaining more.
                                    if cache.len() >= 512 {
                                        cache.retain(|k, _| {
                                            p.clips.get(k).is_some_and(|v| {
                                                to_x(v.at + v.length) >= view_left
                                                    && to_x(v.at) <= view_left + width
                                            })
                                        });
                                    }
                                    cache.insert(cid.clone(), (shade, layer));
                                }
                            }
                            if let Some((_, layer)) = cache.get(cid) {
                                let scale = vec2(
                                    cr.width() / c.length as f32,
                                    if wave {
                                        cr.height()
                                    } else {
                                        (cr.height() - 2.) / 46.
                                    },
                                );
                                let style = if wave {
                                    [0., 1., 0., 1.]
                                } else {
                                    [-0.6, 0., 1., 2.]
                                };
                                previews.push((layer.clone(), cr, scale, style));
                            }
                        }
                        if b.width() > 18. {
                            labels.push((
                                b,
                                format!(
                                    "{}{}",
                                    if linked { "↔  " } else { "" },
                                    if c.name.is_empty() {
                                        t.name.clone()
                                    } else {
                                        format!(
                                            "{}  {}",
                                            t.chain
                                                .first()
                                                .and_then(|key| p.devices[key].preset.as_deref())
                                                .unwrap_or(""),
                                            c.name
                                        )
                                    }
                                ),
                                if sel { WELL } else { FG },
                            ))
                        }
                        if let Some(mouse) = pos
                            && b.contains(mouse)
                        {
                            hit = Some((cid.clone(), full))
                        }
                    }
                    gpu::rects(ui, row, instances);
                    for (layer, cr, scale, style) in previews {
                        layer.draw(ui, row.intersect(cr), cr.min, scale, style);
                    }
                    for (b, s, c) in labels {
                        pen.with_clip_rect(b.intersect(ui.clip_rect())).text(
                            b.min + vec2(4., 1.),
                            Align2::LEFT_TOP,
                            s,
                            FontId::proportional(11.),
                            c,
                        );
                    }
                    if let Some(d) = &self.time.drag {
                        for key in &d.ids {
                            if let Some(c) = d.source.clips.get(key) {
                                let resize = matches!(d.action, Action::Resize | Action::Loop);
                                if rows.iter().position(|k| k == &c.track).is_some_and(|a| {
                                    (a as i32 + if resize { 0 } else { d.dy })
                                        .clamp(0, rows.len() as i32 - 1)
                                        == n as i32
                                }) {
                                    let x = to_x(c.at + if resize { 0 } else { d.dt });
                                    let right = to_x(c.at + c.length + d.dt);
                                    pen.rect_stroke(
                                        Rect::from_min_max(
                                            pos2(x, y + 2.),
                                            pos2(right.max(x + 2.), r.bottom() - 2.),
                                        ),
                                        3,
                                        Stroke::new(2., MINT),
                                        StrokeKind::Inside,
                                    );
                                }
                            }
                        }
                    }
                    pen.vline(to_x(tick), row.y_range(), Stroke::new(1.5, FG));
                    let resp = ui.interact(
                        row,
                        ui.scope_id().with(("lane", id)),
                        Sense::click_and_drag(),
                    );
                    resp.widget_info(|| {
                        WidgetInfo::labeled(Role::Button, true, format!("{} Playlist lane", t.name))
                    });
                    if resp.hovered()
                        && let Some((_, b)) = &hit
                        && pos.is_some_and(|m| m.x > b.right() - 7.)
                    {
                        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal)
                    }
                    if (resp.clicked() || resp.double_clicked() || resp.drag_started())
                        && let Some(mouse) = resp.interact_pointer_pos()
                    {
                        let origin = if resp.drag_started() {
                            ui.input(|i| i.pointer.press_origin()).unwrap_or(mouse)
                        } else {
                            mouse
                        };
                        if resp.drag_started() {
                            hit = boxes
                                .iter()
                                .rev()
                                .find(|(_, b)| b.contains(origin))
                                .cloned()
                        }
                        if let Some((cid, b)) = hit {
                            if !self.selected.contains(&cid) || !resp.drag_started() {
                                self.pick(&cid, mods.shift)
                            }
                            if resp.double_clicked() {
                                if self.time.knife {
                                    self.split(
                                        &cid,
                                        snap(to_tick(mouse.x), self.time.grid, mods.alt),
                                    )
                                } else {
                                    self.editor(Editor::Piano)
                                }
                            } else if resp.drag_started() {
                                let action = if origin.x > b.right() - 7. {
                                    if origin.y < b.center().y {
                                        Action::Loop
                                    } else {
                                        Action::Resize
                                    }
                                } else if mods.command {
                                    if mods.alt { Action::Link } else { Action::Copy }
                                } else {
                                    Action::Move
                                };
                                self.time.drag = Some(Drag {
                                    base: self.client.revision,
                                    source: p.clone(),
                                    ids: self.selected.clone(),
                                    action,
                                    dt: 0,
                                    dy: 0,
                                })
                            }
                        } else if resp.drag_started() {
                            self.time.marquee = Some(origin)
                        } else {
                            let at = snap(to_tick(mouse.x), self.time.grid, mods.alt);
                            self.track = id.clone();
                            self.selected.clear();
                            self.clip.clear();
                            if resp.double_clicked() {
                                self.create(at)
                            } else {
                                self.client.command(json!({"op":"locate","tick":at}))
                            }
                        }
                    }
                }
            });
        let released = ui.input(|i| i.pointer.any_released());
        if let Some(mouse) = pos {
            if let Some(origin) = self.time.marquee {
                let b = Rect::from_two_pos(origin, mouse);
                ui.painter()
                    .rect_stroke(b, 0, Stroke::new(1., MINT), StrokeKind::Inside);
                if released {
                    if !mods.shift {
                        self.selected.clear()
                    }
                    for (id, r) in boxes {
                        if r.intersects(b) {
                            self.selected.insert(id);
                        }
                    }
                    if let Some(id) = self.selected.first() {
                        self.clip = id.clone();
                        self.track = p.clips[id].track.clone()
                    }
                }
            }
            if let Some(d) = &mut self.time.drag
                && let Some(origin) = ui.input(|i| i.pointer.press_origin())
            {
                d.dt = snap((mouse.x - origin.x) / scale, self.time.grid, mods.alt);
                d.dy = ((mouse.y - origin.y) / h).round() as i32;
            }
        }
        if released {
            self.time.marquee = None;
            if let Some(d) = self.time.drag.take() {
                let (ops, sel) = transform(&d.source, &d.ids, d.action, d.dt, d.dy);
                if !ops.is_empty() {
                    self.submit_at(
                        match d.action {
                            Action::Copy => "copy",
                            Action::Move => "later",
                            Action::Link => "linked",
                            Action::Resize | Action::Loop => "longer",
                        },
                        d.base,
                        ops,
                    );
                    self.selected = sel;
                    self.clip = self.selected.first().cloned().unwrap_or_default();
                }
            }
        }
        let max = (p.end_tick() as f32 / bar as f32 + 4. - self.time.span)
            .max(1.)
            .max(self.time.offset);
        ui.spacing_mut().slider_width = width - 10.;
        ui.horizontal(|ui| {
            ui.add_space(head);
            ui.add(
                Slider::new(&mut self.time.offset, 0.0..=max)
                    .show_value(false)
                    .text(""),
            )
            .widget_info(|| {
                WidgetInfo::slider(true, f64::from(self.time.offset), "Scroll Playlist")
            });
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grids_and_zoom() {
        assert_eq!(snap(13., 8, false), 16);
        assert_eq!(snap(13., 8, true), 13);
        let mut t = Timeline {
            span: 16.,
            offset: 2.,
            ..Default::default()
        };
        zoom(&mut t, 2., 0.25);
        assert_eq!((t.span, t.offset), (8., 4.));
    }
    #[test]
    fn trimmed_waveforms_use_audio_engine_offsets() {
        let p = Project::default();
        let map = p.tempo_map().unwrap();
        let beat = map.frame_at(alujo_time::Tick(PPQ)).0 as usize;
        let mut c = Clip {
            at: PPQ,
            offset: PPQ,
            length: 3 * PPQ,
            ..Default::default()
        };
        let mut data = Content {
            start_frame: 128,
            end_frame: Some(128 + beat * 3),
            ..Default::default()
        };
        let at = |c: &Clip, d: &Content, t| source_window(&map, c, d, 128 + beat * 5, t, t + PPQ);
        assert_eq!(at(&c, &data, PPQ), 128 + beat..128 + beat * 2);
        assert!(at(&c, &data, 3 * PPQ).is_empty());
        data.reverse = true;
        assert_eq!(at(&c, &data, 2 * PPQ), 128..128 + beat);
        c.loop_ticks = Some(2 * PPQ);
        assert_eq!(at(&c, &data, 2 * PPQ), 128 + beat * 2..128 + beat * 3);
        data.reverse = false;
        c.transpose = 12;
        assert_eq!(at(&c, &data, PPQ), 128 + beat * 2..128 + beat * 3);
    }
    #[test]
    fn streamed_peaks_match_all_layers_across_block_boundaries() {
        let path = std::env::temp_dir().join(format!("alujo-peaks-{}.wav", std::process::id()));
        let mut s = vec![[0., 0.]; 49157];
        for (i, frame) in s.iter_mut().enumerate() {
            *frame = [((i % 79) as f32) / 80., -((i % 31) as f32) / 32.];
        }
        alujo_studio::audio::write(&path, 48000, &s, 32, 0).unwrap();
        assert_eq!(read_peaks(&path).unwrap(), levels(&s));
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn minmax() {
        let mut s = vec![[0., 0.]; 4097];
        s[4095] = [-0.6, 0.7];
        let v = levels(&s);
        assert_eq!(v[2], vec![(-0.6, 0.7), (0., 0.)]);
    }
}
