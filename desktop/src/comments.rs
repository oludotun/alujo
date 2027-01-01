//! Pin targets are captured when the comment is submitted. Display and
//! navigation always resolve against the current replica.
use super::*;
use alujo_studio::comments::locate;
use alujo_studio::model::{Anchor, Pin};

pub const AMBER: Color32 = Color32::from_rgb(255, 192, 94);

#[derive(Default)]
pub struct Panel {
    pub open: bool,
    pub(super) draft: String,
    saving: Option<(String, String)>,
    editing: String,
    edit_base: u64,
    kind: u8,
    bar: u32,
    relative: bool,
    filter: u8,
    search: String,
    confirm: String,
}
fn display(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{061c}'
            | '\u{200e}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => '\u{fffd}',
            _ => c,
        })
        .collect()
}
fn label(p: &Project, pin: &Pin) -> String {
    let Some(pos) = locate(p, pin) else {
        return "Detached · choose a new target".into();
    };
    let track = pos
        .track
        .as_deref()
        .map(|id| {
            p.tracks
                .get(id)
                .map(|t| t.name.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(id)
        })
        .unwrap_or_default();
    let mut text = match &pin.target {
        Anchor::Bar {
            bar,
            section: Some(id),
        } => format!(
            "Bar {} · {} + {}",
            pos.bar.unwrap_or_default(),
            p.sections[id].name,
            bar - 1
        ),
        Anchor::Bar { bar, .. } => format!("Bar {bar}"),
        Anchor::Track { .. } => format!("Track · {track}"),
        Anchor::Note { .. } => format!(
            "{} · {track} · MIDI {}",
            pos.bar
                .map_or_else(|| "Note".into(), |n| format!("Bar {n}")),
            pos.key.unwrap_or_default()
        ),
    };
    if pos.outside {
        text.push_str(" · outside trim")
    }
    display(&text)
}

impl App {
    pub fn open_comments(&mut self) {
        self.feedback.open = true;
        self.feedback.bar =
            (self.client.project.bar_at(self.tick()).0 + 1).clamp(1, 1_000_000) as u32;
    }
    fn jump_to_pin(&mut self, pin: &Pin) {
        let p = self.client.project.clone();
        let Some(pos) = locate(&p, pin) else { return };
        match &pin.target {
            Anchor::Track { track } => self.pick_track(track),
            Anchor::Note { clip, note } => {
                self.pick(clip, false);
                self.editor(Editor::Piano);
                self.piano.focus_note(&p, clip, note);
            }
            Anchor::Bar { .. } => (),
        }
        if let Some(tick) = pos.tick {
            self.time.offset = (tick as f32 / BAR as f32 - self.time.span * 0.25).max(0.);
            self.client.command(json!({"op":"locate","tick":tick}));
        }
    }
    pub fn comment_dialog(&mut self, ctx: &Context) {
        if !self.feedback.open {
            return;
        }
        let p = self.client.project.clone();
        let revision = self.client.revision;
        let enabled = self.client.connected && self.client.pending == 0;
        let here = (p.bar_at(self.tick()).0 + 1).clamp(1, 1_000_000) as u32;
        let track = self.track.clone();
        let note = self.piano.active_note(&self.clip).and_then(|id| {
            let c = p.clips.get(&self.clip)?;
            let n = p.contents.get(&c.content)?.notes.get(id)?;
            Some((id.to_owned(), i32::from(n.key) + c.transpose))
        });
        let mut open = true;
        let mut jump = None;
        let mut submit = None;
        let panel = &mut self.feedback;
        // The client pulls the committed project before acknowledging an
        // edit. Keep the draft on rejection, disconnect or a new keystroke.
        if enabled
            && let Some((id, text)) = panel.saving.take()
            && p.pins.get(&id).is_some_and(|pin| pin.text == text)
        {
            panel.editing.clear();
            if panel.draft == text {
                panel.draft.clear();
            }
            panel.filter = if p.pins[&id].resolved { 1 } else { 0 };
            panel.search.clear();
        }
        let draw = |ui: &mut Ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("Pin to");
                for (kind, title) in [(0, "Bar"), (1, "Selected track"), (2, "Selected note")] {
                    ui.selectable_value(&mut panel.kind, kind, title);
                }
            });
            let target = match panel.kind {
                0 => {
                    ui.horizontal(|ui| {
                        ui.add(
                            DragValue::new(&mut panel.bar)
                                .range(1..=1_000_000)
                                .prefix("Bar "),
                        );
                        if ui.small_button("Use playhead").clicked() {
                            panel.bar = here
                        }
                    });
                    let at = p.bar_tick(f64::from(panel.bar.saturating_sub(1)));
                    let mut bar = panel.bar;
                    let mut section = None;
                    if let Some((id, s)) = p.sections.iter().find(|(_, s)| {
                        s.at <= at && at < s.at + s.length && p.bar_at(s.at).1 == s.at
                    }) {
                        ui.checkbox(
                            &mut panel.relative,
                            format!("Follow section · {}", display(&s.name)),
                        );
                        if panel.relative {
                            section = Some(id.clone());
                            bar -= p.bar_at(s.at).0 as u32;
                        }
                    }
                    Some(Anchor::Bar { bar, section })
                }
                1 => {
                    if let Some(t) = p.tracks.get(&track) {
                        ui.label(format!("{} · {track}", display(&t.name)));
                        Some(Anchor::Track {
                            track: track.clone(),
                        })
                    } else {
                        ui.weak("Select a track first.");
                        None
                    }
                }
                _ => {
                    if let Some((id, pitch)) = &note {
                        ui.label(format!("MIDI {pitch} · {id}"));
                        Some(Anchor::Note {
                            clip: self.clip.clone(),
                            note: id.clone(),
                        })
                    } else {
                        ui.weak("Select a note in the piano roll.");
                        None
                    }
                }
            };
            let editing = !panel.editing.is_empty();
            ui.add(
                TextEdit::multiline(&mut panel.draft)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2)
                    .hint_text("What should change here?"),
            );
            let valid = !panel.draft.trim().is_empty() && panel.draft.len() <= 4096;
            ui.horizontal_wrapped(|ui| {
                let stale = editing && panel.edit_base != revision;
                let ready = enabled && valid && !stale && (editing || target.is_some());
                if ui
                    .add_enabled(
                        ready,
                        Button::new(if editing { "Save edit" } else { "Add comment" }),
                    )
                    .clicked()
                {
                    let id = if editing {
                        panel.editing.clone()
                    } else {
                        fresh("cmt")
                    };
                    submit = Some(if editing {
                        json!({"op":"comment.update","id":id,"text":panel.draft})
                    } else {
                        json!({"op":"comment.create","id":id,"target":target,"text":panel.draft})
                    });
                    panel.saving = Some((id, panel.draft.clone()));
                }
                if editing && ui.button("Cancel edit").clicked() {
                    panel.editing.clear();
                    panel.draft.clear()
                }
                if stale {
                    ui.colored_label(AMBER, "Revision changed. Reload the comment before saving.");
                }
                if panel.draft.len() > 4096 {
                    ui.colored_label(AMBER, "Limit is 4,096 bytes.");
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let count = p.pins.values().filter(|v| !v.resolved).count();
                ui.selectable_value(&mut panel.filter, 0, format!("Open ({count})"));
                ui.selectable_value(&mut panel.filter, 1, "Resolved");
                ui.selectable_value(&mut panel.filter, 2, "Detached");
                ui.selectable_value(&mut panel.filter, 3, "All");
            });
            ui.add(
                TextEdit::singleline(&mut panel.search).hint_text("Search comments or locations"),
            );
            let search = panel.search.to_lowercase();
            let mut shown = 0;
            for (id, pin) in &p.pins {
                let pos = locate(&p, pin);
                if match panel.filter {
                    0 => pin.resolved,
                    1 => !pin.resolved,
                    2 => pos.is_some(),
                    _ => false,
                } {
                    continue;
                }
                let title = label(&p, pin);
                if !search.is_empty()
                    && !title.to_lowercase().contains(&search)
                    && !pin.text.to_lowercase().contains(&search)
                {
                    continue;
                }
                shown += 1;
                ui.push_id(id,|ui|{
                    ui.separator();
                    ui.horizontal_wrapped(|ui|{
                        ui.colored_label(if pin.resolved{DIM}else{AMBER},&title);
                        if pos.is_some() && ui.small_button("Go to").clicked(){jump=Some(pin.clone())}
                        if pin.resolved {ui.weak("Resolved");}
                    });
                    ui.label(display(&pin.text));
                    ui.add_enabled_ui(enabled,|ui|{
                        ui.horizontal_wrapped(|ui|{
                            if ui.small_button(if pin.resolved{"Reopen"}else{"Resolve"}).clicked(){
                                submit=Some(json!({"op":if pin.resolved{"comment.reopen"}else{"comment.resolve"},"id":id}));
                            }
                            if ui.add_enabled(panel.draft.is_empty() || panel.editing==*id,Button::new("Edit").small()).on_disabled_hover_text("Finish or clear your draft first.").clicked(){
                                panel.draft.clone_from(&pin.text);
                                panel.editing.clone_from(id);
                                panel.edit_base=revision;
                            }
                            if ui.add_enabled(target.is_some(),Button::new("Re-pin here").small()).clicked(){
                                submit=Some(json!({"op":"comment.repin","id":id,"target":target}));
                            }
                            if panel.confirm==*id{
                                if ui.small_button("Confirm delete").clicked(){
                                    submit=Some(json!({"op":"comment.delete","id":id}));
                                    panel.confirm.clear();
                                }
                                if ui.small_button("Cancel").clicked(){panel.confirm.clear()}
                            }else if ui.small_button("Delete…").clicked(){panel.confirm.clone_from(id)}
                        });
                    });
                });
            }
            if shown == 0 {
                ui.weak("No matching pinned comments.");
            }
        };
        Window::new("Comments")
            .open(&mut open)
            .default_width(450.)
            .vscroll(true)
            .show(ctx, draw);
        self.feedback.open = open;
        if let Some(pin) = jump {
            self.jump_to_pin(&pin)
        }
        if let Some(op) = submit {
            self.submit_at("comments", revision, vec![op])
        }
    }
}
