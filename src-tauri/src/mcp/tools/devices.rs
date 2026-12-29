//! The USB devices tools, listed while the `usb-devices` Labs flag is on: what's plugged in and
//! where each device is, and attaching one to WSL or detaching it. Sharing a device needs
//! administrator rights, so it stays on Quayside's Devices page, where Windows asks. Attaching asks
//! every time, as does `run_container` with a device: no policy or earlier answer covers either.

use serde::Deserialize;
use serde_json::Value;

use super::{Consent, Ctx, Spec, Stop, ask, ask_reaching};
use crate::{
    engine::error::EngineError,
    usb::{self, Device, DeviceState, Node, Platform},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BusArgs {
    bus_id: String,
}

pub(super) async fn list(ctx: &Ctx, _a: ListArgs) -> Result<Value, Stop> {
    let backend = ctx.host.backend().ok();
    Ok(usb::report(backend.as_ref()).await)
}

/// The device plugged in at `bus`, as usbipd-win lists it now.
async fn plugged_in(bus: &str) -> Result<(String, Device), Stop> {
    if Platform::HERE != Platform::Windows {
        return Err(Stop::Invalid("Only Windows attaches USB devices to WSL. On Linux, containers can have this computer's devices as they are.".into()));
    }
    let bus = usb::usbipd::bus_id(bus)?;
    let view = usb::read().await;
    if view.tool.as_ref().is_some_and(|t| !t.installed) {
        return Err(Stop::Invalid("usbipd-win isn't installed. Ask the user to install it on Quayside's Devices page.".into()));
    }
    if let Some(error) = view.error {
        return Err(Stop::Invalid(error));
    }
    let device = view.devices.into_iter().find(|d| d.bus_id.as_deref() == Some(bus.as_str()));
    let device = device.ok_or_else(|| Stop::Invalid(format!("No USB device is plugged in at {bus}. list_usb_devices shows the ones that are.")))?;
    Ok((bus, device))
}

pub(super) async fn attach(ctx: &Ctx, spec: &Spec, a: BusArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let (bus, device) = plugged_in(&a.bus_id).await?;
    let name = &device.name;
    match device.state {
        DeviceState::Attached => return Ok(format!("{name} is already attached to WSL.")),
        DeviceState::NotShared => {
            return Err(Stop::Invalid(format!(
                "{name} isn't shared yet. Sharing needs administrator rights, so ask the user to share it on Quayside's Devices page."
            )));
        }
        DeviceState::Incompatible => {
            return Err(Stop::Invalid(format!("{name} is on a USB hub usbipd-win can't share from. Ask the user to plug it into another port.")));
        }
        _ => {}
    }
    let engine = ctx.host.active().ok_or(Stop::Engine(EngineError::NoEngine))?;
    let (title, detail, reaches) = attach_prompt(name, &bus, engine.display_name());
    ask_reaching(ctx, spec, engine, title, detail, reaches, consent).await?;
    let backend = ctx.host.backend().ok();
    usb::attach(backend.as_ref(), &bus).await?;
    Ok(format!("{name} is attached to WSL. list_usb_devices shows its paths there, such as /dev/ttyUSB0, for run_container's devices."))
}

pub(super) async fn detach(ctx: &Ctx, spec: &Spec, a: BusArgs, consent: &mut Option<Consent>) -> Result<String, Stop> {
    let (bus, device) = plugged_in(&a.bus_id).await?;
    let name = &device.name;
    if device.state != DeviceState::Attached {
        return Ok(format!("{name} isn't attached to WSL."));
    }
    let engine = ctx.host.active().ok_or(Stop::Engine(EngineError::NoEngine))?;
    let detail = format!("usbipd-win detaches {name} ({bus}) from WSL and gives it back to Windows. Containers using it lose it.");
    ask(ctx, spec, engine, format!("Detach {name} from WSL?"), detail, consent).await?;
    usb::detach(&bus).await?;
    Ok(format!("{name} is detached and back with Windows."))
}

/// What attaching asks: the question, what it does, and what reaches this computer. A device
/// reaches past every container, so the last is never empty and it asks every time, whatever the
/// policy or an earlier answer.
fn attach_prompt(name: &str, bus: &str, on: &str) -> (String, String, Vec<String>) {
    (
        format!("Attach {name} to WSL?"),
        format!("usbipd-win attaches {name} ({bus}) to WSL, where {on}'s containers can have it. Windows can't use it until it's detached."),
        vec![format!("{name} goes from Windows to WSL, where containers can talk to it directly.")],
    )
}

/// What reaches this computer when an agent gives a container `devices`, one sentence each, for the
/// prompt's host list, so it asks every time. Each device must be a node of a USB device attached
/// now, by the path or the stable name `list_usb_devices` shows (`attached`); anything else, a disk,
/// /dev/mem or a whole bus, is refused with the reason.
pub(super) fn for_container(devices: &[String], attached: Result<Vec<(Node, String)>, String>) -> Result<Vec<String>, String> {
    let attached = attached.map_err(|why| format!("Agents can give a container only a USB device attached now, and Quayside can't read which are: {why}"))?;
    let mut out = Vec::new();
    for device in devices {
        let mut parts = device.split(':');
        let host = parts.next().unwrap_or_default();
        let Some((node, name)) = attached.iter().find(|(n, _)| n.path == host || n.by_id.as_deref() == Some(host)) else {
            let paths: Vec<&str> = attached.iter().map(|(n, _)| n.path.as_str()).collect();
            let now = if paths.is_empty() { "No USB device is attached now.".to_string() } else { format!("Attached now: {}.", paths.join(", ")) };
            return Err(format!(
                "{host} isn't a USB device attached now. Agents can give a container only the paths list_usb_devices shows for attached devices (serial ports and /dev/bus/usb/…), never a disk, memory or a whole bus. {now}"
            ));
        };
        let inside = parts.next().filter(|c| *c != host).map(|c| format!(" as {c}")).unwrap_or_default();
        out.push(format!("The container gets {name} at {}{inside} and can talk to the device directly.", node.path));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        mcp::{confirm::Grants, policy},
        usb::nodes::NodeKind,
    };

    fn arduino() -> Vec<(Node, String)> {
        vec![
            (Node { path: "/dev/ttyACM0".into(), kind: NodeKind::Serial, by_id: Some("/dev/serial/by-id/usb-Arduino_Uno-if00".into()) }, "Arduino Uno".into()),
            (Node { path: "/dev/bus/usb/001/004".into(), kind: NodeKind::Usb, by_id: None }, "Arduino Uno".into()),
        ]
    }

    #[test]
    fn an_agent_gets_only_the_usb_devices_attached_now() {
        for refused in ["/dev/sda", "/dev/mem", "/dev/bus/usb", "/dev/nvme0n1:/dev/disk", "/dev/ttyUSB0"] {
            let why = for_container(&[refused.to_string()], Ok(arduino())).unwrap_err();
            assert!(
                why.starts_with(&format!("{} isn't a USB device attached now", refused.split(':').next().unwrap())) && why.contains("/dev/ttyACM0"),
                "{why}"
            );
        }
        let why = for_container(&["/dev/ttyACM0".into()], Ok(Vec::new())).unwrap_err();
        assert!(why.contains("No USB device is attached now"), "{why}");
        let why = for_container(&["/dev/ttyACM0".into()], Err("docker-desktop isn't running".into())).unwrap_err();
        assert!(why.contains("docker-desktop isn't running"), "{why}");

        let host =
            for_container(&["/dev/ttyACM0".into(), "/dev/serial/by-id/usb-Arduino_Uno-if00:/dev/board".into(), "/dev/bus/usb/001/004".into()], Ok(arduino()))
                .unwrap();
        assert_eq!(
            host,
            [
                "The container gets Arduino Uno at /dev/ttyACM0 and can talk to the device directly.",
                "The container gets Arduino Uno at /dev/ttyACM0 as /dev/board and can talk to the device directly.",
                "The container gets Arduino Uno at /dev/bus/usb/001/004 and can talk to the device directly.",
            ]
        );
        // Each one goes in the prompt's host list, so it asks every time: Allow Changes doesn't
        // answer for it, and neither does an earlier Allow for This Session. Attaching is the same.
        let (_, _, attaching) = attach_prompt("Arduino Uno", "2-1", "Docker Engine");
        assert_eq!(attaching, ["Arduino Uno goes from Windows to WSL, where containers can talk to it directly."]);
        for always in [!host.is_empty(), !attaching.is_empty()] {
            assert_eq!(policy::decide_call(policy::Level::AllowChanges, super::super::Effect::Change, always), policy::Verdict::Ask);
            let mut grants = Grants::default();
            grants.record("run_container", "engine:Docker", crate::mcp::confirm::Decision::AllowSession, always);
            assert!(!grants.covers("run_container", "engine:Docker", always));
        }
    }
}
