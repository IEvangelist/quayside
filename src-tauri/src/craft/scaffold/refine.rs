//! Refine with AI for Containerize a Folder: the model answers with edit blocks, each after a
//! `File:` line, and Quayside makes them on the drafts, not on disk. The result is the drafts as
//! they'd be, each with its diff and Quayside's own checks of the new Dockerfile, for the user to
//! use or leave; nothing is written until Write Files.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{COMPOSE_FILES, DOCKERFILES, FileState, MAX_FILE_BYTES, Review};
use crate::{
    ai::fix::{self, DiffLine},
    craft::{context, dockerfile, rules},
    engine::{
        compose,
        error::{EngineError, EngineResult},
    },
};

/// A drafted file as the page holds it.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DraftFile {
    pub name: String,
    pub text: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RefinedFile {
    pub name: String,
    pub text: String,
    /// What the answer changes in the draft.
    pub diff: Vec<DiffLine>,
    /// The file in the folder, as Write Files sees it with this text: whether it's there, its
    /// fingerprint, and how this text changes it.
    pub state: FileState,
    pub current: Option<String>,
    pub replaces: Vec<DiffLine>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Refinement {
    /// The drafts the answer changes, as they'd be.
    pub files: Vec<RefinedFile>,
    /// Changes Quayside couldn't make, each with why.
    pub skipped: Vec<String>,
    /// What Quayside's checks find in the Dockerfile with the changes made.
    pub problems: usize,
    pub warnings: usize,
    /// That Dockerfile as the workbench shows it.
    pub review: Option<Review>,
}

/// Checks drafts the window sends: the three files Containerize a Folder writes, as text of a sane size.
pub fn checked(drafts: &[DraftFile]) -> EngineResult<()> {
    if drafts.is_empty() || drafts.len() > 3 {
        return Err(EngineError::InvalidInput("Refine with AI works on the drafted files.".into()));
    }
    for d in drafts {
        let name = d.name.as_str();
        if !(DOCKERFILES.contains(&name) || COMPOSE_FILES.contains(&name) || name == ".dockerignore") || d.text.len() > MAX_FILE_BYTES || d.text.contains('\0')
        {
            return Err(EngineError::InvalidInput(format!("{name} isn't one of the drafted files.")));
        }
    }
    Ok(())
}

/// The drafted Dockerfile as the workbench shows it, in the folder as it would be with the
/// drafted `.dockerignore`.
pub fn review_draft(folder: &Path, drafts: &[DraftFile]) -> Option<Review> {
    let dockerfile_draft = drafts.iter().find(|d| DOCKERFILES.contains(&d.name.as_str()))?;
    let mut ctx = context::gather(folder, &folder.join(&dockerfile_draft.name));
    if let Some(ignore) = drafts.iter().find(|d| d.name == ".dockerignore") {
        ctx = ctx.with_ignore(&ignore.text, &folder.join(".dockerignore"));
    }
    Some(super::review(&dockerfile_draft.text, &ctx))
}

/// Quayside's checks of a drafted Dockerfile, in the folder as it would be with the drafted `.dockerignore`.
pub fn check_draft(folder: &Path, drafts: &[DraftFile]) -> Vec<rules::Finding> {
    review_draft(folder, drafts).map(|r| r.findings).unwrap_or_default()
}

/// Which draft a name in the answer means: `./Dockerfile`, `compose.yml` and `dockerignore` all count.
fn owner<'a>(name: &str, drafts: &'a [DraftFile]) -> Option<&'a DraftFile> {
    let n = name.trim().trim_start_matches("./").to_ascii_lowercase();
    drafts.iter().find(|d| d.name.to_ascii_lowercase() == n).or_else(|| {
        drafts.iter().find(|d| {
            let dn = d.name.to_ascii_lowercase();
            (n.contains("ignore") && dn == ".dockerignore")
                || (n.contains("compose") && dn.contains("compose"))
                || ((n.contains("dockerfile") || n.contains("containerfile")) && DOCKERFILES.iter().any(|f| f.to_ascii_lowercase() == dn))
        })
    })
}

/// The answer's prose, and its edit blocks made on `current`: the drafts with earlier answers'
/// changes, so a follow-up builds on them. Each block is made on its own, on the file it names or
/// else on the one draft it matches, so one bad block doesn't sink the rest. The refinement says
/// how the drafts now differ from `sent`, the drafts as the page sent them, so it holds every
/// answer's changes so far; the drafts come back too, for the next answer to build on.
pub fn refine(folder: &Path, sent: &[DraftFile], current: &[DraftFile], answer: &str) -> (String, Option<(Refinement, Vec<DraftFile>)>) {
    let (prose, blocks) = fix::split_answer_files(answer);
    if blocks.is_empty() {
        return (prose, None);
    }
    let mut skipped = Vec::new();
    let mut next: Vec<DraftFile> = current.to_vec();
    let total = blocks.len();
    for (n, (named, edit)) in blocks.into_iter().enumerate() {
        let which = if total > 1 { format!("Change {} of {total}", n + 1) } else { "The change".to_string() };
        let edits = std::slice::from_ref(&edit);
        let make = |d: &DraftFile| fix::apply_edits_in(&d.text, edits, &d.name, !COMPOSE_FILES.contains(&d.name.as_str())).ok();
        let named_draft = named.as_deref().and_then(|name| owner(name, &next)).map(|d| d.name.clone());
        let placed =
            named_draft.as_ref().and_then(|name| next.iter().find(|d| &d.name == name).and_then(|d| make(d).map(|t| (name.clone(), t)))).or_else(|| {
                let fits: Vec<(String, String)> =
                    next.iter().filter(|d| Some(&d.name) != named_draft.as_ref()).filter_map(|d| make(d).map(|t| (d.name.clone(), t))).collect();
                if fits.len() == 1 { fits.into_iter().next() } else { None }
            });
        match placed {
            Some((name, text)) => {
                if let Some(d) = next.iter_mut().find(|d| d.name == name) {
                    d.text = text;
                }
            }
            None => skipped.push(format!("{which} doesn't match {} as drafted.", named_draft.as_deref().unwrap_or("any of the files"))),
        }
    }
    for (before, changed) in current.iter().zip(next.iter_mut()) {
        if !changed.text.ends_with('\n') {
            changed.text.push('\n');
        }
        if changed.text == before.text {
            continue;
        }
        let name = before.name.as_str();
        let broken = if changed.text.len() > MAX_FILE_BYTES {
            Some("the changes make it too large.".to_string())
        } else if COMPOSE_FILES.contains(&name) {
            compose::parse_lenient(&changed.text, &folder.join(name), folder, &compose::variables(folder))
                .err()
                .map(|e| format!("with the changes it no longer reads as a compose file ({e})."))
        } else if DOCKERFILES.contains(&name) && dockerfile::parse(&changed.text).stages.is_empty() {
            Some("with the changes it has no FROM line.".to_string())
        } else {
            None
        };
        if let Some(why) = broken {
            skipped.push(format!("{name}: {why}"));
            changed.text = before.text.clone();
        }
    }
    let mut files = Vec::new();
    for (draft, now) in sent.iter().zip(next.iter()).filter(|(draft, now)| draft.text != now.text) {
        let on_disk = super::proposed(folder, &draft.name, now.text.clone());
        files.push(RefinedFile {
            name: draft.name.clone(),
            diff: fix::diff(&draft.text, &now.text, 3),
            text: now.text.clone(),
            state: on_disk.state,
            current: on_disk.current,
            replaces: on_disk.diff,
        });
    }
    let review = review_draft(folder, &next);
    let count = |s: rules::Severity| review.iter().flat_map(|r| &r.findings).filter(|f| f.severity == s).count();
    let refinement = Refinement { files, skipped, problems: count(rules::Severity::Problem), warnings: count(rules::Severity::Warning), review };
    (prose, Some((refinement, next)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drafts() -> Vec<DraftFile> {
        vec![
            DraftFile { name: "Dockerfile".into(), text: "FROM node:26-slim\nWORKDIR /app\nCOPY . .\nUSER node\nCMD [\"node\", \"server.js\"]\n".into() },
            DraftFile { name: ".dockerignore".into(), text: ".git\n**/node_modules\n".into() },
            DraftFile { name: "compose.yaml".into(), text: "services:\n  web:\n    build: .\n".into() },
        ]
    }

    #[test]
    fn makes_each_block_on_the_draft_it_names_or_the_one_it_matches() {
        let folder = std::env::temp_dir();
        let answer = "The app reads uploads from /data, so make it writable.\n\n**File:** `Dockerfile`\n<<<<<<< FIND\nUSER node\n=======\nRUN mkdir -p /data && chown node:node /data\nUSER node\n>>>>>>> REPLACE\n\nFile: dockerignore\n<<<<<<< FIND\n**/node_modules\n=======\n**/node_modules\ncoverage\n>>>>>>> REPLACE\n\n<<<<<<< FIND\n    build: .\n=======\n    build: .\n    environment:\n      - UPLOADS=/data\n>>>>>>> REPLACE\n";
        let (prose, refined) = refine(&folder, &drafts(), &drafts(), answer);
        assert_eq!(prose, "The app reads uploads from /data, so make it writable.");
        let (refined, next) = refined.unwrap();
        assert_eq!(next.iter().map(|d| d.text.as_str()).collect::<Vec<_>>(), refined.files.iter().map(|f| f.text.as_str()).collect::<Vec<_>>());
        assert!(refined.skipped.is_empty(), "{:?}", refined.skipped);
        let names: Vec<&str> = refined.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Dockerfile", ".dockerignore", "compose.yaml"], "the last block sits under File: dockerignore but only matches compose.yaml");
        assert!(refined.files[0].text.contains("chown node:node /data"));
        assert!(refined.files[2].text.contains("UPLOADS=/data"));
        assert!(refined.files[0].diff.iter().any(|l| l.kind == fix::DiffKind::Add));
    }

    #[test]
    fn a_change_that_breaks_a_file_or_matches_nothing_is_left_out_and_named() {
        let folder = std::env::temp_dir();
        let answer = "<<<<<<< FIND\nCMD [\"node\", \"server.js\"]\n=======\nCMD [\"node\", \"--enable-source-maps\", \"server.js\"]\n>>>>>>> REPLACE\n\nFile: compose.yaml\n<<<<<<< FIND\n    build: .\n=======\n    build: [\n>>>>>>> REPLACE\n\nFile: Dockerfile\n<<<<<<< FIND\nRUN nothing-like-this\n=======\nRUN x\n>>>>>>> REPLACE\n";
        let (_, refined) = refine(&folder, &drafts(), &drafts(), answer);
        let (refined, next) = refined.unwrap();
        assert_eq!(refined.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Dockerfile"]);
        assert_eq!(next[2].text, drafts()[2].text, "a compose file the change would break stays as it was");
        assert!(refined.files[0].text.contains("--enable-source-maps"));
        assert_eq!(refined.skipped.len(), 2, "{:?}", refined.skipped);
        assert!(refined.skipped.iter().any(|s| s == "Change 3 of 3 doesn't match Dockerfile as drafted."), "{:?}", refined.skipped);
        assert!(refined.skipped.iter().any(|s| s.starts_with("compose.yaml: with the changes it no longer reads as a compose file")), "{:?}", refined.skipped);
        assert!(refine(&folder, &drafts(), &drafts(), "It's fine as it is.").1.is_none());
    }

    #[test]
    fn a_follow_up_builds_on_the_last_answer_and_reports_every_change_so_far() {
        let folder = std::env::temp_dir();
        let first = "File: Dockerfile\n<<<<<<< FIND\nUSER node\n=======\nENV PORT=3000\nUSER node\n>>>>>>> REPLACE\n";
        let (_, refined) = refine(&folder, &drafts(), &drafts(), first);
        let (_, after_first) = refined.unwrap();
        let second = "File: compose.yaml\n<<<<<<< FIND\n    build: .\n=======\n    build: .\n    ports:\n      - \"3000:3000\"\n>>>>>>> REPLACE\n\nFile: Dockerfile\n<<<<<<< FIND\nENV PORT=3000\n=======\nENV PORT=3000 NODE_ENV=production\n>>>>>>> REPLACE\n";
        let (_, refined) = refine(&folder, &drafts(), &after_first, second);
        let (refined, _) = refined.unwrap();
        assert!(refined.skipped.is_empty(), "the second answer's FIND reads the first answer's text: {:?}", refined.skipped);
        assert_eq!(refined.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Dockerfile", "compose.yaml"]);
        assert!(refined.files[0].text.contains("ENV PORT=3000 NODE_ENV=production\nUSER node"));
        assert!(refined.files[0].diff.iter().all(|l| l.text != "ENV PORT=3000"), "diffs run from the drafts as sent, not from the last answer");
    }

    #[test]
    fn only_the_drafted_files() {
        assert!(checked(&drafts()).is_ok());
        assert!(checked(&[DraftFile { name: "../.ssh/config".into(), text: String::new() }]).is_err());
        assert!(checked(&[]).is_err());
    }
}
