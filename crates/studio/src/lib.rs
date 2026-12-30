//! Headless project model, operations, storage and deterministic offline rendering.
use serde::{Deserialize, Serialize};
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Serialize, Deserialize)]
pub struct Error {
    pub code: String,
    pub path: String,
    pub message: String,
    pub hint: String,
}
impl Error {
    pub fn new(code: &str, path: &str, message: impl ToString) -> Self {
        Self {
            code: code.into(),
            path: path.into(),
            message: message.to_string(),
            hint: match code {
                "E_CONFLICT" => {
                    "Read the current revision and retry after merging the listed changes."
                }
                "E_UNKNOWN_ID" => "Query the project for current IDs.",
                "E_ASSET_MISSING" => "Restore the named asset from the project backup.",
                "E_BAR_LENGTH" => {
                    "Use rests to fill a short bar or tie long notes across the barline."
                }
                "E_CYCLE" => "Remove the routing loop.",
                "E_BUSY" => "Retry when the active writer has finished.",
                _ => "Check the indicated field and operation schema.",
            }
            .into(),
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {}", self.code, self.path, self.message)
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::new("E_IO", "file", e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::new("E_SCHEMA", "json", e)
    }
}
pub mod audio;
pub mod engine;
pub mod export;
pub mod formats;
pub mod inspect;
pub mod model;
pub mod ops;
pub mod production;
pub mod rules;
pub mod song;
pub mod store;

pub mod schema;
