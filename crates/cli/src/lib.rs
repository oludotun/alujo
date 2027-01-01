//! The standalone CLI and connected desktop share one MCP implementation.
pub mod access;
pub mod mcp;
mod workflows;
pub use workflows::mutation as workflow_edit;
