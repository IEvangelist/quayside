//! Log queries (docs/specs/w2-log-queries.md): a query language for the Logs tab, run where the
//! lines were read rather than in the window.
//!
//! - [`lang`] splits a query into tokens and parses it; [`eval`] compiles it into predicates over the
//!   structure `engine::logs` already reads from each line (level, message, fields, continuation
//!   lines), plus where it came from and when.
//! - [`views`] keeps what each open Logs tab holds, fed by the follows the tab starts, and answers a
//!   query with a bitmap over what it holds; lines that arrive later say for themselves.
//! - [`summary`] adds up what matches, for the Summary panel and the query field's suggestions.
//! - [`saved`] keeps saved queries per app or container.
//!
//! Alert rules (`crate::logalerts`, behind the `log-alerts` flag) run the same predicates on the
//! containers they follow.

pub mod eval;
pub mod lang;
pub mod saved;
pub mod summary;
pub mod views;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use serde::Serialize;
use tauri::State;

pub use views::{Feed, FeedSpec};

use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
    state::AppState,
};

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

/// Sends a batch of a follow's lines to the window, through the view it feeds first, so each line
/// carries its number and, while the view has a query, whether its entry matches.
pub fn send(feed: Option<&Feed>, channel: &tauri::ipc::Channel<Vec<crate::engine::logs::LogLine>>, batch: &mut Vec<crate::engine::logs::LogLine>) {
    if let Some(feed) = feed {
        feed.push(batch);
    }
    let _ = channel.send(std::mem::take(batch));
}

/// Whether a query reads, without running it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Checked {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<lang::QueryError>,
    /// Nothing but whitespace: it matches everything.
    pub empty: bool,
    /// It limits entries by when they were written (`@-15m`).
    pub has_time: bool,
}

pub fn check(query: &str) -> Checked {
    match eval::compile(query, now_ms()) {
        Ok(Some(c)) => Checked { error: None, empty: false, has_time: c.has_time() },
        Ok(None) => Checked { error: None, empty: true, has_time: false },
        Err(e) => Checked { error: Some(e), empty: false, has_time: false },
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> EngineResult<T> {
    tokio::task::spawn_blocking(work).await.map_err(|e| EngineError::Io(format!("Quayside couldn't finish the query: {e}")))
}

/// Sets a log view's query and says which of the lines it holds match. A query that doesn't read
/// comes back as an error with where it is, and the view keeps the query it had.
#[crate::telemetry::command]
pub async fn logs_query(view: String, query: String) -> EngineResult<views::Matches> {
    let compiled = match eval::compile(&query, now_ms()) {
        Ok(c) => c.map(Arc::new),
        Err(error) => return Ok(views::Matches { error: Some(error), ..views::Matches::default() }),
    };
    let view = views::open(&view)?;
    blocking(move || view.lock_safe().set_query(compiled)).await
}

/// Sums up what `query` matches in a view: levels over time, the most common values of `top` and
/// the spread of `numeric` (each picked when not given).
#[crate::telemetry::command]
pub async fn logs_summary(view: String, query: String, top: Option<String>, numeric: Option<String>) -> EngineResult<summary::Summary> {
    let compiled = eval::compile(&query, now_ms()).map_err(|e| EngineError::InvalidInput(e.message))?;
    let view = views::open(&view)?;
    let clean = |f: Option<String>| f.map(|f| f.chars().filter(|c| !c.is_control()).take(200).collect::<String>()).filter(|f| !f.is_empty());
    let (top, numeric) = (clean(top), clean(numeric));
    blocking(move || {
        let v = view.lock_safe();
        // The view's own query, when it's this one, already knows which entries match.
        let own = v.query().filter(|q| compiled.as_ref().is_some_and(|c| c.text == q.text)).cloned();
        let current = own.is_some() || (compiled.is_none() && v.query().is_none());
        let query = own.or(compiled.map(Arc::new));
        summary::summarize(&v, query.as_deref(), current, top.as_deref(), numeric.as_deref())
    })
    .await
}

/// The fields a view's newest entries have, and the most common values of `field`, for suggestions.
#[crate::telemetry::command]
pub async fn logs_fields(view: String, field: Option<String>) -> EngineResult<summary::Catalog> {
    let view = views::open(&view)?;
    let field = field.map(|f| f.chars().filter(|c| !c.is_control()).take(200).collect::<String>()).filter(|f| !f.is_empty());
    blocking(move || summary::catalog(&view.lock_safe(), field.as_deref())).await
}

/// Forgets a view, when its Logs tab closes.
#[crate::telemetry::command]
pub fn logs_view_close(view: String) {
    views::close(&view);
}

/// Forgets the lines a view holds, as Clear does in its Logs tab.
#[crate::telemetry::command]
pub fn logs_view_clear(view: String) {
    views::clear(&view);
}

/// Whether a query reads, for the alert rule editor.
#[crate::telemetry::command]
pub fn logs_query_check(query: String) -> Checked {
    check(&query)
}

#[crate::telemetry::command]
pub fn log_queries_list(state: State<'_, AppState>, scope: saved::Scope) -> Vec<saved::Saved> {
    saved::list(&state.data_dir(), &scope)
}

#[crate::telemetry::command]
pub fn log_query_save(state: State<'_, AppState>, scope: saved::Scope, name: String, query: String) -> EngineResult<Vec<saved::Saved>> {
    saved::add(&state.data_dir(), &scope, &name, &query)
}

#[crate::telemetry::command]
pub fn log_query_delete(state: State<'_, AppState>, scope: saved::Scope, id: String) -> EngineResult<Vec<saved::Saved>> {
    saved::remove(&state.data_dir(), &scope, &id)
}

/// Undo for a removed saved query: puts it back where it was in its scope's list.
#[crate::telemetry::command]
pub fn log_query_restore(state: State<'_, AppState>, query: saved::Saved) -> EngineResult<Vec<saved::Saved>> {
    saved::restore(&state.data_dir(), &query)
}
