//! `quayside energy`: what the engines and the active engine's busiest containers cost in watts,
//! as Energy estimates sees them. A Labs feature: while it's off, the command says how to turn it
//! on and exits with code 6.

use serde_json::Value;

use crate::{
    cli::{BoxFuture, Cell, Command, Ctx, Failure, Method, Parsed, Request, Tone, exit},
    features::FeatureId,
};

pub const COMMAND: Command = Command {
    name: "energy",
    summary: "Estimate the power engines and containers use",
    order: 49,
    run: Some(run),
    methods: &[Method { name: "energy.read", handler: read }],
    examples: &[
        ("quayside energy", "Each engine's processes and the busiest containers, in watts"),
        ("quayside energy --json", "The same, with where the power comes from and how it's measured"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, _: &Parsed) -> Result<i32, Failure> {
    let answer = ctx.call("energy.read", Value::Null)?;
    if ctx.json {
        ctx.out.json(&answer);
        return Ok(exit::OK);
    }
    let engines = answer["engines"].as_array().cloned().unwrap_or_default();
    if engines.is_empty() {
        ctx.out.say("No engine's processes are running on this computer.");
    } else {
        let rows: Vec<Vec<Cell>> = engines
            .iter()
            .map(|e| {
                let what = e["processes"].as_str().unwrap_or_default().to_string();
                let note = match &e["busyWhileIdle"] {
                    Value::Null => Cell::from(""),
                    busy => Cell::lamp(Tone::Warn, format!("Busy with no container running for {} min", busy["minutes"].as_u64().unwrap_or(0))),
                };
                vec![Cell::from(what), Cell::from(cpus(e["cpus"].as_f64())), Cell::from(watts(e["watts"].as_f64(), e["measured"] == true)), note]
            })
            .collect();
        ctx.out.table(&["PROCESSES", "CPU", "POWER", ""], &rows, Some(0));
    }
    if let Some(containers) = answer["containers"].as_array().filter(|c| !c.is_empty()) {
        let rows: Vec<Vec<Cell>> = containers
            .iter()
            .map(|c| {
                vec![
                    Cell::from(c["name"].as_str().unwrap_or_default()),
                    Cell::from(format!("{:.1}%", c["cpuPercent"].as_f64().unwrap_or(0.0))),
                    Cell::from(watts(c["watts"].as_f64(), false)),
                ]
            })
            .collect();
        ctx.out.say("");
        ctx.out.table(&["CONTAINER", "CPU", "POWER"], &rows, Some(0));
    } else if let Some(why) = answer["containers"].as_str() {
        ctx.out.say(why);
    }
    if ctx.out.tty {
        ctx.out.say(format!("\n{}", source(&answer)));
    }
    Ok(exit::OK)
}

/// "6% of a CPU", "1.3 CPUs".
fn cpus(value: Option<f64>) -> String {
    match value {
        Some(n) if n < 1.0 => format!("{:.0}% of a CPU", n * 100.0),
        Some(n) => format!("{n:.1} CPUs"),
        None => "-".into(),
    }
}

/// "about 0.9 W", "1.2 W measured".
fn watts(value: Option<f64>, measured: bool) -> String {
    match value {
        Some(w) if measured => format!("{w:.2} W measured"),
        Some(w) if w < 0.01 => "under 0.01 W".into(),
        Some(w) if w < 10.0 => format!("about {w:.2} W"),
        Some(w) => format!("about {w:.0} W"),
        None => "-".into(),
    }
}

/// Where the figures come from, in a sentence.
fn source(answer: &Value) -> String {
    let rated = answer["device"]["ratedW"].as_f64().unwrap_or(0.0);
    let kind = if answer["device"]["class"] == "laptop" { "laptop" } else { "desktop" };
    match answer["source"].as_str() {
        Some("process") => "Engines' figures are macOS's own energy counts; containers' are estimates from their CPU time.".into(),
        Some("rapl") => format!("Estimates from CPU time, with the processor's power ({rated:.0} W) measured by its energy counter."),
        Some("battery") => format!("Estimates from CPU time, with the processor's power ({rated:.0} W) measured from the battery's discharge."),
        _ => format!("Estimates from CPU time and a {rated:.0} W {kind} processor."),
    }
}

fn read(req: Request) -> BoxFuture<Result<Value, Failure>> {
    Box::pin(async move {
        if !crate::energy::enabled() {
            return Err(Failure::new("featureOff", crate::features::refusal(FeatureId::Energy)).with_hint("Run quayside features on energy to turn it on."));
        }
        let backend = match req.state().active() {
            Some(active) => req.state().backend_for(active.kind).ok(),
            None => None,
        };
        Ok(crate::energy::report(backend.as_ref()).await?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_read_as_estimates() {
        assert_eq!(cpus(Some(0.06)), "6% of a CPU");
        assert_eq!(cpus(Some(1.25)), "1.2 CPUs");
        assert_eq!(watts(Some(0.875), false), "about 0.88 W");
        assert_eq!(watts(Some(0.004), false), "under 0.01 W");
        assert_eq!(watts(Some(1.2), true), "1.20 W measured");
        assert_eq!(
            source(&serde_json::json!({ "device": { "ratedW": 28.0, "class": "laptop" }, "source": "model" })),
            "Estimates from CPU time and a 28 W laptop processor."
        );
    }
}
