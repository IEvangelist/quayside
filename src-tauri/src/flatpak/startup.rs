//! Start at sign-in in the Flatpak (Settings > Startup). Other copies use the autostart plugin,
//! which writes the desktop's autostart entry itself. A Flatpak can't reach the host's
//! `~/.config/autostart`, so it asks the desktop's Background portal instead (portal.rs). The
//! portal can't be asked what it did before, so Quayside keeps its last answer in
//! `flatpak-startup.json` and shows that, with a refusal as off.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{
    engine::error::{EngineError, EngineResult},
    persist,
    state::AppState,
};

const FILE: &str = "flatpak-startup.json";

/// What Quayside last asked the portal for, as the portal answered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignIn {
    /// Never asked, or asked to stop and the desktop agreed.
    #[default]
    Off,
    /// Asked to start at sign-in and the desktop agreed.
    On,
    /// The desktop refused the last request, which leaves it off.
    Refused,
}

/// `flatpak-startup.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    #[serde(default)]
    sign_in: SignIn,
}

/// Start at sign-in in the Flatpak, as Settings shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlatpakStartup {
    /// This is a Flatpak on a desktop with the Background portal, so Quayside can ask it.
    pub available: bool,
    pub sign_in: SignIn,
}

fn load(dir: &Path) -> SignIn {
    persist::load_json::<Saved>(&dir.join(FILE)).map(|s| s.sign_in).unwrap_or_default()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn save(dir: &Path, sign_in: SignIn) -> EngineResult<()> {
    persist::write_json(&dir.join(FILE), &Saved { sign_in }).map_err(|e| EngineError::Io(format!("Couldn't keep what your desktop answered: {e}")))
}

/// Whether the switch asks the portal, and what it last answered. Outside a Flatpak, or on a
/// desktop without the portal, `available` is false and the switch stays off.
#[crate::telemetry::command]
pub async fn flatpak_startup(state: tauri::State<'_, AppState>) -> EngineResult<FlatpakStartup> {
    let dir = state.data_dir();
    let available = available().await;
    let sign_in = tokio::task::spawn_blocking(move || load(&dir)).await.unwrap_or_default();
    Ok(FlatpakStartup { available, sign_in })
}

/// Asks the desktop to start Quayside when you sign in, or to stop. The desktop may ask you first.
#[crate::telemetry::command]
pub async fn flatpak_startup_set(state: tauri::State<'_, AppState>, enabled: bool) -> EngineResult<FlatpakStartup> {
    #[cfg(target_os = "linux")]
    if crate::flatpak::active() {
        let result = linux::set(&state.data_dir(), enabled).await;
        let what = if enabled { "Start Quayside at sign-in" } else { "Stop starting Quayside at sign-in" };
        let answered = result.as_ref().map(|s| format!("{:?}", s.sign_in).to_lowercase()).unwrap_or_default();
        crate::telemetry::outcome("flatpak.startup", what, &[("quayside.sign_in", answered)], &result);
        return result;
    }
    let _ = (state, enabled);
    Err(EngineError::Unsupported("Only the Flatpak asks your desktop's Background portal to start Quayside when you sign in.".into()))
}

#[cfg(target_os = "linux")]
async fn available() -> bool {
    crate::flatpak::active() && linux::available().await
}

#[cfg(not(target_os = "linux"))]
async fn available() -> bool {
    false
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        path::Path,
        sync::atomic::{AtomicU8, Ordering},
        time::Duration,
    };

    use super::{FlatpakStartup, SignIn, save};
    use crate::{
        engine::error::{EngineError, EngineResult},
        flatpak::portal::{self, Answer, Ask},
    };

    /// What the autostart entry runs: Quayside, opening to the tray.
    pub const COMMAND: [&str; 2] = ["quayside", crate::tray::MINIMIZED_FLAG];
    pub const REASON: &str = "Start Quayside when you sign in";
    /// How long you have to answer the desktop's dialog.
    pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(300);

    const UNKNOWN: u8 = 0;
    const FOUND: u8 = 1;
    const MISSING: u8 = 2;
    /// Whether the desktop has the portal, learned once a run: the first time Settings shows
    /// Startup, or when a call to it fails.
    static PORTAL: AtomicU8 = AtomicU8::new(UNKNOWN);

    pub async fn available() -> bool {
        match PORTAL.load(Ordering::Relaxed) {
            FOUND => return true,
            MISSING => return false,
            _ => {}
        }
        let found = match session().await {
            Ok(conn) => portal::version(&conn).await,
            Err(e) => Err(e),
        };
        let message = match &found {
            Ok(version) => format!("The desktop's Background portal is version {version}."),
            Err(why) => format!("The desktop has no Background portal Quayside can use: {why}"),
        };
        crate::telemetry::event(crate::telemetry::Level::Info, "flatpak.portal", message, &[]);
        PORTAL.store(if found.is_ok() { FOUND } else { MISSING }, Ordering::Relaxed);
        found.is_ok()
    }

    async fn session() -> Result<zbus::Connection, portal::Error> {
        match tokio::time::timeout(portal::CALL_TIMEOUT, zbus::Connection::session()).await {
            Ok(result) => Ok(result?),
            Err(_) => Err(portal::Error::Unavailable("The session bus didn't answer.".into())),
        }
    }

    pub async fn set(dir: &Path, enabled: bool) -> EngineResult<FlatpakStartup> {
        let conn = session().await.map_err(no_portal)?;
        apply(&conn, dir, enabled, ANSWER_TIMEOUT).await
    }

    /// The switch's command on the bus `conn`: asks the portal and keeps its answer in `dir`.
    pub async fn apply(conn: &zbus::Connection, dir: &Path, enabled: bool, wait: Duration) -> EngineResult<FlatpakStartup> {
        let ask = Ask { autostart: enabled, commandline: &COMMAND, reason: REASON };
        let answer = portal::request(conn, &ask, wait).await.map_err(|e| match e {
            portal::Error::NoAnswer => EngineError::Command { message: "Your desktop didn't answer, so nothing changed.".into(), detail: None },
            portal::Error::Unavailable(_) => no_portal(e),
        })?;
        let (sign_in, problem) = settle(enabled, answer);
        if let Some(sign_in) = sign_in {
            save(dir, sign_in)?;
        }
        match (problem, sign_in) {
            (Some(problem), _) => Err(problem),
            (None, Some(sign_in)) => Ok(FlatpakStartup { available: true, sign_in }),
            (None, None) => Err(EngineError::Command { message: "Your desktop didn't answer, so nothing changed.".into(), detail: None }),
        }
    }

    /// The portal can't be reached, which turns the switch off for the rest of the run.
    fn no_portal(e: portal::Error) -> EngineError {
        PORTAL.store(MISSING, Ordering::Relaxed);
        EngineError::Command { message: "Quayside couldn't reach your desktop's Background portal.".into(), detail: Some(e.to_string()) }
    }

    /// What an answer leaves the switch at, which is saved, and what went wrong, if anything. A
    /// request that ended some other way changes nothing.
    pub fn settle(asked: bool, answer: Answer) -> (Option<SignIn>, Option<EngineError>) {
        let state = |on: bool| if on { SignIn::On } else { SignIn::Off };
        match answer {
            Answer::Granted { autostart } if autostart == asked => (Some(state(autostart)), None),
            Answer::Granted { autostart } => (
                Some(state(autostart)),
                Some(EngineError::Command { message: "Your desktop answered but didn't change its startup applications.".into(), detail: None }),
            ),
            Answer::Refused => (Some(SignIn::Refused), None),
            Answer::Failed(code) => (
                None,
                Some(EngineError::Command {
                    message: "Your desktop couldn't change its startup applications.".into(),
                    detail: Some(format!("Its Background portal answered {code}.")),
                }),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("quayside-flatpak-startup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_the_answer_0_12_0_kept() {
        let saved: Saved = persist::fixtures::load("v0.12.0/flatpak-startup.json");
        assert_eq!(saved.sign_in, SignIn::Refused);
    }

    #[test]
    fn keeps_the_last_answer_and_starts_off() {
        let dir = scratch("keep");
        assert_eq!(load(&dir), SignIn::Off, "never asked");
        for sign_in in [SignIn::On, SignIn::Refused, SignIn::Off] {
            save(&dir, sign_in).unwrap();
            assert_eq!(load(&dir), sign_in);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_get_camel_case_and_lower_case_answers() {
        let json = serde_json::to_value(FlatpakStartup { available: true, sign_in: SignIn::Refused }).unwrap();
        assert_eq!(json, serde_json::json!({ "available": true, "signIn": "refused" }));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_answer_leaves_the_switch_where_the_desktop_put_it() {
        use crate::flatpak::portal::Answer;
        let settle = |asked, answer| {
            let (sign_in, problem) = linux::settle(asked, answer);
            (sign_in, problem.map(|e| e.to_string()))
        };
        assert_eq!(settle(true, Answer::Granted { autostart: true }), (Some(SignIn::On), None));
        assert_eq!(settle(false, Answer::Granted { autostart: false }), (Some(SignIn::Off), None));
        assert_eq!(settle(true, Answer::Refused), (Some(SignIn::Refused), None), "a refusal is off, and says so");
        let (sign_in, problem) = settle(true, Answer::Granted { autostart: false });
        assert_eq!(sign_in, Some(SignIn::Off), "the desktop allowed it but added no entry");
        assert!(problem.is_some());
        let (sign_in, problem) = settle(true, Answer::Failed(2));
        assert_eq!(sign_in, None, "a request that ended some other way changes nothing");
        assert_eq!(problem.as_deref(), Some("Your desktop couldn't change its startup applications."));
    }

    // The switch's command against the stand-in portal on a private bus: on, off, a refusal, a
    // failure and a desktop without the portal.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "starts a private dbus-daemon; CI's Linux native job runs it"]
    async fn the_switch_turns_start_at_sign_in_on_and_off() {
        use crate::flatpak::portal::stand_in::{Bus, Desktop, Portal};
        use std::time::Duration;
        let wait = Duration::from_secs(10);
        let dir = scratch("switch");
        let bus = Bus::start();
        let portal = Portal::serve(&bus, Desktop::Allows, true).await;
        let conn = bus.connect().await;

        let on = linux::apply(&conn, &dir, true, wait).await.unwrap();
        assert_eq!(on, FlatpakStartup { available: true, sign_in: SignIn::On });
        assert_eq!(load(&dir), SignIn::On);
        let off = linux::apply(&conn, &dir, false, wait).await.unwrap();
        assert_eq!(off.sign_in, SignIn::Off);
        assert_eq!(load(&dir), SignIn::Off);
        let asked: Vec<bool> = portal.calls().iter().map(|options| bool::try_from(&options["autostart"]).unwrap()).collect();
        assert_eq!(asked, [true, false]);

        portal.answer(Desktop::Refuses);
        assert_eq!(linux::apply(&conn, &dir, true, wait).await.unwrap().sign_in, SignIn::Refused);
        assert_eq!(load(&dir), SignIn::Refused, "kept, so Settings still says why it's off");

        portal.answer(Desktop::Fails);
        assert!(linux::apply(&conn, &dir, true, wait).await.is_err());
        assert_eq!(load(&dir), SignIn::Refused, "a failed request changes nothing");

        drop(portal);
        assert!(linux::apply(&conn, &dir, true, wait).await.is_err(), "no portal on the bus");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
