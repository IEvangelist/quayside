//! Templates: databases, message brokers, emulators and observability tools, launched in one step
//! with free ports, generated passwords kept in the credential store, and a connection panel
//! (docs/specs/w1-templates.md). The catalog is built in from `templates/`; nothing downloads until
//! someone launches a template.
//!
//! The functions here take a `Backend` and a data folder rather than Tauri state, so the MCP tools
//! (`mcp::tools::templates`) and a command line can launch the same way the Templates page does.

pub mod catalog;
mod commands;
pub mod launch;
#[cfg(test)]
mod live;
pub mod newer;
pub mod plan;
pub mod records;
pub mod views;

pub use commands::*;
pub use records::{init, stack_variables};
