//! Trusting the certificate authority on this computer, and taking that back. Quayside does it only
//! when asked, after the window has shown exactly these steps:
//!
//! - Windows: the current user's Trusted Root Certification Authorities store. Windows shows its
//!   own warning and asks first.
//! - macOS: the login keychain, trusted for SSL only. macOS asks for the user's password.
//! - Linux: the system's store and the browsers' NSS databases need commands, which Quayside
//!   shows with the certificate's path and never runs.
//!
//! A plan is a list of steps (`plan`), and carrying one out (`carry_out`) goes through a `Store`,
//! so tests check exactly which store calls a confirmation makes without touching this computer's.
//! Whether this computer trusts the authority is asked of the system's own verifier (`trusted`).

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Serialize;

use crate::features::Os;

/// How long macOS's password prompt may wait for an answer.
const ASK_TIMEOUT: Duration = Duration::from_secs(180);
/// What the certificate is called where it's copied on Linux.
const LINUX_FILE: &str = "quayside-local-domains";
/// The name each Windows store and macOS keychain step concerns.
const WINDOWS_STORE: &str = "Root";

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Trust,
    Untrust,
}

/// One thing a plan does.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Step {
    /// Adds the certificate to a Windows certificate store, or takes it out. Windows asks first.
    WindowsStore { add: bool, location: String, store: String, shown: String },
    /// A program Quayside runs. macOS asks for the user's password while it does.
    Run { program: String, args: Vec<String>, what: String },
    /// A command for the user to run in a terminal; Quayside never runs it.
    Show { what: String, command: String, admin: bool },
}

/// What trusting the authority, or taking that back, does here.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub action: Action,
    pub steps: Vec<Step>,
    /// Whether Quayside carries the steps out itself, rather than showing commands.
    pub runs: bool,
    /// What the system does while it runs, in one sentence.
    pub asks: Option<String>,
}

/// Which certificate tools a Linux computer has, which picks the commands it's shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinuxTools {
    /// `update-ca-certificates` (Debian, Ubuntu, openSUSE).
    pub debian: bool,
    /// `update-ca-trust` (Fedora, RHEL).
    pub fedora: bool,
    /// p11-kit's `trust` (Arch).
    pub p11: bool,
}

impl LinuxTools {
    pub fn here() -> LinuxTools {
        let exists = |names: &[&str]| names.iter().any(|n| Path::new(n).exists());
        LinuxTools {
            debian: exists(&["/usr/sbin/update-ca-certificates", "/usr/bin/update-ca-certificates"]),
            fedora: exists(&["/usr/bin/update-ca-trust", "/usr/sbin/update-ca-trust"]),
            p11: exists(&["/usr/bin/trust"]),
        }
    }
}

/// `path` as one word for a POSIX shell.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

/// macOS: the login keychain's file.
fn login_keychain() -> PathBuf {
    std::env::home_dir().unwrap_or_default().join("Library").join("Keychains").join("login.keychain-db")
}

/// What trusting or untrusting the authority in `pem` (its certificate's file) does on `os`.
pub fn plan(action: Action, os: Os, pem: &Path, common_name: &str, linux: LinuxTools) -> Plan {
    let add = action == Action::Trust;
    match os {
        Os::Windows => Plan {
            action,
            steps: vec![Step::WindowsStore {
                add,
                location: "CurrentUser".into(),
                store: WINDOWS_STORE.into(),
                shown: "Trusted Root Certification Authorities, for your account only".into(),
            }],
            runs: true,
            asks: Some(if add {
                "Windows shows a security warning and asks whether to install it.".into()
            } else {
                "Windows asks whether to delete it from your trusted roots.".into()
            }),
        },
        Os::Macos => {
            let keychain = login_keychain().display().to_string();
            let pem = pem.display().to_string();
            let steps = if add {
                vec![Step::Run {
                    program: "/usr/bin/security".into(),
                    args: vec!["add-trusted-cert".into(), "-r".into(), "trustRoot".into(), "-p".into(), "ssl".into(), "-k".into(), keychain, pem],
                    what: "Adds it to your login keychain, trusted for SSL".into(),
                }]
            } else {
                vec![
                    Step::Run {
                        program: "/usr/bin/security".into(),
                        args: vec!["remove-trusted-cert".into(), pem],
                        what: "Takes back its trust for SSL".into(),
                    },
                    Step::Run {
                        program: "/usr/bin/security".into(),
                        args: vec!["delete-certificate".into(), "-c".into(), common_name.into(), keychain],
                        what: "Deletes it from your login keychain".into(),
                    },
                ]
            };
            Plan { action, steps, runs: true, asks: Some("macOS asks for your password to change certificate trust settings.".into()) }
        }
        Os::Linux => {
            let path = quoted(pem);
            let name = format!("\"{}\"", common_name.replace('"', ""));
            let mut steps = Vec::new();
            let system = if linux.fedora && !linux.debian {
                if add {
                    format!("sudo cp {path} /etc/pki/ca-trust/source/anchors/{LINUX_FILE}.pem && sudo update-ca-trust")
                } else {
                    format!("sudo rm -f /etc/pki/ca-trust/source/anchors/{LINUX_FILE}.pem && sudo update-ca-trust")
                }
            } else if linux.p11 && !linux.debian {
                if add { format!("sudo trust anchor --store {path}") } else { format!("sudo trust anchor --remove {path}") }
            } else if add {
                format!("sudo cp {path} /usr/local/share/ca-certificates/{LINUX_FILE}.crt && sudo update-ca-certificates")
            } else {
                format!("sudo rm -f /usr/local/share/ca-certificates/{LINUX_FILE}.crt && sudo update-ca-certificates --fresh")
            };
            steps.push(Step::Show {
                what: if add { "Trust it system-wide, for curl and most programs" } else { "Take it out of the system's store" }.into(),
                command: system,
                admin: true,
            });
            let nss =
                |db: &str| if add { format!("certutil -d sql:{db} -A -t \"C,,\" -n {name} -i {path}") } else { format!("certutil -d sql:{db} -D -n {name}") };
            steps.push(Step::Show {
                what: if add {
                    "Trust it in Chrome and Chromium (certutil comes with libnss3-tools or nss-tools)"
                } else {
                    "Take it out of Chrome and Chromium"
                }
                .into(),
                command: format!("mkdir -p \"$HOME/.pki/nssdb\" && {}", nss("\"$HOME/.pki/nssdb\"")),
                admin: false,
            });
            steps.push(Step::Show {
                what: if add { "Trust it in Firefox, in every profile" } else { "Take it out of Firefox" }.into(),
                command: format!(
                    "for profile in \"$HOME\"/.mozilla/firefox/*/ \"$HOME\"/snap/firefox/common/.mozilla/firefox/*/; do [ -f \"$profile/cert9.db\" ] && {}; done",
                    nss("\"$profile\"")
                ),
                admin: false,
            });
            Plan { action, steps, runs: false, asks: None }
        }
    }
}

/// Where a plan's store calls go: this computer's stores, or a recording in tests.
pub trait Store {
    fn windows_store(&self, add: bool, der: &[u8]) -> Result<(), String>;
    fn run(&self, program: &str, args: &[String]) -> Result<(), String>;
}

/// Carries out the steps Quayside runs itself, in order, stopping at the first that fails. Steps
/// for the user to run are left to them.
pub fn carry_out(plan: &Plan, der: &[u8], store: &dyn Store) -> Result<(), String> {
    for step in &plan.steps {
        match step {
            Step::WindowsStore { add, .. } => store.windows_store(*add, der)?,
            Step::Run { program, args, .. } => store.run(program, args)?,
            Step::Show { .. } => {}
        }
    }
    Ok(())
}

/// This computer's own stores. Only the Trust and Remove buttons reach it, after their confirmation.
pub struct System;

impl Store for System {
    fn windows_store(&self, add: bool, der: &[u8]) -> Result<(), String> {
        #[cfg(windows)]
        {
            if add { windows::add(der) } else { windows::remove(der) }
        }
        #[cfg(not(windows))]
        {
            let _ = (add, der);
            Err("Only Windows has that store.".into())
        }
    }

    fn run(&self, program: &str, args: &[String]) -> Result<(), String> {
        let output = std::process::Command::new(program).args(args).stdin(std::process::Stdio::null()).output();
        let output = output.map_err(|e| format!("Quayside couldn't run {program}: {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&output.stderr).trim().chars().take(300).collect::<String>();
        Err(if said.to_ascii_lowercase().contains("cancel") || said.contains("-128") {
            "You chose not to change it, so nothing changed.".into()
        } else if said.is_empty() {
            format!("{program} stopped with {}.", output.status)
        } else {
            said
        })
    }
}

/// Runs `System`'s calls off the async runtime: Windows and macOS hold them open while they ask.
pub async fn carry_out_here(plan: Plan, der: Vec<u8>) -> Result<(), String> {
    let work = tokio::task::spawn_blocking(move || carry_out(&plan, &der, &System));
    match tokio::time::timeout(ASK_TIMEOUT, work).await {
        Ok(Ok(result)) => result,
        Ok(Err(e)) => Err(format!("Quayside lost track of the change: {e}")),
        Err(_) => Err("Nobody answered the system's question within three minutes, so Quayside stopped waiting.".into()),
    }
}

/// Whether this computer's own verifier, the one browsers on Windows and macOS share, accepts a
/// certificate the authority signs. Linux's reads the system's store; browsers there keep their own.
pub fn trusted(authority: &super::ca::Authority) -> bool {
    use rustls::{
        client::danger::ServerCertVerifier,
        pki_types::{ServerName, UnixTime},
    };
    const PROBE: &str = "quayside-trust-check.localhost";
    let Ok(leaf) = authority.issue(PROBE, super::ca::now_ms()) else { return false };
    let Ok(verifier) = rustls_platform_verifier::Verifier::new(crate::http::inspect::provider()) else { return false };
    let Ok(name) = ServerName::try_from(PROBE) else { return false };
    verifier.verify_server_cert(&leaf.cert[0], &[], &name, &[], UnixTime::now()).is_ok()
}

#[cfg(windows)]
mod windows {
    use std::ptr;

    use windows_sys::Win32::{
        Foundation::ERROR_CANCELLED,
        Security::Cryptography::{
            CERT_FIND_EXISTING, CERT_STORE_ADD_REPLACE_EXISTING, CERT_STORE_PROV_SYSTEM_W, CERT_SYSTEM_STORE_CURRENT_USER, CertAddEncodedCertificateToStore,
            CertCloseStore, CertCreateCertificateContext, CertDeleteCertificateFromStore, CertFindCertificateInStore, CertFreeCertificateContext,
            CertOpenStore, HCERTSTORE, PKCS_7_ASN_ENCODING, X509_ASN_ENCODING,
        },
    };

    const ENCODING: u32 = X509_ASN_ENCODING | PKCS_7_ASN_ENCODING;

    /// The current user's Trusted Root Certification Authorities, closed when dropped.
    struct Root(HCERTSTORE);

    impl Root {
        fn open() -> Result<Root, String> {
            let name: Vec<u16> = super::WINDOWS_STORE.encode_utf16().chain(Some(0)).collect();
            // SAFETY: `name` is NUL-terminated and outlives the call, as CERT_STORE_PROV_SYSTEM_W reads it.
            let store = unsafe { CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, name.as_ptr().cast()) };
            if store.is_null() {
                return Err(format!("Windows couldn't open your certificate store: {}", std::io::Error::last_os_error()));
            }
            Ok(Root(store))
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            // SAFETY: the store was opened in `open` and is closed once, here.
            unsafe { CertCloseStore(self.0, 0) };
        }
    }

    fn failed(what: &str) -> String {
        let e = std::io::Error::last_os_error();
        let cancelled = e.raw_os_error().is_some_and(|code| code == ERROR_CANCELLED as i32 || code as u32 == 0x8007_04C7);
        if cancelled { "You chose not to change it, so nothing changed.".into() } else { format!("Windows couldn't {what}: {e}") }
    }

    /// Windows shows its own security warning first, and fails with ERROR_CANCELLED when it's declined.
    pub fn add(der: &[u8]) -> Result<(), String> {
        let root = Root::open()?;
        let len = u32::try_from(der.len()).map_err(|_| "That certificate is too big.".to_string())?;
        // SAFETY: `der` is valid for `len` bytes and Windows copies it into the store.
        let ok = unsafe { CertAddEncodedCertificateToStore(root.0, ENCODING, der.as_ptr(), len, CERT_STORE_ADD_REPLACE_EXISTING, ptr::null_mut()) };
        if ok == 0 { Err(failed("add it to your trusted roots")) } else { Ok(()) }
    }

    /// Deletes every copy of the certificate from the store. Windows asks first for each.
    pub fn remove(der: &[u8]) -> Result<(), String> {
        let root = Root::open()?;
        let len = u32::try_from(der.len()).map_err(|_| "That certificate is too big.".to_string())?;
        // SAFETY: `der` is valid for `len` bytes; Windows copies it, and the context is freed below.
        let wanted = unsafe { CertCreateCertificateContext(ENCODING, der.as_ptr(), len) };
        if wanted.is_null() {
            return Err(failed("read the certificate"));
        }
        let result = loop {
            // SAFETY: the store is open and `wanted` is a valid context; a found context is handed
            // to CertDeleteCertificateFromStore, which frees it whether or not it succeeds.
            let found = unsafe { CertFindCertificateInStore(root.0, ENCODING, 0, CERT_FIND_EXISTING, wanted.cast(), ptr::null()) };
            if found.is_null() {
                break Ok(());
            }
            // SAFETY: `found` came from the store just above.
            if unsafe { CertDeleteCertificateFromStore(found) } == 0 {
                break Err(failed("delete it from your trusted roots"));
            }
        };
        // SAFETY: `wanted` was created above and isn't used after this.
        unsafe { CertFreeCertificateContext(wanted) };
        result
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// Records the calls a plan makes, as this computer's stores would receive them.
    #[derive(Default)]
    struct Recording {
        calls: RefCell<Vec<String>>,
        fail_on: Option<&'static str>,
    }

    impl Store for Recording {
        fn windows_store(&self, add: bool, der: &[u8]) -> Result<(), String> {
            let call = format!("{} CurrentUser\\Root {} bytes", if add { "add" } else { "remove" }, der.len());
            self.calls.borrow_mut().push(call);
            if self.fail_on == Some("windows") { Err("You chose not to change it, so nothing changed.".into()) } else { Ok(()) }
        }

        fn run(&self, program: &str, args: &[String]) -> Result<(), String> {
            self.calls.borrow_mut().push(format!("{program} {}", args.join(" ")));
            if self.fail_on.is_some_and(|f| args.first().is_some_and(|a| a == f)) { Err("cancelled".into()) } else { Ok(()) }
        }
    }

    const CN: &str = "Quayside local domains 1a2b3c4d";

    fn pem() -> PathBuf {
        PathBuf::from("/home/dev/.local/share/dev.quayside.app/local-domains-ca.pem")
    }

    #[test]
    fn on_windows_trusting_adds_it_to_the_current_users_root_store_once() {
        let plan =
            plan(Action::Trust, Os::Windows, Path::new(r"C:\Users\dev\AppData\Roaming\dev.quayside.app\local-domains-ca.pem"), CN, LinuxTools::default());
        assert!(plan.runs);
        assert_eq!(
            plan.steps,
            vec![Step::WindowsStore {
                add: true,
                location: "CurrentUser".into(),
                store: "Root".into(),
                shown: "Trusted Root Certification Authorities, for your account only".into()
            }]
        );
        assert!(plan.asks.as_deref().unwrap().contains("Windows shows a security warning"));
        let store = Recording::default();
        carry_out(&plan, &[0x30, 1, 2], &store).unwrap();
        assert_eq!(store.calls.into_inner(), ["add CurrentUser\\Root 3 bytes"], "exactly one store call, with the certificate");

        let untrust = super::plan(Action::Untrust, Os::Windows, &pem(), CN, LinuxTools::default());
        let store = Recording::default();
        carry_out(&untrust, &[0x30], &store).unwrap();
        assert_eq!(store.calls.into_inner(), ["remove CurrentUser\\Root 1 bytes"]);
    }

    #[test]
    fn a_declined_windows_prompt_is_the_answer() {
        let plan = plan(Action::Trust, Os::Windows, &pem(), CN, LinuxTools::default());
        let store = Recording { fail_on: Some("windows"), ..Recording::default() };
        assert_eq!(carry_out(&plan, &[0x30], &store).unwrap_err(), "You chose not to change it, so nothing changed.");
    }

    #[test]
    fn on_macos_trusting_runs_security_for_the_login_keychain_and_ssl_only() {
        let plan = plan(
            Action::Trust,
            Os::Macos,
            Path::new("/Users/dev/Library/Application Support/dev.quayside.app/local-domains-ca.pem"),
            CN,
            LinuxTools::default(),
        );
        let store = Recording::default();
        carry_out(&plan, &[0x30], &store).unwrap();
        let calls = store.calls.into_inner();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].starts_with("/usr/bin/security add-trusted-cert -r trustRoot -p ssl -k "), "{calls:?}");
        assert!(calls[0].contains("login.keychain-db") && calls[0].ends_with("Application Support/dev.quayside.app/local-domains-ca.pem"), "{calls:?}");
        assert!(plan.asks.unwrap().contains("password"));

        let untrust = super::plan(Action::Untrust, Os::Macos, &pem(), CN, LinuxTools::default());
        let store = Recording { fail_on: Some("remove-trusted-cert"), ..Recording::default() };
        assert!(carry_out(&untrust, &[0x30], &store).is_err());
        assert_eq!(store.calls.into_inner().len(), 1, "a failed step stops the rest");
        let store = Recording::default();
        carry_out(&untrust, &[0x30], &store).unwrap();
        let calls = store.calls.into_inner();
        assert!(calls[0].starts_with("/usr/bin/security remove-trusted-cert "), "{calls:?}");
        assert!(calls[1].starts_with(&format!("/usr/bin/security delete-certificate -c {CN} ")), "{calls:?}");
    }

    #[test]
    fn on_linux_quayside_shows_commands_and_runs_nothing() {
        let tools = LinuxTools { debian: true, ..LinuxTools::default() };
        let plan = plan(Action::Trust, Os::Linux, Path::new("/home/dev/it's here/ca.pem"), CN, tools);
        assert!(!plan.runs && plan.asks.is_none());
        let store = Recording::default();
        carry_out(&plan, &[0x30], &store).unwrap();
        assert!(store.calls.into_inner().is_empty(), "nothing runs");
        let commands: Vec<&str> = plan.steps.iter().map(|s| if let Step::Show { command, .. } = s { command.as_str() } else { panic!("{s:?}") }).collect();
        assert_eq!(
            commands[0],
            r"sudo cp '/home/dev/it'\''s here/ca.pem' /usr/local/share/ca-certificates/quayside-local-domains.crt && sudo update-ca-certificates"
        );
        assert!(commands[1].contains(r#"certutil -d sql:"$HOME/.pki/nssdb" -A -t "C,," -n "Quayside local domains 1a2b3c4d""#), "{}", commands[1]);
        assert!(commands[2].contains("firefox") && commands[2].contains("cert9.db"), "{}", commands[2]);
        let fedora = super::plan(Action::Trust, Os::Linux, &pem(), CN, LinuxTools { fedora: true, ..LinuxTools::default() });
        assert!(matches!(&fedora.steps[0], Step::Show { command, admin: true, .. } if command.contains("update-ca-trust")));
        let arch = super::plan(Action::Untrust, Os::Linux, &pem(), CN, LinuxTools { p11: true, ..LinuxTools::default() });
        assert!(
            matches!(&arch.steps[0], Step::Show { command, .. } if command == "sudo trust anchor --remove '/home/dev/.local/share/dev.quayside.app/local-domains-ca.pem'")
        );
        let untrust = super::plan(Action::Untrust, Os::Linux, &pem(), CN, tools);
        assert!(matches!(&untrust.steps[1], Step::Show { command, .. } if command.contains("-D -n \"Quayside local domains 1a2b3c4d\"")));
    }

    #[test]
    fn a_new_authority_isnt_trusted_until_someone_trusts_it() {
        let (authority, _) = crate::domains::ca::tests::authority_now();
        assert!(!trusted(&authority), "this computer has never seen a certificate authority made a moment ago");
    }
}
