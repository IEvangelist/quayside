//! Live tests, run by hand on a computer with USB devices, since CI has none
//! (docs/compatibility.md, "USB devices"): from src-tauri,
//! `cargo test --lib -- --ignored usb::live --test-threads=1`.
//!
//! They only read. Nothing here installs usbipd-win, shares, attaches or detaches a device: sharing
//! asks for administrator rights, and attaching takes the device away from Windows. Attach one
//! yourself first to check the second test against it.

use std::time::Instant;

use super::{DeviceState, Platform, devices_of, nodes, probe_distro, probe_here, running_distros, usbipd, wsl_exe};

#[tokio::test]
#[ignore = "reads this computer's USB devices; run by hand"]
async fn usb_devices_read_here() {
    let started = Instant::now();
    match Platform::HERE {
        Platform::Windows => {
            let Some(exe) = usbipd::find() else {
                eprintln!("usbipd-win isn't installed, so there's nothing to read.");
                return;
            };
            let devices = devices_of(&exe).await.expect("usbipd-win lists devices");
            eprintln!("usbipd-win listed {} devices in {} ms", devices.len(), started.elapsed().as_millis());
            for d in &devices {
                eprintln!("  {:?} {} {}:{} {:?}", d.bus_id, d.name, d.vid.as_deref().unwrap_or("?"), d.pid.as_deref().unwrap_or("?"), d.state);
                assert!(d.id.to_ascii_uppercase().starts_with("USB\\"), "an instance id: {}", d.id);
                assert_eq!(d.bus_id.is_some(), d.state != DeviceState::Unplugged);
            }
        }
        Platform::Linux => {
            let devices = probe_here().await.expect("sysfs reads");
            eprintln!("sysfs has {} USB devices, read in {} ms", devices.len(), started.elapsed().as_millis());
            for d in &devices {
                eprintln!("  {} {} {}:{} {:?}", d.port, d.name(), d.vid, d.pid, d.nodes.iter().map(|n| n.path.as_str()).collect::<Vec<_>>());
                assert!(d.nodes.iter().all(|n| std::path::Path::new(&n.path).exists()), "every node is in /dev");
            }
        }
        Platform::Macos => eprintln!("A Mac gives containers no USB devices."),
    }
}

#[tokio::test]
#[ignore = "reads inside a running WSL distro, and checks devices you attached yourself; run by hand"]
async fn usb_attached_devices_show_up_in_wsl() {
    if Platform::HERE != Platform::Windows {
        return;
    }
    let Ok(wsl) = wsl_exe() else { return };
    let listed = Instant::now();
    let Some(distro) = running_distros(&wsl).await.unwrap().into_iter().next() else {
        eprintln!("No WSL distro is running, so there's nowhere to look.");
        return;
    };
    eprintln!("Found {distro} running in {} ms", listed.elapsed().as_millis());
    let started = Instant::now();
    let found = probe_distro(&distro).await.expect("the probe runs in a running distro");
    eprintln!("{distro} has {} USB devices, read in {} ms", found.len(), started.elapsed().as_millis());
    let Some(exe) = usbipd::find() else {
        eprintln!("usbipd-win isn't installed, so nothing is attached to check.");
        return;
    };
    let attached: Vec<_> = devices_of(&exe).await.unwrap().into_iter().filter(|d| d.state == DeviceState::Attached).collect();
    for d in &attached {
        let there = found.iter().find(|f| Some(&f.vid) == d.vid.as_ref() && Some(&f.pid) == d.pid.as_ref());
        let there = there.unwrap_or_else(|| panic!("{} is attached, so WSL has it: {found:?}", d.name));
        assert!(there.nodes.iter().any(|n| n.kind == nodes::NodeKind::Usb), "{} has its /dev/bus/usb node", d.name);
        eprintln!("  {} -> {:?}", d.name, there.nodes.iter().map(|n| n.path.as_str()).collect::<Vec<_>>());
    }
}
