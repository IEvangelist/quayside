//! What listens inside a Podman container, for the Ports page. Rootless Podman's port forwarder
//! (pasta or rootlessport) accepts a connection to a published port itself, so a port with
//! nothing listening behind it can read as a quiet TCP service. The container's own TCP tables,
//! `/proc/net/tcp` and `tcp6` read with `podman exec`, say whether anything listens there. Only
//! ports that answered that way are asked about, at most four containers at once, and each
//! answer is kept for 55 seconds, as the probes are.

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::State;
use tokio::{sync::Semaphore, task::JoinSet};

use crate::{
    engine::{
        Backend, cli,
        cli::operand,
        error::{EngineError, EngineResult},
        model::EngineKind,
    },
    locks::LockExt,
    state::AppState,
};

/// The most containers one call asks about.
pub const MAX_CONTAINERS: usize = 32;
const FRESH: Duration = Duration::from_secs(55);
const TIMEOUT: Duration = Duration::from_secs(5);
const AT_ONCE: usize = 4;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Inside {
    pub id: String,
    /// TCP ports something inside listens on. None when the tables couldn't be read: an image
    /// without `cat`, or a container that stopped.
    pub listening: Option<Vec<u16>>,
}

/// TCP ports in the LISTEN state (`0A`) in `/proc/net/tcp` or `tcp6` text.
pub fn listening(table: &str) -> BTreeSet<u16> {
    table
        .lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let (_slot, local, _remote, state) = (columns.next()?, columns.next()?, columns.next()?, columns.next()?);
            if state != "0A" {
                return None;
            }
            u16::from_str_radix(local.rsplit(':').next()?, 16).ok()
        })
        .collect()
}

/// The listening ports, when `out` is the tables at all.
pub fn read(out: &str) -> Option<Vec<u16>> {
    out.contains("local_address").then(|| listening(out).into_iter().collect())
}

/// What listens inside each container, and when that was read.
type Answers = HashMap<String, (Instant, Option<Vec<u16>>)>;

static CACHE: LazyLock<Mutex<Answers>> = LazyLock::new(Default::default);

/// What listens inside each container, in the order asked.
pub async fn inside(backend: &Backend, ids: &[String]) -> EngineResult<Vec<Inside>> {
    if backend.kind != EngineKind::Podman {
        return Err(EngineError::Unsupported(
            "Quayside looks inside containers for listeners on Podman only, whose port forwarder answers for a container.".into(),
        ));
    }
    if ids.len() > MAX_CONTAINERS {
        return Err(EngineError::InvalidInput(format!("Quayside looks inside {MAX_CONTAINERS} containers or fewer at once.")));
    }
    let ids = ids.iter().map(|id| operand(id, "container")).collect::<EngineResult<Vec<_>>>()?;
    let mut found: HashMap<String, Option<Vec<u16>>> = HashMap::new();
    {
        let cache = CACHE.lock_safe();
        for id in &ids {
            if let Some((at, listening)) = cache.get(id)
                && at.elapsed() < FRESH
            {
                found.insert(id.clone(), listening.clone());
            }
        }
    }
    let gate = Arc::new(Semaphore::new(AT_ONCE));
    let mut asking = JoinSet::new();
    for id in ids.iter().filter(|id| !found.contains_key(*id)) {
        let (b, gate, id) = (backend.clone(), gate.clone(), id.clone());
        asking.spawn(async move {
            let _permit = gate.acquire_owned().await.ok();
            let args = b.argv(vec!["exec".into(), id.clone(), "cat".into(), "/proc/net/tcp".into(), "/proc/net/tcp6".into()]);
            // A check the Ports page makes once a minute: kept out of the call log, as stats are.
            let out = crate::telemetry::quietly(cli::capture(&b.exe, &args, TIMEOUT)).await;
            (id, out.ok().and_then(|c| read(&c.stdout)))
        });
    }
    let mut asked = Vec::new();
    while let Some(done) = asking.join_next().await {
        if let Ok(answer) = done {
            asked.push(answer);
        }
    }
    {
        let mut cache = CACHE.lock_safe();
        cache.retain(|_, (at, _)| at.elapsed() < FRESH * 4);
        for (id, listening) in &asked {
            cache.insert(id.clone(), (Instant::now(), listening.clone()));
        }
    }
    found.extend(asked);
    Ok(ids.into_iter().map(|id| Inside { listening: found.get(&id).cloned().flatten(), id }).collect())
}

/// What listens inside each of `containers`, for ports whose engine forwarder answered for them.
#[crate::telemetry::command]
pub async fn endpoints_inside(state: State<'_, AppState>, engine: EngineKind, containers: Vec<String>) -> EngineResult<Vec<Inside>> {
    let backend = state.backend_for(engine)?;
    inside(&backend, &containers).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listeners_come_from_the_tcp_tables() {
        let tcp = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 00000000:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 18342 1 0000000000000000 100 0 0 10 0\n   1: 0100007F:0CEA 00000000:0000 0A 00000000:00000000 00:00000000 00000000   999        0 18350 1 0000000000000000 100 0 0 10 0\n   2: 0100007F:1F90 0100007F:A2C4 01 00000000:00000000 00:00000000 00000000     0        0 0 1 0000000000000000 20 4 30 10 -1\n";
        let tcp6 = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 00000000000000000000000000000000:0050 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 19011 1 0000000000000000 100 0 0 10 0\n";
        assert_eq!(read(&format!("{tcp}{tcp6}")), Some(vec![80, 3306, 8080]), "an established connection on 8080 isn't a listener, but the LISTEN socket is");
        assert_eq!(read(tcp6), Some(vec![80]));
        let nothing = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
        assert_eq!(read(nothing), Some(vec![]), "the tables, with nothing listening");
        assert_eq!(read("OCI runtime attempted to invoke a command that was not found"), None, "no cat in the image: can't tell");
        assert_eq!(read(""), None);
    }
}
