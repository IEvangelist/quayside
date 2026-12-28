//! Suggest a Fix: turning a model's answer into a change to the compose file that's safe to apply.
//!
//! Like Add Watch Rules (`watch::propose`), the change is text, not a YAML round trip, so comments,
//! quoting and layout stay as they are. The model answers with FIND/REPLACE blocks; each FIND must
//! match the file exactly once (a `[redacted]` value in it matches whatever Quayside hid there, and
//! is put back in the replacement). The result is parsed again before it's offered, the user sees
//! it as a diff, and it's only written when the file hasn't changed since.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::redact::MASK;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub find: String,
    pub replace: String,
}

static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(```+|~~~+)[A-Za-z0-9_-]*\s*$").unwrap());

fn is_start(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("<<<<<<<") && (t.ends_with("FIND") || t.ends_with("SEARCH"))
}

fn is_middle(line: &str) -> bool {
    line.trim() == "======="
}

fn is_end(line: &str) -> bool {
    let t = line.trim();
    t.starts_with(">>>>>>>") && t.ends_with("REPLACE")
}

/// Splits an answer into the prose to show and the edit blocks it proposes. A block cut off before
/// its end marker is dropped.
pub fn split_answer(answer: &str) -> (String, Vec<Edit>) {
    let lines: Vec<&str> = answer.lines().collect();
    let mut prose: Vec<&str> = Vec::new();
    let mut edits = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if is_start(lines[i]) {
            let mid = (i + 1..lines.len()).find(|&j| is_middle(lines[j]));
            let end = mid.and_then(|m| (m + 1..lines.len()).find(|&j| is_end(lines[j])));
            match (mid, end) {
                (Some(m), Some(e)) => {
                    edits.push(Edit { find: lines[i + 1..m].join("\n"), replace: lines[m + 1..e].join("\n") });
                    i = e + 1;
                }
                _ => break,
            }
            continue;
        }
        prose.push(lines[i]);
        i += 1;
    }
    // Fences the model wrapped around its blocks are left empty once the blocks are out.
    let mut kept: Vec<&str> = Vec::new();
    let mut j = 0;
    while j < prose.len() {
        if FENCE.is_match(prose[j]) && prose.get(j + 1).is_some_and(|n| FENCE.is_match(n)) {
            j += 2;
            continue;
        }
        kept.push(prose[j]);
        j += 1;
    }
    if !edits.is_empty() {
        while kept.last().is_some_and(|l| l.trim().is_empty() || FENCE.is_match(l)) {
            kept.pop();
        }
    }
    (kept.join("\n").trim().to_string(), edits)
}

static FILE_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:\*\*)?File:(?:\*\*)?\s*`?([^`*]+?)`?(?:\*\*)?\s*$").unwrap());

/// `split_answer` for edits to several files: a `File: <name>` line before blocks names the file
/// they change, up to the next such line. A block before any names no file.
pub fn split_answer_files(answer: &str) -> (String, Vec<(Option<String>, Edit)>) {
    let mut current: Option<String> = None;
    let mut owners: Vec<Option<String>> = Vec::new();
    let mut kept: Vec<&str> = Vec::new();
    for line in answer.lines() {
        if let Some(c) = FILE_LINE.captures(line) {
            current = Some(c[1].trim().to_string());
            continue;
        }
        if is_start(line) {
            owners.push(current.clone());
        }
        kept.push(line);
    }
    let (prose, edits) = split_answer(&kept.join("\n"));
    (prose, owners.into_iter().zip(edits).collect())
}

/// Lines from the first to the last that aren't blank.
fn trim_blank_edges(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| !l.trim().is_empty()).unwrap_or(lines.len());
    let end = lines.iter().rposition(|l| !l.trim().is_empty()).map_or(start, |e| e + 1);
    lines[start..end].iter().map(|l| l.trim_end()).collect::<Vec<_>>().join("\n")
}

/// Identifies each hidden value in a block by the text before it on its line (indentation aside),
/// so the same setting can be recognized after the model moves it.
fn mask_keys(block: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for line in block.split('\n') {
        let pieces: Vec<&str> = line.split(MASK).collect();
        for k in 1..pieces.len() {
            keys.push(pieces[..k].join(MASK).trim_start().to_string());
        }
    }
    keys
}

/// Applies every edit to `source`, or says which one can't be applied and why.
pub fn apply_edits(source: &str, edits: &[Edit]) -> Result<String, String> {
    apply_edits_in(source, edits, "the compose file", false)
}

/// `apply_edits` for any text file: `what` names it in messages, and `tabs` allows tab characters
/// (Dockerfiles may use them; compose files can't be indented with them).
pub fn apply_edits_in(source: &str, edits: &[Edit], what: &str, tabs: bool) -> Result<String, String> {
    if edits.is_empty() {
        return Err("The suggestion doesn't change the file.".into());
    }
    let crlf = source.contains("\r\n");
    let mut text = source.replace("\r\n", "\n");
    for (n, edit) in edits.iter().enumerate() {
        let which = if edits.len() > 1 { format!("Change {} of {}", n + 1, edits.len()) } else { "The change".into() };
        let find = trim_blank_edges(&edit.find.replace("\r\n", "\n"));
        let replace = trim_blank_edges(&edit.replace.replace("\r\n", "\n"));
        if find.is_empty() {
            return Err(format!("{which} doesn't say what to replace."));
        }
        if !tabs && (find.contains('\t') || replace.contains('\t')) {
            return Err(format!("{which} uses tabs, which compose files can't be indented with."));
        }
        // Trailing spaces in the file don't stop a match; a hidden value matches what it hid.
        let pattern = find.split(MASK).map(|piece| regex::escape(piece).replace('\n', "[ \\t]*\n")).collect::<Vec<_>>().join("([^\\n]*?)");
        let re = Regex::new(&format!("(?m){pattern}[ \\t]*$")).map_err(|e| e.to_string())?;
        let found: Vec<regex::Captures> = re.captures_iter(&text).collect();
        let caps = match found.len() {
            0 => return Err(format!("{which} doesn't match {what} as it is now.")),
            1 => &found[0],
            _ => return Err(format!("{which} matches more than one place in the file, so Quayside can't tell which one to change.")),
        };
        let hidden: Vec<&str> = caps.iter().skip(1).map(|m| m.map_or("", |m| m.as_str())).collect();
        // A hidden value goes back only where the same line asks for it (same key, same text before
        // the mask), never by position: if the model drops or reorders a line, a secret must not
        // land in another variable.
        let mut known: std::collections::HashMap<String, Option<&str>> = std::collections::HashMap::new();
        for (key, value) in mask_keys(&find).into_iter().zip(hidden.iter().copied()) {
            known.entry(key).and_modify(|v| if *v != Some(value) { *v = None }).or_insert(Some(value));
        }
        let parts: Vec<&str> = replace.split(MASK).collect();
        let keys = mask_keys(&replace);
        let mut with_values = String::new();
        for (i, part) in parts.iter().enumerate() {
            with_values.push_str(part);
            if i + 1 < parts.len() {
                let Some(Some(value)) = known.get(&keys[i]).copied() else {
                    return Err(format!("{which} needs a value Quayside hid from the model, so it can't be applied as written."));
                };
                with_values.push_str(value);
            }
        }
        let whole = caps.get(0).expect("match");
        text = format!("{}{}{}", &text[..whole.start()], with_values, &text[whole.end()..]);
    }
    Ok(if crlf { text.replace('\n', "\r\n") } else { text })
}

/// What goes to the model: the whole file when it's small, otherwise `services:` with just the
/// services involved, each copied exactly so FIND blocks still match the real file.
pub fn excerpt(source: &str, services: &[String], max: usize) -> String {
    if source.len() <= max || services.is_empty() {
        return source.to_string();
    }
    let lines: Vec<&str> = source.split('\n').collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let content = |l: &str| !l.trim().is_empty() && !l.trim_start().starts_with('#');
    let key = |l: &str| l.trim().split_once(':').map(|(k, _)| k.trim().trim_matches(['"', '\'']).to_string());
    let Some(start) = lines.iter().position(|l| indent(l) == 0 && key(l).as_deref() == Some("services")) else {
        return clip_lines(source, max);
    };
    let end = (start + 1..lines.len()).find(|&i| content(lines[i]) && indent(lines[i]) == 0).unwrap_or(lines.len());
    let Some(service_indent) = lines[start + 1..end].iter().find(|l| content(l)).map(|l| indent(l)) else {
        return clip_lines(source, max);
    };
    let mut out = vec![lines[start].trim_end_matches('\r').to_string()];
    for name in services {
        let Some(at) = (start + 1..end).find(|&i| indent(lines[i]) == service_indent && key(lines[i]).as_deref() == Some(name.as_str())) else { continue };
        let stop = (at + 1..end).find(|&i| content(lines[i]) && indent(lines[i]) <= service_indent).unwrap_or(end);
        out.extend(lines[at..stop].iter().map(|l| l.trim_end_matches('\r').to_string()));
    }
    if out.len() == 1 {
        return clip_lines(source, max);
    }
    let text = out.join("\n");
    if text.len() > max { clip_lines(&text, max) } else { format!("{text}\n# (other services and sections left out)") }
}

fn clip_lines(text: &str, max: usize) -> String {
    let mut out = String::new();
    for line in text.split('\n') {
        if out.len() + line.len() + 1 > max {
            out.push_str("# (the rest of the file left out)");
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DiffKind {
    Context,
    Add,
    Remove,
    /// Unchanged lines left out between hunks.
    Gap,
}

/// One line of a diff. The change timeline keeps these in its files, so the shape is persisted.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: DiffKind,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
}

/// One step of an edit script: what happened, at which line of the old and new versions.
type Op = (DiffKind, Option<usize>, Option<usize>);

/// Myers' diff of two line lists, in O((N+M)·D) time for D edits: the edit script as (kind, index
/// in `a`, index in `b`). `None` when the lists differ in more than `max_d` lines, where a line diff
/// says less than "everything changed".
fn myers(a: &[&str], b: &[&str], max_d: usize) -> Option<Vec<Op>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let limit = ((n + m) as usize).min(max_d) as isize;
    let offset = limit + 1;
    let mut v = vec![0isize; (2 * limit + 3) as usize];
    // `trace[d]` is `v` for k in -d..=d as round d began: enough to walk back the path.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = false;
    'rounds: for d in 0..=limit {
        trace.push(v[(offset - d) as usize..=(offset + d) as usize].to_vec());
        for k in (-d..=d).step_by(2) {
            let i = (offset + k) as usize;
            let mut x = if k == -d || (k != d && v[i - 1] < v[i + 1]) { v[i + 1] } else { v[i - 1] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[i] = x;
            if x >= n && y >= m {
                found = true;
                break 'rounds;
            }
        }
    }
    if !found {
        return None;
    }
    let mut ops = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (0..trace.len() as isize).rev() {
        let at = |k: isize| trace[d as usize][(k + d) as usize];
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) { k + 1 } else { k - 1 };
        let prev_x = if d == 0 { 0 } else { at(prev_k) };
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            ops.push((DiffKind::Context, Some((x - 1) as usize), Some((y - 1) as usize)));
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            if x == prev_x {
                ops.push((DiffKind::Add, None, Some(prev_y as usize)));
            } else {
                ops.push((DiffKind::Remove, Some(prev_x as usize), None));
            }
        }
        (x, y) = (prev_x, prev_y);
    }
    ops.reverse();
    Some(ops)
}

/// Lines that may differ between two versions before a line diff stops being worth reading.
const MAX_DIFF_EDITS: usize = 4_000;

/// A line diff of two versions of a file, with `context` unchanged lines around each change.
pub fn diff(old: &str, new: &str, context: usize) -> Vec<DiffLine> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (am, bm) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);

    let mut ops: Vec<Op> = (0..prefix).map(|i| (DiffKind::Context, Some(i), Some(i))).collect();
    match myers(am, bm, MAX_DIFF_EDITS) {
        Some(middle) => ops.extend(middle.into_iter().map(|(kind, i, j)| (kind, i.map(|i| prefix + i), j.map(|j| prefix + j)))),
        None => {
            ops.extend((0..am.len()).map(|i| (DiffKind::Remove, Some(prefix + i), None)));
            ops.extend((0..bm.len()).map(|j| (DiffKind::Add, None, Some(prefix + j))));
        }
    }
    let shift = b.len() as isize - a.len() as isize;
    ops.extend((0..suffix).map(|k| {
        let oi = a.len() - suffix + k;
        (DiffKind::Context, Some(oi), Some((oi as isize + shift) as usize))
    }));

    let changed: Vec<usize> = ops.iter().enumerate().filter(|(_, o)| o.0 != DiffKind::Context).map(|(i, _)| i).collect();
    let mut near = vec![false; ops.len()];
    for &c in &changed {
        near[c.saturating_sub(context)..(c + context + 1).min(ops.len())].fill(true);
    }
    let mut out = Vec::new();
    let mut skipped = false;
    for (i, (kind, o, n)) in ops.into_iter().enumerate() {
        if kind == DiffKind::Context && !near[i] {
            skipped = true;
            continue;
        }
        if skipped && !out.is_empty() {
            out.push(DiffLine { kind: DiffKind::Gap, old: None, new: None, text: String::new() });
        }
        skipped = false;
        let text = match (o, n) {
            (Some(o), _) => a[o],
            (None, Some(n)) => b[n],
            _ => "",
        };
        out.push(DiffLine { kind, old: o.map(|x| x + 1), new: n.map(|x| x + 1), text: text.to_string() });
    }
    out
}

/// The same fingerprint Add Watch Rules uses, so a file edited since the suggestion is noticed.
pub fn fingerprint(text: &str) -> String {
    format!("{:016x}", xxhash_rust::xxh3::xxh3_64(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "Port 8080 is taken, so publish web on 8081 instead.\n\n```yaml\n<<<<<<< FIND\n    ports:\n      - \"8080:80\"\n=======\n    ports:\n      - \"8081:80\"\n>>>>>>> REPLACE\n```\n";

    #[test]
    fn answers_split_into_prose_and_edits() {
        let (prose, edits) = split_answer(ANSWER);
        assert_eq!(prose, "Port 8080 is taken, so publish web on 8081 instead.");
        assert_eq!(edits, [Edit { find: "    ports:\n      - \"8080:80\"".into(), replace: "    ports:\n      - \"8081:80\"".into() }]);
        let (prose, edits) = split_answer("Create the folder ./data first; the file is fine.");
        assert_eq!((prose.as_str(), edits.len()), ("Create the folder ./data first; the file is fine.", 0));
        let (_, edits) = split_answer("Change it.\n<<<<<<< FIND\n  a: 1\n=======\n  a: 2");
        assert!(edits.is_empty(), "a block cut off mid-answer isn't applied");
    }

    #[test]
    fn edits_apply_in_place_and_keep_line_endings() {
        let file = "services:\r\n  web:\r\n    image: nginx # front\r\n    ports:\r\n      - \"8080:80\"   \r\n";
        let (_, edits) = split_answer(ANSWER);
        let out = apply_edits(file, &edits).unwrap();
        assert_eq!(out, "services:\r\n  web:\r\n    image: nginx # front\r\n    ports:\r\n      - \"8081:80\"\r\n");
    }

    #[test]
    fn edits_that_dont_match_once_are_refused() {
        let file = "services:\n  a:\n    image: x\n  b:\n    image: x\n";
        let edit = |f: &str, r: &str| vec![Edit { find: f.into(), replace: r.into() }];
        assert!(apply_edits(file, &edit("    image: y", "    image: z")).unwrap_err().contains("doesn't match"));
        assert!(apply_edits(file, &edit("    image: x", "    image: z")).unwrap_err().contains("more than one"));
        assert_eq!(apply_edits(file, &edit("  b:\n    image: x", "  b:\n    image: z")).unwrap(), "services:\n  a:\n    image: x\n  b:\n    image: z\n");
        assert!(apply_edits(file, &edit("\n\n", "x")).is_err());
        assert!(apply_edits(file, &[]).is_err());
        assert!(apply_edits(file, &edit("  b:", "\tb:")).unwrap_err().contains("tabs"));
    }

    #[test]
    fn hidden_values_are_matched_and_put_back() {
        let file = "services:\n  api:\n    environment:\n      - DB_URL=postgres://shop:s3cret@db/shop\n      - PORT=5000\n";
        let edits = vec![Edit {
            find: "      - DB_URL=[redacted]\n      - PORT=[redacted]".into(),
            replace: "      - DB_URL=[redacted]\n      - PORT=[redacted]\n      - HOST=0.0.0.0".into(),
        }];
        let out = apply_edits(file, &edits).unwrap();
        assert_eq!(out, "services:\n  api:\n    environment:\n      - DB_URL=postgres://shop:s3cret@db/shop\n      - PORT=5000\n      - HOST=0.0.0.0\n");
        let greedy = vec![Edit { find: "      - PORT=[redacted]".into(), replace: "      - PORT=[redacted]\n      - KEY=[redacted]".into() }];
        assert!(apply_edits(file, &greedy).unwrap_err().contains("hid"));

        // Dropping or reordering a line must never move a secret into another variable.
        let dropped = vec![Edit { find: "      - DB_URL=[redacted]\n      - PORT=[redacted]".into(), replace: "      - PORT=[redacted]".into() }];
        assert_eq!(apply_edits(file, &dropped).unwrap(), "services:\n  api:\n    environment:\n      - PORT=5000\n");
        let reordered = vec![Edit {
            find: "      - DB_URL=[redacted]\n      - PORT=[redacted]".into(),
            replace: "      - PORT=[redacted]\n      - DB_URL=[redacted]".into(),
        }];
        assert_eq!(apply_edits(file, &reordered).unwrap(), "services:\n  api:\n    environment:\n      - PORT=5000\n      - DB_URL=postgres://shop:s3cret@db/shop\n");
        let renamed = vec![Edit { find: "      - DB_URL=[redacted]".into(), replace: "      - DATABASE_URL=[redacted]".into() }];
        assert!(apply_edits(file, &renamed).unwrap_err().contains("hid"));
    }

    #[test]
    fn diffs_show_changes_with_context_and_gaps() {
        let old = (1..=20).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let new = old.replace("line 3\n", "line 3 changed\n").replace("line 18", "line 18\nline 18b");
        let d = diff(&old, &new, 1);
        let shown: Vec<String> = d
            .iter()
            .map(|l| match l.kind {
                DiffKind::Context => format!(" {}", l.text),
                DiffKind::Add => format!("+{}", l.text),
                DiffKind::Remove => format!("-{}", l.text),
                DiffKind::Gap => "…".into(),
            })
            .collect();
        assert_eq!(shown, [" line 2", "-line 3", "+line 3 changed", " line 4", "…", " line 18", "+line 18b", " line 19"]);
        assert_eq!((d[1].old, d[1].new, d[2].old, d[2].new), (Some(3), None, None, Some(3)));
        assert_eq!(d.last().map(|l| (l.old, l.new)), Some((Some(19), Some(20))));
        assert!(diff("a\nb", "a\nb", 3).is_empty());
    }

    #[test]
    fn long_files_changed_at_both_ends_still_diff_line_by_line() {
        let old = (1..=6_000).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let new = old.replacen("line 1\n", "header\nline 1\n", 1).replace("line 3000\n", "line 3000 changed\n").replace("line 6000", "line 6000\nfooter");
        let started = std::time::Instant::now();
        let d = diff(&old, &new, 0);
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
        let changes: Vec<(DiffKind, &str)> = d.iter().filter(|l| l.kind != DiffKind::Gap).map(|l| (l.kind.clone(), l.text.as_str())).collect();
        assert_eq!(
            changes,
            [(DiffKind::Add, "header"), (DiffKind::Remove, "line 3000"), (DiffKind::Add, "line 3000 changed"), (DiffKind::Add, "footer")],
            "only what changed, not the whole file removed and added"
        );
        let removed = d.iter().find(|l| l.kind == DiffKind::Remove).unwrap();
        assert_eq!((removed.old, removed.new), (Some(3000), None));

        // Two unrelated files are one removal and one addition each way.
        let unrelated = diff("a\nb\nc", "x\ny", 1);
        assert_eq!(unrelated.iter().filter(|l| l.kind == DiffKind::Remove).count(), 3);
        assert_eq!(unrelated.iter().filter(|l| l.kind == DiffKind::Add).count(), 2);
    }

    #[test]
    fn big_files_send_only_the_services_involved() {
        let mut file = String::from("name: shop\nservices:\n  web:\n    image: nginx\n    ports:\n      - \"8080:80\"\n\n  api:\n    image: api\n");
        file.push_str(&"  # padding\n".repeat(50));
        file.push_str("volumes:\n  data: {}\n");
        assert_eq!(excerpt(&file, &["web".into()], 10_000), file, "small files go whole");
        let small = excerpt(&file, &["web".into()], 200);
        assert_eq!(small, "services:\n  web:\n    image: nginx\n    ports:\n      - \"8080:80\"\n\n# (other services and sections left out)");
        assert_eq!(fingerprint("a"), fingerprint("a"));
        assert_ne!(fingerprint("a"), fingerprint("b"));
    }
}
