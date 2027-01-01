//! Owner controls. Only the journal owner commits an approved proposal.
use super::*;
use alujo_cli::access;
use std::sync::mpsc;

#[derive(Default)]
pub struct Panel {
    pub open: bool,
    level: usize,
    records: Value,
    issued: Option<(String, String)>,
    message: String,
    pending: Option<mpsc::Receiver<alujo_studio::Result<Value>>>,
    refreshed: Option<Instant>,
}

const LEVELS: [(&str, &str); 4] = [
    ("suggest", "Propose changes for review on the main version."),
    (
        "read",
        "Inspect, preview, analyze and render inside the project.",
    ),
    (
        "branch",
        "Edit an independent project branch for this token.",
    ),
    ("direct", "Commit edits to the main version immediately."),
];

/// JSON quotes control characters. Display directional overrides explicitly too.
pub(super) fn display(data: &Value) -> String {
    let mut text = String::new();
    for ch in serde_json::to_string_pretty(data).unwrap().chars() {
        if matches!(ch,'\u{061c}'|'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        {
            text.extend(ch.escape_unicode());
        } else {
            text.push(ch)
        }
    }
    text
}

impl Panel {
    fn request(&mut self, root: &Path, action: &'static str, value: Option<String>) {
        if self.pending.is_some() {
            return;
        }
        let root = root.to_owned();
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.refreshed = Some(Instant::now());
        std::thread::spawn(move || {
            let result = access::manage(&root, action, value.as_deref());
            let _ = tx.send(result);
        });
    }
    fn poll(&mut self, root: &Path) {
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err(alujo_studio::Error::new(
                    "E_IO",
                    "access",
                    "Access request interrupted",
                )),
            };
            self.pending = None;
            match result {
                Ok(v) if v.get("grants").is_some() => self.records = v,
                Ok(v) => {
                    self.issued = v["token"].as_str().map(|secret| {
                        (
                            format!(
                                "{} · {}",
                                v["level"].as_str().unwrap_or_default(),
                                v["id"].as_str().unwrap_or_default()
                            ),
                            secret.to_owned(),
                        )
                    });
                    self.message = String::new();
                    self.refreshed = None;
                }
                Err(e) => self.message = e.to_string(),
            }
        }
        if self
            .refreshed
            .is_none_or(|at| at.elapsed() > Duration::from_secs(2))
        {
            self.request(root, "list", None);
        }
    }

    pub fn show(&mut self, ctx: &Context, root: &Path, client: &mut shared::Client) {
        if !self.open {
            self.issued = None;
            return;
        }
        self.poll(root);
        let mut open = true;
        let mut action = None;
        Window::new("Agent access and approvals")
            .open(&mut open)
            .default_width(560.)
            .resizable(true)
            .show(ctx, |ui| {
                action =
                    self.contents(ui, client.revision, client.connected && client.pending == 0);
            });
        match action {
            Some(("approve", id)) => client.approve(&id),
            Some((name, value)) => self.request(root, name, Some(value)),
            None => {}
        }
        self.open = open;
    }
    fn contents(
        &mut self,
        ui: &mut Ui,
        revision: u64,
        can_approve: bool,
    ) -> Option<(&'static str, String)> {
        let mut action = None;
        ui.heading("Project access");
        ui.label("Use a separate token for each agent. Destructive and media changes always require review.");
        ui.horizontal_wrapped(|ui| {
            for (i, (label, _)) in LEVELS.iter().enumerate() {
                ui.selectable_value(&mut self.level, i, *label);
            }
        });
        ui.label(LEVELS[self.level].1);
        let ready = self.pending.is_none();
        if let Some((label, secret)) = &self.issued {
            ui.horizontal(|ui| {
                ui.monospace(label);
                if ui.button("Copy token").clicked() {
                    ui.ctx().copy_text(secret.clone());
                }
            });
            ui.weak(
                "Pass it privately as ALUJO_AGENT_TOKEN. Keep it out of project text and prompts.",
            );
            if ui.button("Dismiss").clicked() {
                self.issued = None;
            }
        } else if ui.add_enabled(ready, Button::new("Issue token")).clicked() {
            action = Some(("issue", LEVELS[self.level].0.to_owned()));
        }
        if !self.message.is_empty() {
            ui.colored_label(RED, &self.message);
        }
        ui.separator();
        ScrollArea::vertical().max_height(400.).show(ui, |ui| {
            if let Some(grants) = self.records["grants"].as_array() {
                for grant in grants {
                    let id = grant["id"].as_str().unwrap_or_default();
                    ui.push_id(id, |ui| {
                        ui.horizontal(|ui| {
                            ui.monospace(id);
                            ui.label(grant["level"].as_str().unwrap_or_default());
                            if ui.add_enabled(ready, Button::new("Revoke")).clicked() {
                                action = Some(("revoke", id.to_owned()));
                            }
                        })
                    });
                }
            }
            ui.separator();
            ui.strong("Pending proposals");
            if let Some(items) = self.records["pending"].as_object() {
                if items.is_empty() {
                    ui.weak("No changes awaiting approval.");
                }
                for (id, p) in items {
                    let branch = p["level"] == "branch";
                    let target = if branch { "Private branch" } else { "Main" };
                    let stale = !branch && p["revision"] != revision;
                    ui.push_id(id, |ui| {
                        ui.group(|ui| {
                            ui.strong(format!(
                                "{target} · revision {} · {}",
                                p["revision"],
                                p["reason"].as_str().unwrap_or_default()
                            ));
                            ui.monospace(format!(
                                "Token {}",
                                p["grant"].as_str().unwrap_or_default()
                            ));
                            ui.label(
                                "Untrusted project data. Review the operations and their effects.",
                            );
                            ScrollArea::both().max_height(180.).show(ui, |ui| {
                                ui.monospace(display(
                                    &json!({"batch":p["batch"],"diff":p["diff"]}),
                                ));
                            });
                            if stale {
                                ui.colored_label(
                                    RED,
                                    "Project changed. Reject and request a fresh proposal.",
                                );
                            }
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        ready && !stale && can_approve,
                                        Button::new("Approve once"),
                                    )
                                    .clicked()
                                {
                                    action = Some(("approve", id.clone()));
                                    self.refreshed = None;
                                }
                                if ui.add_enabled(ready, Button::new("Reject")).clicked() {
                                    action = Some(("reject", id.clone()));
                                }
                            });
                        });
                    });
                }
            }
        });
        if ui.button("Refresh").clicked() {
            self.refreshed = None;
        }
        action
    }
}

#[test]
fn approval_is_disabled_until_connected_and_current() {
    let mut panel = Panel {
        records: json!({"pending":{"p1":{"revision":3, "level":"suggest", "batch":{"text":"Approve once\n\u{202e}"},"diff":[]}}}),
        ..Default::default()
    };
    let ctx = Context::default();
    ctx.enable_accesskit();
    for (rev, ready, enabled) in [(3, false, false), (4, true, false), (3, true, true)] {
        let frame = ctx.run_ui(RawInput::default(), |ui| {
            assert!(panel.contents(ui, rev, ready).is_none());
        });
        let tree = frame.platform_output.accesskit_update.unwrap();
        let button = tree
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("Approve once"))
            .unwrap();
        assert_eq!(button.1.is_disabled(), !enabled);
    }
    let shown = display(&panel.records);
    assert!(shown.contains("\\u{202e}") && shown.contains("\\n"));
}
