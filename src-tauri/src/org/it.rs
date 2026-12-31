//! The templates IT deploys a policy with, generated from one table of the policy's keys so they
//! can't drift from what `policy.rs` reads (a test checks every key a template writes reads back):
//!
//! - `Quayside.admx` and `en-US/Quayside.adml` for Group Policy and Intune's imported ADMX, under
//!   Computer and User Configuration, writing `Software\Policies\Quayside` as the reader expects.
//! - `Quayside.mobileconfig`, a macOS configuration profile for the `dev.quayside.app` domain.
//! - `policy.json`, the Linux file, with every section filled in as an example.
//! - `QuaysidePolicy.wxs`, the MSI's policy properties (`msiexec /i Quayside.msi
//!   QUAYSIDE_UPDATES_CHANNEL=stable`), and `msi-properties.md` listing them.
//!
//! `src-tauri/tests/golden/policy/` holds what this writes; `QUAYSIDE_GOLDEN=update` rewrites it.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::engine::error::{EngineError, EngineResult};

/// What a key holds, which decides its control in Group Policy and how it's written.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    /// On or off; the policy's own enabled state writes 1 or 0.
    Switch,
    /// One of these words.
    Choice(&'static [&'static str]),
    Number {
        min: u32,
        max: u32,
        default: u32,
    },
    Text,
    /// A list, as a multi-string.
    Lines,
    /// Names and values, each a value under a key of its own.
    Pairs,
    /// A Labs feature: on (1), off (0) or hidden (2).
    Rule,
    /// A setting: its value, and whether it's locked.
    Setting(&'static Field),
}

/// One key of the policy, as a template writes it.
#[derive(Clone, Debug)]
struct Key {
    /// The JSON key, such as `updates.channel`.
    json: String,
    /// The registry subkey under `Software\Policies\Quayside`, and the value's name.
    subkey: String,
    value: String,
    category: &'static str,
    title: String,
    help: String,
    field: Field,
}

const BOOL: Field = Field::Switch;
const MCP_LEVELS: &[&str] = &["ask", "allowChanges", "readOnly"];

/// How each setting a policy can set is written. `every_setting_has_a_field` keeps it whole.
fn setting_field(name: &str) -> Option<&'static Field> {
    // The pseudo-locale is for checking layouts, so a policy doesn't offer it.
    const LANGUAGE: Field = Field::Choice(&["system", "en", "de", "es", "fr", "ja", "pt-BR", "zh-Hans"]);
    const THEME: Field = Field::Choice(&["system", "light", "dark"]);
    const PALETTE: Field = Field::Choice(&["galvanized", "harbor", "graphite", "linen", "sage", "dusk", "ink", "mondrian", "midnight", "contrast"]);
    const ACCENT: Field = Field::Choice(&["pinkink", "orange", "blue", "maroon", "green", "teal", "violet", "rose", "mondrian", "amber", "graphite"]);
    const REACH: Field = Field::Choice(&["subtle", "tinted", "vivid"]);
    const DENSITY: Field = Field::Choice(&["comfortable", "compact"]);
    const MOTION: Field = Field::Choice(&["system", "reduced"]);
    const SCALE: Field = Field::Number { min: 90, max: 200, default: 100 };
    const TEXT: Field = Field::Text;
    const LINES: Field = Field::Number { min: 1000, max: 1_000_000, default: 10_000 };
    const DAYS: Field = Field::Number { min: 1, max: 365, default: 14 };
    const MB: Field = Field::Number { min: 10, max: 10_000, default: 200 };
    const SCAN: Field = Field::Choice(&["all", "trivy", "grype"]);
    const MODE: Field = Field::Choice(&["auto", "notify", "manual"]);
    const CHANNEL: Field = Field::Choice(&["stable", "preview"]);
    const CHECKS: Field = Field::Choice(&["off", "daily", "weekly"]);
    const FLIGHT_MB: Field = Field::Number { min: 1, max: 1_024, default: 4 };
    const FLIGHT_EVENTS: Field = Field::Number { min: 500, max: 50_000, default: 2_000 };
    const FLIGHT_STEP: Field = Field::Number { min: 1, max: 3_600, default: 30 };
    Some(match name {
        "language" => &LANGUAGE,
        "theme" => &THEME,
        "palette" => &PALETTE,
        "accent" => &ACCENT,
        "accentReach" => &REACH,
        "density" => &DENSITY,
        "motion" => &MOTION,
        "textScale" => &SCALE,
        "fontUi" | "fontMono" | "fontProse" => &TEXT,
        "desktopNotifications"
        | "notifyOnSuccess"
        | "notifyOnFailure"
        | "notifyOnDisconnect"
        | "logTimestamps"
        | "logWrap"
        | "sidebarCollapsed"
        | "closeToTray"
        | "nativeTitleBar"
        | "singleKeyShortcuts"
        | "imageSuggestions" => &BOOL,
        "logMaxLines" => &LINES,
        "diagnosticsDays" => &DAYS,
        "diagnosticsMaxMb" => &MB,
        "scanWith" => &SCAN,
        "updateMode" => &MODE,
        "updateChannel" => &CHANNEL,
        "imageUpdateChecks" => &CHECKS,
        "flightRecordMb" => &FLIGHT_MB,
        "flightEventsShown" => &FLIGHT_EVENTS,
        "flightStepSeconds" => &FLIGHT_STEP,
        _ => return None,
    })
}

fn key(json: &str, subkey: &str, value: &str, category: &'static str, title: &str, help: &str, field: Field) -> Key {
    Key { json: json.into(), subkey: subkey.into(), value: value.into(), category, title: title.into(), help: help.into(), field }
}

/// Every key the policy reads, in the order the templates list them.
fn keys() -> Vec<Key> {
    let mut keys = Vec::new();
    for meta in crate::features::CATALOG.iter().filter(|m| m.shipped) {
        let id = meta.id.as_str();
        keys.push(key(
            &format!("features.{id}"),
            "Features",
            id,
            "Features",
            meta.title,
            &format!("{} On turns it on and holds it there, Off holds it off, and Hidden also leaves it out of Labs.", meta.summary),
            Field::Rule,
        ));
    }
    for name in crate::policy::SETTINGS {
        let field = setting_field(name).unwrap_or(&Field::Text);
        keys.push(key(
            &format!("settings.{name}"),
            &format!("Settings\\{name}"),
            "Value",
            "Settings",
            &format!("Setting: {name}"),
            "Sets this setting. With Locked, people can't change it; without, it's where new installs start and where Reset goes back to.",
            Field::Setting(field),
        ));
    }
    keys.extend([
        key("updates.channel", "Updates", "Channel", "Updates", "Update channel", "Locks the update channel.", Field::Choice(&["stable", "preview"])),
        key(
            "updates.mode",
            "Updates",
            "Mode",
            "Updates",
            "Install updates",
            "Locks how Quayside installs updates.",
            Field::Choice(&["auto", "notify", "manual"]),
        ),
        key("ai.off", "AI", "Off", "AI", "Turn off AI", "Turns AI off in Quayside.", BOOL),
        key("ai.allowedProviders", "AI", "AllowedProviders", "AI", "AI providers people can choose", "One per line: copilot, openAi or local.", Field::Lines),
        key("mcp.enabled", "MCP", "Enabled", "Agents", "MCP server", "Turns the MCP server on or off and locks it.", BOOL),
    ]);
    for scope in ["engine", "kube", "sandbox"] {
        keys.push(key(
            &format!("mcp.defaultPolicy.{scope}"),
            "MCP\\DefaultPolicy",
            scope,
            "Agents",
            &format!("What agents may do on a {scope}"),
            "Until someone picks a level on the AI page.",
            Field::Choice(MCP_LEVELS),
        ));
    }
    keys.extend([
        key("network.mode", "Network", "Mode", "Network", "Proxy mode", "How Quayside finds a proxy.", Field::Choice(&["system", "manual", "pac", "off"])),
        key("network.httpProxy", "Network", "HttpProxy", "Network", "HTTP proxy", "Such as http://proxy.contoso.com:8080, for Manual mode.", Field::Text),
        key("network.httpsProxy", "Network", "HttpsProxy", "Network", "HTTPS proxy", "For https:// addresses in Manual mode; empty uses the HTTP proxy.", Field::Text),
        key("network.bypass", "Network", "Bypass", "Network", "Addresses that skip the proxy", "Hosts, domains such as .contoso.com, addresses, networks such as 10.0.0.0/8, and <local>, separated by commas.", Field::Text),
        key("network.pacUrl", "Network", "PacUrl", "Network", "Proxy auto-config script", "Its address, for PAC mode.", Field::Text),
        key("network.certificates", "Network", "Certificates", "Network", "Certificates to trust", "Full paths to PEM or DER files, one per line.", Field::Lines),
        key("network.containerProxy", "Network", "ContainerProxy", "Network", "Pass the proxy to new containers", "Gives containers made from now on the proxy settings.", BOOL),
        key("network.containerCertificates", "Network", "ContainerCertificates", "Network", "Trust added certificates in new containers", "Gives containers made from now on the certificates Quayside trusts.", BOOL),
        key("registries.allow", "Registries", "Allow", "Registries", "Registries Quayside may use", "One per line: a host such as mcr.microsoft.com, *. and a domain such as *.azurecr.io, or a host and path such as ghcr.io/contoso. Quayside refuses pulls, pushes, builds and runs that would reach any other.", Field::Lines),
        key("registries.requireSigned", "Registries", "RequireSigned", "Registries", "Require signed images", "Who may sign the images containers start from, one per line: a certificate identity (* matches anything, so * alone takes any signer), or a public key's full path or https:// address ending in .pub or .pem.", Field::Lines),
        key("registries.mirrors", "Registries\\Mirrors", "", "Registries", "Registry mirrors", "Each registry, such as docker.io, with its mirrors separated by commas, in the order to try them.", Field::Pairs),
        key("tools.mirror", "Tools", "Mirror", "Tools", "Tool download mirror", "An https:// address with the tools Quayside downloads under their host and path, such as https://tools.contoso.com/quayside.", Field::Text),
        key("bundles.publicKey", "Bundles", "PublicKey", "Tools", "Offline bundle signing key", "The Ed25519 public key offline bundles must be signed with: the full path of a .pem or .pub file, or the key itself. Quayside installs no bundle without its signature.", Field::Text),
        key("reporting.endpoint", "Reporting", "Endpoint", "Reporting", "Organization reporting collector", "The https:// address of your OpenTelemetry collector. People turn on Organization reporting in Labs, or the policy does.", Field::Text),
        key("reporting.interval", "Reporting", "Interval", "Reporting", "Minutes between reports", "From 5 to 1440.", Field::Number { min: 5, max: 1440, default: 60 }),
        key("reporting.includeNames", "Reporting", "IncludeNames", "Reporting", "Include names in reports", "Sends the computer's name, the account's and images' names; without it, reports carry a random ID for this install.", BOOL),
        key("reporting.headers", "Reporting\\Headers", "", "Reporting", "Headers to send with each report", "Each header's name and value, such as Authorization.", Field::Pairs),
    ]);
    keys
}

const CATEGORIES: &[(&str, &str)] = &[
    ("Features", "Labs features"),
    ("Settings", "Settings"),
    ("Updates", "Updates"),
    ("AI", "AI"),
    ("Agents", "Agents"),
    ("Network", "Network"),
    ("Registries", "Registries"),
    ("Tools", "Tools"),
    ("Reporting", "Organization reporting"),
];

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn policy_name(k: &Key) -> String {
    ident(&k.json)
}

/// Text as an ADMX id, which takes letters, digits and underscores: "pt-BR" is "pt_BR".
fn ident(text: &str) -> String {
    text.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

fn reg_key(subkey: &str) -> String {
    format!(r"Software\Policies\Quayside\{subkey}")
}

fn decimal(n: u32) -> String {
    format!("<decimal value=\"{n}\" />")
}

/// One policy's elements, and its presentation's controls.
fn elements(k: &Key) -> (String, String, String) {
    let name = policy_name(k);
    let enum_of = |id: &str, value: &str, items: &[&str]| {
        let items: String = items
            .iter()
            .map(|i| format!("          <item displayName=\"$(string.{name}_{})\"><value><string>{i}</string></value></item>\n", ident(i)))
            .collect();
        format!("        <enum id=\"{id}\" valueName=\"{value}\" required=\"true\">\n{items}        </enum>\n")
    };
    match k.field {
        Field::Switch => {
            (String::new(), format!("      <enabledValue>{}</enabledValue>\n      <disabledValue>{}</disabledValue>\n", decimal(1), decimal(0)), String::new())
        }
        Field::Choice(items) => (enum_of("Value", &k.value, items), String::new(), "<dropdownList refId=\"Value\" noSort=\"true\">Value</dropdownList>".into()),
        Field::Number { min, max, default } => (
            format!("        <decimal id=\"Value\" valueName=\"{}\" minValue=\"{min}\" maxValue=\"{max}\" required=\"true\" />\n", k.value),
            String::new(),
            format!("<decimalTextBox refId=\"Value\" defaultValue=\"{default}\">Value</decimalTextBox>"),
        ),
        Field::Text => (
            format!("        <text id=\"Value\" valueName=\"{}\" required=\"true\" />\n", k.value),
            String::new(),
            "<textBox refId=\"Value\"><label>Value</label></textBox>".into(),
        ),
        Field::Lines => (
            format!("        <multiText id=\"Value\" valueName=\"{}\" required=\"true\" />\n", k.value),
            String::new(),
            "<multiTextBox refId=\"Value\">One per line</multiTextBox>".into(),
        ),
        Field::Pairs => (
            format!("        <list id=\"Value\" key=\"{}\" explicitValue=\"true\" />\n", reg_key(&k.subkey)),
            String::new(),
            "<listBox refId=\"Value\">Names and values</listBox>".into(),
        ),
        Field::Rule => {
            let items: String = [("on", 1), ("off", 0), ("hidden", 2)]
                .iter()
                .map(|(i, n)| format!("          <item displayName=\"$(string.Rule_{i})\"><value>{}</value></item>\n", decimal(*n)))
                .collect();
            (
                format!("        <enum id=\"Rule\" valueName=\"{}\" required=\"true\">\n{items}        </enum>\n", k.value),
                String::new(),
                "<dropdownList refId=\"Rule\" noSort=\"true\">Rule</dropdownList>".into(),
            )
        }
        Field::Setting(inner) => {
            let value = Key { field: *inner, ..k.clone() };
            let (mut el, _, mut pres) = match inner {
                Field::Switch => (
                    "        <boolean id=\"Value\" valueName=\"Value\"><trueValue><decimal value=\"1\" /></trueValue><falseValue><decimal value=\"0\" /></falseValue></boolean>\n".to_string(),
                    String::new(),
                    "<checkBox refId=\"Value\">On</checkBox>".to_string(),
                ),
                _ => elements(&value),
            };
            el.push_str("        <boolean id=\"Locked\" valueName=\"Locked\"><trueValue><decimal value=\"1\" /></trueValue><falseValue><decimal value=\"0\" /></falseValue></boolean>\n");
            pres.push_str("<checkBox refId=\"Locked\" defaultChecked=\"true\">Locked</checkBox>");
            (el, String::new(), pres)
        }
    }
}

/// Group Policy's definitions.
pub fn admx() -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<policyDefinitions xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" revision=\"1.0\" schemaVersion=\"1.0\" xmlns=\"http://schemas.microsoft.com/GroupPolicy/2006/07/PolicyDefinitions\">\n  <policyNamespaces>\n    <target prefix=\"quayside\" namespace=\"Quayside.Policies.Quayside\" />\n  </policyNamespaces>\n  <resources minRequiredRevision=\"1.0\" />\n  <supportedOn>\n    <definitions>\n      <definition name=\"SUPPORTED_Quayside\" displayName=\"$(string.SUPPORTED_Quayside)\" />\n    </definitions>\n  </supportedOn>\n  <categories>\n    <category name=\"Quayside\" displayName=\"$(string.Quayside)\" />\n",
    );
    for (id, _) in CATEGORIES {
        out.push_str(&format!("    <category name=\"{id}\" displayName=\"$(string.Category_{id})\"><parentCategory ref=\"Quayside\" /></category>\n"));
    }
    out.push_str("  </categories>\n  <policies>\n");
    for k in keys() {
        let name = policy_name(&k);
        let (els, states, pres) = elements(&k);
        let presentation = if pres.is_empty() { String::new() } else { format!(" presentation=\"$(presentation.{name})\"") };
        let value_name = if matches!(k.field, Field::Switch) { format!(" valueName=\"{}\"", k.value) } else { String::new() };
        out.push_str(&format!(
            "    <policy name=\"{name}\" class=\"Both\" displayName=\"$(string.{name})\" explainText=\"$(string.{name}_Help)\"{presentation} key=\"{}\"{value_name}>\n      <parentCategory ref=\"{}\" />\n      <supportedOn ref=\"SUPPORTED_Quayside\" />\n{states}",
            reg_key(&k.subkey),
            k.category
        ));
        if !els.is_empty() {
            out.push_str(&format!("      <elements>\n{els}      </elements>\n"));
        }
        out.push_str("    </policy>\n");
    }
    out.push_str("  </policies>\n</policyDefinitions>\n");
    out
}

/// Group Policy's English strings and controls.
pub fn adml() -> String {
    let mut strings = vec![("Quayside".to_string(), "Quayside".to_string()), ("SUPPORTED_Quayside".into(), "Quayside 0.12 and later".into())];
    strings.extend(CATEGORIES.iter().map(|(id, title)| (format!("Category_{id}"), title.to_string())));
    strings.extend([("Rule_on", "On"), ("Rule_off", "Off"), ("Rule_hidden", "Hidden")].map(|(a, b)| (a.to_string(), b.to_string())));
    let mut presentations = String::new();
    for k in keys() {
        let name = policy_name(&k);
        strings.push((name.clone(), k.title.clone()));
        strings.push((format!("{name}_Help"), format!("{} JSON key: {}.", k.help, k.json)));
        let choices = match k.field {
            Field::Choice(items) | Field::Setting(&Field::Choice(items)) => items,
            _ => &[],
        };
        strings.extend(choices.iter().map(|i| (format!("{name}_{}", ident(i)), i.to_string())));
        let (_, _, pres) = elements(&k);
        if !pres.is_empty() {
            presentations.push_str(&format!("      <presentation id=\"{name}\">{pres}</presentation>\n"));
        }
    }
    let strings: String = strings.iter().map(|(id, text)| format!("      <string id=\"{id}\">{}</string>\n", escape(text))).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<policyDefinitionResources xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" revision=\"1.0\" schemaVersion=\"1.0\" xmlns=\"http://schemas.microsoft.com/GroupPolicy/2006/07/PolicyDefinitions\">\n  <displayName>Quayside</displayName>\n  <description>Managed settings for Quayside</description>\n  <resources>\n    <stringTable>\n{strings}    </stringTable>\n    <presentationTable>\n{presentations}    </presentationTable>\n  </resources>\n</policyDefinitionResources>\n"
    )
}

/// An example of every key, as a policy file writes it.
pub fn example() -> Value {
    let mut root = Map::new();
    root.insert("version".into(), json!(crate::policy::VERSION));
    let example_of = |k: &Key| -> Value {
        match (k.json.as_str(), k.field) {
            ("ai.allowedProviders", _) => json!(["copilot", "local"]),
            ("network.httpProxy", _) => json!("http://proxy.contoso.com:8080"),
            ("network.httpsProxy", _) => json!(""),
            ("network.bypass", _) => json!(".contoso.com, 10.0.0.0/8, <local>"),
            ("network.pacUrl", _) => json!(""),
            ("network.certificates", _) => json!([]),
            ("network.mode", _) => json!("system"),
            ("registries.allow", _) => json!(["mcr.microsoft.com", "*.azurecr.io", "ghcr.io/contoso"]),
            ("registries.requireSigned", _) => json!(["https://github.com/contoso/*"]),
            ("registries.mirrors", _) => json!({ "docker.io": ["https://harbor.contoso.com/dockerhub-proxy"] }),
            ("tools.mirror", _) => json!("https://tools.contoso.com/quayside"),
            ("bundles.publicKey", _) => json!("/etc/quayside/bundle.pub"),
            ("reporting.endpoint", _) => json!("https://collector.contoso.com/v1/metrics"),
            ("reporting.headers", _) => json!({ "Authorization": "Bearer <token>" }),
            ("ai.off" | "network.containerProxy" | "network.containerCertificates" | "reporting.includeNames", _) => json!(false),
            ("mcp.enabled", _) => json!(true),
            (_, Field::Rule) => json!("off"),
            (_, Field::Setting(inner)) => {
                let value = match inner {
                    Field::Choice(items) => json!(items[0]),
                    Field::Number { default, .. } => json!(default),
                    Field::Switch => json!(false),
                    _ => json!(""),
                };
                json!({ "value": value, "locked": false })
            }
            (_, Field::Choice(items)) => json!(items[0]),
            (_, Field::Number { default, .. }) => json!(default),
            _ => json!(""),
        }
    };
    for k in keys() {
        let parts: Vec<&str> = k.json.split('.').collect();
        let (last, path) = parts.split_last().expect("keys have dots");
        // `features.org-reporting` and `mcp.defaultPolicy.kube` nest as their dots say.
        let mut map = &mut root;
        for part in path {
            map = map.entry(part.to_string()).or_insert_with(|| json!({})).as_object_mut().expect("sections are objects");
        }
        map.insert(last.to_string(), example_of(&k));
    }
    Value::Object(root)
}

/// The Linux policy file, with every key.
pub fn linux_policy() -> String {
    serde_json::to_string_pretty(&example()).unwrap_or_default() + "\n"
}

fn plist_value(value: &Value, indent: usize) -> String {
    let pad = "  ".repeat(indent);
    match value {
        Value::Bool(b) => format!("{pad}<{}/>\n", if *b { "true" } else { "false" }),
        Value::Number(n) => format!("{pad}<integer>{n}</integer>\n"),
        Value::String(s) => format!("{pad}<string>{}</string>\n", escape(s)),
        Value::Array(items) => {
            let inner: String = items.iter().map(|i| plist_value(i, indent + 1)).collect();
            if inner.is_empty() { format!("{pad}<array/>\n") } else { format!("{pad}<array>\n{inner}{pad}</array>\n") }
        }
        Value::Object(map) => {
            let inner: String = map.iter().map(|(k, v)| format!("{pad}  <key>{}</key>\n{}", escape(k), plist_value(v, indent + 1))).collect();
            format!("{pad}<dict>\n{inner}{pad}</dict>\n")
        }
        Value::Null => String::new(),
    }
}

/// A macOS configuration profile for the `dev.quayside.app` domain, with every key. Its
/// identifiers and UUIDs are examples to replace.
pub fn mobileconfig() -> String {
    let mut payload = example().as_object().cloned().unwrap_or_default();
    payload.insert("PayloadType".into(), json!("dev.quayside.app"));
    payload.insert("PayloadIdentifier".into(), json!("com.contoso.quayside.policy"));
    payload.insert("PayloadUUID".into(), json!("6F2D1C7E-3B1A-4E7C-9A51-2C0D8B9E4F10"));
    payload.insert("PayloadVersion".into(), json!(1));
    payload.insert("PayloadDisplayName".into(), json!("Quayside managed settings"));
    let profile = json!({
        "PayloadContent": [Value::Object(payload)],
        "PayloadDisplayName": "Quayside",
        "PayloadIdentifier": "com.contoso.quayside",
        "PayloadType": "Configuration",
        "PayloadUUID": "0C8B3A52-7D41-4C4B-9C0E-5E1F2A3B4C5D",
        "PayloadVersion": 1,
    });
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n{}</plist>\n",
        plist_value(&profile, 0)
    )
}

/// The MSI property for a key: `updates.channel` is `QUAYSIDE_UPDATES_CHANNEL`, and
/// `ai.allowedProviders` is `QUAYSIDE_AI_ALLOWED_PROVIDERS`.
fn property(k: &Key) -> String {
    let mut out = String::from("QUAYSIDE");
    for (i, part) in k.json.split('.').enumerate() {
        let part = match (i, part) {
            (0, "features") => "feature",
            (0, "settings") => "setting",
            (_, p) => p,
        };
        out.push('_');
        let mut previous_lower = false;
        for c in part.chars() {
            if c.is_ascii_uppercase() && previous_lower {
                out.push('_');
            }
            previous_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
            out.push(if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' });
        }
    }
    out
}
/// Keys an MSI property can set: one value each. Names and values (mirrors, headers) go through
/// `QUAYSIDE_POLICY`, the whole policy as JSON.
fn msi_keys() -> Vec<Key> {
    keys().into_iter().filter(|k| !matches!(k.field, Field::Pairs)).collect()
}

/// A WiX fragment the MSI includes: each property, when given, writes its value under
/// `HKLM\SOFTWARE\Policies\Quayside` at install and removes it at uninstall.
pub fn msi_fragment() -> String {
    let mut properties = String::from("    <Property Id=\"QUAYSIDE_POLICY\" Secure=\"yes\" />\n");
    let mut components = String::from(
        "      <Component Id=\"QuaysidePolicy_Json\" Guid=\"*\">\n        <Condition>QUAYSIDE_POLICY</Condition>\n        <RegistryValue Root=\"HKLM\" Key=\"SOFTWARE\\Policies\\Quayside\" Name=\"Policy\" Type=\"string\" Value=\"[QUAYSIDE_POLICY]\" KeyPath=\"yes\" />\n      </Component>\n",
    );
    let mut refs = String::from("      <ComponentRef Id=\"QuaysidePolicy_Json\" />\n");
    for k in msi_keys() {
        let prop = property(&k);
        let id = format!("QuaysidePolicy_{}", policy_name(&k));
        properties.push_str(&format!("    <Property Id=\"{prop}\" Secure=\"yes\" />\n"));
        // A setting written straight under Settings is locked; a feature's rule and switches are numbers.
        let (subkey, name) = match k.field {
            Field::Setting(_) => ("Settings".to_string(), k.json.trim_start_matches("settings.").to_string()),
            _ => (k.subkey.clone(), k.value.clone()),
        };
        let kind = match k.field {
            Field::Switch | Field::Number { .. } | Field::Rule | Field::Setting(Field::Switch | Field::Number { .. }) => "integer",
            _ => "string",
        };
        components.push_str(&format!(
            "      <Component Id=\"{id}\" Guid=\"*\">\n        <Condition>{prop}</Condition>\n        <RegistryValue Root=\"HKLM\" Key=\"SOFTWARE\\Policies\\Quayside\\{subkey}\" Name=\"{name}\" Type=\"{kind}\" Value=\"[{prop}]\" KeyPath=\"yes\" />\n      </Component>\n"
        ));
        refs.push_str(&format!("      <ComponentRef Id=\"{id}\" />\n"));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!-- Quayside's policy as MSI properties. Generated by src-tauri/src/org/it.rs; QUAYSIDE_GOLDEN=update rewrites it. -->\n<Wix xmlns=\"http://schemas.microsoft.com/wix/2006/wi\">\n  <Fragment>\n{properties}    <DirectoryRef Id=\"TARGETDIR\">\n{components}    </DirectoryRef>\n    <ComponentGroup Id=\"QuaysidePolicy\">\n{refs}    </ComponentGroup>\n  </Fragment>\n</Wix>\n"
    )
}

/// The MSI's properties, as a Markdown table.
pub fn msi_properties() -> String {
    let mut out =
        String::from("| Property | Key | Value |\n|---|---|---|\n| `QUAYSIDE_POLICY` | Every key | The whole policy as JSON, written as `Policy` |\n");
    for k in msi_keys() {
        let value = match k.field {
            Field::Switch | Field::Setting(Field::Switch) => "`1` or `0`".to_string(),
            Field::Rule => "`1` (on), `0` (off) or `2` (hidden)".to_string(),
            Field::Choice(items) | Field::Setting(&Field::Choice(items)) => items.iter().map(|i| format!("`{i}`")).collect::<Vec<_>>().join(", "),
            Field::Number { min, max, .. } | Field::Setting(&Field::Number { min, max, .. }) => format!("A number from {min} to {max}"),
            Field::Lines => "A list separated by commas".to_string(),
            _ => "Text".to_string(),
        };
        out.push_str(&format!("| `{}` | `{}` | {value} |\n", property(&k), k.json));
    }
    out
}

/// Every template, by the name it's written as.
pub fn all() -> Vec<(&'static str, String)> {
    vec![
        ("Quayside.admx", admx()),
        ("en-US/Quayside.adml", adml()),
        ("Quayside.mobileconfig", mobileconfig()),
        ("policy.json", linux_policy()),
        ("QuaysidePolicy.wxs", msi_fragment()),
        ("msi-properties.md", msi_properties()),
    ]
}

/// Writes every template into `folder`, returning the paths written.
pub fn write_all(folder: &Path) -> EngineResult<Vec<String>> {
    let mut written = Vec::new();
    for (name, text) in all() {
        let path: PathBuf = folder.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::persist::write_atomic(&path, text.as_bytes()).map_err(|e| EngineError::Io(format!("Quayside couldn't write {name}: {e}")))?;
        written.push(path.to_string_lossy().into_owned());
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/policy")
    }

    /// `QUAYSIDE_GOLDEN=update` writes the golden files again from what the generators write now,
    /// and the MSI's fragment the Windows build includes (`src-tauri/windows/QuaysidePolicy.wxs`).
    #[test]
    fn the_templates_match_the_golden_files() {
        let update = std::env::var("QUAYSIDE_GOLDEN").is_ok_and(|v| v == "update");
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("windows/QuaysidePolicy.wxs");
        let mut stale = Vec::new();
        for (name, text) in all() {
            let file = golden().join(name);
            if update {
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, &text).unwrap();
                continue;
            }
            let kept = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
            if kept != text {
                stale.push(name);
            }
        }
        if update {
            std::fs::write(&shipped, msi_fragment()).unwrap();
        } else if std::fs::read_to_string(&shipped).unwrap_or_default().replace("\r\n", "\n") != msi_fragment() {
            stale.push("windows/QuaysidePolicy.wxs");
        }
        assert!(stale.is_empty(), "templates differ from tests/golden/policy (QUAYSIDE_GOLDEN=update writes them): {stale:?}");
    }

    #[test]
    fn every_setting_has_a_field() {
        for name in crate::policy::SETTINGS {
            assert!(setting_field(name).is_some(), "{name} needs a field in it.rs");
        }
    }

    /// Group Policy's editor refuses a template whose ids hold anything but letters, digits and
    /// underscores, such as the hyphen in a choice like `pt-BR`.
    #[test]
    fn group_policy_ids_are_letters_digits_and_underscores() {
        let mut ids = Vec::new();
        for text in [admx(), adml()] {
            for (open, close) in
                [("$(string.", ")"), ("$(presentation.", ")"), ("<string id=\"", "\""), ("<policy name=\"", "\""), ("<presentation id=\"", "\"")]
            {
                for part in text.split(open).skip(1) {
                    ids.push(part.split(close).next().unwrap_or_default().to_string());
                }
            }
        }
        let bad: Vec<&String> = ids.iter().filter(|id| id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).collect();
        assert!(bad.is_empty(), "ids Group Policy can't read: {bad:?}");
        assert!(ids.iter().any(|id| id == "settings_language_pt_BR"), "the language choices are among them");
    }

    /// The Linux file and the macOS profile read back as a policy with every key and nothing skipped.
    #[test]
    fn every_key_a_template_writes_reads_back() {
        let policy = crate::policy::from_value("policy.json", example());
        let view = policy.view();
        assert!(view.unknown.is_empty() && view.issues.is_empty(), "{:?} {:?}", view.unknown, view.issues);
        assert_eq!(view.entries.len(), keys().len(), "one entry per key");
        let profile = mobileconfig();
        assert!(profile.contains("<key>registries</key>") && profile.contains("<string>dev.quayside.app</string>"));
    }

    /// What Group Policy writes for each kind of control reads back as the key it's for.
    #[test]
    fn group_policys_registry_values_read_back_as_their_keys() {
        use crate::policy::{RegKey, RegValue};
        let sub = |name: &str, values: Vec<(&str, RegValue)>| {
            (name.to_string(), RegKey { values: values.into_iter().map(|(n, v)| (n.to_string(), v)).collect(), keys: vec![] })
        };
        let key = RegKey {
            values: vec![],
            keys: vec![
                sub("Features", vec![("org-reporting", RegValue::Dword(1))]),
                sub("Updates", vec![("Channel", RegValue::Sz("stable".into()))]),
                sub(
                    "Registries",
                    vec![
                        ("Allow", RegValue::MultiSz(vec!["mcr.microsoft.com".into(), "ghcr.io/contoso".into()])),
                        ("RequireSigned", RegValue::MultiSz(vec!["*".into()])),
                    ],
                ),
                sub(
                    "Reporting",
                    vec![
                        ("Endpoint", RegValue::Sz("https://collector.contoso.com".into())),
                        ("Interval", RegValue::Dword(30)),
                        ("IncludeNames", RegValue::Dword(0)),
                    ],
                ),
                (
                    "Settings".into(),
                    RegKey { values: vec![], keys: vec![sub("theme", vec![("Value", RegValue::Sz("dark".into())), ("Locked", RegValue::Dword(1))])] },
                ),
            ],
        };
        let (value, problem) = crate::policy::from_registry(&key);
        assert_eq!(problem, None);
        let policy = crate::policy::from_value("HKLM", value);
        let view = policy.view();
        assert!(view.unknown.is_empty() && view.issues.is_empty(), "{:?} {:?}", view.unknown, view.issues);
        assert_eq!(policy.rule("org-reporting").map(|r| r.0), Some(crate::policy::Rule::On));
        assert_eq!(policy.text("reporting.endpoint").map(|t| t.0), Some("https://collector.contoso.com"));
        assert!(matches!(crate::org::signed::requirement(&policy).map(|r| r.0), Some(crate::org::signed::Requirement::Signers(s)) if s.len() == 1));
        assert!(admx().contains("<multiText id=\"Value\" valueName=\"RequireSigned\""));
    }

    #[test]
    fn msi_properties_name_their_keys() {
        let keys = msi_keys();
        let find = |json: &str| property(keys.iter().find(|k| k.json == json).unwrap());
        assert_eq!(find("updates.channel"), "QUAYSIDE_UPDATES_CHANNEL");
        assert_eq!(find("features.org-reporting"), "QUAYSIDE_FEATURE_ORG_REPORTING");
        assert_eq!(find("ai.allowedProviders"), "QUAYSIDE_AI_ALLOWED_PROVIDERS");
        assert_eq!(find("settings.textScale"), "QUAYSIDE_SETTING_TEXT_SCALE");
        let fragment = msi_fragment();
        let mut ids: Vec<&str> = fragment.lines().filter_map(|l| l.trim().strip_prefix("<Property Id=\"")).map(|l| l.split('"').next().unwrap()).collect();
        let total = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), total, "every property is unique");
        assert!(
            ids.iter().all(|i| i.len() <= 72 && i.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')),
            "MSI public properties are upper case"
        );
    }
}
