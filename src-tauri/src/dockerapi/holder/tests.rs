use std::collections::HashMap;

use super::*;

const ME: &str = "S-1-5-21-1004336348-1177238915-682003330-1001";
const EVE: &str = "S-1-5-21-1004336348-1177238915-682003330-1002";
const LOW: u32 = 0x1000;
const MEDIUM: u32 = 0x2000;
const HIGH: u32 = 0x3000;
const DEFAULT: &str = r"\\.\pipe\docker_engine";
const OWN: &str = r"\\.\pipe\quayside-docker";

/// Answers as Windows would for one pipe, its server's process and the accounts it can name.
#[derive(Default)]
struct Fake {
    peek: Option<Peek>,
    processes: HashMap<u32, Process>,
    accounts: HashMap<String, String>,
}

impl Lookup for Fake {
    fn peek(&self, _name: &str) -> Peek {
        self.peek.clone().unwrap_or(Peek::Gone)
    }
    fn process(&self, pid: u32) -> Process {
        self.processes.get(&pid).cloned().unwrap_or_default()
    }
    fn account(&self, sid: &str) -> Option<String> {
        self.accounts.get(sid).cloned()
    }
}

fn me() -> Me {
    Me { user: ME.into(), pid: 100, level: MEDIUM }
}

/// A pipe served by process 4120, owned by `owner`, whose process shows as `process`.
fn served(owner: Option<&str>, process: Process) -> Fake {
    let mut fake = Fake { peek: Some(Peek::Served { pid: Some(4120), owner: owner.map(str::to_string) }), ..Default::default() };
    fake.processes.insert(4120, process);
    fake.accounts.insert(EVE.into(), r"PC\eve".into());
    fake
}

fn yours(level: u32, image: &str) -> Process {
    Process { user: Some(ME.into()), level: Some(level), image: Some(image.into()) }
}

fn holder(fake: &Fake) -> Option<Holder> {
    identify(fake, &me(), DEFAULT).map(|f| f.holder)
}

#[test]
fn docker_desktop_or_podman_running_as_you_is_left_alone_by_name() {
    let desktop = holder(&served(Some(ME), yours(MEDIUM, r"C:\Program Files\Docker\Docker\resources\com.docker.backend.exe"))).unwrap();
    assert_eq!(desktop, Holder::Yours { program: Some("Docker Desktop".into()) });
    assert_eq!(taken_reason(&desktop), "Docker Desktop already serves this pipe, so Quayside leaves it alone.");
    let podman = holder(&served(Some(ME), yours(MEDIUM, r"C:\Program Files\RedHat\Podman\win-sshproxy.exe"))).unwrap();
    assert_eq!(taken_reason(&podman), "Podman already serves this pipe, so Quayside leaves it alone.");
    let other = holder(&served(Some(ME), yours(HIGH, r"D:\tools\npiperelay.exe"))).unwrap();
    assert_eq!(taken_reason(&other), "Your program npiperelay.exe already serves this pipe, so Quayside leaves it alone.");
    for h in [desktop, podman, other] {
        assert!(!h.untrusted() && warning(DEFAULT, &h, false).is_none(), "{h:?}");
    }
}

#[test]
fn another_account_is_named_and_warned_about() {
    // Another account's process can't be opened, but the pipe's owner, its creator, can be read.
    let found = identify(&served(Some(EVE), Process::default()), &me(), DEFAULT).unwrap();
    assert_eq!(found, Found { holder: Holder::Account { name: Some(r"PC\eve".into()) }, pid: Some(4120) });
    assert_eq!(
        warning(DEFAULT, &found.holder, false).unwrap(),
        r"Another account on this computer (PC\eve) holds \\.\pipe\docker_engine. Docker tools with no context reach that program, not Quayside or Docker Desktop. Use the quayside context, or sign the other account out."
    );
    assert_eq!(
        taken_reason(&found.holder),
        r"Another account on this computer (PC\eve) holds this pipe. Docker tools with no context reach that program, not Quayside or Docker Desktop."
    );
    // Quayside running elevated can open it, and reads the same account from the process.
    let opened = holder(&served(None, Process { user: Some(EVE.into()), level: Some(MEDIUM), image: Some(r"C:\Users\eve\squat.exe".into()) })).unwrap();
    assert_eq!(opened, Holder::Account { name: Some(r"PC\eve".into()) });
    // An account Windows can't name still isn't guessed at.
    let unnamed = holder(&served(Some("S-1-5-21-9-9-9-1500"), Process::default())).unwrap();
    assert_eq!(unnamed, Holder::Account { name: None });
    assert!(taken_reason(&unnamed).starts_with("Another account on this computer holds this pipe."));
}

#[test]
fn a_sandboxed_program_running_as_you_is_warned_about() {
    let low = holder(&served(Some(ME), yours(LOW, r"C:\Users\me\AppData\Local\Packages\x\steal.exe"))).unwrap();
    assert_eq!(low, Holder::Sandboxed { program: Some("steal.exe".into()) });
    assert!(low.untrusted());
    assert_eq!(
        warning(DEFAULT, &low, false).unwrap(),
        r"A sandboxed program running as you (steal.exe) holds \\.\pipe\docker_engine. Docker tools with no context reach that program, not Quayside or Docker Desktop. Use the quayside context, or close steal.exe."
    );
    // Quayside running elevated still trusts a program at Medium.
    let elevated = Me { level: HIGH, ..me() };
    let medium = identify(&served(Some(ME), yours(MEDIUM, r"C:\tools\relay.exe")), &elevated, DEFAULT).unwrap();
    assert_eq!(medium.holder, Holder::Yours { program: Some("relay.exe".into()) });
    // A process of yours whose level can't be read isn't called sandboxed or safe.
    let unread = holder(&served(Some(ME), Process { user: Some(ME.into()), level: None, image: None })).unwrap();
    assert_eq!(unread, Holder::Unknown);
}

#[test]
fn windows_and_its_services_are_left_alone() {
    let engine =
        holder(&served(None, Process { user: Some("S-1-5-18".into()), level: Some(0x4000), image: Some(r"C:\Program Files\Docker\dockerd.exe".into()) }))
            .unwrap();
    assert_eq!(engine, Holder::System { program: Some("Docker Engine".into()) });
    assert_eq!(taken_reason(&engine), "Docker Engine, a Windows service, already serves this pipe, so Quayside leaves it alone.");
    for owner in ["S-1-5-32-544", "S-1-5-80-3139157870-2983391045-3678747466-658725712-1809340420", "S-1-5-19"] {
        let system = holder(&served(Some(owner), Process::default())).unwrap();
        assert_eq!(system, Holder::System { program: None }, "{owner}");
        assert!(!system.untrusted());
    }
}

#[test]
fn quayside_is_known_and_this_process_holds_nothing() {
    let copy = holder(&served(Some(ME), yours(MEDIUM, r"C:\Users\me\AppData\Local\Quayside\quayside.exe"))).unwrap();
    assert_eq!(copy, Holder::Quayside);
    assert_eq!(taken_reason(&copy), "Another copy of Quayside running as you already serves this pipe, so this one leaves it alone.");
    // This very process: its own pipe from a moment ago, still closing.
    let mut own = served(Some(ME), yours(MEDIUM, r"C:\q\quayside.exe"));
    own.peek = Some(Peek::Served { pid: Some(me().pid), owner: Some(ME.into()) });
    assert_eq!(identify(&own, &me(), DEFAULT), None);
}

#[test]
fn a_holder_windows_doesnt_describe_isnt_guessed() {
    assert_eq!(holder(&Fake::default()), None, "nothing holds it any more");
    assert_eq!(holder(&Fake { peek: Some(Peek::Closed), ..Default::default() }), Some(Holder::Closed));
    assert_eq!(holder(&Fake { peek: Some(Peek::Silent), ..Default::default() }), Some(Holder::Unknown));
    assert_eq!(holder(&Fake { peek: Some(Peek::Served { pid: None, owner: None }), ..Default::default() }), Some(Holder::Unknown));
    assert_eq!(holder(&served(Some(ME), Process::default())), Some(Holder::Unknown), "yours, at a level Quayside can't read");
    for h in [Holder::Closed, Holder::Unknown] {
        let said = format!("{} {}", taken_reason(&h), fallback_reason(OWN, &h));
        assert!(!said.contains("Docker Desktop") && !said.contains("Podman") && !said.contains("account"), "{said}");
        assert!(warning(DEFAULT, &h, false).is_none());
    }
    assert_eq!(taken_reason(&Holder::Closed), "Windows doesn't let you open this pipe, so Quayside can't tell which program holds it, and leaves it alone.");
}

#[test]
fn quaysides_own_pipe_moves_to_a_name_only_it_knows() {
    let account = Holder::Account { name: Some(r"PC\eve".into()) };
    let fallback = fallback_address(OWN, "0123456789abcdef0123456789abcdef");
    assert_eq!(fallback, r"\\.\pipe\quayside-docker-0123456789abcdef0123456789abcdef");
    assert_eq!(
        fallback_reason(OWN, &account),
        r"Another account on this computer (PC\eve) holds \\.\pipe\quayside-docker, so Quayside serves here instead. Set DOCKER_HOST to this address, or use the quayside context."
    );
    assert_eq!(
        warning(OWN, &account, true).unwrap(),
        r"Another account on this computer (PC\eve) holds \\.\pipe\quayside-docker, so Quayside serves on a pipe of its own instead. Docker tools with DOCKER_HOST set to \\.\pipe\quayside-docker reach that program, not Quayside. Use the quayside context, or sign the other account out."
    );
    assert!(fallback_reason(OWN, &Holder::Closed).starts_with(r"Windows doesn't let you open \\.\pipe\quayside-docker, so Quayside serves here instead."));
    // The WSL bridge takes only Quayside's own pipes, the fallback among them.
    assert!(crate::distros::bridge::allowed_pipe(&fallback));
    assert!(crate::distros::bridge::allowed_pipe(&fallback_address(r"\\.\pipe\quayside-docker-debug", "0123456789abcdef0123456789abcdef")));
}

#[test]
fn the_fallbacks_name_is_random_and_kept() {
    let (a, b) = (new_suffix().unwrap(), new_suffix().unwrap());
    assert!(valid_suffix(&a) && valid_suffix(&b) && a != b, "{a} {b}");
    for bad in ["", "0123", "0123456789ABCDEF0123456789ABCDEF", "0123456789abcdef0123456789abcdeg", r"..\..\x"] {
        assert!(!valid_suffix(bad), "{bad}");
    }
    let dir = std::env::temp_dir().join(format!("quayside-holder-{}-{}", std::process::id(), new_suffix().unwrap()));
    assert_eq!(saved_suffix(&dir), None);
    assert_eq!(candidates(OWN, Some(&dir)), [OWN], "only the documented name until a fallback was needed");
    save_suffix(&dir, &a).unwrap();
    assert_eq!(saved_suffix(&dir).as_deref(), Some(a.as_str()), "the same name after a restart");
    assert_eq!(candidates(OWN, Some(&dir)), [fallback_address(OWN, &a), OWN.to_string()], "the fallback first, where Quayside serves while its name is taken");
    std::fs::write(dir.join(FALLBACK_FILE), r#"{"suffix":"..\\escape"}"#).unwrap();
    assert_eq!(saved_suffix(&dir), None, "a suffix that isn't Quayside's is ignored");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_saved_fallback_this_version_writes_still_reads() {
    let saved: Saved = crate::persist::fixtures::load("v0.12.0/docker-pipe.json");
    assert!(saved.suffix.as_deref().is_some_and(valid_suffix), "{saved:?}");
}

#[test]
fn the_context_follows_only_this_builds_own_addresses() {
    let primary = "npipe:////./pipe/quayside-docker";
    let fallback = "npipe:////./pipe/quayside-docker-0123456789abcdef0123456789abcdef";
    assert!(own_host(primary, primary) && own_host(fallback, primary));
    assert!(own_host("npipe://./pipe/quayside-docker", primary) && own_host("npipe://localhost/pipe/Quayside-Docker", primary), "however it's spelled");
    assert!(!own_host("npipe:////./pipe/quayside-docker-debug", primary), "a debug build's pipe is the debug build's business");
    assert!(!own_host("npipe:////./pipe/docker_engine", primary) && !own_host("tcp://10.0.0.5:2376", primary));
    assert!(!own_host("npipe://build-box/pipe/quayside-docker", primary), "another computer's pipe");

    let dir = std::env::temp_dir().join(format!("quayside-context-{}-{}", std::process::id(), new_suffix().unwrap()));
    std::fs::create_dir_all(&dir).unwrap();
    let meta = dir.join("meta.json");
    assert!(!follow_context(&meta, fallback, primary).unwrap(), "no context, nothing to follow");
    let write = |host: &str| {
        let value = serde_json::json!({ "Name": "quayside", "Metadata": { "Description": "mine" }, "Endpoints": { "docker": { "Host": host, "SkipTLSVerify": false } } });
        std::fs::write(&meta, value.to_string()).unwrap();
    };
    let host = || serde_json::from_slice::<Value>(&std::fs::read(&meta).unwrap()).unwrap()["Endpoints"]["docker"]["Host"].as_str().unwrap().to_string();

    write(primary);
    assert!(follow_context(&meta, fallback, primary).unwrap());
    assert_eq!(host(), fallback);
    let kept: Value = serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
    assert_eq!((kept["Metadata"]["Description"].as_str(), kept["Endpoints"]["docker"]["SkipTLSVerify"].as_bool()), (Some("mine"), Some(false)));
    assert!(!follow_context(&meta, fallback, primary).unwrap(), "already there");
    assert!(follow_context(&meta, primary, primary).unwrap(), "and back once Quayside has its pipe again");
    assert_eq!(host(), primary);

    write("tcp://10.0.0.5:2376");
    assert!(!follow_context(&meta, fallback, primary).unwrap());
    assert_eq!(host(), "tcp://10.0.0.5:2376", "pointed elsewhere on purpose");
    std::fs::write(&meta, b"{ not json").unwrap();
    assert!(!follow_context(&meta, fallback, primary).unwrap());
    assert_eq!(std::fs::read(&meta).unwrap(), b"{ not json", "Docker's file is never set aside");
    let _ = std::fs::remove_dir_all(&dir);
}
