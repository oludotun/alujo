//! The active note drives inline expression. Multi-note edits use the entire
//! selection, and paste creates new IDs via notes.add, including across clips.
use super::*;

pub(super) fn batch(c: &Clip, data: &Content, edits: Map<Option<Note>>) -> Vec<Value> {
    if edits.len() > 16 {
        // Applying N separate notes.update/delete operations would repeatedly
        // serialise the whole content. Replace the map once for a large edit.
        let mut notes = data.notes.clone();
        for (id, change) in edits {
            if let Some(n) = change {
                notes.insert(id, n);
            } else {
                notes.remove(&id);
            }
        }
        vec![json!({"op":"content.update","id":c.content,"value":{"notes":notes}})]
    } else {
        edits
            .into_iter()
            .map(|(id, change)| match change {
                Some(n) => update(&c.content, &id, &n),
                None => remove(&c.content, &id),
            })
            .collect()
    }
}

impl Piano {
    pub(super) fn clipboard_label(&self) -> String {
        format!("Alujo · {} piano notes", self.clipboard.len())
    }
    pub(super) fn choose(&mut self, id: &str) {
        self.highlight = None;
        self.selected = id.into();
        self.selection.clear();
        if !id.is_empty() {
            self.selection.insert(id.into());
        }
    }
    pub(super) fn focus_selection(&mut self) {
        self.highlight = None;
        if !self.selection.contains(&self.selected) {
            self.selected = self.selection.first().cloned().unwrap_or_default();
        }
    }
    pub(super) fn selected_notes(&self, data: &Content) -> Map<Note> {
        self.selection
            .iter()
            .filter_map(|id| data.notes.get(id).map(|n| (id.clone(), n.clone())))
            .collect()
    }
    pub(super) fn select_at(&mut self, v: &View, data: &Content, pos: Pos2, extend: bool) {
        self.cursor = (v.tick(pos) / self.grid * self.grid).max(v.start);
        if let Some((id, n)) = v.hit(data, pos) {
            if extend {
                if !self.selection.remove(id) {
                    self.selection.insert(id.clone());
                    self.selected = id.clone();
                }
                self.focus_selection();
            } else {
                self.choose(id);
            }
            self.pitch = n.key;
            self.audition = Some((n.key, n.velocity));
        } else {
            self.drag = Some(Drag {
                anchor: pos,
                kind: Gesture::Marquee {
                    current: pos,
                    extend,
                },
            });
        }
    }
    pub(super) fn marquee(&mut self, view: &View, data: &Content) {
        let Some(Drag {
            anchor,
            kind: Gesture::Marquee { current, extend },
        }) = &self.drag
        else {
            return;
        };
        let rect = Rect::from_two_pos(*anchor, *current).intersect(view.grid);
        if !extend {
            self.selection.clear();
        }
        if rect.is_positive() {
            self.selection.extend(
                data.notes
                    .iter()
                    .filter(|(_, n)| view.note(n).intersects(rect))
                    .map(|(id, _)| id.clone()),
            );
        }
        self.focus_selection();
    }

    pub fn command(&mut self, p: &Project, clip_id: &str, id: &str) -> Vec<Value> {
        if !self.select_clip(p, clip_id) || self.editing() {
            return vec![];
        }
        let c = &p.clips[clip_id];
        let data = &p.contents[&c.content];
        let (start, end) = bounds(c);
        match id {
            "notes_all" => {
                self.selection = data
                    .notes
                    .iter()
                    .filter(|(_, n)| (start..end).contains(&n.at))
                    .map(|(key, _)| key.clone())
                    .collect();
                self.focus_selection();
                return vec![];
            }
            "notes_none" => {
                self.choose("");
                return vec![];
            }
            "notes_paste" => {
                let copy = self.clipboard.clone();
                return self.paste(c, copy, self.cursor);
            }
            _ => {}
        }
        let mut chosen = self.selected_notes(data);
        if chosen.is_empty() {
            return vec![];
        }
        let first = chosen.values().map(|n| n.at).min().unwrap();
        let last = chosen.values().map(|n| n.at + n.length).max().unwrap();
        match id {
            "notes_copy" | "notes_cut" => {
                self.clipboard = chosen.values().cloned().collect();
                self.copy_requested = true;
                self.cursor = if id == "notes_cut" {
                    first
                } else {
                    last.min(end - 1)
                };
                if id == "notes_copy" {
                    return vec![];
                }
            }
            "notes_duplicate" => return self.paste(c, chosen.into_values().collect(), last),
            "notes_delete" => {}
            "notes_mute" => {
                let mute = chosen.values().any(|n| !n.mute);
                for n in chosen.values_mut() {
                    n.mute = mute;
                }
            }
            "notes_earlier" | "notes_later" | "notes_up" | "notes_down" => {
                let dt = match id {
                    "notes_earlier" => -self.grid,
                    "notes_later" => self.grid,
                    _ => 0,
                };
                let dp = match id {
                    "notes_up" => 1,
                    "notes_down" => -1,
                    _ => 0,
                };
                let before = chosen.clone();
                self.move_notes(p, c, &before, &mut chosen, (dt, dp, false));
            }
            _ => return vec![],
        }
        let deleted = matches!(id, "notes_cut" | "notes_delete");
        if deleted {
            self.choose("");
        }
        let edits = chosen
            .into_iter()
            .filter(|(key, n)| deleted || *n != data.notes[key])
            .map(|(key, n)| (key, (!deleted).then_some(n)))
            .collect();
        batch(c, data, edits)
    }
    fn paste(&mut self, c: &Clip, mut copy: Vec<Note>, cursor: i64) -> Vec<Value> {
        let Some(first) = copy.iter().map(|n| n.at).min() else {
            return vec![];
        };
        let (start, end) = bounds(c);
        let dt = cursor.max(start) - first;
        if copy.iter().any(|n| n.at + n.length + dt > end) {
            self.message = Some("The selection extends past the pattern. Move the cursor earlier.");
            return vec![];
        }
        for n in &mut copy {
            n.at += dt;
        }
        self.cursor = copy
            .iter()
            .map(|n| n.at + n.length)
            .max()
            .unwrap()
            .min(end - 1);
        vec![add(&c.content, &copy)]
    }
    pub(super) fn move_notes(
        &self,
        p: &Project,
        c: &Clip,
        before: &Map<Note>,
        after: &mut Map<Note>,
        (mut dt, mut dp, resize): (i64, i32, bool),
    ) {
        let (start, end) = bounds(c);

        // Clamp the gesture once, preserving chord intervals and offsets.
        for n in before.values() {
            let (lo, hi) = if resize {
                (1 - n.length, end - n.at - n.length)
            } else {
                (start - n.at, end - n.at - n.length)
            };
            dt = dt.clamp(lo.min(0), hi.max(0));
            dp = dp.clamp(-i32::from(n.key), 127 - i32::from(n.key));
        }
        for (id, n) in after {
            let original = &before[id];
            if resize {
                n.length = original.length + dt;
            } else {
                n.at = original.at + dt;
                let pitch = (i32::from(original.key) + dp) as u8;
                n.key = if dt == 0 && dp == 0 {
                    original.key
                } else {
                    self.locked(p, c, n.at, pitch)
                };
            }
        }
    }
    pub(super) fn selection_menu(&mut self, ui: &mut Ui, p: &Project, id: &str) -> Vec<Value> {
        let mut ops = vec![];
        ui.menu_button(format!("Edit ({})", self.selection.len()), |ui| {
            ui.label("Shift-click to toggle notes. Shift-drag to add a box.");
            for (action, label) in [
                ("notes_all", "Select all notes"),
                ("notes_none", "Clear selection"),
                ("notes_copy", "Copy"),
                ("notes_cut", "Cut"),
                ("notes_paste", "Paste at cursor"),
                ("notes_duplicate", "Duplicate"),
                ("notes_mute", "Mute / unmute"),
                ("notes_up", "Transpose up"),
                ("notes_down", "Transpose down"),
                ("notes_earlier", "Move earlier"),
                ("notes_later", "Move later"),
                ("notes_delete", "Delete"),
            ] {
                let enabled = match action {
                    "notes_all" => true,
                    "notes_paste" => !self.clipboard.is_empty(),
                    _ => !self.selection.is_empty(),
                };
                if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                    ops = self.command(p, id, action);
                    ui.close();
                }
            }
        });
        if let Some(msg) = self.message
            && ui.small_button(msg).clicked()
        {
            self.message = None;
        }
        ops
    }
}
