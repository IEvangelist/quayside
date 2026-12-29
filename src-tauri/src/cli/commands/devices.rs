//! `quayside devices`: this computer's USB devices, each with where it is (shared, attached to WSL,
//! used by a container) and its paths where the engine runs, as the Devices page shows them.
//! `quayside devices attach <bus-id>` and `detach` attach a shared device to WSL and give it back to
//! Windows, after asking unless given `--yes`. Sharing a device needs administrator rights, so it
//! stays on the Devices page. A Labs feature: while it's off, the commands say how to turn it on and
//! exit with code 6.

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    features::FeatureId,
    usb::{self, DeviceState, Platform},
};

const YES: Arg = Arg::flag("yes", Some('y'), "Go ahead without asking");

pub const COMMAND: Command = Command {
    name: "devices",
    summary: "List USB devices, and attach them to WSL for containers",
    order: 45,
    subcommands: &[
        Command {
            name: "list",
            summary: "Each USB device, where it is, its paths for containers and the containers using it",
            run: Some(list_run),
            methods: &[Method { name: "devices.list", handler: list }],
            examples: &[
                ("quayside devices", "Each device with its lamp: Not shared, Shared, Attached to WSL or In use"),
                ("quayside devices --json", "The same as JSON, as the MCP tool list_usb_devices gives it"),
            ],
            ..Command::EMPTY
        },
        Command {
            name: "attach",
            summary: "Attach a shared device to WSL, where containers can have it (Windows)",
            args: &[Arg::positional("bus-id", "The device's bus id, such as 2-1, as quayside devices lists it"), YES],
            run: Some(attach_run),
            methods: &[Method { name: "devices.attach", handler: attach }],
            examples: &[("quayside devices attach 2-1", "Attach the device at 2-1, after asking")],
            ..Command::EMPTY
        },
        Command {
            name: "detach",
            summary: "Give a device back to Windows (Windows)",
            args: &[Arg::positional("bus-id", "The device's bus id, such as 2-1"), YES],
            run: Some(detach_run),
            methods: &[Method { name: "devices.detach", handler: detach }],
            examples: &[("quayside devices detach 2-1 --yes", "Detach it without asking")],
            ..Command::EMPTY
        },
    ],
    default: Some("list"),
    ..Command::EMPTY
};

/// A device's lamp, as the Devices page shows it.
pub fn lamp(device: &Value) -> (Tone, String) {
    let used: Vec<&str> = device["used_by"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if let Some(first) = used.first() {
        let more = if used.len() > 1 { format!(" and {} more", used.len() - 1) } else { String::new() };
        return (Tone::Run, format!("In use by {first}{more}"));
    }
    match device["state"].as_str().unwrap_or_default() {
        "attached to WSL" => (Tone::Run, "Attached to WSL".into()),
        "shared" => (Tone::Warn, "Shared".into()),
        "available" => (Tone::Run, "Available".into()),
        "unplugged" => (Tone::Off, "Unplugged".into()),
        "not shared" => (Tone::Off, "Not shared".into()),
        other => (Tone::Bad, other.to_string()),
    }
}

fn list_run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("devices.list", json!({}))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    if let Some(why) = answer["unsupported"].as_str() {
        ctx.out.say(why);
        return Ok(exit::OK);
    }
    if answer["usbipd"]["installed"] == false {
        ctx.out.say("usbipd-win isn't installed. Install it on Quayside's Devices page to share USB devices with WSL.");
        return Ok(exit::OK);
    }
    if answer["usbipd"]["outdated"] == true {
        let version = answer["usbipd"]["version"].as_str().unwrap_or("This usbipd-win");
        ctx.out.say(format!(
            "usbipd-win {version} is older than {}. Update it on Quayside's Devices page.",
            answer["usbipd"]["minimum"].as_str().unwrap_or(usb::usbipd::MINIMUM)
        ));
        return Ok(exit::OK);
    }
    if let Some(error) = answer["error"].as_str() {
        return Err(Failure::new("usbipd", error.to_string()));
    }
    let devices = answer["devices"].as_array().cloned().unwrap_or_default();
    if devices.is_empty() {
        ctx.out.say("No USB devices are plugged in.");
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = devices
        .iter()
        .map(|d| {
            let (tone, word) = lamp(d);
            let paths: Vec<&str> = d["paths"].as_array().into_iter().flatten().filter_map(|p| p["path"].as_str()).collect();
            vec![
                Cell::from(d["bus_id"].as_str().unwrap_or("-")),
                Cell::from(d["name"].as_str().unwrap_or_default()),
                Cell::from(d["ids"].as_str().unwrap_or("-")),
                Cell::lamp(tone, word),
                Cell::from(if paths.is_empty() { "-".to_string() } else { paths.join(", ") }),
            ]
        })
        .collect();
    ctx.out.table(&["BUS", "DEVICE", "IDS", "STATE", "PATHS"], &rows, Some(1));
    if let Some(note) = answer["engine"]["note"].as_str().filter(|_| ctx.out.tty) {
        ctx.out.say(format!("\n{note}"));
    }
    Ok(exit::OK)
}

fn change_run(ctx: &mut Ctx, parsed: &Parsed, method: &str, verb: &str) -> Result<i32, Failure> {
    let bus = usb::usbipd::bus_id(parsed.required("bus-id")).map_err(|e| Failure::usage(e.to_string()))?;
    if !parsed.flag("yes") {
        let question = format!("{verb} the USB device at {bus}?");
        if !ctx.confirm(&question, "--yes")? {
            return Err(Failure::declined("Nothing changed."));
        }
    }
    let answer = ctx.call(method, json!({ "busId": bus }))?;
    if ctx.json {
        ctx.out.json(&answer);
    } else {
        let line = ctx.out.lamp(if method == "devices.attach" { Tone::Run } else { Tone::Off }, answer["said"].as_str().unwrap_or("Done."));
        ctx.out.say(line);
    }
    Ok(exit::OK)
}

fn attach_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    change_run(ctx, parsed, "devices.attach", "Attach")
}

fn detach_run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    change_run(ctx, parsed, "devices.detach", "Detach")
}

fn check_on() -> Result<(), Failure> {
    if usb::enabled() {
        return Ok(());
    }
    Err(Failure::new("featureOff", crate::features::refusal(FeatureId::UsbDevices)).with_hint("Run quayside features on usb-devices to turn it on."))
}

fn list(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        check_on()?;
        let backend = req.state().active_backend();
        Ok(usb::report(backend.as_ref()).await)
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BusParams {
    bus_id: String,
}

/// The device at `bus` now, on Windows.
async fn plugged_in(bus: &str) -> Result<usb::Device, Failure> {
    if Platform::HERE != Platform::Windows {
        return Err(Failure::unsupported("Only Windows attaches USB devices to WSL. On Linux, containers can have this computer's devices as they are."));
    }
    let bus = usb::usbipd::bus_id(bus).map_err(|e| Failure::usage(e.to_string()))?;
    let view = usb::read().await;
    if let Some(error) = view.error {
        return Err(Failure::new("usbipd", error));
    }
    view.devices
        .into_iter()
        .find(|d| d.bus_id.as_deref() == Some(bus.as_str()))
        .ok_or_else(|| Failure::not_found(format!("No USB device is plugged in at {bus}.")).with_hint("Run quayside devices to see the ones that are."))
}

fn attach(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        check_on()?;
        let bus = req.params::<BusParams>()?.bus_id;
        let device = plugged_in(&bus).await?;
        let said = match device.state {
            DeviceState::Attached => format!("{} is already attached to WSL.", device.name),
            DeviceState::NotShared => {
                return Err(Failure::unsupported(format!("{} isn't shared yet.", device.name))
                    .with_hint("Share it on Quayside's Devices page first; Windows asks for administrator rights once."));
            }
            _ => {
                let backend = req.state().active_backend();
                usb::attach(backend.as_ref(), &bus).await?;
                format!("{} is attached to WSL.", device.name)
            }
        };
        Ok(json!({ "busId": bus, "name": device.name, "attached": true, "said": said }))
    })
}

fn detach(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        check_on()?;
        let bus = req.params::<BusParams>()?.bus_id;
        let device = plugged_in(&bus).await?;
        let said = if device.state == DeviceState::Attached {
            usb::detach(&bus).await?;
            format!("{} is back with Windows.", device.name)
        } else {
            format!("{} isn't attached to WSL.", device.name)
        };
        Ok(json!({ "busId": bus, "name": device.name, "attached": false, "said": said }))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_device_lamp_names_the_container_using_it_first() {
        let used = json!({ "state": "attached to WSL", "used_by": ["shop-iot-1", "flasher"] });
        assert_eq!(lamp(&used).1, "In use by shop-iot-1 and 1 more");
        assert_eq!(lamp(&json!({ "state": "attached to WSL", "used_by": [] })).1, "Attached to WSL");
        assert_eq!(lamp(&json!({ "state": "not shared" })).1, "Not shared");
        assert_eq!(lamp(&json!({ "state": "available", "used_by": [] })).1, "Available");
    }
}
