//! Local model job control. No project operations, network or audio device.
//! The only registered worker is a deterministic CPU protocol fixture.
use alujo_model::{Error, Result, rules::digest};
use serde::{Deserialize, Serialize};
use serde_json::json;

mod cache;
mod process;
mod queue;
pub use process::{WORKER_FLAG, serve};
pub use queue::{Queue, State, Ticket};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Weight {
    pub url: String,
    pub blake3: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    pub version: u32,
    pub job: String,
    pub weights: Vec<Weight>,
    pub weights_licence: String,
    pub commercial_use: String,
    pub training_data: String,
    pub devices: Vec<String>,
    pub memory_mb: u32,
}

pub fn manifest() -> Manifest {
    Manifest {
        name: "Alujo test worker".into(),
        version: 1,
        job: "embed".into(),
        weights: vec![],
        weights_licence: "No model weights. Built-in test code under MIT OR Apache-2.0.".into(),
        commercial_use: "yes".into(),
        training_data: "None. Synthetic test vectors only.".into(),
        devices: vec!["cpu".into()],
        memory_mb: 0,
    }
}

impl Manifest {
    /// Bind approval to the entire reviewed description, including all weights.
    pub fn id(&self) -> String {
        digest(json!(self))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub input: String,
    pub seed: u64,
    pub dimensions: u8,
}

impl Request {
    pub fn example(seed: u64) -> Self {
        Self {
            input: hash(b"Alujo offline worker self-test v1"),
            seed,
            dimensions: 8,
        }
    }

    pub fn key(&self) -> String {
        digest(json!({
            "model":manifest(), "inputs":[self.input], "seed":self.seed,
            "settings":{"dimensions":self.dimensions}
        }))
    }

    fn validate(&self) -> Result<()> {
        if !valid_hash(&self.input) || !(1..=32).contains(&self.dimensions) {
            return Err(Error::new(
                "E_SCHEMA",
                "worker",
                "Expected a lowercase BLAKE3 input and 1 to 32 dimensions",
            ));
        }
        Ok(())
    }

    // A real model must supply its own validation. This fixture can verify
    // the entire answer cheaply, including its binding to the input key.
    fn output(&self) -> Vec<u8> {
        let bytes = blake3::hash(self.key().as_bytes());
        bytes.as_bytes()[..usize::from(self.dimensions)].to_vec()
    }
}

fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_string()
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
