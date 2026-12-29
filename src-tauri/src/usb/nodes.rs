//! Device nodes where an engine's containers run, read from sysfs by [`PROBE`]: on Linux this
//! computer's, and on Windows the WSL VM's, where usbipd-win attaches devices. A device attached
//! to WSL shows up in every WSL 2 distro, since they share one kernel.
//!
//! WSL's kernel has no USB bus at all until usbipd-win attaches the first device and loads
//! `vhci_hcd`, so the probe prints only `end` before then.

use serde::Serialize;
use serde_json::Value;

use super::DeviceKind;

/// Prints a line per USB device (`dev`), per interface (`if`) and per serial port (`tty`), then
/// the stable names under /dev/serial/by-id (`link`), then `end`. Fields are tab-separated. It reads
/// with `read`, which runs in the shell itself, so a dozen devices cost no extra processes. A fixed
/// script: nothing in it comes from the user.
pub const PROBE: &str = r#"for d in /sys/bus/usb/devices/*; do
  [ -r "$d/idVendor" ] || continue
  n=${d##*/}
  case $n in usb*|*:*) continue ;; esac
  v= p= b= m= c= s= f= r=
  read -r v 2>/dev/null < "$d/idVendor"; read -r p 2>/dev/null < "$d/idProduct"
  read -r b 2>/dev/null < "$d/busnum"; read -r m 2>/dev/null < "$d/devnum"
  read -r c 2>/dev/null < "$d/bDeviceClass"; read -r s 2>/dev/null < "$d/serial"
  read -r f 2>/dev/null < "$d/manufacturer"; read -r r 2>/dev/null < "$d/product"
  printf 'dev\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$n" "$v" "$p" "$b" "$m" "$c" "$s" "$f" "$r"
  for i in "$d/$n":*; do
    [ -d "$i" ] || continue
    k=; read -r k 2>/dev/null < "$i/bInterfaceClass"
    printf 'if\t%s\t%s\n' "$n" "$k"
    for t in "$i"/tty/* "$i"/tty[A-Z]*; do [ -e "$t" ] && printf 'tty\t%s\t%s\n' "$n" "${t##*/}"; done
  done
done
for l in /dev/serial/by-id/*; do [ -L "$l" ] && printf 'link\t%s\t%s\n' "$l" "$(readlink -f "$l")"; done
echo end"#;

/// A device node a container can be given.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub path: String,
    pub kind: NodeKind,
    /// The name under /dev/serial/by-id that stays the same whichever port the device is in.
    pub by_id: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum NodeKind {
    /// A serial port: /dev/ttyUSB0, /dev/ttyACM0.
    Serial,
    /// The whole device, for programs that talk USB themselves (libusb): /dev/bus/usb/001/004.
    Usb,
}

/// A USB device where the engine's containers run.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VmDevice {
    /// sysfs's name for where it's plugged in: `1-1`, `3-2.4`.
    pub port: String,
    pub vid: String,
    pub pid: String,
    pub serial: Option<String>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub kind: DeviceKind,
    /// Its serial ports first, then the device itself.
    pub nodes: Vec<Node>,
}

impl VmDevice {
    /// "Arduino Uno", from the device's own strings, or its ids.
    pub fn name(&self) -> String {
        match (&self.manufacturer, &self.product) {
            (Some(m), Some(p)) if p.starts_with(m.as_str()) => p.clone(),
            (Some(m), Some(p)) => format!("{m} {p}"),
            (None, Some(p)) => p.clone(),
            (Some(m), None) => format!("{m} device {}:{}", self.vid, self.pid),
            (None, None) => format!("USB device {}:{}", self.vid, self.pid),
        }
    }
}

/// What `PROBE` printed, or None when it didn't get to `end`.
pub fn read_probe(out: &str) -> Option<Vec<VmDevice>> {
    let mut devices: Vec<(VmDevice, Vec<u8>, Option<u8>, String)> = Vec::new();
    let mut links: Vec<(String, String)> = Vec::new();
    let mut ended = false;
    for line in out.lines().map(|l| l.trim_end_matches('\r')) {
        let fields: Vec<&str> = line.split('\t').collect();
        let text =
            |i: usize| fields.get(i).map(|f| f.trim()).filter(|f| !f.is_empty()).map(|f| f.chars().filter(|c| !c.is_control()).take(128).collect::<String>());
        match fields.first().copied() {
            Some("dev") if fields.len() >= 10 => {
                let (Some(port), Some(vid), Some(pid)) = (text(1), text(2), text(3)) else { continue };
                let hex = |s: &str| s.len() == 4 && s.chars().all(|c| c.is_ascii_hexdigit());
                if !hex(&vid) || !hex(&pid) {
                    continue;
                }
                let number = |i: usize| text(i).and_then(|n| n.parse::<u32>().ok());
                let usb = match (number(4), number(5)) {
                    (Some(bus), Some(dev)) => format!("/dev/bus/usb/{bus:03}/{dev:03}"),
                    _ => String::new(),
                };
                let class = text(6).and_then(|c| u8::from_str_radix(&c, 16).ok());
                let product = fields[9..].join(" ");
                let product = Some(product.trim().chars().filter(|c| !c.is_control()).take(128).collect::<String>()).filter(|p| !p.is_empty());
                let device = VmDevice {
                    port,
                    vid: vid.to_ascii_lowercase(),
                    pid: pid.to_ascii_lowercase(),
                    serial: text(7),
                    manufacturer: text(8),
                    product,
                    kind: DeviceKind::Other,
                    nodes: Vec::new(),
                };
                devices.push((device, Vec::new(), class, usb));
            }
            Some("if") => {
                if let (Some(port), Some(class)) = (text(1), text(2).and_then(|c| u8::from_str_radix(&c, 16).ok()))
                    && let Some(d) = devices.iter_mut().find(|d| d.0.port == port)
                {
                    d.1.push(class);
                }
            }
            Some("tty") => {
                if let (Some(port), Some(name)) = (text(1), text(2))
                    && name.starts_with("tty")
                    && name.chars().all(|c| c.is_ascii_alphanumeric())
                    && let Some(d) = devices.iter_mut().find(|d| d.0.port == port)
                {
                    let path = format!("/dev/{name}");
                    if !d.0.nodes.iter().any(|n| n.path == path) {
                        d.0.nodes.push(Node { path, kind: NodeKind::Serial, by_id: None });
                    }
                }
            }
            Some("link") => {
                if let (Some(link), Some(target)) = (text(1), text(2))
                    && link.starts_with("/dev/serial/by-id/")
                {
                    links.push((link, target));
                }
            }
            Some("end") => ended = true,
            _ => {}
        }
    }
    if !ended {
        return None;
    }
    Some(
        devices
            .into_iter()
            .filter(|(_, _, class, _)| *class != Some(0x09))
            .map(|(mut d, interfaces, class, usb)| {
                for node in &mut d.nodes {
                    node.by_id = links.iter().find(|(_, target)| *target == node.path).map(|(link, _)| link.clone());
                }
                d.kind = kind_of(class, &interfaces, !d.nodes.is_empty());
                if !usb.is_empty() {
                    d.nodes.push(Node { path: usb, kind: NodeKind::Usb, by_id: None });
                }
                d
            })
            .collect(),
    )
}

/// What a device is from its USB classes: the device's own, then its interfaces'.
fn kind_of(class: Option<u8>, interfaces: &[u8], serial: bool) -> DeviceKind {
    if serial {
        return DeviceKind::Serial;
    }
    let classes: Vec<u8> = class.into_iter().filter(|c| *c != 0 && *c != 0xef).chain(interfaces.iter().copied()).collect();
    let has = |c: u8| classes.contains(&c);
    if has(0x02) || has(0x0a) {
        DeviceKind::Serial
    } else if has(0x08) {
        DeviceKind::Storage
    } else if has(0x0e) {
        DeviceKind::Camera
    } else if has(0x01) {
        DeviceKind::Audio
    } else if has(0xe0) {
        DeviceKind::Bluetooth
    } else if has(0x03) {
        DeviceKind::Input
    } else {
        DeviceKind::Other
    }
}

// ───────────── What containers were given ─────────────

/// One device a container has: `--device <host>:<container>:<permissions>`.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceMapping {
    pub host: String,
    pub container: String,
    pub permissions: Option<String>,
}

/// A container's devices, as `HostConfig.Devices` in Docker's and Podman's inspect lists them.
/// GPUs' own nodes are GPUs, not devices someone added (`engine::gpus`).
pub fn mappings(inspect: &Value) -> Vec<DeviceMapping> {
    let list = inspect.pointer("/HostConfig/Devices").and_then(Value::as_array).cloned().unwrap_or_default();
    list.iter()
        .filter_map(|d| {
            let text = |key: &str| d.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
            let host = text("PathOnHost")?;
            if gpu_node(&host) {
                return None;
            }
            Some(DeviceMapping { container: text("PathInContainer").unwrap_or_else(|| host.clone()), host, permissions: text("CgroupPermissions") })
        })
        .collect()
}

/// WSL's DirectX 12 device, Linux's render nodes, NVIDIA's device nodes and CDI device names.
pub fn gpu_node(path: &str) -> bool {
    path == crate::engine::gpus::DXG
        || path == crate::engine::gpus::DRI
        || path.starts_with("/dev/dri/")
        || path.starts_with("/dev/nvidia")
        || path.contains('=')
}

/// Whether a container given `host` reaches this node: by its path, its stable name, or the
/// whole bus it's on.
pub fn reaches(node: &Node, host: &str) -> bool {
    let host = host.trim_end_matches('/');
    host == node.path
        || node.by_id.as_deref() == Some(host)
        || (node.kind == NodeKind::Usb && (host == "/dev/bus/usb" || node.path.starts_with(&format!("{host}/"))))
}

/// A device as an agent gives one: `<host>[:<container>[:<permissions>]]`, where the host path is
/// under /dev, the container path is absolute, and the permissions are some of `rwm`.
pub fn device_spec(text: &str) -> Result<String, String> {
    let text = text.trim();
    let shown: String = text.chars().filter(|c| !c.is_control()).take(80).collect();
    let bad = || format!("{shown} isn't a device: give a path under /dev, like /dev/ttyUSB0, or /dev/ttyUSB0:/dev/ttyACM0 to name it differently inside.");
    let path_ok =
        |p: &str| p.starts_with('/') && p.len() <= 256 && !p.split('/').any(|s| s == "..") && p.chars().all(|c| !c.is_control() && !c.is_whitespace());
    let parts: Vec<&str> = text.split(':').collect();
    match parts.as_slice() {
        [host, rest @ ..] if host.starts_with("/dev/") && path_ok(host) && rest.len() <= 2 => {
            if let Some(container) = rest.first()
                && !path_ok(container)
            {
                return Err(bad());
            }
            if let Some(permissions) = rest.get(1)
                && (permissions.is_empty() || !permissions.chars().all(|c| "rwm".contains(c)))
            {
                return Err(format!("{shown}: permissions are some of r, w and m."));
            }
            Ok(text.to_string())
        }
        _ => Err(bad()),
    }
}
