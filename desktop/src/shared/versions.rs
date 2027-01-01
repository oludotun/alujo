//! Owner-only version requests. Render on a worker. Only a matched pair
//! reaches the feeder and the client never needs a copy of either buffer.
use super::*;
use alujo_studio::versions::{self, Comparison};

#[derive(Default)]
pub(super) struct SessionState {
    rendering: Option<thread::JoinHandle<Result<Comparison>>>,
    ready: Option<Arc<Comparison>>,
    id: u64,
    swapped: bool,
    blind: bool,
}
impl SessionState {
    pub(super) fn invalidate(&mut self, live: &mut crate::live::Live) {
        if self.id != 0 {
            live.command(json!({"op":"compare_stop"}));
            self.id = 0;
            self.ready = None;
            self.rendering = None;
        }
    }
    pub(super) fn dispatch(
        &mut self,
        s: &mut Store,
        live: &mut crate::live::Live,
        args: Value,
    ) -> Result<Value> {
        let action = args["action"].as_str().unwrap_or_default();
        if action == "list" {
            return versions::list(s);
        }
        if action == "release" {
            if args["id"] == self.id {
                self.invalidate(live);
            }
            return Ok(Value::Null);
        }
        if args["base"] != s.revision() {
            return Err(Error::new(
                "E_CONFLICT",
                "versions",
                "The song changed. Refresh versions.",
            ));
        }
        if action == "prepare" {
            if self.rendering.as_ref().is_some_and(|t| !t.is_finished()) {
                return Err(Error::new(
                    "E_BUSY",
                    "compare",
                    "A comparison is still rendering",
                ));
            }
            let (a, b) = if args["kind"] == "proposal" {
                access::proposal_pair(s, args["name"].as_str().unwrap_or_default())?
            } else {
                versions::pair(s, &args)?
            };
            let root = s.root.clone();
            self.blind = args["blind"] == true;
            self.swapped = self.blind
                && getrandom::u64().map_err(|_| error("Randomization unavailable"))? & 1 == 1;
            self.id = getrandom::u64()
                .map_err(|_| error("Comparison ID unavailable"))?
                .max(1);
            live.command(json!({"op":"compare_stop"}));
            self.ready = None;
            self.rendering = Some(thread::spawn(move || {
                let a = crate::plugins::freeze_all(&root, &a)?;
                let b = crate::plugins::freeze_all(&root, &b)?;
                versions::compare(&root, &a, &b)
            }));
            return Ok(json!({"id":self.id,"rendering":true}));
        }
        if matches!(action, "poll" | "listen" | "reveal" | "release") {
            if self.id == 0 || args["id"] != self.id {
                return Err(error("Comparison expired"));
            }
            if self.rendering.as_ref().is_some_and(|t| !t.is_finished()) {
                return Ok(json!({"id":self.id,"rendering":true}));
            }
            if let Some(task) = self.rendering.take() {
                self.ready = Some(Arc::new(
                    task.join()
                        .map_err(|_| error("Comparison worker stopped"))??,
                ));
            }
            let pair = self
                .ready
                .as_ref()
                .ok_or_else(|| error("Prepare a comparison first"))?;
            if action == "listen" {
                if live.status()["playing"] == true {
                    return Err(Error::new("E_BUSY", "compare", "Stop song playback first"));
                }
                live.compare(pair.clone(), (args["side"] == "B") ^ self.swapped);
            }
            if action == "reveal" {
                self.blind = false
            }
            let mut info = json!({"id":self.id,"ready":true,"blind":self.blind,"difference_lu":pair.report["difference_lu"]});
            if !self.blind {
                info["swapped"] = json!(self.swapped);
                info["measurement"] = pair.report.clone();
            }
            return Ok(info);
        }
        access::owner_versions(s, &args)
    }
}
