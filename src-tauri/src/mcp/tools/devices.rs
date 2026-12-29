//! The USB devices tools, listed while the `usb-devices` Labs flag is on: what's plugged in and
//! where each device is, and attaching one to WSL or detaching it. Sharing a device needs
//! administrator rights, so it stays on Quayside's Devices page, where Windows asks.

use serde::Deserialize;
use serde_json::Value;

use super::{Consent, Ctx, Spec, Stop, ask};
use crate::{
    engine::error::EngineError,
    usb::{self, Device, DeviceState, Platform},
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
    let detail = format!(
        "usbipd-win attaches {name} ({bus}) to WSL, where {}'s containers can have it. Windows can't use it until it's detached.",
        engine.display_name()
    );
    ask(ctx, spec, engine, format!("Attach {name} to WSL?"), detail, consent).await?;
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
