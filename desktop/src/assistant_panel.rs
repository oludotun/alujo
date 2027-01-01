//! Consent for transmission and approval of edits are separate UI actions.
use super::*;
use agent_access::display;
use alujo_desktop::assistant::{self as ai, Budget, Decision, Job, Offer, Provider, Service};
use std::thread::JoinHandle;

fn selection<'a>(
    clips: impl Iterator<Item = &'a String>,
    notes: impl Iterator<Item = impl AsRef<str>>,
) -> Value {
    const MAX: usize = 256;
    let mut clips = clips;
    let clip_ids: Vec<_> = clips.by_ref().take(MAX).collect();
    let clip_count = clip_ids.len() + clips.count();
    let mut ids = vec![];
    let mut count = 0;
    for note in notes {
        if count < MAX {
            ids.push(note.as_ref().to_owned());
        }
        count += 1;
    }
    json!({"clips":clip_ids,"clips_total":clip_count,
        "clips_incomplete":clip_count>MAX,"notes":ids,"notes_total":count,"notes_incomplete":count>MAX})
}

#[test]
fn selection_counts_are_explicit() {
    let ids: BTreeSet<_> = (0..50).map(|i| format!("clp_{i:03}")).collect();
    let full = selection(ids.iter(), ["not_a", "not_b"].into_iter());
    assert_eq!(full["clips"][49], "clp_049");
    assert_eq!(full["clips_incomplete"], false);
    assert_eq!(full["notes_total"], 2);
    let big: BTreeSet<_> = (0..300).map(|i| format!("clp_{i:03}")).collect();
    let partial = selection(big.iter(), big.iter());
    for key in ["clips", "notes"] {
        assert_eq!(partial[format!("{key}_total")], 300);
        assert_eq!(partial[format!("{key}_incomplete")], true);
        assert_eq!(partial[key].as_array().unwrap().len(), 256);
    }
}

#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    pub(super) service: Service,
    pub(super) prompt: String,
    preferences: String,
    read_only: bool,
    budget: Budget,
    ceiling: f64,
    rate: f64,
    remaining: Budget,
    key: String,
    key_job: Option<JoinHandle<alujo_studio::Result<()>>>,
    log: Vec<(String, String)>,
    plan: Vec<String>,
    cards: Vec<Review>,
    job: Option<Job>,
    offer: Option<Offer>,
    rights: Option<(String, std::sync::mpsc::Sender<String>)>,
    spend: bool,
    pub(super) status: String,
    comparison: versions::Panel,
}
struct Review {
    card: ai::Card,
    pending: bool,
    status: String,
    accepted: Option<u64>,
}
fn clean(s: &str) -> String {
    s.chars().map(|ch|if matches!(ch,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'){'\u{fffd}'}else{ch}).collect()
}
fn money(value: u64) -> String {
    format!("USD {:.6}", value as f64 / 1e6)
}
impl Panel {
    fn log(&mut self, who: &str, msg: &str) {
        if self.log.len() >= 60 {
            self.log.remove(0);
        }
        self.log.push((who.into(), clean(msg)));
    }
    fn finish(&mut self, text: String) {
        self.job = None;
        self.rights = None;
        self.offer = None;
        for review in &mut self.cards {
            if review.pending {
                review.pending = false;
                review.status = "Review closed. Check History for the final state.".into();
            }
        }
        self.status = text;
    }
    fn poll(&mut self) {
        if self.key_job.as_ref().is_some_and(|j| j.is_finished()) {
            self.status = match self.key_job.take().unwrap().join() {
                Ok(Ok(())) => "Credential updated.".into(),
                Ok(Err(e)) => e.message,
                Err(_) => "Credential worker stopped.".into(),
            };
        }
        while let Some(job) = &self.job {
            match job.events.try_recv() {
                Ok(ai::Event::Rights(asset, reply)) => {
                    self.rights = Some((asset, reply));
                    self.status = "Confirm rights for local timing analysis.".into();
                }
                Ok(ai::Event::Request(offer)) => {
                    self.spend = false;
                    self.offer = Some(offer);
                    self.status = "Review the next request.".into();
                }
                Ok(ai::Event::Remaining(b)) => self.remaining = b,
                Ok(ai::Event::Message(msg, plan)) => {
                    self.log("Assistant", &msg);
                    if !plan.is_empty() {
                        self.plan = plan
                    }
                }
                Ok(ai::Event::Tool(tool)) => self.log("MCP", &tool),
                Ok(ai::Event::Review(card)) => {
                    self.status = "Review the proposed edit.".into();
                    self.cards.push(Review {
                        card,
                        pending: true,
                        status: String::new(),
                        accepted: None,
                    })
                }
                Ok(ai::Event::Reviewed(id, accepted)) => {
                    if let Some(review) = self.cards.iter_mut().find(|c| c.card.id == id) {
                        review.pending = false;
                        review.accepted = accepted;
                        review.status = accepted.map_or_else(
                            || "Rejected".into(),
                            |r| format!("Accepted · revision {r}"),
                        );
                    }
                    self.log(
                        "Review",
                        if accepted.is_some() {
                            "Committed"
                        } else {
                            "Rejected"
                        },
                    );
                }
                Ok(ai::Event::End(text)) => self.finish(text),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => self.finish("Assistant worker stopped.".into()),
            }
        }
    }
    fn configure(&mut self, ui: &mut Ui) {
        let previous = self.service.provider;
        ui.horizontal_wrapped(|ui| {
            for (provider, title) in [
                (Provider::Local, "Local"),
                (Provider::OpenAi, "OpenAI compatible"),
                (Provider::Anthropic, "Anthropic"),
                (Provider::Google, "Google"),
            ] {
                ui.selectable_value(&mut self.service.provider, provider, title);
            }
        });
        if previous != self.service.provider {
            self.service.model.clear();
            self.key.clear();
            self.rate = 0.;
        }
        let cloud = self.service.provider != Provider::Local;
        ui.horizontal_wrapped(|ui| {
            if self.service.provider == Provider::OpenAi {
                ui.label("HTTPS host");
                if ui
                    .add(TextEdit::singleline(&mut self.service.host).desired_width(190.))
                    .changed()
                {
                    self.key.clear()
                }
            }
            if !cloud {
                ui.label("127.0.0.1");
                ui.add(
                    DragValue::new(&mut self.service.port)
                        .range(1..=65535)
                        .prefix("Port "),
                );
            }
            ui.label("Model");
            ui.add(
                TextEdit::singleline(&mut self.service.model)
                    .hint_text("Model ID")
                    .desired_width(180.),
            );
        });
        if cloud {
            ui.collapsing("Provider key · Windows Credential Manager", |ui| {
                ui.label(format!("For {}", self.service.origin().unwrap_or_default()));
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.key)
                            .password(true)
                            .hint_text("API key"),
                    );
                    let save = ui
                        .add_enabled(!self.key.is_empty(), Button::new("Save key"))
                        .clicked();
                    if save || ui.button("Remove stored key").clicked() {
                        let key = std::mem::take(&mut self.key);
                        let service = self.service.clone();
                        self.key_job = Some(std::thread::spawn(move || {
                            ai::change_key(&service, save.then_some(key.as_str()))
                        }))
                    }
                });
            });
            ui.label("Enter an upper price covering both input and output. Estimates depend on the rate you enter.");
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    DragValue::new(&mut self.ceiling)
                        .range(0.0..=1000.)
                        .speed(0.01)
                        .prefix("Limit $"),
                );
                ui.add(
                    DragValue::new(&mut self.rate)
                        .range(0.0..=100000.)
                        .speed(0.1)
                        .prefix("$ per million tokens "),
                );
            });
        } else {
            ui.weak("Ollama or llama.cpp · /v1/chat/completions · no stored key. Use a trusted local server.");
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                DragValue::new(&mut self.budget.tokens)
                    .range(1..=2_000_000)
                    .speed(100.)
                    .suffix(" tokens"),
            );
            ui.add(
                DragValue::new(&mut self.budget.batches)
                    .range(1..=32)
                    .suffix(" batches"),
            );
            ui.add(
                DragValue::new(&mut self.budget.seconds)
                    .range(1..=3600)
                    .suffix(" s"),
            );
            ui.checkbox(&mut self.read_only, "Read only");
        });
        ui.add(
            TextEdit::singleline(&mut self.preferences)
                .char_limit(512)
                .desired_width(f32::INFINITY)
                .hint_text("Preferences for this conversation"),
        );
    }
    fn submit(&mut self, root: &Path, client: &shared::Client, selection: Value) {
        let mut budget = self.budget;
        budget.micros = (self.ceiling * 1e6).floor() as u64;
        budget.rate = (self.rate * 1e6).ceil() as u64;
        if self.service.provider == Provider::Local {
            budget.rate = 0;
            budget.micros = 0;
        }
        let recent:Vec<_>=client.history.iter().rev().take(6)
            .map(|h|json!({"revision":h.revision,"title":h.title.chars().take(120).collect::<String>()})).collect();
        let conversation: Vec<_> = self
            .log
            .iter()
            .skip(self.log.len().saturating_sub(8))
            .map(|(who, text)| json!([who, text.chars().take(800).collect::<String>()]))
            .collect();
        let context = json!({"selection":selection,"recent_changes":recent,"preferences":self.preferences,
            "branch":client.branch,"conversation":conversation});
        let task = ai::Task {
            service: self.service.clone(),
            budget,
            question: self.prompt.clone(),
            context,
            revision: client.revision,
            read_only: self.read_only,
        };
        match ai::start(root.to_owned(), task) {
            Ok(job) => {
                self.job = Some(job);
                self.status = "Reading project context…".into();
                self.remaining = budget;
                self.plan.clear();
                self.cards.retain(|r| r.accepted == Some(client.revision));
                let text = std::mem::take(&mut self.prompt);
                self.log("You", &text);
            }
            Err(e) => self.status = e.message,
        }
    }
    fn offer(&mut self, ui: &mut Ui) {
        let Some(offer) = &self.offer else { return };
        ui.group(|ui|{
            ui.strong("Allow this transfer?");
            ui.label(&offer.url);
            ui.label("Includes your prompt, recent conversation, selection, preferences, song overview, open comments and any tool results shown below.");
            ui.collapsing("Inspect outgoing JSON",|ui|{
                ScrollArea::both().max_height(185.).show(ui,|ui|{ui.monospace(clean(&offer.body));});
            });
            ui.label(format!("Reservation · {} tokens · {}",offer.tokens,money(offer.micros)));
            if offer.micros>0{
                ui.checkbox(&mut self.spend,"Approve spending for this request at the displayed estimate");
            }
        });
        let send = ui
            .add_enabled(
                offer.micros == 0 || self.spend,
                Button::new("Send this request"),
            )
            .clicked();
        if send || ui.button("Decline transfer").clicked() {
            let _ = offer.reply.send(ai::Consent {
                transfer: send,
                spend: self.spend,
            });
            self.offer = None;
            self.status = "Waiting for response…".into();
        }
    }
    fn reviews(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        client: &mut shared::Client,
        ready: bool,
    ) -> Option<u64> {
        let mut undo = None;
        for review in self.cards.iter_mut().rev() {
            let card = &review.card;
            ui.push_id(&card.id, |ui| {
                ui.group(|ui| {
                    ui.strong(format!("Suggested batch · revision {}", card.base));
                    let diff = |ui: &mut Ui| {
                        ScrollArea::both().max_height(165.).show(ui, |ui| {
                            ui.monospace(display(&json!({"ops":card.ops,"diff":card.diff})));
                        });
                    };
                    if review.pending {
                        ui.label("Untrusted operations and their effects");
                        diff(ui);
                    } else {
                        ui.collapsing("Reviewed changes", diff);
                    }
                    ui.label(&review.status);
                    if review.pending && review.status.is_empty() {
                        let current = client.revision == card.base;
                        if !current {
                            ui.colored_label(RED, "Project changed. Request a new proposal.");
                        }
                        ui.add_enabled_ui(ready && current, |ui| {
                            self.comparison.proposal(ui, root, client, &card.id);
                        });
                        ui.horizontal_wrapped(|ui| {
                            let yes = ui
                                .add_enabled(ready && current, Button::new("Accept batch"))
                                .clicked();
                            if yes || ui.button("Reject batch").clicked() {
                                let _ = card.reply.send(if yes {
                                    Decision::Accept
                                } else {
                                    Decision::Reject
                                });
                                review.status = "Waiting for the engine…".into();
                            }
                        });
                    }
                    if let Some(rev) = review.accepted
                        && ui
                            .add_enabled(
                                ready && client.revision == rev && self.job.is_none(),
                                Button::new("Undo this batch"),
                            )
                            .on_disabled_hover_text(
                                "Finish the task first. Use History for earlier edits.",
                            )
                            .clicked()
                    {
                        undo = Some(rev);
                    }
                })
            });
        }
        undo
    }
}
impl App {
    pub fn assistant_dialog(&mut self, ctx: &Context) {
        self.assistant.poll();
        if !self.assistant.open
            || !self
                .assistant
                .cards
                .iter()
                .any(|r| r.pending && r.status.is_empty())
        {
            self.assistant.comparison.end_proposal(&self.root);
        }
        if !self.assistant.open {
            return;
        }
        let ready = self.client.connected
            && self.client.pending == 0
            && !self.recorder.busy()
            && !self.plugins.busy()
            && !self.delivery.busy();
        let tick = self.tick();
        let mut undo = None;
        let panel = &mut self.assistant;
        let mut open = true;
        Window::new("AI assistant")
            .open(&mut open)
            .default_width(590.)
            .default_height(710.)
            .vscroll(true)
            .show(ctx, |ui| {
                if let Some(job) = &panel.job {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    let b = panel.remaining;
                    ui.strong(format!(
                        "Remaining · {} tokens · {} batches · {} · {} s",
                        b.tokens,
                        b.batches,
                        money(b.micros),
                        job.until
                            .saturating_duration_since(Instant::now())
                            .as_secs()
                    ));
                    if ui.button("Stop task").clicked() {
                        job.cancel()
                    }
                } else {
                    if panel.key_job.is_some() {
                        ctx.request_repaint_after(Duration::from_millis(100));
                    }
                    ui.add_enabled_ui(panel.key_job.is_none(), |ui| panel.configure(ui));
                }
                if !panel.status.is_empty() {
                    ui.label(clean(&panel.status));
                }
                ui.separator();
                if !panel.log.is_empty() {
                    ScrollArea::vertical()
                        .id_salt("conversation")
                        .max_height(165.)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for (who, text) in &panel.log {
                                ui.strong(who);
                                ui.label(text);
                            }
                        });
                }
                for (i, step) in panel.plan.iter().enumerate() {
                    ui.label(format!("{}. {}", i + 1, clean(step)));
                }
                if let Some((asset, reply)) = &panel.rights {
                    let name = self
                        .client
                        .project
                        .assets
                        .get(asset)
                        .map(|a| clean(&a.name))
                        .unwrap_or_default();
                    ui.label(format!("{name} · {asset}"));
                    let confirmed = ui
                        .horizontal_wrapped(|ui| {
                            for (title, kind) in [
                                ("I own this", "own"),
                                ("Licensed", "licensed"),
                                ("Private study", "private_study"),
                            ] {
                                if ui.button(title).clicked() {
                                    let _ = reply.send(kind.into());
                                    return true;
                                }
                            }
                            if ui.button("Decline analysis").clicked() {
                                return true;
                            }
                            false
                        })
                        .inner;
                    if confirmed {
                        panel.rights = None;
                    }
                }
                panel.offer(ui);
                undo = panel.reviews(ui, &self.root, &mut self.client, ready);
                if panel.job.is_none() {
                    ui.add(
                        TextEdit::multiline(&mut panel.prompt)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .hint_text("Ask about this song or suggest an edit…"),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                ready && panel.key_job.is_none() && !panel.prompt.trim().is_empty(),
                                Button::new("Review request"),
                            )
                            .clicked()
                        {
                            let p = &self.client.project;
                            let clip = p.clips.get(&self.clip);
                            let valid_note = |k: &str| {
                                clip.is_some_and(|c| p.contents[&c.content].notes.contains_key(k))
                            };
                            let mut selection = selection(
                                self.selected.iter().filter(|k| p.clips.contains_key(*k)),
                                self.piano
                                    .selected_note_ids(&self.clip)
                                    .filter(|k| valid_note(k)),
                            );
                            selection["track"] = json!(self.track);
                            selection["clip"] = json!(self.clip);
                            selection["note"] =
                                json!(self.piano.active_note(&self.clip).filter(|k| valid_note(k)));
                            selection["tick"] = json!(tick);
                            selection["audio"] = json!(self.audio_edit.selection(&self.clip));
                            panel.submit(&self.root, &self.client, selection)
                        }
                        if ui.button("Clear conversation").clicked() {
                            panel.log.clear();
                            panel.plan.clear();
                            panel.cards.clear();
                            panel.status.clear();
                            panel.prompt.clear();
                        }
                    });
                }
            });
        panel.open = open;
        if !open {
            panel.key.clear();
            if let Some(job) = &panel.job {
                job.cancel()
            }
        }
        if let Some(rev) = undo {
            self.submit_at("undo", rev, vec![json!({"op":"history.undo","batch":rev})]);
        }
    }
}
