//! `quayside networks`: the engine's networks with their subnets, and `networks create`, which
//! takes what the New Network dialog takes. `--subnet free` picks a subnet clear of the engine's
//! networks and this computer's routes, VPNs included, as Suggest a Free Subnet does.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{
    cli::{Arg, BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, exit},
    engine::networks::NetworkSpec,
    subnets::cidr::Family,
    telemetry::Caller,
};

const DRIVERS: &[&str] = &["bridge", "macvlan", "ipvlan", "overlay"];

const LIST: Command = Command {
    name: "list",
    summary: "List the engine's networks with their subnets",
    run: Some(list),
    examples: &[("quayside networks", "Each network with its driver and subnets")],
    ..Command::EMPTY
};

const CREATE: Command = Command {
    name: "create",
    summary: "Create a network with the options the New Network dialog takes",
    args: &[
        Arg::positional("name", "The network's name"),
        Arg::value("driver", Some('d'), "<driver>", "bridge (the default), macvlan, ipvlan or overlay").complete(crate::cli::Complete::Choices(DRIVERS)),
        Arg::value("subnet", None, "<cidr>", "Its IPv4 subnet, like 172.20.0.0/24, or free for one nothing here uses"),
        Arg::value("gateway", None, "<ip>", "The subnet's gateway"),
        Arg::value("ip-range", None, "<cidr>", "The part of the subnet containers get addresses from"),
        Arg::flag("ipv6", None, "Give it IPv6 addresses too"),
        Arg::value("ipv6-subnet", None, "<cidr>", "Its IPv6 subnet, or free for one nothing here uses"),
        Arg::value("dns", None, "<ip>", "A DNS server for its containers; give it up to 3 times"),
        Arg::flag("internal", None, "Keep its containers off the internet and this computer's network"),
        Arg::flag("attachable", None, "Let containers outside Docker Swarm join it"),
        Arg::value("label", Some('l'), "<key=value>", "A label; give it once for each"),
        Arg::value("parent", None, "<interface>", "The interface a macvlan or ipvlan network sits on"),
    ],
    run: Some(create),
    examples: &[
        ("quayside networks create backend", "A bridge network, with a subnet the engine picks"),
        ("quayside networks create backend --subnet free --internal", "An internal network on a subnet clear of your VPN's routes"),
        ("quayside networks create lan -d macvlan --subnet 192.168.1.0/24 --gateway 192.168.1.1 --parent eth0", "Containers with addresses on your network"),
    ],
    ..Command::EMPTY
};

pub const COMMAND: Command = Command {
    name: "networks",
    summary: "List networks, and create one with a subnet, IPv6, DNS and labels",
    order: 45,
    subcommands: &[LIST, CREATE],
    default: Some("list"),
    methods: &[Method { name: "networks.list", handler: networks }, Method { name: "networks.create", handler: create_one }],
    examples: &[
        ("quayside networks", "Each network with its driver and subnets"),
        ("quayside networks create backend --subnet free", "A network on a free subnet"),
    ],
    ..Command::EMPTY
};

fn list(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("networks.list", json!({}))?;
    let mut list = answer.as_array().cloned().unwrap_or_default();
    list.sort_by_key(|n| (n["builtin"] == true, n["name"].as_str().unwrap_or_default().to_ascii_lowercase()));
    if ctx.json {
        ctx.out.json(&Value::Array(list));
        return Ok(exit::OK);
    }
    let rows: Vec<Vec<Cell>> = list
        .iter()
        .map(|n| {
            let subnets: Vec<&str> = n["subnets"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let mut notes = Vec::new();
            for (key, word) in [("internal", "internal"), ("ipv6", "IPv6"), ("builtin", "the engine's own")] {
                if n[key] == true {
                    notes.push(word);
                }
            }
            vec![
                Cell::from(n["name"].as_str().unwrap_or_default()),
                Cell::from(n["driver"].as_str().unwrap_or_default()),
                Cell::from(subnets.join(", ")),
                Cell::from(notes.join(", ")),
            ]
        })
        .collect();
    ctx.out.table(&["NAME", "DRIVER", "SUBNETS", "NOTES"], &rows, Some(2));
    Ok(exit::OK)
}

/// The spec the New Network dialog would send, from the options. The app checks every field again.
pub fn spec(parsed: &Parsed) -> Result<Value, Failure> {
    let labels = parsed
        .values("label")
        .into_iter()
        .map(|pair| match pair.split_once('=') {
            Some((key, value)) if !key.trim().is_empty() => Ok(json!({ "key": key.trim(), "value": value })),
            _ => Err(Failure::usage(format!("A label is key=value, not {}.", pair.chars().filter(|c| !c.is_control()).take(60).collect::<String>()))),
        })
        .collect::<Result<Vec<Value>, Failure>>()?;
    let dns = parsed.values("dns");
    if dns.len() > crate::engine::networks::MAX_DNS {
        return Err(Failure::usage(format!("Containers read at most {} DNS servers.", crate::engine::networks::MAX_DNS)));
    }
    let ipv6 = parsed.flag("ipv6") || parsed.value("ipv6-subnet").is_some();
    let spec = json!({
        "name": parsed.required("name"),
        "driver": parsed.value("driver").unwrap_or("bridge"),
        "subnet": parsed.value("subnet"),
        "gateway": parsed.value("gateway"),
        "ipRange": parsed.value("ip-range"),
        "ipv6": ipv6,
        "ipv6Subnet": parsed.value("ipv6-subnet"),
        "dns": dns,
        "internal": parsed.flag("internal"),
        "attachable": parsed.flag("attachable"),
        "labels": labels,
        "parent": parsed.value("parent"),
    });
    // The app reads this exactly, refusing fields it doesn't know.
    serde_json::from_value::<NetworkSpec>(spec.clone()).map_err(|e| Failure::usage(format!("Quayside can't make that network: {e}")))?;
    Ok(spec)
}

fn create(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("networks.create", json!({ "spec": spec(parsed)? }))?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let subnets: Vec<&str> = [answer["subnet"].as_str(), answer["ipv6Subnet"].as_str()].into_iter().flatten().collect();
    let on = if subnets.is_empty() { String::new() } else { format!(" on {}", subnets.join(" and ")) };
    ctx.out.say(format!("Made the {} network {}{on}.", answer["driver"].as_str().unwrap_or("bridge"), answer["name"].as_str().unwrap_or_default()));
    if let Some(chosen) = answer["chose"].as_str() {
        ctx.out.tell(chosen);
    }
    Ok(exit::OK)
}

fn networks(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let (engine, _) = req.engine().await?;
        let list = crate::commands::networks_list(req.state(), engine, Caller::current()).await?;
        // Their subnets, as Suggest a Free Subnet reads them; a list without them is still a list.
        let space = crate::subnets::network_space(req.state(), engine, Caller::current()).await.ok();
        let mut subnets: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for used in space.iter().flat_map(|s| &s.used).filter(|u| u.source == crate::subnets::Source::Network) {
            subnets.entry(used.name.clone()).or_default().push(used.prefix.clone());
        }
        let list: Vec<Value> = list
            .into_iter()
            .map(|n| {
                let mut value = serde_json::to_value(&n).unwrap_or_default();
                value["subnets"] = json!(subnets.get(&n.name).cloned().unwrap_or_default());
                value
            })
            .collect();
        Ok(Value::Array(list))
    })
}

/// Creates the network, picking a free subnet first for `free`, as Suggest a Free Subnet does.
fn create_one(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        let mut spec: NetworkSpec =
            serde_json::from_value(req.params["spec"].clone()).map_err(|e| Failure::usage(format!("Quayside can't make that network: {e}")))?;
        let (engine, _) = req.engine().await?;
        let mut chose = Vec::new();
        for (family, field) in [(Family::Ipv4, &mut spec.subnet), (Family::Ipv6, &mut spec.ipv6_subnet)] {
            if field.as_deref().is_some_and(|s| s.trim().eq_ignore_ascii_case("free")) {
                let suggestion = crate::subnets::network_suggest_subnet(req.state(), engine, family, None, Caller::current()).await?;
                let clear = match suggestion.vpns.as_slice() {
                    [] => format!("clear of {} networks and {} routes", suggestion.networks, suggestion.routes),
                    vpns => format!("clear of {} networks and {} routes, {}'s among them", suggestion.networks, suggestion.routes, vpns.join(" and ")),
                };
                chose.push(format!("{} is free: it's {clear}.", suggestion.subnet));
                *field = Some(suggestion.subnet);
            }
        }
        let id = crate::subnets::network_create(req.state(), engine, spec.clone(), Caller::current()).await?;
        Ok(json!({
            "id": id, "name": spec.name, "driver": spec.driver, "subnet": spec.subnet, "ipv6Subnet": spec.ipv6_subnet,
            "engine": engine, "chose": if chose.is_empty() { Value::Null } else { json!(chose.join(" ")) },
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::args;

    fn parsed(line: &str) -> Result<Parsed, Failure> {
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        args::parse(&CREATE, "networks create", &words)
    }

    #[test]
    fn the_options_make_the_dialogs_spec() {
        let made =
            spec(&parsed("backend --subnet free --gateway 172.20.0.1 --dns 1.1.1.1 --dns 9.9.9.9 -l team=web -l tier=back --internal").unwrap()).unwrap();
        assert_eq!(made["name"], "backend");
        assert_eq!(made["driver"], "bridge");
        assert_eq!(made["subnet"], "free");
        assert_eq!(made["dns"], json!(["1.1.1.1", "9.9.9.9"]));
        assert_eq!(made["labels"], json!([{ "key": "team", "value": "web" }, { "key": "tier", "value": "back" }]));
        assert_eq!((made["internal"].as_bool(), made["ipv6"].as_bool()), (Some(true), Some(false)));
        assert_eq!(spec(&parsed("v6 --ipv6-subnet fd00:1::/64").unwrap()).unwrap()["ipv6"], true, "an IPv6 subnet turns IPv6 on");
        assert_eq!(spec(&parsed("x -l nokey").unwrap()).unwrap_err().message, "A label is key=value, not nokey.");
        assert_eq!(spec(&parsed("x --dns 1.1.1.1 --dns 1.0.0.1 --dns 8.8.8.8 --dns 8.8.4.4").unwrap()).unwrap_err().exit_code(), 2);
        assert_eq!(parsed("x -d vxlan").unwrap_err().message, "--driver is one of bridge, macvlan, ipvlan or overlay, not vxlan.");
    }
}
