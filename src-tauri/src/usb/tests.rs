use std::path::Path;

use serde_json::json;

use super::{
    DeviceKind,
    DeviceState::{self, *},
    auto, machine_distro,
    nodes::{Node, NodeKind, device_spec, mappings, reaches, read_probe},
    usbipd::*,
};
use crate::persist;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("usb").join(name)).unwrap()
}

#[test]
fn reads_usbipd_state_with_attached_and_unshared_devices() {
    let devices = read_state(&fixture("state-jlink.json")).unwrap();
    let states: Vec<(Option<&str>, DeviceState)> = devices.iter().map(|d| (d.bus_id.as_deref(), d.state)).collect();
    assert_eq!(states, [(Some("7-2"), Attached), (Some("8-2"), Attached), (Some("9-2"), NotShared)], "by bus id");
    let first = &devices[0];
    assert_eq!(first.id, r"USB\VID_1366&PID_1051\001050114502");
    assert_eq!((first.vid.as_deref(), first.pid.as_deref(), first.serial.as_deref()), (Some("1366"), Some("1051"), Some("001050114502")));
    assert_eq!((first.client.as_deref(), first.kind, first.forced), (Some("172.24.192.52"), DeviceKind::Serial, false));
    assert_eq!(first.guid.as_deref(), Some("620917ea-73c4-4365-8604-2c415a29a977"));
    assert_eq!(devices[2].guid, None, "a device that isn't shared has no GUID");
    assert_eq!(super::attached(&devices), 2);
}

#[test]
fn a_shared_device_thats_unplugged_comes_last() {
    let devices = read_state(&fixture("state-unplugged.json")).unwrap();
    let last = devices.last().unwrap();
    assert_eq!((last.state, last.bus_id.as_deref(), last.serial.as_deref()), (Unplugged, None, Some("001050139568")));
    assert_eq!(super::attached(&devices), 2);
}

#[test]
fn state_reads_as_utf8_and_skips_made_up_serial_numbers() {
    let devices = read_state(&fixture("state-utf8.json")).unwrap();
    assert_eq!(devices[0].name, "USB 输入设备, Microsoft Usbccid Smartcard Reader (WUDF)");
    assert_eq!((devices[0].state, devices[0].serial.as_deref(), devices[0].kind), (Shared, None, DeviceKind::Input), "Windows made up 5&242A2F40&0&4");
    assert_eq!(devices[1].state, Unplugged);
    assert!(read_state("not json").is_err());
    assert!(read_state("{}").unwrap().is_empty());
}

#[test]
fn the_list_reads_in_any_language_and_alignment() {
    let fr = read_list(&fixture("list-fr.txt"));
    let rows: Vec<(&str, &str, DeviceState)> = fr.iter().map(|d| (d.bus_id.as_deref().unwrap_or_default(), d.name.as_str(), d.state)).collect();
    assert_eq!(
        rows,
        [
            ("5-1", "Prise en charge d’impression USB, Canon CP1300 Null Driver", NotShared),
            ("5-3", "Canon EOS 100D", Attached),
            ("5-4", "Périphérique d’entrée USB", NotShared)
        ]
    );
    assert_eq!((fr[0].vid.as_deref(), fr[0].pid.as_deref(), fr[0].id.as_str()), (Some("04a9"), Some("32db"), "busid:5-1"));

    let de = read_list(&fixture("list-de-persisted.txt"));
    assert_eq!(de.len(), 7);
    let persisted = de.last().unwrap();
    assert_eq!(
        (persisted.name.as_str(), persisted.state, persisted.id.as_str()),
        ("USB-SERIAL CH340 (COM3)", Unplugged, "guid:358623cf-530e-4db0-87d1-bec49d24ad35")
    );
    assert_eq!(persisted.guid.as_deref(), Some("358623cf-530e-4db0-87d1-bec49d24ad35"), "unsharing it takes its GUID");
    assert_eq!(persisted.kind, DeviceKind::Serial);

    let cjk = read_list(&fixture("list-cjk.txt"));
    assert_eq!((cjk[0].name.as_str(), cjk[1].name.as_str(), cjk[1].state), ("USB 输入设备", "HDC Device", Shared));

    let forced = read_list(&fixture("list-forced.txt"));
    assert_eq!((forced[1].state, forced[1].forced), (Shared, true));
    assert_eq!((forced[3].bus_id.as_deref(), forced[3].name.as_str()), (Some("3-10"), "Realtek Bluetooth Adapter, Realtek 8821CU Wireless LAN 80..."));
    assert_eq!(forced[0].name, "USB Attached SCSI (UAS) Mass Storage Device", "Attached in a name isn't the state");
    assert_eq!(forced[0].state, NotShared);

    let misaligned = read_list(&fixture("list-misaligned.txt"));
    assert_eq!((misaligned[0].name.as_str(), misaligned[0].state), ("USB-SERIAL CH340 (COM7)", Attached));
}

#[test]
fn reads_a_version_and_compares_it() {
    assert_eq!(read_version(&fixture("version.txt")).as_deref(), Some("5.0.0"));
    assert_eq!(read_version("4.4.0+Branch.master"), Some("4.4.0".into()));
    assert_eq!(read_version("usbipd: error: nope"), None);
    assert!(older("3.2.0", MINIMUM) && older("4.3.9", "4.4"));
    assert!(!older("4.0.0", MINIMUM) && !older("5.3.0", MINIMUM) && !older("10.0", "9.9"));
}

#[test]
fn commands_take_only_bus_ids_and_name_the_distro_last() {
    assert_eq!(bus_id(" 2-1 ").unwrap(), "2-1");
    for bad in ["", "1", "0-1", "1-0", "100-1", "1-2-3", "-1-2", "1-2;calc", "a-b", "1--2", "01-2", "2-1 --force"] {
        assert!(bus_id(bad).is_err(), "{bad}");
    }
    assert_eq!(attach_args("2-1", None), ["attach", "--busid", "2-1", "--wsl"]);
    assert_eq!(attach_args("2-1", Some("Ubuntu-24.04")), ["attach", "--busid", "2-1", "--wsl", "Ubuntu-24.04"]);
    assert_eq!(
        auto_args("2-1", Some("podman-machine-default"), true),
        ["attach", "--busid", "2-1", "--auto-attach", "--unplugged", "--wsl", "podman-machine-default"]
    );
    assert_eq!(auto_args("2-1", None, false), ["attach", "--busid", "2-1", "--auto-attach", "--wsl"]);
    assert_eq!(detach_args("2-1"), ["detach", "--busid", "2-1"]);
    assert_eq!(bind_args("2-1", false), ["bind", "--busid", "2-1"]);
    assert_eq!(bind_args("2-1", true), ["bind", "--busid", "2-1", "--force"]);
    assert_eq!(unbind_args(Unbind::Bus("2-1")), ["unbind", "--busid", "2-1"]);
    assert_eq!(unbind_args(Unbind::Guid("358623cf-530e-4db0-87d1-bec49d24ad35")), ["unbind", "--guid", "358623cf-530e-4db0-87d1-bec49d24ad35"]);
    assert_eq!(guid(" 358623CF-530E-4DB0-87D1-BEC49D24AD35 ").unwrap(), "358623cf-530e-4db0-87d1-bec49d24ad35");
    for bad in [
        "",
        "358623cf530e4db087d1bec49d24ad35",
        "358623cf-530e-4db0-87d1-bec49d24ad3",
        "358623cf-530e-4db0-87d1-bec49d24ad35;calc",
        "{358623cf-530e-4db0-87d1-bec49d24ad35}",
        "x58623cf-530e-4db0-87d1-bec49d24ad35",
    ] {
        assert!(guid(bad).is_err(), "{bad}");
    }
    assert!(distro_name("Ubuntu-24.04").is_ok() && distro_name("-x").is_err() && distro_name("a b").is_err() && distro_name("").is_err());
    assert_eq!((machine_distro("podman-machine-default"), machine_distro("gpu")), ("podman-machine-default".to_string(), "podman-gpu".to_string()));
}

#[test]
fn sharing_runs_usbipd_elevated_and_nothing_else() {
    use crate::wsldoctor::elevate::ps_quote;
    let exe = Path::new(r"C:\Program Files\usbipd-win\usbipd.exe");
    let dir = Path::new(r"C:\Users\o'neil\AppData\Local\Temp\quayside-usbipd-1-0");
    let script = elevated_script(exe, &bind_args("2-1", true), dir).unwrap();
    let quoted = |p: &Path| ps_quote(&p.display().to_string());
    assert_eq!(
        script,
        format!(
            "$p = Start-Process -FilePath 'C:\\Program Files\\usbipd-win\\usbipd.exe' -ArgumentList 'bind','--busid','2-1','--force' -RedirectStandardOutput {} -RedirectStandardError {} -NoNewWindow -Wait -PassThru\nif ($null -eq $p.ExitCode) {{ exit 1 }}\nexit $p.ExitCode\n",
            quoted(&dir.join(OUT)),
            quoted(&dir.join(ERR)),
        )
    );
    assert!(script.contains("o''neil"), "a quote in the path is doubled for PowerShell");
    let sneaky = ["bind".to_string(), "--busid".into(), "1-1;Remove-Item".into()];
    assert!(elevated_script(exe, &sneaky, dir).is_err());
    assert!(elevated_script(exe, &[], dir).is_err());
    let unbind = elevated_script(exe, &unbind_args(Unbind::Bus("3-4")), dir).unwrap();
    assert!(unbind.contains("-ArgumentList 'unbind','--busid','3-4' "));
    let forget = elevated_script(exe, &unbind_args(Unbind::Guid("358623cf-530e-4db0-87d1-bec49d24ad35")), dir).unwrap();
    assert!(forget.contains("-ArgumentList 'unbind','--guid','358623cf-530e-4db0-87d1-bec49d24ad35' "));
    // Windows asks first: the script runs in a PowerShell started with -Verb RunAs.
    let launcher = crate::wsldoctor::elevate::launcher(&script);
    assert!(launcher[3].contains("-Verb RunAs") && launcher[3].contains("-EncodedCommand"));
}

#[test]
fn reads_what_the_elevated_step_wrote() {
    let said = "usbipd: error: There is no device with busid '2-1'.";
    let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain(said.encode_utf16().flat_map(u16::to_le_bytes)).collect();
    assert_eq!(read_output(&utf16), said);
    assert_eq!(read_output(b"\xEF\xBB\xBFok"), "ok");
    assert_eq!(read_output(b"plain"), "plain");
}

#[test]
fn usbipd_errors_say_what_to_do() {
    let not_shared = explain(&fixture("attach-not-shared.txt"), "");
    assert_eq!(not_shared.to_string(), "Share the device first. Windows asks for administrator rights once.");
    let error_state = explain(&fixture("attach-error-state.txt"), "");
    assert!(error_state.to_string().starts_with("The device didn't start in WSL."), "{error_state}");
    assert!(error_state.detail().is_some_and(|d| d.contains("WSL usbip: error: Attach Request for 7-1 failed - Device in error state")));
    for (said, says) in [
        (
            "usbipd: error: There is no WSL 2 distribution running; keep a command prompt to a WSL 2 distribution open to leave it running.",
            "No WSL distro is running",
        ),
        (
            "usbipd: error: The selected WSL distribution is not running. Keep a command prompt to the distribution open to leave it running.",
            "Start Docker Engine or Podman",
        ),
        ("usbipd: error: WSL kernel is not USBIP capable; update with 'wsl --update'.", "wsl --update"),
        (
            "usbipd: warning: A firewall appears to be blocking the connection; ensure TCP port 3240 is allowed.\nusbipd: error: Failed to attach device with busid '2-1'.",
            "TCP port 3240",
        ),
        ("usbipd: error: The service is currently not running; a reboot should fix that.", "Restart Windows"),
        ("usbipd: error: Access denied; this operation requires administrator privileges.", "administrator rights"),
        ("usbipd: error: There is no device with busid '2-1'.", "isn't plugged in"),
        ("usbipd: error: Device with busid '2-1' is already attached to a client.", "already attached"),
        (
            "usbipd: warning: The device appears to be used by Windows; stop the software using the device, or bind the device using the '--force' option.",
            "Force",
        ),
    ] {
        let e = explain(said, "");
        assert!(e.to_string().contains(says), "{said} -> {e}");
    }
    assert_eq!(explain("usbipd: error: Something new.", "").to_string(), "usbipd-win: Something new.");
}

#[test]
fn an_auto_attach_loop_says_what_it_did_last() {
    let lines: Vec<String> = fixture("auto-attach.txt").lines().filter_map(loop_line).collect();
    assert_eq!(lines.last().map(String::as_str), Some("Failed to attach device 3-4"));
    assert!(lines.iter().any(|l| l == "Device 3-4 is available. Attempting to attach..."), "{lines:?}");
    assert!(lines.iter().any(|l| l == "Monitoring host 172.31.224.1 for BUSID: 3-4"));
    assert_eq!(loop_line("   "), None);
}

#[test]
fn installing_runs_winget_or_the_pinned_installer() {
    assert_eq!(
        winget_args(),
        [
            "install",
            "--exact",
            "--id",
            "dorssel.usbipd-win",
            "--source",
            "winget",
            "--accept-package-agreements",
            "--accept-source-agreements",
            "--disable-interactivity"
        ]
    );
    assert_eq!(msiexec_args(Path::new("usbipd-win_5.3.0_x64.msi")), ["/i", "usbipd-win_5.3.0_x64.msi", "/passive", "/norestart"]);
    for msi in [&MSI_X64, &MSI_ARM64] {
        assert!(msi.url.starts_with("https://github.com/dorssel/usbipd-win/releases/download/v5.3.0/usbipd-win_5.3.0_"), "{}", msi.url);
        assert!(msi.sha256.len() == 64 && msi.sha256.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert!(msi.bytes > 1 << 20);
    }
    assert_eq!(install_commands(true), [format!("winget {}", winget_args().join(" "))]);
    assert!(install_commands(false)[0].starts_with("msiexec /i %TEMP%\\usbipd-win_5.3.0_"));
    let winget = "Found usbipd-win [dorssel.usbipd-win] Version 5.3.0\r\n  ██████▒▒▒▒  2.00 MB / 4.29 MB\r  ██████████  4.29 MB / 4.29 MB\r\nSuccessfully verified installer hash\r\n-\r\\\r|\r\nStarting package install...\r\nSuccessfully installed\r\n";
    assert_eq!(
        super::commands::winget_lines(winget),
        [
            "Found usbipd-win [dorssel.usbipd-win] Version 5.3.0",
            "Successfully verified installer hash",
            "Starting package install...",
            "Successfully installed"
        ]
    );
}

#[test]
fn the_probe_reads_nothing_before_wsl_has_a_usb_bus() {
    assert_eq!(read_probe(&fixture("probe-wsl-empty.txt")), Some(Vec::new()));
    assert_eq!(read_probe("dev\t1-1\t1a86\t7523\t1\t2\tff\t\t\tUSB Serial\n"), None, "a probe that didn't finish");
}

#[test]
fn the_probe_finds_serial_ports_and_their_stable_names() {
    let wsl = read_probe(&fixture("probe-ch340.txt")).unwrap();
    assert_eq!(wsl.len(), 1);
    assert_eq!(
        wsl[0].nodes,
        [
            Node { path: "/dev/ttyUSB0".into(), kind: NodeKind::Serial, by_id: None },
            Node { path: "/dev/bus/usb/001/002".into(), kind: NodeKind::Usb, by_id: None }
        ]
    );
    assert_eq!((wsl[0].kind, wsl[0].name(), wsl[0].serial.as_deref()), (DeviceKind::Serial, "USB Serial".to_string(), None));

    let linux = read_probe(&fixture("probe-linux.txt")).unwrap();
    assert_eq!(linux.iter().map(|d| d.port.as_str()).collect::<Vec<_>>(), ["1-1", "1-2.1", "1-3"], "the hub is left out");
    let uno = &linux[0];
    assert_eq!((uno.name(), uno.kind), ("Arduino (www.arduino.cc) Arduino Uno".to_string(), DeviceKind::Serial));
    assert_eq!(uno.nodes[0].path, "/dev/ttyACM0");
    assert_eq!(uno.nodes[0].by_id.as_deref(), Some("/dev/serial/by-id/usb-Arduino__www.arduino.cc__Arduino_Uno_75735323230351D0B1F1-if00"));
    assert_eq!(uno.nodes[1].path, "/dev/bus/usb/001/004");
    assert_eq!(linux[1].name(), "Silicon Labs CP2102 USB to UART Bridge Controller");
    assert_eq!((linux[2].kind, linux[2].nodes.len()), (DeviceKind::Input, 1), "a keyboard has no serial port");
    let device = super::Device::from_vm(linux[0].clone());
    assert_eq!((device.id.as_str(), device.state, device.bus_id.as_deref()), ("2341:0043:75735323230351D0B1F1", Available, Some("1-1")));
}

#[test]
fn a_containers_devices_leave_its_gpus_out() {
    let inspect = json!({ "HostConfig": { "Devices": [
        { "PathOnHost": "/dev/ttyUSB0", "PathInContainer": "/dev/ttyUSB0", "CgroupPermissions": "rwm" },
        { "PathOnHost": "/dev/serial/by-id/usb-x", "PathInContainer": "/dev/arduino", "CgroupPermissions": "rw" },
        { "PathOnHost": "/dev/dxg", "PathInContainer": "/dev/dxg", "CgroupPermissions": "rwm" },
        { "PathOnHost": "nvidia.com/gpu=all", "PathInContainer": "", "CgroupPermissions": "" }
    ] } });
    let found = mappings(&inspect);
    let shown: Vec<(&str, &str, Option<&str>)> = found.iter().map(|m| (m.host.as_str(), m.container.as_str(), m.permissions.as_deref())).collect();
    assert_eq!(shown, [("/dev/ttyUSB0", "/dev/ttyUSB0", Some("rwm")), ("/dev/serial/by-id/usb-x", "/dev/arduino", Some("rw"))], "GPUs are left out");
    assert!(mappings(&json!({ "HostConfig": { "Devices": null } })).is_empty());
    assert!(mappings(&json!([])).is_empty());

    let port = Node { path: "/dev/ttyUSB0".into(), kind: NodeKind::Serial, by_id: Some("/dev/serial/by-id/usb-x".into()) };
    assert!(reaches(&port, "/dev/ttyUSB0") && reaches(&port, "/dev/serial/by-id/usb-x") && !reaches(&port, "/dev/ttyUSB1"));
    let bus = Node { path: "/dev/bus/usb/001/002".into(), kind: NodeKind::Usb, by_id: None };
    assert!(reaches(&bus, "/dev/bus/usb") && reaches(&bus, "/dev/bus/usb/001/") && !reaches(&port, "/dev/bus/usb"));
}

#[test]
fn an_agents_device_is_a_path_under_dev() {
    for good in
        ["/dev/ttyUSB0", "/dev/ttyUSB0:/dev/ttyACM0", "/dev/bus/usb/001/002:/dev/bus/usb/001/002:rw", "/dev/serial/by-id/usb-1a86_USB_Serial-if00-port0"]
    {
        assert_eq!(device_spec(good).as_deref(), Ok(good), "{good}");
    }
    for bad in [
        "",
        "ttyUSB0",
        "/etc/shadow",
        "/dev/../etc/shadow",
        "/dev/ttyUSB0:relative",
        "/dev/ttyUSB0:/x:rwx",
        "/dev/ttyUSB0:/x:",
        "/dev/a:/b:r:m",
        "/dev/tty USB0",
        "--privileged",
    ] {
        assert!(device_spec(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_windows_device_finds_its_nodes_in_wsl_by_ids_and_serial_number() {
    let devices = read_state(&fixture("state-jlink.json")).unwrap();
    let wsl = read_probe("dev\t1-1\t1366\t1051\t1\t2\tef\t001050114502\tSEGGER\tJ-Link\nif\t1-1\t02\ntty\t1-1\tttyACM0\nend\n").unwrap();
    let paths = |d: &super::Device| super::nodes_of(d, &wsl).into_iter().map(|n| n.path).collect::<Vec<_>>();
    assert_eq!(paths(&devices[0]), ["/dev/ttyACM0", "/dev/bus/usb/001/002"], "the same ids and serial number");
    assert!(paths(&devices[1]).is_empty(), "another J-Link's serial number differs");
    assert!(paths(&devices[2]).is_empty(), "a device that isn't attached has no nodes in WSL");
    assert_eq!(super::state_word(Attached), "attached to WSL");
}

#[test]
fn the_shipped_auto_attach_file_still_reads() {
    let store: auto::Store = persist::fixtures::load("v0.12.0/usb-devices.json");
    let ids: Vec<(&str, &str)> = store.auto_attach.iter().map(|r| (r.instance_id.as_str(), r.bus_id.as_str())).collect();
    assert_eq!(ids, [(r"USB\VID_1366&PID_1051\001050114502", "7-2"), (r"USB\VID_1A86&PID_7523\5&2A5F8A3E&0&2", "2-2")]);
    let empty: auto::Store = serde_json::from_str("{}").unwrap();
    assert!(empty.auto_attach.is_empty());
}

#[test]
fn detaching_or_unsharing_finds_the_device_that_attaches_automatically() {
    let mut devices = read_state(&fixture("state-unplugged.json")).unwrap();
    devices.extend(read_list(&fixture("list-de-persisted.txt")).into_iter().filter(|d| d.state == Unplugged));
    let store: auto::Store = persist::fixtures::load("v0.12.0/usb-devices.json");
    let chosen: Vec<&str> = auto::chosen(&devices, &store.auto_attach).iter().map(|d| d.id.as_str()).collect();
    assert_eq!(chosen, [r"USB\VID_1366&PID_1051\001050114502"], "only devices set to attach automatically");
    let jlink = devices.iter().find(|d| d.id == chosen[0]).unwrap();
    let bus = jlink.bus_id.as_deref();
    assert!(super::named(jlink, bus, None) && !super::named(jlink, Some("1-1"), None));
    let ch340 = devices.last().unwrap();
    assert!(super::named(ch340, None, Some("358623CF-530E-4DB0-87D1-BEC49D24AD35")), "by its GUID, in any case");
    assert!(!super::named(ch340, None, None));
}

#[test]
fn engines_say_why_they_take_no_devices() {
    use crate::engine::model::{EngineKind, Support};
    for (kind, reason) in [(EngineKind::Wslc, super::WSLC_REASON), (EngineKind::Apple, super::APPLE_REASON), (EngineKind::WindowsContainers, super::WINDOWS_REASON)] {
        assert_eq!(crate::engine::usb_support(kind), Support::Unsupported { reason: reason.into() });
        let refused = futures_lite(super::engine_devices(None, kind));
        assert_eq!((refused.supported, refused.reason.as_deref()), (false, Some(reason)));
    }
    let docker = crate::engine::usb_support(EngineKind::Docker);
    assert_eq!(docker == Support::Available, !cfg!(target_os = "macos"));
    let stopped = futures_lite(super::engine_devices(None, EngineKind::Podman));
    assert!(!stopped.supported);
    assert!(stopped.reason.unwrap().contains(if cfg!(target_os = "macos") { "Mac" } else { "isn't running" }));
}

fn futures_lite<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(f)
}
