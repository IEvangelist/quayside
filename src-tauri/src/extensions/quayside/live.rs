//! Live: an extension image built from `samples/extension-hello` installs on every engine. Its
//! files are copied out of a created, never started, container; it's served; and removing it
//! deletes its files and its image.
//!
//! ```text
//! cargo test --lib -- --ignored install_from_an_image --test-threads=1
//! ```

use std::path::Path;

use tokio_util::sync::CancellationToken;

use super::{install, registry, server};
use crate::{
    engine::{Backend, ObjectType},
    layers::updates::trust::Verdict,
    live::{ALPINE, ensure_image, temp_dir},
};

crate::live::on_every_engine!(install_from_an_image);

fn copy_sample(to: &Path) {
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("samples").join("extension-hello");
    for entry in std::fs::read_dir(&sample).unwrap().flatten() {
        if entry.path().is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

async fn install_from_an_image(b: Backend) {
    let tag: &str = &format!("{}/qext-hello:1", crate::live::name());
    ensure_image(&b, ALPINE).await;
    let dir = temp_dir("qext-image");
    let context = dir.join("context");
    std::fs::create_dir_all(context.join("extension")).unwrap();
    copy_sample(&context.join("extension"));
    std::fs::write(context.join("Dockerfile"), format!("FROM {ALPINE}\nLABEL dev.quayside.extension=/extension\nCOPY extension /extension\n")).unwrap();
    let spec = crate::engine::build::BuildSpec { context: context.display().to_string(), tags: vec![tag.into()], ..Default::default() };
    crate::builds::run(&b, &dir.join("builds"), "qext-live", &spec, CancellationToken::new(), |_| {}).await.unwrap();

    let data = dir.join("data");
    let mut lines = Vec::new();
    let token = CancellationToken::new();
    let prepared = install::prepare_image(&b, &data, tag, &token, &mut |l| lines.push(l)).await.unwrap();
    eprintln!("{}", lines.join("\n"));
    assert!(prepared.problems.is_empty(), "{:?}", prepared.problems);
    let review = prepared.review.expect("a review");
    assert_eq!(review.manifest.id, "hello");
    let signature = review.signature.expect("what's known about its signature");
    assert_eq!(signature.verdict, Verdict::NotChecked, "built here: nothing to verify");
    assert!(lines.iter().any(|l| l.starts_with(&format!("Using {tag} as it is"))), "{lines:?}");

    // An organization that requires signed images holds extensions to it too, and this one has no
    // signature in a registry: WSL Containers lists no registry digest for a build, and the
    // containerd image store lists one cosign finds nothing at.
    {
        let _policy = crate::policy::testing::value(serde_json::json!({ "registries": { "requireSigned": true } }));
        let refused = install::prepare_image(&b, &data, tag, &token, &mut |_| {}).await.unwrap_err();
        assert!(matches!(&refused, crate::engine::error::EngineError::Blocked(m) if m.contains("registries.requireSigned")), "{refused:?}");
    }

    let no_docker = || Err(crate::engine::error::EngineError::Unsupported("no backend".into()));
    let installed = install::commit(&data, "hello", no_docker, &token, &mut |_| {}).await.unwrap();
    assert!(!installed.dev() && installed.root(&data).join("index.html").is_file());
    let page = server::answer(&data, "hello.localhost:1", true, "/");
    assert_eq!(page.status(), hyper::StatusCode::OK);

    install::remove(&data, "hello", no_docker, Some(&b), &mut |_| {}).await.unwrap();
    assert!(registry::find(&data, "hello").is_none());
    assert!(!registry::files(&data, "hello").exists());
    assert!(b.inspect(ObjectType::Image, tag).await.is_err(), "removing it removes its image");
    let _ = std::fs::remove_dir_all(&dir);
}
