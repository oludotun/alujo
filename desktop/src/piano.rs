//! Graphite piano roll. UI state never mutates the project directly.
//! Drags hold a preview until release and emit one batch of studio operations.
mod edit;
mod midi;
mod selection;
#[cfg(test)]
mod tests;
mod view;

use alujo_studio::model::{Clip, Content, Map, Note, Point, Project};
use alujo_time::PPQ;
use edit::*;
use eframe::egui::{self, Color32, Pos2, Rect, Ui, pos2, vec2};
use serde_json::{Value, json};
use view::View;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    Draw,
    Select,
    Paint,
    Slice,
    Mute,
    Glue,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    Velocity,
    Release,
    Chance,
    Cc(u8),
    Pitch,
    Pressure,
    Timbre,
}
impl Lane {
    fn name(self) -> String {
        match self {
            Self::Velocity => "Velocity",
            Self::Release => "Release",
            Self::Chance => "Chance",
            Self::Cc(n) => return format!("CC {n}"),
            Self::Pitch => "Pitch",
            Self::Pressure => "Pressure",
            Self::Timbre => "Timbre",
        }
        .into()
    }
    fn expr(self) -> Option<&'static str> {
        match self {
            Self::Pitch => Some("pitch"),
            Self::Pressure => Some("pressure"),
            Self::Timbre => Some("timbre"),
            _ => None,
        }
    }
    fn value(self, n: &Note) -> Option<f64> {
        match self {
            Self::Velocity => Some(n.velocity),
            Self::Release => Some(n.release_velocity),
            Self::Chance => Some(n.chance),
            _ => None,
        }
    }
    fn to_unit(self, value: f64) -> f64 {
        if self == Self::Pitch {
            (value / 96. + 0.5).clamp(0., 1.)
        } else {
            value.clamp(0., 1.)
        }
    }
    fn set(self, n: &mut Note, t: i64, value: f64) {
        match self {
            Self::Velocity => n.velocity = value,
            Self::Release => n.release_velocity = value,
            Self::Chance => n.chance = value,
            Self::Cc(_) => (),
            other => {
                let points = n.expr.entry(other.expr().unwrap().to_string()).or_default();
                let tick = (t - n.at).clamp(0, n.length);
                if points.is_empty() && tick > 0 {
                    points.push(Point {
                        at: 0,
                        value: if other == Self::Timbre { 0.5 } else { 0. },
                    })
                }
                set_point(
                    points,
                    tick,
                    if other == Self::Pitch {
                        (value - 0.5) * 96.
                    } else {
                        value
                    },
                );
            }
        }
    }
}
struct Drag {
    anchor: Pos2,
    kind: Gesture,
}
enum Gesture {
    Insert(Vec<Note>),
    Marquee {
        current: Pos2,
        extend: bool,
    },
    Move {
        id: String,
        before: Map<Note>,
        notes: Map<Note>,
        resize: bool,
    },
    Adjust {
        id: String,
        note: Note,
        lane: Lane,
        rect: Rect,
    },
    Cc {
        lanes: Map<Vec<Point>>,
        key: String,
        rect: Rect,
    },
}

pub struct Piano {
    pub audition: Option<(u8, f64)>,
    tool: Tool,
    grid: i64,
    length: i64,
    velocity: f64,
    pitch: u8,
    cursor: i64,
    clip: String,
    selected: String,
    selection: std::collections::BTreeSet<String>,
    clipboard: Vec<Note>,
    copy_requested: bool,
    revision: u64,
    focus: Option<egui::Id>,
    cache: Option<view::Layers>,
    highlight: Option<view::Layers>,
    message: Option<&'static str>,
    top: i32,
    view_at: i64,
    zoom: f32,
    drag: Option<Drag>,
    lanes: Vec<Lane>,
    cc: u8,
    inline: Option<Lane>,
    lock: Lock,
    chords: bool,
    ghosts: bool,
    stamp: usize,
    inversion: usize,
    rhythm: Rhythm,
    midi: midi::Midi,
}
impl Default for Piano {
    fn default() -> Self {
        Self {
            audition: None,
            tool: Tool::Draw,
            grid: PPQ / 4,
            length: PPQ / 2,
            velocity: 0.8,
            pitch: 60,
            cursor: 0,
            clip: String::new(),
            selected: String::new(),
            selection: Default::default(),
            clipboard: vec![],
            copy_requested: false,
            revision: 0,
            focus: None,
            cache: None,
            highlight: None,
            message: None,
            top: 68,
            view_at: 0,
            zoom: 1.,
            drag: None,
            lanes: vec![Lane::Velocity],
            cc: 1,
            inline: None,
            lock: Lock::Off,
            chords: false,
            ghosts: true,
            stamp: 0,
            inversion: 0,
            rhythm: Rhythm::default(),
            midi: midi::Midi::default(),
        }
    }
}
impl Piano {
    /// Supply the current project version and playhead before showing the roll.
    pub fn sync(&mut self, revision: u64, tick: i64, playing: bool) {
        if revision != self.revision {
            self.cache = None;
            self.revision = revision;
        }
        self.midi.sync(tick, playing);
    }
    pub fn grid_focused(&self, ctx: &egui::Context) -> bool {
        self.focus.is_some_and(|id| ctx.memory(|m| m.has_focus(id)))
    }
    pub fn cancel(&mut self) {
        self.drag = None;
        self.midi.cancel();
        self.audition = None;
    }
    pub fn editing(&self) -> bool {
        self.drag.is_some() || self.midi.active()
    }
    pub fn selected_note_ids(&self, clip: &str) -> impl Iterator<Item = &String> {
        let active = self.clip == clip;
        self.selection.iter().filter(move |_| active)
    }
    pub fn active_note(&self, clip: &str) -> Option<&str> {
        (self.clip == clip && self.selection.contains(&self.selected))
            .then_some(self.selected.as_str())
    }
    pub fn focus_note(&mut self, p: &Project, clip: &str, note: &str) {
        if self.select_clip(p, clip)
            && let Some(n) = p.contents[&p.clips[clip].content].notes.get(note)
        {
            self.choose(note);
            self.cursor = n.at;
            self.pitch = n.key;
            self.top = (i32::from(n.key) + 3).min(127);
            self.view_at = n.at;
        }
    }
    fn select_clip(&mut self, p: &Project, id: &str) -> bool {
        let Some(c) = p.clips.get(id) else {
            self.cancel();
            return false;
        };
        let Some(data) = p.contents.get(&c.content).filter(|n| n.asset.is_none()) else {
            self.cancel();
            return false;
        };
        if self.clip != id {
            self.cancel();
            self.choose("");
            self.cache = None;
            self.clip = id.into();
            self.rhythm.seed = data
                .notes
                .values()
                .find_map(|n| n.expr.get("humanise_seed")?.first())
                .map_or(0, |p| (p.value as u32).min(999_999));
            self.zoom = 1.;
            self.cursor = bounds(c).0;
            self.view_at = self.cursor;
            self.top = data
                .notes
                .values()
                .map(|n| n.key)
                .max()
                .map_or(68, |key| i32::from(key) + 2)
                .min(127);
            self.pitch = data.notes.values().next().map_or(60, |n| n.key);
        }
        true
    }
    fn locked(&self, p: &Project, c: &Clip, at: i64, key: u8) -> u8 {
        if self.lock == Lock::Snap {
            snap(key, palette(p, c, at, self.chords))
        } else {
            key
        }
    }
    fn stamp(&self, p: &Project, c: &Clip, at: i64, key: u8) -> Vec<Note> {
        let root = self.locked(p, c, at, key);
        let tones = STAMPS[self.stamp].1;
        let mut notes = vec![];
        // Keep compound extensions above the new bass. Shift the complete
        // shape at the MIDI ceiling instead of wrapping individual pitches.
        let mut shape = Vec::with_capacity(tones.len());
        for &interval in tones.iter().cycle().skip(self.inversion).take(tones.len()) {
            let mut pitch = root + interval;
            while shape.last().is_some_and(|&last| last >= pitch) {
                pitch += 12;
            }
            shape.push(pitch);
        }
        let down = shape.last().unwrap().saturating_sub(127).div_ceil(12) * 12;
        for pitch in shape {
            let k = self.locked(p, c, at, pitch - down);
            if !notes.iter().any(|n: &Note| n.key == k) {
                notes.push(Note {
                    key: k,
                    at,
                    length: self.length.min(bounds(c).1 - at).max(1),
                    velocity: self.velocity,
                    ..Note::default()
                });
            }
        }
        notes
    }
    /// Also used by the keyboard command palette.
    pub fn step(&mut self, p: &Project, clip_id: &str, key: u8) -> Vec<Value> {
        if !self.select_clip(p, clip_id) || self.editing() {
            return vec![];
        }
        let c = &p.clips[clip_id];
        let (start, end) = bounds(c);
        self.cursor = self.cursor.clamp(start, end - 1);
        let notes = self.stamp(p, c, self.cursor, key.min(127));
        self.pitch = notes[0].key;
        self.audition = Some((self.pitch, self.velocity));
        self.cursor += self.grid;
        if self.cursor >= end {
            self.cursor = start
        }
        vec![add(&c.content, &notes)]
    }

    fn rhythm_menu(&mut self, ui: &mut Ui, p: &Project, c: &Clip, data: &Content) -> Vec<Value> {
        let mut ops = vec![];
        let r = &mut self.rhythm;
        ui.menu_button("Quantise", |ui| {
            ui.label(if self.selection.is_empty() {
                "Apply to this pattern"
            } else {
                "Apply to selected notes"
            });
            ui.add(
                egui::Slider::new(&mut r.strength, 0..=100)
                    .text("Strength")
                    .suffix("%"),
            );
            ui.add(
                egui::Slider::new(&mut r.range, 0..=100)
                    .text("Range")
                    .suffix("%"),
            )
            .on_hover_text("Distance from the grid, as a percentage of half a step");
            ui.checkbox(&mut r.ends, "Quantise note ends");
            ui.separator();
            ui.label("Playback offsets • Grid stays unchanged");
            ui.add(
                egui::Slider::new(&mut r.swing, -45..=45)
                    .text("Swing")
                    .suffix("%"),
            );
            egui::ComboBox::from_label("Groove")
                .selected_text(GROOVES[r.groove].0)
                .show_ui(ui, |ui| {
                    for (i, (name, _)) in GROOVES.iter().enumerate() {
                        ui.selectable_value(&mut r.groove, i, *name);
                    }
                });
            ui.add(
                egui::Slider::new(&mut r.jitter, 0..=35)
                    .text("Humanise")
                    .suffix("%"),
            );
            ui.horizontal(|ui| {
                let label = ui.label("Seed");
                ui.add(egui::DragValue::new(&mut r.seed).range(0..=999_999))
                    .labelled_by(label.id);
                if ui.button("Reroll").clicked() {
                    r.seed = (r.seed + 1) % 1_000_000
                }
            });
            if ui.button("Apply timing").clicked() {
                ops = r.apply_selected(p, c, data, self.grid, &self.selection);
                ui.close();
            }
            if ui.button("Clear swing, groove and humanise").clicked() {
                *r = Rhythm {
                    strength: 0,
                    ..Rhythm::default()
                };
                ops = r.apply_selected(p, c, data, self.grid, &self.selection);
                ui.close();
            }
        });
        ops
    }
    fn lane_menu(&mut self, ui: &mut Ui, c: &Clip, data: &Content) -> Vec<Value> {
        let mut ops = vec![];
        ui.menu_button("Lanes", |ui| {
            for lane in [
                Lane::Velocity,
                Lane::Release,
                Lane::Chance,
                Lane::Pitch,
                Lane::Pressure,
                Lane::Timbre,
            ] {
                let mut show = self.lanes.contains(&lane);
                if ui.checkbox(&mut show, lane.name()).changed() {
                    if show {
                        self.lanes.push(lane)
                    } else {
                        self.lanes.retain(|&v| v != lane)
                    }
                }
            }
            ui.horizontal(|ui| {
                let label = ui.label("MIDI CC");
                ui.add(egui::DragValue::new(&mut self.cc).range(0..=127))
                    .labelled_by(label.id);
                if ui.button("Show").clicked() && !self.lanes.contains(&Lane::Cc(self.cc)) {
                    self.lanes.push(Lane::Cc(self.cc))
                }
            });
            self.lanes.retain(|v| {
                !matches!(v, Lane::Cc(_)) || !ui.button(format!("Hide {}", v.name())).clicked()
            });
            ui.separator();
            ui.label("Draw on the selected note");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.inline, None, "Off");
                for lane in [Lane::Pitch, Lane::Pressure, Lane::Timbre] {
                    ui.selectable_value(&mut self.inline, Some(lane), lane.name());
                }
            });
            if let Some(n) = data.notes.get(&self.selected)
                && ui.button("Clear selected expression").clicked()
            {
                let mut n = n.clone();
                for k in ["pitch", "pressure", "timbre"] {
                    n.expr.remove(k);
                }
                ops.push(update(&c.content, &self.selected, &n));
                ui.close();
            }
        });
        ops
    }
    fn inspect_note(&mut self, data: &Content, c: &Clip, next: bool) {
        let mut notes: Vec<_> = data
            .notes
            .iter()
            .filter(|(_, n)| n.at + n.length > bounds(c).0 && n.at < bounds(c).1)
            .collect();
        if notes.is_empty() {
            return;
        }
        notes.sort_unstable_by_key(|(id, n)| (n.at, n.key, *id));
        let index = notes
            .iter()
            .position(|(key, _)| *key == &self.selected)
            .map_or(if next { 0 } else { notes.len() - 1 }, |i| {
                (i + if next { 1 } else { notes.len() - 1 }) % notes.len()
            });
        let (id, n) = notes[index];
        self.choose(id);
        self.audition = Some((n.key, n.velocity));
        self.pitch = n.key;
        self.velocity = n.velocity;
        self.length = n.length;
        self.cursor = n.at;
        self.top = i32::from(n.key) + 2;
        self.view_at = n.at;
    }

    fn toolbar(&mut self, ui: &mut Ui, p: &Project, id: &str) -> Vec<Value> {
        let c = &p.clips[id];
        let data = &p.contents[&c.content];
        let mut ops = vec![];
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            ui.menu_button(format!("{:?}", self.tool), |ui| {
                for tool in [
                    Tool::Draw,
                    Tool::Select,
                    Tool::Paint,
                    Tool::Slice,
                    Tool::Mute,
                    Tool::Glue,
                ] {
                    if ui
                        .selectable_value(&mut self.tool, tool, format!("{tool:?}"))
                        .clicked()
                    {
                        self.inline = None;
                        ui.close()
                    }
                }
                ui.checkbox(&mut self.ghosts, "Ghost notes");
                ui.label("Right-click to delete");
                ui.label("Drag the right edge to resize");
            });
            ops.extend(self.selection_menu(ui, p, id));
            ui.menu_button(format!("1/{}", 4 * PPQ / self.grid), |ui| {
                for denom in [1, 2, 4, 8, 12, 16, 24, 32, 64] {
                    if ui
                        .selectable_value(&mut self.grid, 4 * PPQ / denom, format!("1/{denom}"))
                        .clicked()
                    {
                        self.length = self.grid;
                        ui.close()
                    }
                }
            })
            .response
            .on_hover_text("Grid and new note length");
            ui.menu_button("Scale", |ui| {
                for mode in [Lock::Off, Lock::Highlight, Lock::Snap] {
                    ui.selectable_value(&mut self.lock, mode, format!("{mode:?}"));
                }
                ui.checkbox(&mut self.chords, "Follow chord track");
                ui.separator();
                egui::ComboBox::from_label("Stamp")
                    .selected_text(STAMPS[self.stamp].0)
                    .show_ui(ui, |ui| {
                        for (i, (name, _)) in STAMPS.iter().enumerate() {
                            if ui.selectable_value(&mut self.stamp, i, *name).clicked() {
                                self.inversion = 0;
                            }
                        }
                    });
                if self.stamp != 0 {
                    ui.add(
                        egui::Slider::new(&mut self.inversion, 0..=STAMPS[self.stamp].1.len() - 1)
                            .text("Inversion"),
                    );
                }
            });
            ops.extend(self.rhythm_menu(ui, p, c, data));
            ops.extend(self.lane_menu(ui, c, data));
            ui.menu_button(format!("Step {}", view::note_name(self.pitch)), |ui| {
                ui.label("Arrow keys move the cursor. Enter adds a note.");
                ui.horizontal(|ui| {
                    if ui.button("Previous note").clicked() {
                        self.inspect_note(data, c, false)
                    }
                    if ui.button("Next note").clicked() {
                        self.inspect_note(data, c, true)
                    }
                });
                if let Some(n) = data.notes.get(&self.selected) {
                    ui.label(format!(
                        "Selected {} · tick {} · velocity {:.0}%",
                        view::note_name(n.key),
                        n.at,
                        n.velocity * 100.
                    ));
                }
                for (name, n, max) in [
                    ("Position", &mut self.cursor, bounds(c).1 - 1),
                    ("Duration", &mut self.length, PPQ * 64),
                ] {
                    let min = if name == "Position" { bounds(c).0 } else { 1 };
                    ui.add(egui::Slider::new(n, min..=max).text(name).suffix(" ticks"));
                }
                ui.add(egui::Slider::new(&mut self.pitch, 0..=127).text("MIDI key"));
                ui.add(egui::Slider::new(&mut self.velocity, 0.01..=1.).text("Velocity"));
                if let Some(note) = data.notes.get(&self.selected) {
                    ui.horizontal(|ui| {
                        if ui.button("Apply to selected note").clicked() {
                            let new = Note {
                                at: self.cursor,
                                key: self.locked(p, c, self.cursor, self.pitch),
                                length: self.length,
                                velocity: self.velocity,
                                ..note.clone()
                            };
                            ops.push(update(&c.content, &self.selected, &new));
                        }
                        if ui.button("Delete note").clicked() {
                            ops.push(remove(&c.content, &self.selected));
                        }
                    });
                }
                if ui.button("Enter note and advance").clicked() {
                    ops.extend(self.step(p, id, self.pitch));
                }
            });
            ops.extend(self.midi.ui(ui, p, c, &mut self.audition));
            if ui.button("−").on_hover_text("Zoom out").clicked() {
                self.zoom = (self.zoom * 0.5).max(1.)
            }
            if ui.button("+").on_hover_text("Zoom in").clicked() {
                self.zoom = (self.zoom * 2.).min(256.)
            }
            if ui.button("Fit").clicked() {
                self.zoom = 1.;
                self.view_at = bounds(c).0;
            }
            ui.weak(format!("{} notes", data.notes.len()));
        });
        ops
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        p: &Project,
        clip_id: &str,
        color: Color32,
        tick: i64,
    ) -> Vec<Value> {
        if !self.select_clip(p, clip_id) {
            ui.label("Select an instrument clip to edit its notes.");
            return vec![];
        }
        let c = &p.clips[clip_id];
        let data = &p.contents[&c.content];
        if self.cache.is_none() {
            self.selection.retain(|id| data.notes.contains_key(id));
            self.focus_selection();
        }
        let mut ops = self.toolbar(ui, p, clip_id);
        if ui.available_width() < 130. || ui.available_height() < 44. {
            return ops;
        }
        let (area, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        self.focus = Some(response.id);
        let v = View::new(self, c, area);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                format!(
                    "Piano roll. {} at tick {}. Use arrows and Enter to add notes.",
                    view::note_name(self.pitch),
                    self.cursor
                ),
            )
        });
        if response.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
        }
        let key = |key| response.has_focus() && ui.input(|i| i.key_pressed(key));
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.cancel()
        }
        if response.has_focus() || !ui.ctx().egui_wants_keyboard_input() {
            let action = ui.input(|i| {
                // App shortcuts own keyboard events. Some desktop backends
                // emit only native clipboard requests and no Key event.
                if i.events.iter().any(|e| {
                    matches!(e,
                        egui::Event::Key{
                            key:egui::Key::C|egui::Key::X|egui::Key::V,
                            pressed:true,modifiers,..
                        } if modifiers.command
                    )
                }) {
                    return None;
                }
                i.events.iter().find_map(|e| match e {
                    egui::Event::Copy => Some("notes_copy"),
                    egui::Event::Cut => Some("notes_cut"),
                    egui::Event::Paste(text) if text == &self.clipboard_label() => {
                        Some("notes_paste")
                    }
                    _ => None,
                })
            });
            if let Some(action) = action {
                ops.extend(self.command(p, clip_id, action));
            }
        }
        // egui-winit emits no Paste event for an empty system clipboard.
        // Keep the actual note data in this editor and expose only a label.
        if std::mem::take(&mut self.copy_requested) {
            ui.ctx().copy_text(self.clipboard_label());
        }
        if response.clicked() || response.drag_started() {
            response.request_focus();
        }
        if response.hovered() {
            let (scroll, z) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            self.zoom = (self.zoom * z).clamp(1., 256.);
            if scroll.y != 0. {
                self.top = (self.top + (scroll.y / 8.).round() as i32).clamp(v.rows - 1, 127);
            }
            self.view_at -= (scroll.x * v.span as f32 / v.grid.width()) as i64;
        }
        if response.has_focus()
            && ui.input(|i| {
                !i.modifiers.alt
                    && !i.modifiers.command
                    && i.events
                        .iter()
                        .any(|ev| matches!(ev, egui::Event::Key { pressed: true, .. }))
            })
        {
            use egui::Key::*;
            let (start, end) = bounds(c);
            self.cursor = (self.cursor
                + (i64::from(key(ArrowRight)) - i64::from(key(ArrowLeft))) * self.grid)
                .clamp(start, end - 1);
            self.pitch = (i32::from(self.pitch) + i32::from(key(ArrowUp))
                - i32::from(key(ArrowDown)))
            .clamp(0, 127) as u8;
            if key(ArrowUp) || key(ArrowDown) {
                self.audition = Some((self.pitch, self.velocity));
            }
            if key(Enter) {
                ops.extend(self.step(p, clip_id, self.pitch));
            }
            if self.pitch as i32 > v.top {
                self.top = i32::from(self.pitch);
            }
            if i32::from(self.pitch) <= v.top - v.rows {
                self.top = i32::from(self.pitch) + v.rows - 1;
            }
            if self.cursor < v.start || self.cursor >= v.start + v.span {
                self.view_at = self.cursor;
            }
        }
        if let Some(pos) = response.interact_pointer_pos()
            && !key(egui::Key::Enter)
        {
            let alt = ui.input(|i| i.modifiers.alt);
            if response.secondary_clicked() {
                if let Some((id, _)) = v.hit(data, pos) {
                    ops.push(remove(&c.content, id));
                }
            } else if response.clicked() || response.drag_started_by(egui::PointerButton::Primary) {
                let anchor = ui
                    .input(|i| i.pointer.press_origin())
                    .filter(|x| area.contains(*x))
                    .unwrap_or(pos);
                let extend = ui.input(|i| i.modifiers.shift);
                if v.grid.contains(anchor)
                    && (extend || (self.tool == Tool::Select && v.hit(data, anchor).is_none()))
                {
                    self.select_at(&v, data, anchor, extend);
                } else {
                    ops.extend(self.begin(&v, p, c, data, anchor, alt));
                }
            }
            if self.drag.is_some() {
                self.motion(&v, p, c, pos, alt);
            }
        }
        if response.clicked() || response.drag_stopped() {
            self.marquee(&v, data);
            ops.extend(self.finish(c, data));
        }
        v.draw(ui, self, p, c, color, (tick, response.has_focus()));
        let grid = ui.painter_at(v.grid);
        for pin in p.pins.values().filter(|pin| !pin.resolved && !pin.detached) {
            if let alujo_studio::model::Anchor::Note { clip, note } = &pin.target
                && clip == clip_id
                && pin.source.as_ref() == Some(&c.content)
                && let Some(n) = data.notes.get(note)
            {
                let at = v.note(n).left_top() + vec2(3., 2.);
                grid.circle_filled(at, 4., Color32::BLACK);
                grid.circle_filled(at, 3., Color32::from_rgb(255, 192, 94));
            }
        }
        ops
    }

    fn begin(
        &mut self,
        v: &View,
        p: &Project,
        c: &Clip,
        data: &Content,
        pos: Pos2,
        alt: bool,
    ) -> Vec<Value> {
        let at = v.tick(pos);
        let key = v.key(pos);
        let snapped = if alt {
            at
        } else {
            (at / self.grid * self.grid).max(v.start)
        };
        self.cursor = snapped;
        self.pitch = key;
        let kind = if pos.y >= v.grid.bottom() {
            let Some((lane, rect)) = v.lanes.iter().find(|(_, r)| r.contains(pos)).copied() else {
                return vec![];
            };
            if let Lane::Cc(index) = lane {
                Gesture::Cc {
                    lanes: data.cc.clone(),
                    key: index.to_string(),
                    rect,
                }
            } else {
                // Notes in a chord share a start. Prefer the selected note.
                let Some((id, n)) = data
                    .notes
                    .iter()
                    .filter(|(_, n)| {
                        at >= n.at && at < n.at + n.length || (v.x(n.at) - pos.x).abs() < 6.
                    })
                    .min_by_key(|(id, n)| (*id != &self.selected, (n.at - at).abs()))
                else {
                    return vec![];
                };
                self.choose(id);
                Gesture::Adjust {
                    id: id.clone(),
                    note: n.clone(),
                    lane,
                    rect,
                }
            }
        } else if pos.x < v.grid.left() {
            self.audition = Some((key, self.velocity));
            return vec![];
        } else if let Some((id, n)) = v.hit(data, pos) {
            let was_selected = self.selected == *id;
            if self.selection.contains(id) {
                self.selected = id.clone();
            } else {
                self.choose(id);
            }
            self.pitch = n.key;
            self.cursor = n.at;
            self.velocity = n.velocity;
            self.length = n.length;
            self.audition = Some((n.key, n.velocity));
            if was_selected && let Some(lane) = self.inline {
                Gesture::Adjust {
                    id: id.clone(),
                    note: n.clone(),
                    lane,
                    rect: v.note(n),
                }
            } else {
                match self.tool {
                    Tool::Mute => {
                        return vec![update(
                            &c.content,
                            id,
                            &Note {
                                mute: !n.mute,
                                ..n.clone()
                            },
                        )];
                    }
                    Tool::Slice => {
                        return slice(
                            c,
                            id,
                            n,
                            if alt {
                                at
                            } else {
                                (at + self.grid / 2) / self.grid * self.grid
                            },
                        );
                    }
                    Tool::Glue => return glue(c, data, id, n),
                    _ => Gesture::Move {
                        id: id.clone(),
                        before: self.selected_notes(data),
                        notes: self.selected_notes(data),
                        resize: v.x(n.at + n.length) - pos.x < 5_f32.min(v.note(n).width() * 0.4),
                    },
                }
            }
        } else if matches!(self.tool, Tool::Paint | Tool::Draw) {
            self.choose("");
            let notes = self.stamp(p, c, snapped, key);
            self.audition = Some((notes[0].key, self.velocity));
            Gesture::Insert(notes)
        } else {
            return vec![];
        };
        self.drag = Some(Drag { anchor: pos, kind });
        vec![]
    }
    fn motion(&mut self, v: &View, p: &Project, c: &Clip, pos: Pos2, alt: bool) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        let at = v.tick(pos);
        let key = v.key(pos);
        let (start, end) = bounds(c);
        let unit = |r: &Rect| f64::from(((r.bottom() - pos.y) / r.height()).clamp(0., 1.));
        let dx = at - v.tick(drag.anchor);
        let delta = if alt {
            dx
        } else {
            (dx as f64 / self.grid as f64).round() as i64 * self.grid
        };
        match &mut drag.kind {
            Gesture::Insert(notes) if self.tool == Tool::Paint => {
                let time = (at / self.grid * self.grid).max(start);
                let mut last = notes.last().unwrap().at;
                let step = self.grid * (time - last).signum();
                while (time - last).abs() >= self.grid && notes.len() < 4096 {
                    last += step;
                    for n in self.stamp(p, c, last, key) {
                        if !notes.iter().any(|old| old.at == last && old.key == n.key) {
                            notes.push(n)
                        }
                    }
                }
            }
            Gesture::Insert(notes) => {
                if dx.abs() > 0 && (pos.x - drag.anchor.x).abs() > 4. {
                    let length = (if alt {
                        at - notes[0].at
                    } else {
                        ((at - notes[0].at) / self.grid + 1) * self.grid
                    })
                    .clamp(1, end - notes[0].at);
                    for note in notes {
                        note.length = length;
                    }
                }
            }
            Gesture::Marquee { current, .. } => *current = pos,
            Gesture::Move {
                id,
                before,
                notes,
                resize,
            } => {
                let start_key = before[id].key;
                let old_key = notes[id].key;
                self.move_notes(
                    p,
                    c,
                    before,
                    notes,
                    (delta, i32::from(key) - i32::from(start_key), *resize),
                );
                if old_key != notes[id].key {
                    self.audition = Some((notes[id].key, notes[id].velocity));
                }
            }
            Gesture::Adjust {
                note, lane, rect, ..
            } => lane.set(note, at, unit(rect)),
            Gesture::Cc { lanes, key, rect } => {
                set_point(lanes.entry(key.clone()).or_default(), at, unit(rect))
            }
        }
        self.drag = Some(drag);
    }
    fn finish(&mut self, c: &Clip, data: &Content) -> Vec<Value> {
        let Some(drag) = self.drag.take() else {
            return vec![];
        };
        vec![match drag.kind {
            Gesture::Insert(notes) => {
                self.length = notes[0].length;
                self.cursor = notes.last().unwrap().at + self.grid;
                if self.cursor >= bounds(c).1 {
                    self.cursor = bounds(c).0;
                }
                add(&c.content, &notes)
            }
            Gesture::Marquee { .. } => return vec![],
            Gesture::Move {
                id, before, notes, ..
            } => {
                self.length = notes[&id].length;
                self.velocity = notes[&id].velocity;
                let edits = notes
                    .into_iter()
                    .filter(|(k, n)| before[k] != *n)
                    .map(|(id, n)| (id, Some(n)))
                    .collect();
                return selection::batch(c, data, edits);
            }
            Gesture::Adjust { id, note, .. } => {
                self.length = note.length;
                self.velocity = note.velocity;
                update(&c.content, &id, &note)
            }
            Gesture::Cc { lanes, .. } => {
                json!({"op":"content.update","id":c.content,"value":{"cc":lanes}})
            }
        }]
    }
}
