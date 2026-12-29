//! The desktop's Background portal (`org.freedesktop.portal.Background`), which starts a Flatpak
//! when you sign in. A Flatpak can't write `~/.config/autostart` on the host, so it asks the
//! portal: the desktop may show a dialog, writes or removes the app's autostart entry, and answers
//! on the `Response` signal of a Request object.
//! <https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Background.html>
//!
//! Only `startup.rs` uses this: once a run to learn whether the desktop has the portal, and when
//! the Start at sign-in switch is used. It needs nothing but zbus, std and tokio.

use std::{
    collections::{BTreeMap, HashMap},
    pin::Pin,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use zbus::{
    Connection, Proxy,
    export::futures_core::Stream,
    proxy::{CacheProperties, SignalStream},
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

/// The portal's service and the object it serves its interfaces on.
pub const DESKTOP: &str = "org.freedesktop.portal.Desktop";
pub const DESKTOP_PATH: &str = "/org/freedesktop/portal/desktop";
pub const BACKGROUND: &str = "org.freedesktop.portal.Background";
const REQUEST: &str = "org.freedesktop.portal.Request";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// How long the bus and the portal get for a call. Answering the desktop's dialog takes longer:
/// `request` waits as long as it's told to for that.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// What Quayside asks the portal for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ask<'a> {
    /// Start at sign-in, or stop.
    pub autostart: bool,
    /// What the autostart entry runs inside the Flatpak: the portal starts it with
    /// `flatpak run --command=<first> <app id> <the rest>`.
    pub commandline: &'a [&'a str],
    /// Why, for the desktop's dialog.
    pub reason: &'a str,
}

/// How the portal answered a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// 0: the desktop agreed. `autostart` is whether it starts the app at sign-in now.
    Granted { autostart: bool },
    /// 1: the user refused in the desktop's dialog, or had before.
    Refused,
    /// 2, or a code the portal doesn't document: the request ended some other way.
    Failed(u32),
}

/// Why a request got no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The desktop has no Background portal, or the call to it failed.
    Unavailable(String),
    /// The portal took the request, but nobody answered in time.
    NoAnswer,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unavailable(why) => f.write_str(why),
            Error::NoAnswer => f.write_str("The desktop didn't answer."),
        }
    }
}

impl From<zbus::Error> for Error {
    fn from(e: zbus::Error) -> Self {
        Error::Unavailable(e.to_string())
    }
}

/// The version of the desktop's Background portal, or why there isn't one:
/// `org.freedesktop.portal.Desktop` doesn't answer, or doesn't have the interface.
pub async fn version(conn: &Connection) -> Result<u32, Error> {
    let reply = within(conn.call_method(Some(DESKTOP), DESKTOP_PATH, Some(PROPERTIES), "Get", &(BACKGROUND, "version"))).await?;
    let value: OwnedValue = reply.body().deserialize()?;
    u32::try_from(&value).map_err(|e| Error::Unavailable(format!("The Background portal's version isn't a number: {e}")))
}

/// Asks the portal to start the app at sign-in, or to stop, and waits up to `wait` for the answer.
pub async fn request(conn: &Connection, ask: &Ask<'_>, wait: Duration) -> Result<Answer, Error> {
    let token = token();
    let sender = conn.unique_name().ok_or_else(|| Error::Unavailable("The session bus gave Quayside no name.".into()))?;
    let expected = request_path(sender.as_str(), &token).ok_or_else(|| Error::Unavailable(format!("{sender} doesn't make a request path.")))?;
    // Listen first: the answer can arrive before the call's own reply does.
    let mut responses = Box::pin(answers(conn, expected.clone()).await?);
    let reply = within(conn.call_method(Some(DESKTOP), DESKTOP_PATH, Some(BACKGROUND), "RequestBackground", &("", options(&token, ask)))).await?;
    let handle: OwnedObjectPath = reply.body().deserialize()?;
    if handle != expected {
        // A portal older than handle_token picks the path itself.
        responses = Box::pin(answers(conn, handle).await?);
    }
    let message = match tokio::time::timeout(wait, next(responses.as_mut())).await {
        Err(_) => return Err(Error::NoAnswer),
        Ok(None) => return Err(Error::Unavailable("The session bus closed before the desktop answered.".into())),
        Ok(Some(message)) => message,
    };
    let (code, results): (u32, HashMap<String, OwnedValue>) = message.body().deserialize()?;
    Ok(answer(code, &results, ask.autostart))
}

/// The options RequestBackground takes, in a fixed order.
pub fn options(token: &str, ask: &Ask<'_>) -> BTreeMap<&'static str, Value<'static>> {
    BTreeMap::from([
        ("handle_token", Value::from(token.to_string())),
        ("reason", Value::from(ask.reason.to_string())),
        ("autostart", Value::from(ask.autostart)),
        ("commandline", Value::from(ask.commandline.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())),
        ("dbus-activatable", Value::from(false)),
    ])
}

/// What a Response signal's code and results mean. A portal that leaves `autostart` out did what
/// it was asked.
pub fn answer(code: u32, results: &HashMap<String, OwnedValue>, asked: bool) -> Answer {
    match code {
        0 => Answer::Granted { autostart: results.get("autostart").and_then(|v| bool::try_from(v).ok()).unwrap_or(asked) },
        1 => Answer::Refused,
        other => Answer::Failed(other),
    }
}

/// The path of the Request object the portal makes for `token`: the caller's unique name without
/// its `:` and with `_` for each `.`, then the token.
pub fn request_path(unique_name: &str, token: &str) -> Option<OwnedObjectPath> {
    let sender = unique_name.strip_prefix(':').unwrap_or(unique_name).replace('.', "_");
    OwnedObjectPath::try_from(format!("{DESKTOP_PATH}/request/{sender}/{token}")).ok()
}

/// A name for one request, unique on this connection.
fn token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("quayside_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The Response signals of the Request object at `path`.
async fn answers(conn: &Connection, path: OwnedObjectPath) -> Result<SignalStream<'static>, Error> {
    let request: Proxy<'static> =
        zbus::proxy::Builder::new(conn).destination(DESKTOP)?.path(path)?.interface(REQUEST)?.cache_properties(CacheProperties::No).build().await?;
    within(request.receive_signal("Response")).await
}

async fn next<S: Stream>(mut stream: Pin<&mut S>) -> Option<S::Item> {
    std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await
}

/// A call to the bus, given `CALL_TIMEOUT`.
async fn within<T>(call: impl Future<Output = zbus::Result<T>>) -> Result<T, Error> {
    match tokio::time::timeout(CALL_TIMEOUT, call).await {
        Ok(result) => Ok(result?),
        Err(_) => Err(Error::Unavailable(format!("The session bus didn't answer in {} seconds.", CALL_TIMEOUT.as_secs()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{
        Array, LE,
        serialized::{Context, Data},
    };

    const ASK: Ask<'static> = Ask { autostart: true, commandline: &["quayside", "--minimized"], reason: "Start Quayside when you sign in" };

    /// A message body as it travels on the bus: little-endian, from offset 0.
    fn decode<T: for<'d> serde::Deserialize<'d> + zbus::zvariant::Type>(hex: &str) -> T {
        let bytes: Vec<u8> = hex.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
        let length = bytes.len();
        let data = Data::new(bytes, Context::new_dbus(LE, 0));
        let (value, read) = data.deserialize::<T>().unwrap();
        assert_eq!(read, length, "the whole body is read");
        value
    }

    fn strings(value: &OwnedValue) -> Vec<String> {
        <&Array>::try_from(value).unwrap().iter().map(|item| <&str>::try_from(item).unwrap().to_string()).collect()
    }

    // Response bodies as xdg-desktop-portal's background portal sends them (src/background.c): the
    // response code, then `background` and `autostart`. Marshalled by hand from the D-Bus
    // specification: `ua{sv}`, little-endian.
    const GRANTED: &str = "00 00 00 00  30 00 00 00
        0a 00 00 00 62 61 63 6b 67 72 6f 75 6e 64 00  01 62 00  00 00  01 00 00 00
        09 00 00 00 61 75 74 6f 73 74 61 72 74 00  01 62 00  00 00 00  01 00 00 00";
    const REFUSED: &str = "01 00 00 00  30 00 00 00
        0a 00 00 00 62 61 63 6b 67 72 6f 75 6e 64 00  01 62 00  00 00  00 00 00 00
        09 00 00 00 61 75 74 6f 73 74 61 72 74 00  01 62 00  00 00 00  00 00 00 00";
    const FAILED: &str = "02 00 00 00  00 00 00 00";

    #[test]
    fn reads_what_the_portal_answers() {
        let read = |hex: &str, asked: bool| {
            let (code, results): (u32, HashMap<String, OwnedValue>) = decode(hex);
            answer(code, &results, asked)
        };
        assert_eq!(read(GRANTED, true), Answer::Granted { autostart: true });
        assert_eq!(read(REFUSED, true), Answer::Refused);
        assert_eq!(read(FAILED, true), Answer::Failed(2));
        // The desktop agreed to run Quayside in the background but couldn't add the entry.
        let (_, mut results): (u32, HashMap<String, OwnedValue>) = decode(GRANTED);
        results.insert("autostart".into(), OwnedValue::from(false));
        assert_eq!(answer(0, &results, true), Answer::Granted { autostart: false });
        assert_eq!(answer(0, &HashMap::new(), false), Answer::Granted { autostart: false }, "no autostart result: as asked");
        assert_eq!(answer(3, &HashMap::new(), true), Answer::Failed(3));
    }

    #[test]
    fn asks_for_the_minimized_command_with_a_reason_and_a_token() {
        let body = zbus::zvariant::to_bytes(Context::new_dbus(LE, 0), &("", options("quayside_7_1", &ASK))).unwrap();
        let hex: String = body.bytes().iter().map(|b| format!("{b:02x} ")).collect();
        let (parent, options): (String, HashMap<String, OwnedValue>) = decode(&hex);
        assert_eq!(parent, "", "no parent window");
        let text = |key: &str| <&str>::try_from(&options[key]).unwrap().to_string();
        assert_eq!(text("handle_token"), "quayside_7_1");
        assert_eq!(text("reason"), "Start Quayside when you sign in");
        assert!(bool::try_from(&options["autostart"]).unwrap());
        assert!(!bool::try_from(&options["dbus-activatable"]).unwrap());
        assert_eq!(strings(&options["commandline"]), ["quayside", "--minimized"]);
        assert_eq!(options.len(), 5);
        let off = super::options("t", &Ask { autostart: false, ..ASK });
        assert!(!bool::try_from(&off["autostart"]).unwrap(), "turning it off asks again with autostart false");
    }

    #[test]
    fn request_paths_follow_the_caller_and_the_token() {
        assert_eq!(request_path(":1.42", "quayside_7_1").unwrap().as_str(), "/org/freedesktop/portal/desktop/request/1_42/quayside_7_1");
        assert_eq!(request_path(":1.2.3", "t").unwrap().as_str(), "/org/freedesktop/portal/desktop/request/1_2_3/t");
        assert!(request_path(":1.42", "not a token").is_none());
        let (a, b) = (token(), token());
        assert_ne!(a, b);
        assert!(request_path(":1.1", &a).is_some(), "{a} is a valid path element");
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "starts a private dbus-daemon; CI's Linux native job runs it"]
    async fn the_stand_in_portal_turns_autostart_on_and_off() {
        let bus = stand_in::Bus::start();
        let portal = stand_in::Portal::serve(&bus, stand_in::Desktop::Allows, true).await;
        let conn = bus.connect().await;
        assert_eq!(version(&conn).await, Ok(2));

        let wait = Duration::from_secs(10);
        assert_eq!(request(&conn, &ASK, wait).await, Ok(Answer::Granted { autostart: true }));
        assert_eq!(request(&conn, &Ask { autostart: false, ..ASK }, wait).await, Ok(Answer::Granted { autostart: false }));
        let calls = portal.calls();
        assert_eq!(calls.len(), 2);
        assert!(bool::try_from(&calls[0]["autostart"]).unwrap());
        assert!(!bool::try_from(&calls[1]["autostart"]).unwrap());
        assert_eq!(strings(&calls[0]["commandline"]), ["quayside", "--minimized"]);
        assert_eq!(<&str>::try_from(&calls[0]["reason"]).unwrap(), "Start Quayside when you sign in");

        portal.answer(stand_in::Desktop::AllowsBeforeReplying);
        assert_eq!(request(&conn, &ASK, wait).await, Ok(Answer::Granted { autostart: true }), "an answer ahead of the reply isn't missed");
        portal.answer(stand_in::Desktop::Refuses);
        assert_eq!(request(&conn, &ASK, wait).await, Ok(Answer::Refused));
        portal.answer(stand_in::Desktop::Fails);
        assert_eq!(request(&conn, &ASK, wait).await, Ok(Answer::Failed(2)));
        portal.answer(stand_in::Desktop::Silent);
        assert_eq!(request(&conn, &ASK, Duration::from_millis(300)).await, Err(Error::NoAnswer));
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "starts a private dbus-daemon; CI's Linux native job runs it"]
    async fn a_desktop_without_the_background_portal_is_unavailable() {
        // No portal at all, and nothing on the private bus can be started on demand.
        let bus = stand_in::Bus::start();
        let conn = bus.connect().await;
        assert!(matches!(version(&conn).await, Err(Error::Unavailable(_))));
        assert!(matches!(request(&conn, &ASK, Duration::from_secs(5)).await, Err(Error::Unavailable(_))));
        // A portal with another interface, but not Background.
        let _portal = stand_in::Portal::serve(&bus, stand_in::Desktop::Allows, false).await;
        assert!(matches!(version(&conn).await, Err(Error::Unavailable(_))));
        assert!(matches!(request(&conn, &ASK, Duration::from_secs(5)).await, Err(Error::Unavailable(_))));
    }
}

/// A stand-in for the desktop's portal, for tests: a private bus of its own, and a service on it
/// that answers RequestBackground as xdg-desktop-portal does and records each call. Nothing here
/// reaches the desktop's own session bus.
#[cfg(test)]
pub(crate) mod stand_in {
    use std::{
        collections::HashMap,
        io::{BufRead, BufReader},
        path::PathBuf,
        process::{Child, Command, Stdio},
        sync::{
            Arc, Mutex,
            atomic::{AtomicU64, Ordering},
        },
        time::Duration,
    };

    use zbus::{
        Connection, connection,
        message::Header,
        zvariant::{OwnedObjectPath, OwnedValue, Value},
    };

    use super::{DESKTOP, DESKTOP_PATH, REQUEST, request_path};

    /// The bus's configuration: one socket in its own folder, everything allowed, and no service
    /// folders, so no real portal can be started on it.
    const CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={dir}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

    /// A dbus-daemon of its own, stopped when dropped.
    pub struct Bus {
        child: Child,
        dir: PathBuf,
        address: String,
    }

    impl Bus {
        pub fn start() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!("quayside-bus-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let config = dir.join("bus.conf");
            std::fs::write(&config, CONFIG.replace("{dir}", &dir.to_string_lossy())).unwrap();
            let mut child = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--print-address=1"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .expect("dbus-daemon runs the private bus (the dbus package has it)");
            let mut address = String::new();
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut address).unwrap();
            assert!(address.starts_with("unix:"), "dbus-daemon printed {address:?}");
            Bus { child, dir, address: address.trim().to_string() }
        }

        pub async fn connect(&self) -> Connection {
            connection::Builder::address(self.address.as_str()).unwrap().build().await.unwrap()
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// How the stand-in's desktop answers.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Desktop {
        /// Agrees a moment after replying to the call, as when someone chooses Allow.
        Allows,
        /// Agrees before replying to the call.
        AllowsBeforeReplying,
        Refuses,
        Fails,
        /// Never answers.
        Silent,
    }

    type Calls = Arc<Mutex<Vec<HashMap<String, OwnedValue>>>>;

    /// The portal service, on a connection of its own, until dropped.
    pub struct Portal {
        calls: Calls,
        desktop: Arc<Mutex<Desktop>>,
        _conn: Connection,
    }

    impl Portal {
        /// Serves `org.freedesktop.portal.Desktop` on `bus`: with the Background interface, or
        /// with `background` false only an unrelated one.
        pub async fn serve(bus: &Bus, desktop: Desktop, background: bool) -> Self {
            let calls = Calls::default();
            let desktop = Arc::new(Mutex::new(desktop));
            let builder = connection::Builder::address(bus.address.as_str()).unwrap().name(DESKTOP).unwrap();
            let builder = if background {
                builder.serve_at(DESKTOP_PATH, Background { calls: calls.clone(), desktop: desktop.clone() }).unwrap()
            } else {
                builder.serve_at(DESKTOP_PATH, Settings).unwrap()
            };
            Portal { calls, desktop, _conn: builder.build().await.unwrap() }
        }

        pub fn answer(&self, desktop: Desktop) {
            *self.desktop.lock().unwrap() = desktop;
        }

        /// The options of every call so far.
        pub fn calls(&self) -> Vec<HashMap<String, OwnedValue>> {
            self.calls.lock().unwrap().iter().map(|options| options.iter().map(|(k, v)| (k.clone(), v.try_clone().unwrap())).collect()).collect()
        }
    }

    struct Background {
        calls: Calls,
        desktop: Arc<Mutex<Desktop>>,
    }

    #[zbus::interface(name = "org.freedesktop.portal.Background")]
    impl Background {
        #[zbus(property, name = "version")]
        fn version(&self) -> u32 {
            2
        }

        async fn request_background(
            &self,
            #[zbus(header)] header: Header<'_>,
            #[zbus(connection)] conn: &Connection,
            _parent_window: &str,
            options: HashMap<String, OwnedValue>,
        ) -> zbus::fdo::Result<OwnedObjectPath> {
            let failed = |what: &str| zbus::fdo::Error::Failed(what.to_string());
            let sender = header.sender().ok_or_else(|| failed("no sender"))?.to_string();
            let token = options.get("handle_token").and_then(|v| <&str>::try_from(v).ok()).unwrap_or("stand_in").to_string();
            let autostart = options.get("autostart").and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
            let path = request_path(&sender, &token).ok_or_else(|| failed("bad token"))?;
            self.calls.lock().unwrap().push(options);
            // As background.c answers: `background` is whether the desktop allowed it, `autostart`
            // whether the entry is there now.
            let results = |allowed: bool| HashMap::from([("background", Value::from(allowed)), ("autostart", Value::from(allowed && autostart))]);
            let desktop = *self.desktop.lock().unwrap();
            let body = match desktop {
                Desktop::Allows | Desktop::AllowsBeforeReplying => (0u32, results(true)),
                Desktop::Refuses => (1, results(false)),
                Desktop::Fails => (2, HashMap::new()),
                Desktop::Silent => return Ok(path),
            };
            if desktop == Desktop::AllowsBeforeReplying {
                conn.emit_signal(Some(sender.as_str()), path.as_str(), REQUEST, "Response", &body).await?;
            } else {
                let (conn, at) = (conn.clone(), path.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(50));
                    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
                    runtime.block_on(conn.emit_signal(Some(sender.as_str()), at.as_str(), REQUEST, "Response", &body)).unwrap();
                });
            }
            Ok(path)
        }
    }

    /// Another portal interface, for a desktop without Background.
    struct Settings;

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl Settings {
        #[zbus(property, name = "version")]
        fn version(&self) -> u32 {
            2
        }
    }
}
