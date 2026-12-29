//! Windows containers' tools: how far setup has come on this PC, and whether a Windows image runs
//! here and with which isolation. A Labs feature's tools, listed only while `windows-containers`
//! is on.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Consent, Ctx, Spec, Stop, approve_registry_read, image_reference};
use crate::engine::{
    ObjectType,
    model::EngineKind,
    windows::{
        host::{self, FeatureState},
        images::{self, Fit, ImageOs},
        setup,
    },
};

/// Setup's verdict, this PC's Windows, each step and what Set Up would change.
pub(super) async fn engine() -> Result<Value, Stop> {
    let s = setup::status(false).await?;
    Ok(json!({
        "verdict": s.verdict,
        "windows": { "name": s.host.product, "build": s.host.version(), "arch": s.host.arch },
        "isolation": { "process": s.process, "hyperv": s.hyperv },
        "steps": s.steps.iter().map(|step| json!({ "step": step.title, "state": step.lamp, "result": step.result })).collect::<Vec<_>>(),
        "setUpChanges": s.changes.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
        "engine": { "service": s.engine.service, "pipe": s.engine.pipe, "installed": s.engine.installed, "pinned": s.engine.pinned },
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ImageArgs {
    image: String,
}

/// How the best of an image's platforms runs here, in a sentence an agent can pass on.
pub fn verdict(reads: &[ImageOs], hyperv_on: bool) -> String {
    let best = reads.iter().map(|r| r.fit).min_by_key(|fit| match fit {
        Fit::Process => 0,
        Fit::Hyperv => 1,
        Fit::No => 2,
    });
    match best {
        Some(Fit::Process) => "It runs here with process isolation.".into(),
        Some(Fit::Hyperv) if hyperv_on => "It runs here with Hyper-V isolation only. Choose Hyper-V isolation when running it.".into(),
        Some(Fit::Hyperv) => "It runs here only with Hyper-V isolation, and Hyper-V is off. Turn it on from Windows containers' setup in Quayside.".into(),
        Some(Fit::No) | None if reads.iter().all(|r| !r.os.eq_ignore_ascii_case("windows")) => {
            "It isn't a Windows image. Run it on one of the Linux engines.".into()
        }
        Some(Fit::No) | None => "It doesn't run on this PC.".into(),
    }
}

/// From the engine's own copy when Windows containers are in use and have it, else from its
/// registry, asking first for a registry that isn't public and none of the engine's images come from.
pub(super) async fn check_image(ctx: &Ctx, spec: &Spec, a: ImageArgs, consent: &mut Option<Consent>) -> Result<Value, Stop> {
    let reference = image_reference(&a.image).map_err(Stop::Invalid)?;
    let facts = host::facts();
    let hyperv_on = host::probe(false).await.is_ok_and(|p| p.hyperv == FeatureState::On);
    let here = json!({ "windows": facts.product, "build": facts.version(), "arch": facts.arch, "hyperv": hyperv_on });
    let local = match ctx.host.backend() {
        Ok(backend) if backend.kind == EngineKind::WindowsContainers => backend.inspect(ObjectType::Image, &reference).await.ok(),
        _ => None,
    };
    let (from, reads) = match local {
        Some(found) => {
            let text = |key: &str| found.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
            let read = images::image_os(&facts, &text("Os"), Some(text("OsVersion").as_str()).filter(|v| !v.is_empty()), Some(text("Architecture").as_str()));
            ("engine", vec![read])
        }
        None => {
            approve_registry_read(ctx, spec, &reference, consent).await?;
            let platforms = crate::layers::oci::platforms_os(&reference).await?;
            let reads = platforms.iter().map(|p| images::image_os(&facts, &p.os, p.os_version.as_deref(), Some(p.architecture.as_str()))).collect();
            ("registry", reads)
        }
    };
    Ok(json!({ "image": reference, "from": from, "here": here, "runs": verdict(&reads, hyperv_on), "platforms": reads }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::windows::host::HostFacts;

    #[test]
    fn the_verdict_names_the_best_way_an_image_runs() {
        let host = HostFacts { product: "Windows 11 Pro".into(), build: 26100, arch: "x64".into(), ..Default::default() };
        let read = |os: &str, version: &str| images::image_os(&host, os, Some(version), Some("amd64"));
        let ltsc2019 = read("windows", "10.0.17763.6893");
        let ltsc2025 = read("windows", "10.0.26100.4652");
        assert_eq!(verdict(&[ltsc2019.clone(), ltsc2025], false), "It runs here with process isolation.");
        assert!(verdict(std::slice::from_ref(&ltsc2019), false).contains("Hyper-V is off"));
        assert!(verdict(&[ltsc2019], true).starts_with("It runs here with Hyper-V isolation only"));
        assert_eq!(verdict(&[read("linux", "")], true), "It isn't a Windows image. Run it on one of the Linux engines.");
        assert_eq!(verdict(&[read("windows", "10.0.28000.1")], true), "It doesn't run on this PC.");
    }
}
