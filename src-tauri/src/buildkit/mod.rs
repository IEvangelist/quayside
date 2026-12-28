//! Bake, builders and BuildKit's history on the Builds page: reading Bake definitions and running
//! them with each target in the build history, making builders step by step, and the Tauri
//! commands for all of it. What the engines' CLIs print is read in `engine::bake`,
//! `engine::builders` and `engine::buildkit_history`.

pub mod commands;
pub mod run;
pub mod setup;

#[cfg(test)]
mod live;
