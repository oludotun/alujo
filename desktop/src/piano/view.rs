//! The same transform drives hit testing and drawing. Avoid per-note egui
//! widgets or font work for dense piano rolls.
use super::*;
use egui::{Align2, FontId, Painter};
const LEFT: f32 = 64.;
const INK: Color32 = Color32::from_rgb(14, 18, 24);
const LINE: Color32 = Color32::from_rgb(38, 42, 49);
const DIM: Color32 = Color32::from_rgb(160, 169, 188);
const STRIPE: Color32 = Color32::from_rgb(21, 23, 27);

pub(super) fn note_name(k: u8) -> String {
    let note = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ][(k % 12) as usize];
    format!("{note}{}", i32::from(k / 12) - 1)
}
struct Background {
    key: GridKey,
    layer: crate::gpu::Layer,
    scene: Option<crate::gpu::Cached>,
}
pub(super) struct Layers {
    project: usize,
    color: Color32,
    ghosts: bool,
    lanes: Vec<Lane>,
    notes: crate::gpu::Layer,
    backdrop: Option<Background>,
    columns: Vec<crate::gpu::Layer>,
}
fn world_note(at: i64, len: i64, key: i32) -> Rect {
    Rect::from_min_size(pos2(at as f32, (127 - key) as f32), vec2(len as f32, 1.))
}
impl Layers {
    fn new(s: &Piano, p: &Project, c: &Clip, color: Color32, selection: bool) -> Self {
        let data = &p.contents[&c.content];
        let mut notes = Vec::with_capacity(data.notes.len());
        if s.ghosts && !selection {
            View::ghosts(p, c, &mut notes);
        }
        let mut bars = vec![vec![]; s.lanes.len()];
        let mut dense = vec![std::collections::BTreeMap::<i64, f32>::new(); s.lanes.len()];
        for (id, n) in &data.notes {
            if selection && !s.selection.contains(id) {
                continue;
            }
            let tint = if n.mute && !selection {
                Color32::from_rgb(87, 90, 100)
            } else {
                color
            };
            notes.push((world_note(n.at, n.length, n.key.into()), tint));
            for (i, lane) in s.lanes.iter().enumerate() {
                if let Some(value) = lane.value(n) {
                    if data.notes.len() > 512 && (!n.mute || selection) {
                        let peak = dense[i].entry(n.at).or_default();
                        *peak = peak.max(value as f32);
                    } else {
                        bars[i].push((column(n.at, value as f32), tint));
                    }
                }
            }
        }
        let columns = bars
            .into_iter()
            .zip(dense)
            .map(|(mut bars, dense)| {
                bars.extend(dense.into_iter().map(|(tick, h)| (column(tick, h), color)));
                crate::gpu::Layer::new(bars)
            })
            .collect();
        Self {
            project: std::ptr::from_ref(p).addr(),
            color,
            ghosts: s.ghosts,
            lanes: s.lanes.clone(),
            notes: crate::gpu::Layer::new(notes),
            backdrop: None,
            columns,
        }
    }
}
fn column(tick: i64, height: f32) -> Rect {
    Rect::from_min_max(pos2(tick as f32, 1. - height), pos2(tick as f32, 1.))
}
#[derive(PartialEq)]
struct GridKey {
    area: Rect,
    grid: Rect,
    top: i32,
    rows: i32,
    start: i64,
    span: i64,
    step: i64,
    scale: bool,
    chords: bool,
    pixels_per_point: f32,
}

pub(super) struct View {
    area: Rect,
    pub grid: Rect,
    pub top: i32,
    pub rows: i32,
    pub start: i64,
    pub span: i64,
    pub lanes: Vec<(Lane, Rect)>,
}
impl View {
    pub fn new(state: &mut Piano, c: &Clip, area: Rect) -> Self {
        let lane_count = state.lanes.len();
        let lane_h = (area.height() * 0.48 / lane_count.max(1) as f32).min(54.);
        let grid = Rect::from_min_max(
            area.min + vec2(LEFT, 0.),
            area.max - vec2(0., lane_h * lane_count as f32),
        );
        let lanes = state
            .lanes
            .iter()
            .enumerate()
            .map(|(i, &l)| {
                (
                    l,
                    Rect::from_min_size(
                        grid.left_bottom() + vec2(0., i as f32 * lane_h),
                        vec2(grid.width(), lane_h),
                    ),
                )
            })
            .collect();
        let rows = (grid.height() / if state.inline.is_some() { 27. } else { 13. })
            .floor()
            .clamp(1., 128.) as i32;
        state.top = state.top.clamp(rows - 1, 127);
        let (lo, hi) = bounds(c);
        let span = (((hi - lo) as f64 / state.zoom as f64) as i64).clamp(1, hi - lo);
        state.view_at = state.view_at.clamp(lo, hi - span);
        Self {
            area,
            grid,
            top: state.top,
            rows,
            start: state.view_at,
            span,
            lanes,
        }
    }
    pub fn x(&self, t: i64) -> f32 {
        self.grid.left() + (t - self.start) as f32 * self.grid.width() / self.span as f32
    }
    fn h(&self) -> f32 {
        self.grid.height() / self.rows as f32
    }
    fn y(&self, key: i32) -> f32 {
        self.grid.top() + (self.top - key) as f32 * self.h()
    }
    pub fn tick(&self, pos: Pos2) -> i64 {
        self.start
            + (((pos.x - self.grid.left()) / self.grid.width()).clamp(0., 1.) * self.span as f32)
                .floor()
                .min((self.span - 1) as f32) as i64
    }
    pub fn key(&self, pos: Pos2) -> u8 {
        (self.top - ((pos.y - self.grid.top()) / self.h()).floor() as i32).clamp(0, 127) as u8
    }
    fn bar(&self, t: i64, len: i64, key: i32) -> Rect {
        Rect::from_min_size(
            pos2(self.x(t), self.y(key) + 0.6),
            vec2(
                ((len as f32) * self.grid.width() / self.span as f32 - 1.).max(1.),
                self.h() - 1.3,
            ),
        )
    }
    pub fn note(&self, n: &Note) -> Rect {
        self.bar(n.at, n.length, n.key.into())
    }
    pub fn hit<'a>(&self, data: &'a Content, pos: Pos2) -> Option<(&'a String, &'a Note)> {
        if !self.grid.contains(pos) {
            return None;
        }
        let t = self.tick(pos);
        let k = self.key(pos);
        data.notes
            .iter()
            .rev()
            .find(|(_, n)| n.at <= t && t < n.at + n.length && n.key == k)
    }
    fn backdrop(&self, key: &GridKey, p: &Project, c: &Clip) -> crate::gpu::Layer {
        let mut batch = vec![];
        let ppp = key.pixels_per_point;
        // Snap thin strokes to physical pixels and preserve subpixel opacity.
        let pixel = 1. / ppp;
        let edge = |mut pos: f32, width: f32, color: Color32| {
            egui::Stroke::new(width, color).round_center_to_pixel(ppp, &mut pos);
            let size = (width * ppp).round().max(1.) * pixel;
            (
                pos - size * 0.5,
                size,
                color.gamma_multiply((width / size).min(1.)),
            )
        };
        batch.push((
            Rect::from_min_max(pos2(self.area.left(), self.grid.bottom()), self.area.max),
            STRIPE,
        ));
        let (lo, hi) = (self.start, self.start + self.span);
        let mut spans = vec![];
        if key.scale {
            let base = origin(c);
            let mut changes = vec![lo, hi];
            let mut split = |at: i64| {
                let x = at - base;
                if lo < x && x < hi {
                    changes.push(x)
                }
            };
            for key in &p.keys {
                split(key.at);
            }
            if key.chords {
                for chord in &p.chords {
                    split(chord.at);
                    split(chord.at + chord.length);
                }
            }
            changes.sort_unstable();
            changes.dedup();
            for pair in changes.windows(2) {
                spans.push((
                    self.x(pair[0]),
                    self.x(pair[1]),
                    palette(p, c, pair[0], key.chords),
                ));
            }
        }
        for offset in 0..self.rows {
            let key = self.top - offset;
            let y = self.y(key);
            let row = Rect::from_min_size(pos2(self.area.left(), y), vec2(LEFT, self.h()));
            let black = matches!(key % 12, 1 | 3 | 6 | 8 | 10);
            batch.push((row, Color32::from_gray(200)));
            if black {
                batch.push((
                    Rect::from_min_size(row.min, vec2(LEFT * 0.71, row.height())),
                    Color32::from_rgb(35, 40, 49),
                ));
            }
            let fill = if black {
                Color32::from_rgb(17, 19, 23)
            } else {
                STRIPE
            };
            batch.push((
                Rect::from_min_size(row.right_top(), vec2(self.grid.width(), self.h())),
                fill,
            ));
            for &(x0, x1, mask) in &spans {
                if mask & (1 << (key % 12)) != 0 {
                    batch.push((
                        Rect::from_min_max(pos2(x0, y), pos2(x1, y + self.h())),
                        Color32::from_rgb(25, 46, 44),
                    ));
                }
            }
            let (top, height, tint) = edge(y, 0.65, LINE);
            batch.push((
                Rect::from_min_size(
                    pos2(self.area.left(), top),
                    vec2(self.area.width() - pixel, height),
                ),
                tint,
            ));
        }
        let mut spacing = key.step;
        while (spacing as f32) * self.grid.width() / (self.span as f32) < 5. {
            spacing *= 2;
        }
        let mut t = ((lo + spacing - 1) / spacing) * spacing;
        let bar = p.bar_ticks(c.at).max(1);
        while t < hi {
            let color = if t % bar == 0 {
                Color32::from_gray(73)
            } else if t % PPQ == 0 {
                Color32::from_gray(52)
            } else {
                LINE
            };
            let (left, width, tint) = edge(self.x(t), 0.7, color);
            batch.push((
                Rect::from_min_size(
                    pos2(left, self.area.top()),
                    vec2(width, self.area.height() - pixel),
                ),
                tint,
            ));
            t += spacing;
        }
        crate::gpu::Layer::new(batch)
    }
    fn background(&self, ui: &Ui, s: &mut Piano, p: &Project, c: &Clip) {
        // The note cache owns the backdrop so project edits and new clips invalidate both.
        let key = GridKey {
            area: self.area,
            grid: self.grid,
            top: self.top,
            rows: self.rows,
            start: self.start,
            span: self.span,
            step: s.grid,
            scale: s.lock != Lock::Off,
            chords: s.chords,
            pixels_per_point: ui.pixels_per_point(),
        };
        let layers = s.cache.as_mut().unwrap();
        if layers.backdrop.as_ref().is_none_or(|b| b.key != key) {
            let layer = self.backdrop(&key, p, c);
            let pixels = self.area.size() * key.pixels_per_point;
            let notes = p.contents[&c.content].notes.len();
            let side = ui.input(|i| i.max_texture_side) as f32;
            // Retain the instance path for small edits or oversized views.
            // Bound the uncompressed source size to 32 MiB at four bytes/pixel.
            let scene = if (513..=65_536).contains(&notes)
                && pixels.x.ceil() * pixels.y.ceil() <= 8_388_608.
                && pixels.max_elem() <= side
                && pixels.min_elem() >= 1.
            {
                let mut scene = crate::gpu::Scene::new(self.area, key.pixels_per_point);
                scene.add(&layer, self.area, Pos2::ZERO, vec2(1., 1.), [0.; 4]);
                self.world(
                    &layers.notes,
                    &layers.columns,
                    |layer, area, origin, scale, style| {
                        scene.add(layer, area, origin, scale, style)
                    },
                );
                let old = layers.backdrop.take().and_then(|bg| bg.scene);
                scene.finish(ui, old)
            } else {
                None
            };
            layers.backdrop = Some(Background { key, layer, scene });
        }
        let bg = layers.backdrop.as_ref().unwrap();
        if let Some(scene) = &bg.scene {
            scene.draw(ui);
        } else {
            bg.layer
                .draw(ui, self.area, Pos2::ZERO, vec2(1., 1.), [0.; 4]);
            self.world(
                &layers.notes,
                &layers.columns,
                |layer, area, origin, scale, style| layer.draw(ui, area, origin, scale, style),
            );
        }
        let paint = ui.painter_at(self.area);
        for offset in 0..self.rows {
            let key = self.top - offset;
            if key % 12 == 0 || i32::from(s.pitch) == key {
                paint.text(
                    pos2(self.grid.left() - 2., self.y(key) + self.h() * 0.5),
                    Align2::RIGHT_CENTER,
                    note_name(key as u8),
                    FontId::proportional(10.),
                    INK,
                );
            }
        }
        for &(lane, rect) in &self.lanes {
            paint.hline(
                self.area.x_range(),
                rect.top(),
                (1., Color32::from_gray(69)),
            );
            if rect.height() > 9. {
                paint.text(
                    pos2(self.area.left() + 5., rect.center().y),
                    Align2::LEFT_CENTER,
                    lane.name(),
                    FontId::proportional(10.),
                    DIM,
                );
            }
        }
    }
    fn ghosts(p: &Project, c: &Clip, out: &mut Vec<(Rect, Color32)>) {
        let mut work = 250_000_usize;
        let first = origin(c);
        let (start, end) = bounds(c);
        let left = first + start;
        let right = first + end;
        for other in p
            .clips
            .values()
            .filter(|o| o.content != c.content && !o.mute && o.at < right && o.at + o.length > left)
        {
            let Some(data) = p
                .contents
                .get(&other.content)
                .filter(|data| !data.notes.is_empty())
            else {
                continue;
            };
            let stride = other.loop_ticks.unwrap_or(other.length);
            let mut base = origin(other);
            if other.loop_ticks.is_some() {
                base += ((left - base) / stride).max(0) * stride;
            }
            while base < right.min(other.at + other.length) {
                // Limit scans independently of visible notes. A muted, densely
                // looped pattern can otherwise monopolise the render thread.
                let Some(left_to_scan) = work.checked_sub(data.notes.len()) else {
                    return;
                };
                work = left_to_scan;
                let until = if other.loop_ticks.is_some() {
                    (base + stride).min(other.at + other.length)
                } else {
                    other.at + other.length
                };
                for n in data.notes.values().filter(|n| !n.mute) {
                    let start = (base + n.at).max(other.at);
                    let end = (base + n.at + n.length).min(until);
                    let key = i32::from(n.key) + other.transpose - c.transpose;
                    if start < right && end > left && end > start && (0..=127).contains(&key) {
                        out.push((
                            world_note(start - first, end - start, key),
                            Color32::from_rgb(56, 63, 75),
                        ));
                        if out.len() >= 16000 {
                            return;
                        }
                    }
                }
                if other.loop_ticks.is_none() {
                    break;
                }
                base += stride;
            }
        }
    }
    fn curve(
        &self,
        paint: &Painter,
        rect: Rect,
        lane: Lane,
        points: &[Point],
        origin: i64,
        color: Color32,
    ) {
        let paint = paint.with_clip_rect(rect.intersect(paint.clip_rect()));
        let at = |v: &Point| {
            pos2(
                self.x(origin + v.at),
                rect.bottom() - rect.height() * lane.to_unit(v.value) as f32,
            )
        };
        if let Some(last) = points.last() {
            for pair in points.windows(2) {
                paint.line_segment([at(&pair[0]), at(&pair[1])], (1.5, color));
            }
            paint.hline(at(last).x..=rect.right(), at(last).y, (1., color));
            for p in points {
                paint.circle_filled(at(p), 2., color);
            }
        }
    }
    fn world(
        &self,
        notes: &crate::gpu::Layer,
        columns: &[crate::gpu::Layer],
        mut draw: impl FnMut(&crate::gpu::Layer, Rect, Pos2, egui::Vec2, [f32; 4]),
    ) {
        let scale = self.grid.width() / self.span as f32;
        draw(
            notes,
            self.grid,
            pos2(self.x(0), self.y(127) + 0.6),
            vec2(scale, self.h()),
            [-1., -1.3, 1., 1.],
        );
        for ((_, rect), columns) in self.lanes.iter().zip(columns) {
            draw(
                columns,
                *rect,
                pos2(self.x(0), rect.top() + 3.),
                vec2(scale, (rect.height() - 3.).max(0.)),
                [0., 0., 3., 1.],
            );
        }
    }
    pub fn draw(
        &self,
        ui: &Ui,
        s: &mut Piano,
        p: &Project,
        c: &Clip,
        color: Color32,
        (tick, focused): (i64, bool),
    ) {
        let data = &p.contents[&c.content];
        // Zoom and panning leave the original note coordinates intact.
        // Revision invalidation happens in Piano::sync. Keyboard and drag
        // feedback are separate transient overlays.
        if self.grid.is_positive() {
            if s.cache.as_ref().is_none_or(|l| {
                l.color != color
                    || l.project != std::ptr::from_ref(p).addr()
                    || l.ghosts != s.ghosts
                    || l.lanes != s.lanes
            }) {
                s.cache = Some(Layers::new(s, p, c, color, false));
                s.highlight = None;
            }
            self.background(ui, s, p, c);
        }
        let grid = ui.painter_at(self.grid);
        let mut cc = &data.cc;
        let mut selected = data.notes.get(&s.selected);
        let mut overlay = vec![];
        let mut bars = vec![];
        let mut highlight = |n: &Note| {
            let rect = self.note(n);
            if rect.intersects(self.grid) {
                overlay.push((rect, Color32::WHITE));
            }
            for (lane, r) in &self.lanes {
                if let Some(level) = lane.value(n) {
                    let height = (level as f32 * (r.height() - 3.)).max(1.);
                    let x = self.x(n.at);
                    let rect = Rect::from_min_size(pos2(x, r.bottom() - height), vec2(3., height))
                        .intersect(*r);
                    if rect.is_positive() {
                        bars.push((rect, Color32::WHITE));
                    }
                }
            }
        };
        if !matches!(
            s.drag.as_ref().map(|d| &d.kind),
            Some(Gesture::Move { .. } | Gesture::Adjust { .. })
        ) {
            if s.selection.len() > 128 {
                if s.highlight.is_none() {
                    s.highlight = Some(Layers::new(s, p, c, Color32::WHITE, true));
                }
                let selected = s.highlight.as_ref().unwrap();
                self.world(
                    &selected.notes,
                    &selected.columns,
                    |layer, area, origin, scale, style| layer.draw(ui, area, origin, scale, style),
                );
            } else {
                for key in &s.selection {
                    if let Some(n) = data.notes.get(key) {
                        highlight(n);
                    }
                }
            }
        }
        if let Some(d) = &s.drag {
            match &d.kind {
                Gesture::Marquee { current, .. } => {
                    let rect = Rect::from_two_pos(d.anchor, *current);
                    grid.rect_filled(rect, 0., color.linear_multiply(0.14));
                    grid.rect_stroke(rect, 0., (1., color), egui::StrokeKind::Inside);
                }
                Gesture::Insert(notes) => notes.iter().for_each(&mut highlight),
                Gesture::Move { notes, .. } => {
                    selected = notes.get(&s.selected);
                    notes.values().for_each(&mut highlight);
                }
                Gesture::Adjust { note, .. } => {
                    selected = Some(note);
                    highlight(note);
                }
                Gesture::Cc { lanes, .. } => cc = lanes,
            }
        }
        crate::gpu::rects(ui, self.grid, overlay);
        crate::gpu::rects(ui, self.area, bars);
        if data.notes.len() < 512 && s.inline.is_none() {
            for n in data.notes.values() {
                let rect = self.note(n);
                if rect.width() > 25. && rect.intersects(self.grid) {
                    grid.text(
                        rect.left_center() + vec2(3., 0.),
                        Align2::LEFT_CENTER,
                        note_name(n.key),
                        FontId::proportional(10.),
                        INK,
                    );
                }
            }
        }
        for &(lane, r) in &self.lanes {
            if let Lane::Cc(index) = lane {
                if let Some(points) = cc.get(&index.to_string()) {
                    self.curve(ui.painter(), r, lane, points, 0, color)
                }
            } else if let Some(k) = lane.expr()
                && let Some(n) = selected
            {
                let range = Rect::from_min_max(
                    pos2(self.x(n.at), r.top()),
                    pos2(self.x(n.at + n.length), r.bottom()),
                )
                .intersect(r);
                ui.painter()
                    .rect_filled(range, 0., color.linear_multiply(0.13));
                if let Some(points) = n.expr.get(k) {
                    self.curve(ui.painter(), range, lane, points, n.at, color);
                }
            }
        }
        if let Some(n) = selected
            && let Some(lane) = s.inline
            && let Some(key) = lane.expr()
            && let Some(points) = n.expr.get(key)
        {
            self.curve(&grid, self.note(n), lane, points, n.at, INK);
        }
        if tick >= c.at && tick < c.at + c.length {
            grid.vline(self.x(position(c, tick)), self.grid.y_range(), (1., color));
        }
        if focused {
            let box_ = self.bar(s.cursor, s.grid, s.pitch.into());
            grid.rect_stroke(
                box_,
                1.,
                (1.25, Color32::from_rgb(255, 196, 115)),
                egui::StrokeKind::Inside,
            );
        }
    }
}

#[test]
fn stationary_grid_reuses_its_texture_until_a_view_or_score_change() {
    let mut project = Project::default();
    let mut content = Content::default();
    for i in 0..600 {
        content.notes.insert(
            format!("n{i}"),
            Note {
                at: i * 10,
                length: 10,
                key: 63,
                ..Default::default()
            },
        );
    }
    project.contents.insert("pattern".into(), content);
    let clip = Clip {
        content: "pattern".into(),
        length: 16 * PPQ,
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let mut roll = Piano::default();
    let uploaded = |s: &mut Piano, p: &Project, tick| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let view = View::new(s, &clip, ui.max_rect());
            view.draw(ui, s, p, &clip, Color32::LIGHT_GREEN, (tick, false));
        });
        let scene = s
            .cache
            .as_ref()
            .unwrap()
            .backdrop
            .as_ref()
            .unwrap()
            .scene
            .as_ref()
            .unwrap();
        let uploaded = out
            .textures_delta
            .set
            .iter()
            .any(|(id, _)| *id == scene.texture_id());
        out.textures_delta.clear();
        uploaded
    };
    assert!(uploaded(&mut roll, &project, 0));
    roll.cursor = PPQ;
    roll.pitch = 63;
    roll.choose("n0");
    assert!(!uploaded(&mut roll, &project, PPQ));
    roll.zoom = 2.;
    assert!(uploaded(&mut roll, &project, PPQ));
    assert!(!uploaded(&mut roll, &project, PPQ + 1));
    roll.view_at = PPQ;
    assert!(uploaded(&mut roll, &project, PPQ));
    roll.grid *= 2;
    assert!(uploaded(&mut roll, &project, PPQ));
    roll.lanes.push(Lane::Chance);
    assert!(uploaded(&mut roll, &project, PPQ));
    assert!(!uploaded(&mut roll, &project, PPQ + 1));
    project
        .contents
        .get_mut("pattern")
        .unwrap()
        .notes
        .get_mut("n0")
        .unwrap()
        .key = 60;
    roll.sync(1, PPQ, true);
    assert!(uploaded(&mut roll, &project, PPQ));
}
