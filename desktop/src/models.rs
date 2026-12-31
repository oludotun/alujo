//! Opt-in local worker diagnostics. The queue belongs to this window's project
//! session. Closing the panel keeps jobs running and transport monitoring active.
use super::*;
use alujo_ai::{Queue, Request, State, Ticket, manifest};

#[derive(Default)]
pub struct Panel {
    pub open: bool,
    queue: Option<Queue>,
    accepted: bool,
    seed: u64,
    jobs: Vec<(u64, Ticket)>,
    last_dropouts: [u64; 2],
    playback_pause: bool,
    error: String,
}

impl Panel {
    fn monitor(&mut self, status: &Value) {
        let counters = ["dropouts", "disk_dropouts"].map(|key| status[key].as_u64().unwrap_or(0));
        if let Some(queue) = &self.queue
            && counters
                .iter()
                .zip(self.last_dropouts)
                .any(|(&n, old)| n > old)
        {
            queue.pause(true);
            self.playback_pause = true;
        }
        self.last_dropouts = counters;
    }

    fn submit(&mut self) -> alujo_studio::Result<()> {
        if self.queue.is_none() {
            self.queue = Some(Queue::new(
                alujo_desktop::plugins::home().join("worker-cache"),
            )?);
        }
        let id = if self.accepted {
            manifest().id()
        } else {
            String::new()
        };
        let ticket = self
            .queue
            .as_ref()
            .unwrap()
            .submit(Request::example(self.seed), &id)?;
        self.jobs.push((self.seed, ticket));
        if self.jobs.len() > 32
            && let Some(i) = self.jobs.iter().position(|(_, t)| t.state().finished())
        {
            self.jobs.remove(i);
        }
        Ok(())
    }

    pub fn show(&mut self, ctx: &Context, status: &Value) {
        self.monitor(status);
        if !self.open {
            return;
        }
        let mut open = true;
        Window::new("Model manager")
            .open(&mut open)
            .default_width(450.)
            .resizable(true)
            .show(ctx, |ui| self.contents(ui));
        self.open = open;
    }

    fn contents(&mut self, ui: &mut Ui) {
        let model = manifest();
        ui.horizontal(|ui| {
            ui.strong(&model.name);
            ui.colored_label(MINT, "Local · CPU");
        });
        ui.label("Run a synthetic job to check the worker and its cache. No project audio is read and nothing is downloaded.");
        ui.separator();
        ui.label(&model.weights_licence);
        ui.label(format!(
            "Commercial use · {}    Training data · {}",
            model.commercial_use, model.training_data
        ));
        ui.checkbox(&mut self.accepted, "I accept these terms for this session");
        ui.horizontal(|ui| {
            ui.label("Seed");
            ui.add(DragValue::new(&mut self.seed).range(0..=u32::MAX));
            if ui
                .add_enabled(self.accepted, Button::new("Queue test"))
                .clicked()
            {
                self.error = self
                    .submit()
                    .err()
                    .map(|e| e.to_string())
                    .unwrap_or_default();
            }
        });
        ui.weak("Repeat a seed to check reuse. Switch projects or quit to cancel pending tests.");
        if !self.error.is_empty() {
            ui.colored_label(RED, &self.error);
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Jobs");
            if let Some(q) = &self.queue {
                let paused = q.paused();
                if ui.button(if paused { "Resume" } else { "Pause" }).clicked() {
                    q.pause(!paused);
                    self.playback_pause = false;
                }
                if ui.button("Clear finished").clicked() {
                    self.jobs.retain(|(_, t)| !t.state().finished());
                }
            }
        });
        if self.playback_pause {
            ui.label("Paused after a playback dropout. Resume when playback is stable.");
        }
        if self.jobs.is_empty() {
            ui.weak("No tests queued.");
        }
        ScrollArea::vertical().max_height(240.).show(ui, |ui| {
            for (i, (seed, ticket)) in self.jobs.iter().enumerate().rev() {
                ui.push_id(i, |ui| {
                    let state = ticket.state();
                    ui.horizontal(|ui| {
                        ui.label(format!("Seed {seed}")).on_hover_text(ticket.key());
                        match &state {
                            State::Queued => {
                                ui.weak("Queued");
                            }
                            State::Running { percent } => {
                                ui.label(format!("Running {percent}%"));
                            }
                            State::Paused { percent } => {
                                ui.label(format!("Paused at {percent}%"));
                            }
                            State::Saving => {
                                ui.label("Saving…");
                            }
                            State::Cancelled => {
                                ui.weak("Cancelled");
                            }
                            State::Complete { output, reused } => {
                                ui.colored_label(MINT, if *reused { "Reused" } else { "Complete" });
                                ui.monospace(&output[..12]).on_hover_text(output);
                            }
                            State::Failed { code, .. } => {
                                ui.colored_label(RED, code);
                            }
                        }
                        if !state.finished()
                            && state != State::Saving
                            && ui.small_button("Cancel").clicked()
                        {
                            ticket.cancel();
                        }
                    });
                    if let State::Failed { message, .. } = state {
                        ui.colored_label(RED, message);
                    }
                });
            }
        });
    }
}

#[test]
fn queue_button_requires_licence_review() {
    let mut panel = Panel::default();
    let ctx = Context::default();
    ctx.enable_accesskit();
    for accepted in [false, true, false] {
        panel.accepted = accepted;
        let frame = ctx.run_ui(RawInput::default(), |ui| panel.contents(ui));
        let tree = frame.platform_output.accesskit_update.unwrap();
        let button = tree
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("Queue test"))
            .unwrap();
        assert_eq!(button.1.is_disabled(), !accepted);
    }
    assert!(panel.queue.is_none());
}

#[test]
fn playback_pause_works_even_when_hidden() {
    let mut panel = Panel::default();
    panel.monitor(&json!({"dropouts":4}));
    panel.queue = Some(Queue::new(PathBuf::new()).unwrap());
    panel.monitor(&json!({"dropouts":4}));
    assert!(!panel.queue.as_ref().unwrap().paused());
    panel.monitor(&json!({"dropouts":5}));
    assert!(panel.queue.as_ref().unwrap().paused());
    panel.queue.as_ref().unwrap().pause(false);
    panel.monitor(&json!({"dropouts":0}));
    assert!(!panel.queue.as_ref().unwrap().paused());
    panel.monitor(&json!({"disk_dropouts":1}));
    assert!(panel.queue.as_ref().unwrap().paused());
}
