//! The editor emits ordinary reversible project operations. Files remain immutable.
use super::*;
use alujo_studio::{
    audio,
    ops::arrangement::{independent as independent_copy, placement, val, value_at},
};
use alujo_time::{Frame as SampleFrame, TempoMap, Tick};

fn create(c: &Clip) -> Value {
    json!({"op":"clip.create","id":fresh("clp"),"value":c})
}
fn update(id: &str, v: Value) -> Value {
    json!({"op":"clip.update","id":id,"value":v})
}
fn remove(id: &str) -> Value {
    json!({"op":"clip.delete","id":id})
}
// Keep both sides of a splice. Its ranges are half-open integer ticks.
fn anchor(clock: &TempoMap, points: &mut BTreeMap<i64, f64>, lane: &Lane, src: i64, dst: i64) {
    if (0..=2_000_000_000).contains(&dst) && src >= 0 {
        points.insert(dst, value_at(clock, &lane.points, src));
    }
}
fn curve(p: &Project, clock: &TempoMap, lane: &Lane, a: i64, b: i64) -> Vec<Point> {
    let mut points: BTreeMap<_, _> = lane
        .points
        .iter()
        .filter(|q| (a..b).contains(&q.at))
        .map(|q| (q.at - a, q.value))
        .collect();
    for t in &p.tempo {
        if (a..b).contains(&t.at) {
            anchor(clock, &mut points, lane, t.at, t.at - a);
        }
    }
    anchor(clock, &mut points, lane, a, 0);
    anchor(clock, &mut points, lane, b - 1, b - 1 - a);
    points
        .into_iter()
        .map(|(at, value)| Point { at, value })
        .collect()
}
fn replace_curve(
    p: &Project,
    clock: &TempoMap,
    old: Option<&Lane>,
    at: i64,
    length: i64,
    cut: &Lane,
) -> Lane {
    let mut points = BTreeMap::new();
    let end = at + length;
    if let Some(old) = old {
        points.extend(
            old.points
                .iter()
                .filter(|q| !(at..end).contains(&q.at))
                .map(|q| (q.at, q.value)),
        );
        anchor(clock, &mut points, old, at - 1, at - 1);
        anchor(clock, &mut points, old, end, end);
    }
    for t in &p.tempo {
        if (at..end).contains(&t.at) {
            points.insert(t.at, val(&cut.points, t.at - at));
        }
    }
    points.extend(cut.points.iter().map(|q| (q.at + at, q.value)));
    Lane {
        points: points
            .into_iter()
            .map(|(at, value)| Point { at, value })
            .collect(),
        ..cut.clone()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Cut,
    Delete,
    Insert,
    Duplicate,
    Split,
}
#[derive(Default)]
struct TimeClipboard {
    length: i64,
    clips: Vec<Clip>,
    lanes: BTreeMap<String, Lane>,
}
impl TimeClipboard {
    fn paste(&self, p: &Project, at: i64) -> Vec<Value> {
        let mut ops = vec![];
        for c in &self.clips {
            let mut copy = c.clone();
            copy.at += at;
            ops.push(create(&copy));
        }
        let clock = p.tempo_map().expect("validated tempo");
        for (id, cut) in &self.lanes {
            let old = p.lanes.get(id);
            let lane = replace_curve(p, &clock, old, at, self.length, cut);
            ops.extend(lane_ops(id, &lane, old));
        }
        ops
    }
    fn button(&self, ui: &mut Ui, p: &Project, at: i64, ops: &mut Vec<Value>) {
        if ui
            .add_enabled(
                !self.clips.is_empty() || !self.lanes.is_empty(),
                Button::new("Paste at start"),
            )
            .clicked()
        {
            ops.extend(self.paste(p, at));
        }
    }
}
fn range(
    p: &Project,
    tracks: &BTreeSet<String>,
    a: i64,
    b: i64,
    action: Action,
    ripple: bool,
) -> (Vec<Value>, TimeClipboard) {
    let mut ops = vec![];
    let mut clipboard = TimeClipboard::default();
    if a < 0 || a >= b {
        return (ops, clipboard);
    }
    let length = b - a;
    clipboard.length = length;
    let Ok(clock) = p.tempo_map() else {
        return (ops, clipboard);
    };
    let mut copies = BTreeMap::new();
    let insert = action == Action::Insert;
    let duplicate = action == Action::Duplicate;
    let edge = if duplicate { b } else { a };
    let shift = if action == Action::Split || !ripple {
        0
    } else if insert || duplicate {
        length
    } else {
        -length
    };
    for (id, c) in &p.clips {
        if !tracks.contains(&c.track) {
            continue;
        }
        let end = c.at + c.length;
        let lo = c.at.max(a);
        let hi = end.min(b);
        if lo < hi && (action == Action::Cut || duplicate) {
            let mut copy = c.section_in(&clock, lo, hi);
            let data = &p.contents[&c.content];
            if data.frame_locked() {
                copy.elapsed_frames = Some(c.elapsed(&clock, lo));
            }
            copy.at -= a;
            if duplicate {
                copy.at += b;
                independent_copy(p, &mut copy, &mut copies, &mut ops, &mut fresh);
                ops.push(create(&copy));
            } else {
                clipboard.clips.push(copy);
            }
        }
        if insert || duplicate {
            if shift == 0 {
                continue;
            }
            if c.at >= edge {
                ops.push(update(id, placement(p, &clock, c, c.at, c.at + shift)));
            } else if end > edge {
                ops.push(json!({"op":"clip.split","id":id,"at":edge,"new_id":fresh("clp"),"value":placement(p,&clock,c,edge,edge+shift)}));
            }
        } else if lo < hi {
            if action == Action::Split && lo == c.at && hi == end {
                continue;
            }
            // Cut right to left. Each split transfers note pins to the
            // surviving piece before any material is removed.
            if hi < end {
                ops.push(json!({"op":"clip.split","id":id,"at":hi,"new_id":fresh("clp"),"value":placement(p,&clock,c,hi,hi+shift)}));
            }
            let middle = if c.at < lo {
                let part_id = fresh("clp");
                ops.push(json!({"op":"clip.split","id":id,"at":lo,"new_id":part_id}));
                part_id
            } else {
                id.clone()
            };
            if action != Action::Split {
                ops.push(remove(&middle))
            }
        } else if c.at >= b && shift != 0 {
            ops.push(update(id, placement(p, &clock, c, c.at, c.at + shift)));
        }
    }
    // Move automation on the same tracks and their insert devices.
    if action != Action::Split {
        for (id, l) in &p.lanes {
            if !tracks.iter().any(|t| {
                t == &l.target || p.tracks.get(t).is_some_and(|v| v.chain.contains(&l.target))
            }) {
                continue;
            }
            if action == Action::Cut {
                clipboard.lanes.insert(
                    id.clone(),
                    Lane {
                        points: curve(p, &clock, l, a, b),
                        ..l.clone()
                    },
                );
            }
            let mut points = BTreeMap::new();
            for q in &l.points {
                if !insert && !duplicate && (a..b).contains(&q.at) {
                    continue;
                }
                let at = if q.at >= edge { q.at + shift } else { q.at };
                points.insert(at, q.value);
            }
            if duplicate && !ripple {
                let copy = Lane {
                    points: curve(p, &clock, l, a, b),
                    ..l.clone()
                };
                ops.extend(lane_ops(
                    id,
                    &replace_curve(p, &clock, Some(l), b, length, &copy),
                    Some(l),
                ));
                continue;
            }
            if ripple {
                // Break at tempo changes in both the source and destination.
                let start = if insert || duplicate { edge } else { b };
                for t in &p.tempo {
                    for src in [t.at, t.at - shift] {
                        if src >= start {
                            anchor(&clock, &mut points, l, src, src + shift);
                        }
                    }
                    if duplicate && (b..b + length).contains(&t.at) {
                        anchor(&clock, &mut points, l, t.at - length, t.at);
                    }
                }
            }
            if insert || duplicate {
                anchor(&clock, &mut points, l, edge - 1, edge - 1);
                anchor(&clock, &mut points, l, edge, edge + shift);
                if duplicate {
                    points.extend(
                        curve(p, &clock, l, a, b)
                            .into_iter()
                            .map(|q| (b + q.at, q.value)),
                    );
                }
            } else if !points.is_empty() || ripple {
                anchor(&clock, &mut points, l, a - 1, a - 1);
                anchor(&clock, &mut points, l, b, if ripple { a } else { b });
            }
            let lane = Lane {
                points: points
                    .into_iter()
                    .map(|(at, value)| Point { at, value })
                    .collect(),
                ..l.clone()
            };
            if lane != *l {
                ops.extend(lane_ops(id, &lane, Some(l)));
            }
        }
    }
    (ops, clipboard)
}

fn comp(p: &Project, group: &str, take: u32, a: i64, b: i64) -> Vec<Value> {
    let Ok(map) = p.tempo_map() else {
        return vec![];
    };
    if group.is_empty() || a >= b {
        return vec![];
    }
    // A final, partial pass must not erase the rest of the previous comp.
    // Only replace audio covered by this pass on *every* grouped track.
    // Taking the union erased the old comp under a missing or trimmed mic.
    let mut tracks = BTreeMap::<&str, Vec<(i64, i64)>>::new();
    for c in p.clips.values() {
        let Some(edit) = c.audio.as_ref().filter(|e| e.group == group) else {
            continue;
        };
        let intervals = tracks.entry(&c.track).or_default();
        let (l, r) = (c.at.max(a), (c.at + c.length).min(b));
        if edit.lane && edit.take == take && l < r {
            intervals.push((l, r));
        }
    }
    let mut common = vec![(a, b)];
    for intervals in tracks.values_mut() {
        intervals.sort_unstable();
        let mut overlap: Vec<(i64, i64)> = Vec::new();
        let mut i = 0;
        for &(lo, hi) in intervals.iter() {
            while i < common.len() && common[i].1 <= lo {
                i += 1;
            }
            for &(start, end) in &common[i..] {
                if start >= hi {
                    break;
                }
                let (l, r) = (start.max(lo), end.min(hi));
                if let Some(last) = overlap.last_mut()
                    && last.1 >= l
                {
                    last.1 = last.1.max(r);
                } else {
                    overlap.push((l, r));
                }
            }
        }
        common = overlap;
    }
    let Some(&(a, b)) = common.first() else {
        return vec![];
    };
    let width =
        (map.tick_at(SampleFrame(
            map.frame_at(Tick(a)).0 + i64::from(p.sample_rate) / 100,
        ))
        .0 - a)
            .max(1)
            .min((b - a) / 2);
    let mut ops = vec![];
    let mut sources = BTreeSet::new();
    for c in p.clips.values().filter(|c| {
        c.audio
            .as_ref()
            .is_some_and(|v| v.group == group && v.lane && v.take == take)
    }) {
        let left = a.max(c.at);
        let right = b.min(c.at + c.length);
        if left >= right {
            continue;
        }
        sources.insert(c.track.clone());
        let mut piece = c.section_in(&map, left, right);
        piece.envelope_frames = None;
        piece.mute = false;
        let audio = piece.audio.as_mut().unwrap();
        audio.lane = false;
        audio.fade_trim = None;
        audio.shape = 1;
        if left == a && a > c.at {
            piece.fade_in = width;
        }
        if right == b
            && p.clips.values().any(|old| {
                old.track == c.track
                    && old.at < b
                    && old.at + old.length > b
                    && old
                        .audio
                        .as_ref()
                        .is_some_and(|e| e.group == group && !e.lane)
            })
        {
            piece.fade_out = width;
        }
        ops.push(create(&piece));
    }
    if sources.is_empty() {
        return vec![];
    }
    for (id, c) in &p.clips {
        if !sources.contains(&c.track)
            || !c
                .audio
                .as_ref()
                .is_some_and(|v| v.group == group && !v.lane)
        {
            continue;
        }
        let end = c.at + c.length;
        if c.at >= b || end <= a {
            continue;
        }
        ops.push(remove(id));
        if c.at < a {
            let mut left = c.section_in(&map, c.at, (a + width).min(end));
            left.audio.as_mut().unwrap().shape = 1;
            left.envelope_frames = None;
            left.audio.as_mut().unwrap().fade_trim = None;
            left.fade_out = left.length.min(width);
            ops.push(create(&left));
        }
        if end > b {
            let mut right = c.section_in(&map, (b - width).max(c.at), end);
            right.audio.as_mut().unwrap().shape = 1;
            right.envelope_frames = None;
            right.audio.as_mut().unwrap().fade_trim = None;
            right.fade_in = right.length.min(width);
            ops.push(create(&right));
        }
    }
    ops
}
fn batch(
    ids: &BTreeSet<String>,
    prefix: &str,
    gain: f64,
    fade: i64,
    shape: u8,
    p: &Project,
) -> Vec<Value> {
    ids.iter()
        .filter_map(|id| p.clips.get(id).map(|c| (id, c)))
        .enumerate()
        .map(|(i, (id, c))| {
            let mut edit = c.audio.clone().unwrap_or_default();
            edit.shape = shape;
            edit.fade_trim = None;
            let name = if prefix.is_empty() { c.name.clone() } else { format!("{prefix} {:03}", i + 1) };
            update(id, json!({"name":name,"gain_db":gain,"fade_in":fade.min(c.length),"fade_out":fade.min(c.length),"audio":edit}))
        })
        .collect()
}

struct Analysis {
    asset: String,
    pcm: Vec<[f32; 2]>,
    hits: Vec<usize>,
    tempo: Vec<(u32, usize)>,
    peak: f64,
    lufs: Option<f64>,
}
// The PCM digest includes the rate. Bump the filename version with the detector.
fn cached_onsets(dir: &Path, asset: &str, pcm: &[[f32; 2]], rate: u32) -> Vec<usize> {
    use std::{fs, io::Write};
    let path = dir.join(format!("flux-v2-{asset}.json"));
    if let Ok(meta) = fs::symlink_metadata(&path)
        && meta.is_file()
        && meta.len() <= 8 * 1024 * 1024
        && let Ok(data) = fs::read(&path)
        && let Ok(hits) = serde_json::from_slice::<Vec<usize>>(&data)
        && hits.windows(2).all(|w| w[0] < w[1])
        && hits.last().is_none_or(|&i| i < pcm.len())
    {
        return hits;
    }
    let hits = audio::warp::onsets(pcm, rate);
    if fs::create_dir_all(dir).is_ok() {
        let tmp = dir.join(fresh("flux"));
        if let Ok(mut file) = fs::File::create_new(&tmp) {
            let saved = serde_json::to_writer(&mut file, &hits).is_ok() && file.flush().is_ok();
            drop(file);
            if !saved || fs::rename(&tmp, &path).is_err() {
                let _ = fs::remove_file(tmp);
            }
        }
    }
    hits
}
impl Analysis {
    fn load(root: PathBuf, asset: String) -> Result<Self, String> {
        let (rate, pcm) = audio::read(&root.join("assets").join(format!("{asset}.wav")))
            .map_err(|e| e.to_string())?;
        if alujo_dsp::pcm_hash(rate, &pcm).to_string() != asset {
            return Err("Asset digest mismatch".into());
        }
        let hits = cached_onsets(&home().join("transients"), &asset, &pcm, rate);
        let tempo = audio::warp::tempo_guesses(&hits, rate);
        let meters = audio::measure(rate, &pcm);
        Ok(Self {
            asset,
            pcm,
            hits,
            tempo,
            peak: meters["peak_dbfs"].as_f64().unwrap_or(-160.),
            lufs: meters["lufs_i"]
                .as_f64()
                .filter(|_| meters["gated_blocks"].as_u64().unwrap_or(0) > 0),
        })
    }
}

#[derive(Default)]
pub struct EditorState {
    pub open: bool,
    clip: String,
    content: String,
    a: i64,
    b: i64,
    scope: usize,
    clipboard: TimeClipboard,
    prefix: String,
    gain: f64,
    fade: i64,
    shape: u8,
    mode: usize,
    source: usize,
    dest: usize,
    warp: Vec<[usize; 2]>,
    warp_origin: i64,
    warp_tempo: Vec<alujo_studio::model::Tempo>,
    follow_tempo: bool,
    pitch_cents: i32,
    formant_cents: i32,
    preserve_formants: bool,
    transients: bool,
    threshold: f32,
    pad: usize,
    minimum: usize,
    target: f64,
    drag: Option<i64>,
    analysis: Option<Analysis>,
    job: Option<std::thread::JoinHandle<Result<Analysis, String>>>,
    error: String,
}
fn independent(id: &str, data: &Content) -> Vec<Value> {
    let new = fresh("cnt");
    vec![
        json!({"op":"content.create","id":new,"value":data}),
        update(id, json!({"content":new})),
    ]
}
fn slices(p: &Project, id: &str, c: &Clip, regions: &[[usize; 2]]) -> Vec<Value> {
    let Ok(map) = p.tempo_map() else {
        return vec![];
    };
    let mut ops = vec![];
    // Match the renderer: a left trim first consumes sub-tick placement
    // delay and only then consumes samples from the underlying asset.
    let clip_start = map.frame_at(Tick(c.at)).0;
    let data = &p.contents[&c.content];
    let delay = c.audio.as_ref().map_or(0, |a| i64::from(a.delay));
    let off = c.elapsed(&map, c.at) - delay;
    let start = clip_start + (-off).max(0);
    if start >= map.frame_at(Tick(c.at + c.length)).0 {
        return vec![];
    }
    let source = data.start_frame + off.max(0) as usize;
    let end = data
        .end_frame
        .unwrap_or(usize::MAX)
        .min(source + (map.frame_at(Tick(c.at + c.length)).0 - start) as usize);
    for &[a, b] in regions {
        let a = a.max(source);
        let b = b.min(end);
        if a >= b {
            continue;
        }
        let mut d = data.clone();
        d.start_frame = a;
        d.end_frame = Some(b);
        let cid = fresh("cnt");
        ops.push(json!({"op":"content.create","id":cid,"value":d}));
        let mut piece = c.clone();
        piece.content = cid;
        let head = start + (a - source) as i64;
        let tail = start + (b - source) as i64;
        let mut t = map.tick_at(SampleFrame(head)).0;
        if map.frame_at(Tick(t)).0 > head {
            t -= 1;
        }
        piece.at = t;
        let audio = piece.audio.get_or_insert_default();
        audio.delay = (head - map.frame_at(Tick(t)).0) as u32;
        audio.fade_trim = None;
        for point in &mut audio.line {
            point.at -= t - c.at;
        }
        let e = map.tick_at(SampleFrame(tail)).0;
        piece.length = (e + i64::from(map.frame_at(Tick(e)).0 < tail) - t).max(1);
        piece.offset = 0;
        piece.elapsed_frames = None;
        piece.envelope_frames = None;
        piece.loop_ticks = None;
        piece.fade_in = 0;
        piece.fade_out = 0;
        ops.push(create(&piece));
    }
    if !ops.is_empty() {
        ops.insert(0, remove(id));
    }
    ops
}

fn drum_slices(p: &Project, asset: &str, hits: &[usize], n: usize) -> Vec<Value> {
    let track = fresh("trk");
    let mut regions = vec![];
    for (i, &start) in hits.iter().take(92).enumerate() {
        let key = i as u8 + 36;
        regions.push(Region {
            start,
            end: Some(hits.get(i + 1).copied().unwrap_or(n)),
            asset: asset.into(),
            root: key,
            lo: key,
            hi: key,
            ..Default::default()
        });
    }
    if regions.is_empty() {
        return vec![];
    }
    vec![
        json!({"op":"track.create","id":track,"value":{"name":"Slices","order":format!("{:05}",p.tracks.len()),"kind":"instrument"}}),
        json!({"op":"device.insert","track":track,"value":{"kind":"drums","regions":regions}}),
    ]
}
fn envelope(ui: &mut Ui, c: &Clip, id: &str, ops: &mut Vec<Value>) {
    let mut edit = c.audio.clone().unwrap_or_default();
    ui.horizontal(|ui| {
        if ui.checkbox(&mut edit.invert, "Invert polarity").changed() {
            ops.push(update(id, json!({"audio":edit})));
        }
        if ui.button("Reset gain line").clicked() {
            edit.line.clear();
            ops.push(update(id, json!({"audio":edit})));
        }
    });
    ui.small("Click to add a gain point • right-click to remove the nearest point • −48 to +12 dB");
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 74.), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Clip gain line"));
    ui.painter().rect_filled(r, 3., WELL);
    let mut last = None;
    for q in edit.line.iter().filter(|q| (0..=c.length).contains(&q.at)) {
        let xy = pos2(
            r.left() + r.width() * q.at as f32 / c.length as f32,
            r.top() + r.height() * (12. - q.value as f32) / 60.,
        );
        if let Some(prev) = last {
            ui.painter()
                .line_segment([prev, xy], Stroke::new(1.5, MINT));
        }
        ui.painter().circle_filled(xy, 3., MINT);
        last = Some(xy);
    }
    if (response.clicked() || response.secondary_clicked())
        && let Some(pos) = response.interact_pointer_pos()
    {
        let at = ((pos.x - r.left()) / r.width() * c.length as f32).round() as i64;
        if response.secondary_clicked() {
            if let Some((i, _)) = edit
                .line
                .iter()
                .enumerate()
                .min_by_key(|(_, q)| q.at.abs_diff(at))
            {
                edit.line.remove(i);
            }
        } else {
            edit.line.retain(|pt| pt.at != at);
            edit.line.push(Point {
                at,
                value: (12. - 60. * (pos.y - r.top()) / r.height()) as f64,
            });
            edit.line.sort_by_key(|pt| pt.at);
        }
        ops.push(update(id, json!({"audio":edit})));
    }
}

impl EditorState {
    pub(super) fn selection(&self, clip: &str) -> Option<Value> {
        (self.open && self.clip == clip && self.a < self.b).then(|| {
            json!({
                "range":[self.a,self.b],
                "ripple":(["off","selected","all"][self.scope])
            })
        })
    }

    fn time(
        &mut self,
        ui: &mut Ui,
        p: &Project,
        ids: &BTreeSet<String>,
        c: &Clip,
        ops: &mut Vec<Value>,
    ) {
        ui.horizontal(|ui| {
            ui.add(
                DragValue::new(&mut self.a)
                    .range(0..=1_999_999_999)
                    .prefix("From tick "),
            );
            ui.add(
                DragValue::new(&mut self.b)
                    .range(self.a + 1..=2_000_000_000)
                    .prefix("To tick "),
            );
        });
        ui.horizontal_wrapped(|ui| {
            for (i, label) in ["No ripple", "Selected tracks", "All tracks"]
                .iter()
                .enumerate()
            {
                ui.selectable_value(&mut self.scope, i, *label);
            }
        });
        let mut tracks: BTreeSet<_> = ids
            .iter()
            .filter_map(|id| p.clips.get(id))
            .map(|v| v.track.clone())
            .collect();
        tracks.insert(c.track.clone());
        let groups: BTreeSet<_> = p
            .clips
            .values()
            .filter(|v| tracks.contains(&v.track))
            .filter_map(|v| v.audio.as_ref())
            .map(|v| v.group.clone())
            .filter(|s| !s.is_empty())
            .collect();
        for v in p.clips.values() {
            if self.scope == 2 || v.audio.as_ref().is_some_and(|a| groups.contains(&a.group)) {
                tracks.insert(v.track.clone());
            }
        }
        if self.scope == 2 {
            tracks.extend(p.tracks.keys().cloned());
        }
        ui.horizontal_wrapped(|ui| {
            for (name, act) in [
                ("Razor", Action::Split),
                ("Cut", Action::Cut),
                ("Delete", Action::Delete),
                ("Insert", Action::Insert),
                ("Duplicate", Action::Duplicate),
            ] {
                if ui
                    .add_enabled(act != Action::Insert || self.scope != 0, Button::new(name))
                    .clicked()
                {
                    let (batch, clipboard) =
                        range(p, &tracks, self.a, self.b, act, self.scope != 0);
                    if act == Action::Cut {
                        self.clipboard = clipboard;
                    }
                    ops.extend(batch);
                    if self.scope == 2
                        && act != Action::Split
                        && p.pins.values().any(|pin| {
                            matches!(pin.target, Anchor::Bar { section: None, .. }) && !pin.detached
                        })
                    {
                        let length = self.b - self.a;
                        let delta = if matches!(act, Action::Duplicate | Action::Insert) {
                            length
                        } else {
                            -length
                        };
                        let edge = if act == Action::Duplicate {
                            self.b
                        } else {
                            self.a
                        };
                        ops.push(json!({"op":"comment.ripple","at":edge,"delta":delta}));
                    }
                }
            }
            self.clipboard.button(ui, p, self.a, ops);
        });
        if let Some(audio) = &c.audio
            && !audio.group.is_empty()
        {
            let lanes: BTreeSet<_> = p
                .clips
                .values()
                .filter_map(|v| v.audio.as_ref())
                .filter(|e| e.group == audio.group && e.lane)
                .map(|e| e.take)
                .collect();
            if !lanes.is_empty() {
                ui.strong("Swipe across a take to replace that range on all linked tracks");
                let start = p
                    .clips
                    .values()
                    .filter(|x| {
                        x.audio
                            .as_ref()
                            .is_some_and(|v| v.group == audio.group && v.lane)
                    })
                    .map(|x| x.at)
                    .min()
                    .unwrap();
                let end = p
                    .clips
                    .values()
                    .filter(|x| {
                        x.audio
                            .as_ref()
                            .is_some_and(|v| v.group == audio.group && v.lane)
                    })
                    .map(|x| x.at + x.length)
                    .max()
                    .unwrap();
                for pass in lanes {
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 23.), Sense::drag());
                    let name = format!("Take {pass}");
                    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
                    ui.painter().rect_filled(
                        r,
                        2.,
                        if pass == audio.take {
                            Color32::from_rgb(39, 89, 77)
                        } else {
                            WELL
                        },
                    );
                    text(ui, r.left_center() + vec2(5., 0.), &name, 13., FG);
                    let tick = |pos: Pos2| {
                        start
                            + (((pos.x - r.left()) / r.width()).clamp(0., 1.)
                                * (end - start) as f32) as i64
                    };
                    if resp.drag_started() {
                        self.drag = ui.input(|i| i.pointer.press_origin()).map(tick);
                    }
                    if resp.dragged()
                        && let (Some(a), Some(x)) = (self.drag, resp.interact_pointer_pos())
                    {
                        let left = r.left() + r.width() * (a - start) as f32 / (end - start) as f32;
                        ui.painter().rect_filled(
                            Rect::from_two_pos(
                                pos2(left, r.top()),
                                pos2(x.x.clamp(r.left(), r.right()), r.bottom()),
                            ),
                            1.,
                            MINT.gamma_multiply(0.45),
                        );
                    }
                    if resp.drag_stopped()
                        && let (Some(a), Some(x)) =
                            (self.drag.take(), ui.input(|i| i.pointer.latest_pos()))
                    {
                        let b = tick(x);
                        ops.extend(comp(p, &audio.group, pass, a.min(b), a.max(b)));
                    }
                    if ui
                        .button(format!("Use take {pass} for selected ticks"))
                        .clicked()
                    {
                        ops.extend(comp(p, &audio.group, pass, self.a, self.b));
                    }
                }
            }
        }
    }

    fn analyse(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        p: &Project,
        c: &Clip,
        id: &str,
        ops: &mut Vec<Value>,
    ) {
        let data = &p.contents[&c.content];
        let Some(asset) = &data.asset else { return };
        let n = p.assets[asset].frames;
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            match self
                .job
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("Analysis failed".into()))
            {
                Ok(v) => self.analysis = Some(v),
                Err(e) => self.error = e,
            }
        }
        if ui
            .add_enabled(
                self.job.is_none(),
                Button::new(if self.job.is_none() {
                    "Analyse source audio"
                } else {
                    "Analysing…"
                }),
            )
            .clicked()
        {
            let asset = asset.clone();
            let root = root.to_owned();
            self.job = Some(std::thread::spawn(move || Analysis::load(root, asset)));
        }
        let map = p.tempo_map().unwrap();
        let origin = c.at - c.offset;
        let start = map.frame_at(Tick(origin)).0;
        let at = |frame: usize| map.tick_at(SampleFrame(start + frame as i64)).0;
        let frame = |t: i64| (map.frame_at(Tick(t)).0 - start).max(0) as usize;
        if let Some(a) = self.analysis.as_ref().filter(|v| v.asset == *asset) {
            ui.label(format!(
                "{} transients • {:.1} dBFS • tempo guesses {:?}",
                a.hits.len(),
                a.peak,
                a.tempo
            ));
            ui.horizontal(|ui| {
                ui.add(
                    DragValue::new(&mut self.target)
                        .range(-70.0..=0.)
                        .prefix("Target "),
                );
                for (name, level) in [("Normalise peak", Some(a.peak)), ("Normalise LUFS", a.lufs)]
                {
                    if ui
                        .add_enabled(level.is_some_and(|v| v > -140.), Button::new(name))
                        .clicked()
                    {
                        ops.push(update(
                            id,
                            json!({"gain_db":(self.target-level.unwrap()).clamp(-144.,48.)}),
                        ));
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    DragValue::new(&mut self.threshold)
                        .range(-96.0..=0.)
                        .prefix("Threshold dB "),
                );
                ui.add(
                    DragValue::new(&mut self.minimum)
                        .range(0..=5000)
                        .prefix("Minimum ms "),
                );
                ui.add(
                    DragValue::new(&mut self.pad)
                        .range(0..=1000)
                        .prefix("Pad ms "),
                );
            });
            let raw =
                data.warp.is_none() && !data.reverse && c.transpose == 0 && c.loop_ticks.is_none();
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(raw, Button::new("Strip silence")).clicked() {
                    let ms = |v: usize| v * p.sample_rate as usize / 1000;
                    let intervals = audio::warp::regions(
                        &a.pcm,
                        10f32.powf(self.threshold / 20.),
                        ms(self.minimum),
                        ms(self.pad),
                    );
                    ops.extend(slices(p, id, c, &intervals));
                }
                if ui.add_enabled(raw, Button::new("Slice to clips")).clicked() {
                    let mut hits = a.hits.clone();
                    hits.push(0);
                    hits.push(n);
                    hits.sort();
                    hits.dedup();
                    let intervals = hits.windows(2).map(|w| [w[0], w[1]]).collect::<Vec<_>>();
                    ops.extend(slices(p, id, c, &intervals));
                }
                if ui.button("Slice to drum pads").clicked() {
                    ops.extend(drum_slices(p, asset, &a.hits, n));
                }
                if ui.button("Extract groove").clicked() {
                    let (track, _, mut make) = add_track("Groove", "audio", p.tracks.len());
                    make[0]["value"]["kind"] = json!("midi");
                    let (key, more) = add_clip(&track, c.at, c.length);
                    let _ = key;
                    let content = more[0]["id"].clone();
                    let notes = a
                        .hits
                        .iter()
                        .map(|&x| at(x) - c.at)
                        .filter(|t| (0..c.length).contains(t))
                        .take(4096)
                        .map(|t| json!({"key":36,"at":t,"length":PPQ/16}))
                        .collect::<Vec<_>>();
                    ops.extend(make);
                    ops.extend(more);
                    ops.push(json!({"op":"notes.add","id":content,"notes":notes}));
                }
                if ui.button("Quantise to 1/16").clicked() {
                    let mut markers = vec![[0, 0]];
                    for &src in &a.hits {
                        let dst = frame(((at(src) + PPQ / 8) / (PPQ / 4)) * (PPQ / 4));
                        if src > 0
                            && src < n
                            && dst > markers.last().unwrap()[1]
                            && dst < n
                            && markers.len() < 4095
                        {
                            markers.push([src, dst]);
                        }
                    }
                    markers.push([n, n]);
                    self.follow_tempo = true;
                    self.warp = markers;
                    self.mode = 0;
                }
            });
            if !raw {
                ui.small("For slicing and stripping, use unwarped forward audio without loops or transposition.");
            }
        }
        ui.separator();
        ui.strong("Warp source frames to timeline ticks");
        let modes = ["beats", "tones", "full", "resample"];
        ui.horizontal_wrapped(|ui| {
            for (i, name) in modes.iter().enumerate() {
                ui.selectable_value(&mut self.mode, i, *name);
            }
        });
        ui.checkbox(
            &mut self.follow_tempo,
            "Keep marker ticks aligned when tempo changes",
        );
        if self.mode == 2 {
            ui.strong("Signalsmith Stretch");
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    DragValue::new(&mut self.pitch_cents)
                        .range(-2400..=2400)
                        .prefix("Pitch ")
                        .suffix(" cents"),
                );
                ui.add(
                    DragValue::new(&mut self.formant_cents)
                        .range(-1200..=1200)
                        .prefix("Formants ")
                        .suffix(" cents"),
                );
                ui.checkbox(
                    &mut self.preserve_formants,
                    "Preserve formants when pitching",
                );
            });
            ui.add_enabled(
                self.pitch_cents == 0 && self.formant_cents == 0,
                Checkbox::new(&mut self.transients, "Protect original attacks"),
            );
        } else if self.mode == 0 {
            ui.checkbox(&mut self.transients, "Loop and crossfade short tails");
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                DragValue::new(&mut self.source)
                    .range(1..=n.max(1))
                    .prefix("Frame "),
            );
            ui.add(
                DragValue::new(&mut self.dest)
                    .range(1..=2_000_000_000)
                    .prefix("Relative tick "),
            );
            if ui.button("Set marker").clicked() {
                let target = frame(origin + self.dest as i64);
                self.warp.retain(|m| m[0] != self.source);
                self.warp.push([self.source, target]);
                self.warp.sort();
            }
        });
        let mut delete = None;
        ScrollArea::vertical()
            .max_height(98.)
            .id_salt("warp")
            .show(ui, |ui| {
                for (i, &[src, dst]) in self.warp.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(
                                self.source == src,
                                format!("{src} → tick {}", at(dst) - origin),
                            )
                            .clicked()
                        {
                            self.source = src;
                            self.dest = (at(dst) - origin) as usize;
                        }
                        if src > 0 && src != n && ui.small_button("Remove").clicked() {
                            delete = Some(i);
                        }
                    });
                }
            });
        if let Some(i) = delete {
            self.warp.remove(i);
        }
        ui.horizontal(|ui| {
            if ui.button("Apply warp").clicked() {
                let mut d = data.clone();
                d.warp = Some(Warp {
                    mode: modes[self.mode].into(),
                    markers: self.warp.clone(),
                    ticks: if self.follow_tempo { self.warp.iter().map(|m| at(m[1]) - origin).collect() } else { vec![] },
                    pitch_cents: if self.mode == 2 { self.pitch_cents } else { 0 },
                    formant_cents: if self.mode == 2 { self.formant_cents } else { 0 },
                    preserve_formants: self.mode == 2 && self.preserve_formants,
                    transients: self.transients && (self.mode == 0 || self.mode == 2),
                });
                ops.extend(independent(id, &d));
                if data.start_frame == 0 && data.end_frame.unwrap_or(n) == n && c.offset == 0 {
                    let target = self.warp.last().unwrap()[1];
                    let t = at(target);
                    ops.push(update(id, json!({"length":(t-c.at+i64::from(!self.follow_tempo && frame(t)<target)).max(1)})));
                }
            }
            if ui.button("Remove warp").clicked() {
                let mut d = data.clone();
                d.warp = None;
                ops.extend(independent(id, &d));
                self.warp = vec![[0, 0], [n, n]];
                if data.start_frame == 0 && c.offset == 0 {
                    ops.push(update(id, json!({"length":(at(n)-c.at+i64::from(frame(at(n))<n)).max(1)})));
                }
            }
        });
    }
}

impl App {
    pub fn audio_tools(&mut self, ctx: &Context) {
        let s = &mut self.audio_edit;
        if !s.open {
            return;
        }
        let p = &self.client.project;
        let mut open = true;
        let mut ops = vec![];
        Window::new("Audio and time editing")
            .open(&mut open)
            .default_width(510.)
            .vscroll(true)
            .show(ctx, |ui| {
                let id = &self.clip;
                let Some(c) = p.clips.get(id) else {
                    ui.label("Select a Playlist clip to edit a range.");
                    ui.add(
                        DragValue::new(&mut s.a)
                            .range(0..=1_999_999_999)
                            .prefix("Start tick "),
                    );
                    s.clipboard.button(ui, p, s.a, &mut ops);
                    return;
                };
                let d = &p.contents[&c.content];
                let mut ids = self.selected.clone();
                ids.insert(id.clone());
                ids.retain(|id| p.clips.contains_key(id));
                if s.clip != *id
                    || s.content != c.content
                    || s.warp_origin != c.at - c.offset
                    || s.warp_tempo != p.tempo
                {
                    s.warp_origin = c.at - c.offset;
                    s.warp_tempo.clone_from(&p.tempo);
                    s.content = c.content.clone();
                    s.clip = id.clone();
                    s.a = c.at;
                    s.b = c.at + c.length;
                    s.gain = c.gain_db;
                    s.fade = c.fade_in;
                    s.shape = c.audio.as_ref().map_or(0, |v| v.shape);
                    s.threshold = -48.;
                    s.target = -1.;
                    s.minimum = 60;
                    s.pad = 12;
                    s.error.clear();
                    let n = d.asset.as_ref().map_or(0, |key| p.assets[key].frames);
                    let old = d.warp.as_ref();
                    s.follow_tempo = old.is_none_or(|w| !w.ticks.is_empty());
                    s.pitch_cents = old.map_or(0, |w| w.pitch_cents);
                    s.formant_cents = old.map_or(0, |w| w.formant_cents);
                    s.preserve_formants = old.is_none_or(|w| w.preserve_formants);
                    s.transients = old.is_some_and(|w| w.transients);
                    s.warp = old.map_or_else(
                        || vec![[0, 0], [n, n]],
                        |w| {
                            w.resolve(&p.tempo_map().unwrap(), c.at - c.offset)
                                .map_or_else(|_| w.markers.clone(), |w| w.markers)
                        },
                    );
                    s.mode = d
                        .warp
                        .as_ref()
                        .and_then(|w| {
                            ["beats", "tones", "full", "resample"]
                                .iter()
                                .position(|m| *m == w.mode)
                        })
                        .unwrap_or(3);
                }
                ui.strong(format!(
                    "{} • {} selected",
                    p.tracks[&c.track].name,
                    ids.len()
                ));
                if !s.error.is_empty() {
                    ui.colored_label(RED, &s.error);
                }
                s.time(ui, p, &ids, c, &mut ops);
                ui.separator();
                if d.asset.is_some() {
                    envelope(ui, c, id, &mut ops);
                    if ui
                        .button(if d.reverse {
                            "Play forwards"
                        } else {
                            "Reverse clip"
                        })
                        .clicked()
                    {
                        let mut data = d.clone();
                        data.reverse = !data.reverse;
                        ops.extend(independent(id, &data));
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        DragValue::new(&mut s.gain)
                            .range(-144.0..=48.)
                            .speed(0.2)
                            .prefix("Gain dB "),
                    );
                    ui.add(
                        DragValue::new(&mut s.fade)
                            .range(0..=c.length)
                            .prefix("Fade ticks "),
                    );
                    for (i, name) in ["Linear", "Equal power", "Square", "Smooth"]
                        .iter()
                        .enumerate()
                    {
                        ui.selectable_value(&mut s.shape, i as u8, *name);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let response = ui.add(
                        TextEdit::singleline(&mut s.prefix)
                            .desired_width(140.)
                            .hint_text("Rename prefix"),
                    );
                    response.widget_info(|| {
                        WidgetInfo::labeled(Role::TextInput, true, "Batch rename prefix")
                    });
                    if ui.button("Apply to selection").clicked() {
                        ops.extend(batch(&ids, &s.prefix, s.gain, s.fade, s.shape, p));
                    }
                    if ui
                        .add_enabled(ids.len() == 2, Button::new("Crossfade overlap"))
                        .clicked()
                    {
                        let mut keys = ids.iter().collect::<Vec<_>>();
                        keys.sort_by_key(|k| p.clips[*k].at);
                        let x = &p.clips[keys[0]];
                        let y = &p.clips[keys[1]];
                        let overlap = (x.at + x.length - y.at).min(y.length);
                        if overlap > 0 {
                            for (i, k) in keys.iter().enumerate() {
                                let mut a = p.clips[*k].audio.clone().unwrap_or_default();
                                a.shape = 1;
                                a.fade_trim = None;
                                let mut value = json!({"audio":a});
                                value[if i == 0 { "fade_out" } else { "fade_in" }] = json!(overlap);
                                ops.push(update(k, value));
                            }
                        } else {
                            s.error = "Overlap two clips first.".into();
                        }
                    }
                });
                s.analyse(ui, &self.root, p, c, id, &mut ops);
            });
        s.open = open;
        if !ops.is_empty() {
            if ops.len() > 10000 {
                self.message = "Narrow the edit to at most 10,000 operations.".into();
            } else {
                self.submit_command("audio_edit", ops);
            }
        }
    }
}

#[cfg(test)]
mod audit;

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(count: usize) -> Project {
        let mut p = Project::default();
        p.tracks.insert("trk_x".into(), Track::default());
        p.contents.insert("cnt_x".into(), Content::default());
        for i in 0..count {
            p.clips.insert(
                format!("clp_{i}"),
                Clip {
                    track: "trk_x".into(),
                    content: "cnt_x".into(),
                    at: i as i64 * PPQ,
                    length: PPQ,
                    ..Default::default()
                },
            );
        }
        p
    }
    #[test]
    fn note_pins_follow_razor_ripple_and_section_moves() {
        use alujo_studio::{comments::locate, ops::edit};
        let mut p = fixture(1);
        p.clips.get_mut("clp_0").unwrap().length = BAR * 6;
        p.contents.get_mut("cnt_x").unwrap().notes.insert(
            "not_1".into(),
            Note {
                at: BAR * 2 + 240,
                ..Default::default()
            },
        );
        p.sections.insert(
            "sec_one".into(),
            Section {
                at: BAR * 2,
                length: BAR,
                ..Default::default()
            },
        );
        let p=edit(&p,&mut [
            json!({"op":"comment.create","id":"cmt_x","target":{"kind":"note","clip":"clp_0","note":"not_1"},"text":"Fix this"}),
            json!({"op":"comment.create","id":"cmt_y","target":{"kind":"bar","bar":3},"text":"Here"})
        ],1).unwrap();
        for (action, offset) in [
            (Action::Split, 0),
            (Action::Insert, BAR),
            (Action::Delete, -BAR),
            (Action::Duplicate, BAR),
        ] {
            let (mut ops, _) = range(
                &p,
                &BTreeSet::from(["trk_x".into()]),
                BAR,
                2 * BAR,
                action,
                true,
            );
            assert!(declared_edit("audio_edit", &ops));
            let q = edit(&p, &mut ops, 2).unwrap();
            assert_eq!(
                locate(&q, &q.pins["cmt_x"]).unwrap().tick,
                Some(BAR * 2 + 240 + offset)
            );
        }
        let mut ops = crate::edit::section(&p, "sec_one", 4 * BAR, true);
        assert!(declared_edit("song_map", &ops));
        let q = edit(&p, &mut ops, 2).unwrap();
        assert_eq!(
            locate(&q, &q.pins["cmt_x"]).unwrap().tick,
            Some(BAR * 4 + 240)
        );
        assert_eq!(locate(&q, &q.pins["cmt_y"]).unwrap().tick, Some(BAR * 4));
    }
    #[test]
    fn cut_paste_restores_deleted_automation_and_clips() {
        let mut p = fixture(1);
        let lane = Lane {
            target: "trk_x".into(),
            param: "gain_db".into(),
            points: vec![Point { at: 14, value: -6. }],
        };
        p.lanes.insert("lan_x".into(), lane.clone());
        let dir = std::env::temp_dir().join(fresh("cut"));
        let mut store = Store::create(&dir, p.clone()).unwrap();
        let (cut, clipboard) = range(
            &p,
            &BTreeSet::from(["trk_x".into()]),
            0,
            PPQ,
            Action::Cut,
            false,
        );
        store
            .apply(json!({"author":"desktop","ops":cut}), false)
            .unwrap();
        assert!(store.project.lanes.is_empty() && store.project.clips.is_empty());
        let paste = clipboard.paste(&store.project, PPQ);
        store
            .apply(json!({"author":"desktop","ops":paste}), false)
            .unwrap();
        assert!(
            store.project.lanes["lan_x"]
                .points
                .iter()
                .any(|pt| pt.at == PPQ + 14 && pt.value == -6.)
        );
        assert_eq!(store.project.clips.values().next().unwrap().at, PPQ);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_thousand_clips_one_undo() {
        let p = fixture(1000);
        let dir = std::env::temp_dir().join(fresh("batch"));
        let mut store = Store::create(&dir, p.clone()).unwrap();
        let ops = batch(&p.clips.keys().cloned().collect(), "Stem", -3., 16, 1, &p);
        store
            .apply(json!({"author":"desktop","ops":ops}), false)
            .unwrap();
        assert!(
            store
                .project
                .clips
                .values()
                .all(|c| c.name.contains("Stem") && c.gain_db == -3.)
        );
        store
            .apply(
                json!({"author":"desktop","ops":[{"op":"history.undo"}]}),
                false,
            )
            .unwrap();
        assert_eq!(store.project.hash(), p.hash());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn randomized_ranges_remain_valid_and_undo() {
        let p = fixture(6);
        let dir = std::env::temp_dir().join(fresh("razor"));
        let mut store = Store::create(&dir, p.clone()).unwrap();
        let mut seed = 53u64;
        for i in 0..80 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let a = seed as i64 % (PPQ * 5);
            let a = a.abs();
            let action = [
                Action::Insert,
                Action::Cut,
                Action::Delete,
                Action::Duplicate,
                Action::Split,
            ][i % 5];
            let (ops, _) = range(
                &p,
                &BTreeSet::from(["trk_x".into()]),
                a,
                a + (i as i64 + 1) * 67,
                action,
                true,
            );
            store
                .apply(json!({"author":"desktop","ops":ops}), false)
                .unwrap();
            store.project.validate().unwrap();
            store
                .apply(
                    json!({"author":"desktop","ops":[{"op":"history.undo"}]}),
                    false,
                )
                .unwrap();
            assert_eq!(store.project.hash(), p.hash());
        }
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn slicing_preserves_subtick_delay_before_and_after_trim() {
        let mut p = fixture(1);
        p.contents.get_mut("cnt_x").unwrap().start_frame = 10;
        let map = p.tempo_map().unwrap();
        let mut c = p.clips["clp_0"].clone();
        c.audio = Some(AudioEdit {
            delay: 7,
            ..Default::default()
        });
        for trim in [0, PPQ / 4] {
            c.at = trim;
            c.offset = trim;
            let ops = slices(&p, "clp_0", &c, &[[0, 9000], [9000, 9500]]);
            let start = map.frame_at(Tick(trim)).0;
            assert_eq!(ops[1]["value"]["start_frame"], 10 + (start - 7).max(0));
            for (op, frame) in [(2, start.max(7)), (4, 8997)] {
                let piece: Clip = serde_json::from_value(ops[op]["value"].clone()).unwrap();
                assert_eq!(
                    map.frame_at(Tick(piece.at)).0 + i64::from(piece.audio.unwrap().delay),
                    frame
                );
            }
        }
    }
    #[test]
    fn a_trimmed_mic_never_erases_the_rest_of_a_grouped_comp() {
        let mut p = fixture(0);
        for track in ["trk_x", "trk_y"] {
            for lane in [true, false] {
                p.clips.insert(
                    fresh("clp"),
                    Clip {
                        track: track.into(),
                        content: "cnt_x".into(),
                        mute: lane,
                        length: if lane && track == "trk_y" {
                            PPQ
                        } else {
                            3 * PPQ
                        },
                        audio: Some(AudioEdit {
                            group: "kit".into(),
                            lane,
                            take: if lane { 2 } else { 1 },
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                );
            }
        }
        let ops = comp(&p, "kit", 2, 0, 2 * PPQ);
        let pieces: Vec<_> = ops
            .iter()
            .filter(|op| op["op"] == "clip.create" && op["value"]["audio"]["take"] == 2)
            .collect();
        assert_eq!(pieces.len(), 2);
        assert!(pieces.iter().all(|op| op["value"]["length"] == PPQ));
        assert!(comp(&p, "kit", 2, PPQ, 2 * PPQ).is_empty());
    }
    #[test]
    fn five_grouped_passes_comp_with_equal_power_boundaries() {
        let mut p = fixture(0);
        p.tracks.insert("trk_y".into(), Track::default());
        for track in ["trk_x", "trk_y"] {
            for i in 0..=5 {
                let id = fresh("clp");
                p.clips.insert(
                    id,
                    Clip {
                        track: track.into(),
                        content: "cnt_x".into(),
                        mute: i > 0,
                        audio: Some(AudioEdit {
                            group: "kit".into(),
                            take: i,
                            lane: i > 0,
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                );
            }
        }
        let dir = std::env::temp_dir().join(fresh("comp"));
        let mut store = Store::create(&dir, p.clone()).unwrap();
        for i in 1..=5 {
            let before = store.project.hash();
            let ops = comp(&store.project, "kit", i, PPQ, PPQ * 2);
            store
                .apply(json!({"author":"desktop","ops":ops}), false)
                .unwrap();
            let main: Vec<_> = store.project.clips.values().filter(|c| !c.mute).collect();
            assert_eq!(main.len(), 6);
            assert_eq!(
                main.iter()
                    .filter(|c| c.fade_in > 0
                        && c.fade_out > 0
                        && c.audio.as_ref().unwrap().take == i)
                    .count(),
                2
            );
            store
                .apply(
                    json!({"author":"desktop","ops":[{"op":"history.undo"}]}),
                    false,
                )
                .unwrap();
            assert_eq!(store.project.hash(), before);
        }
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
