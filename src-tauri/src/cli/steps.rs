//! Step timelines in the terminal: the reports Trace a Request, Network Doctor and the connection
//! tests fill in step by step, as the window's step timelines show them. The app sends the whole
//! report each time a step changes; `Steps` prints each step once, when it settles, then the
//! verdict says what it found and what to do about it.

use std::collections::HashSet;

use serde_json::Value;

use super::{Out, Tone};

/// A step's or verdict's status as a lamp. Pending and running steps have none yet.
pub fn tone(status: &str) -> Option<Tone> {
    match status {
        "pass" | "done" | "ok" | "ready" => Some(Tone::Ok),
        "warn" => Some(Tone::Warn),
        "fail" | "failed" | "error" => Some(Tone::Bad),
        "skipped" | "cached" | "cancelled" => Some(Tone::Off),
        _ => None,
    }
}

/// Milliseconds as a person reads them: 12 ms, 1.4 s, 2 min 5 s.
pub fn took(ms: u64) -> String {
    match ms {
        0..1_000 => format!("{ms} ms"),
        1_000..60_000 => format!("{:.1} s", ms as f64 / 1000.0),
        _ => format!("{} min {} s", ms / 60_000, (ms % 60_000) / 1000),
    }
}

/// Prints a report's steps as they settle, each once.
#[derive(Default)]
pub struct Steps {
    printed: HashSet<String>,
}

impl Steps {
    /// Prints the steps in `steps` (each with `id`, `title`, `status`, `summary`, and optionally
    /// `explanation` and `elapsedMs`) that settled since the last call. Titles line up, since every
    /// report lists all its steps from the start.
    pub fn show(&mut self, out: &mut Out, steps: &Value) {
        let steps = steps.as_array().map(Vec::as_slice).unwrap_or_default();
        let width = steps.iter().filter_map(|s| s["title"].as_str()).map(|t| t.chars().count()).max().unwrap_or(0);
        for step in steps {
            let Some(tone) = step["status"].as_str().and_then(tone) else { continue };
            let id = step["id"].as_str().or(step["title"].as_str()).unwrap_or_default();
            if !self.printed.insert(id.to_string()) {
                continue;
            }
            let title = step["title"].as_str().unwrap_or_default();
            let mut summary = step["summary"].as_str().unwrap_or_default().to_string();
            if let Some(ms) = step["elapsedMs"].as_u64().filter(|ms| *ms > 0) {
                summary = if summary.is_empty() { took(ms) } else { format!("{summary} ({})", took(ms)) };
            }
            let lamp = out.lamp(tone, &format!("{title:width$}"));
            out.say(format!("{lamp}  {summary}").trim_end());
            if matches!(tone, Tone::Warn | Tone::Bad)
                && let Some(why) = step["explanation"].as_str().or(step["detail"].as_str()).filter(|w| !w.trim().is_empty())
            {
                for line in why.lines() {
                    out.say(format!("    {line}"));
                }
            }
        }
    }
}

/// Prints a report's verdict: its status and summary, then each fix it offers, with the command or
/// settings to copy. Returns whether it failed.
pub fn verdict(out: &mut Out, verdict: &Value) -> bool {
    let status = verdict["status"].as_str().unwrap_or_default();
    let Some(summary) = verdict["summary"].as_str().filter(|s| !s.is_empty()) else { return status == "fail" };
    out.say("");
    let line = out.lamp(tone(status).unwrap_or(Tone::Info), summary);
    out.say(line);
    if let Some(fix) = verdict["fix"].as_str() {
        out.say(fix);
    }
    snippet(out, &verdict["snippet"]);
    for fix in verdict["fixes"].as_array().into_iter().flatten() {
        let title = fix["title"].as_str().unwrap_or_default();
        let detail = fix["detail"].as_str().unwrap_or_default();
        out.say(format!("{title}: {detail}").trim_end_matches([':', ' ']));
        snippet(out, &fix["snippet"]);
    }
    status == "fail"
}

fn snippet(out: &mut Out, snippet: &Value) {
    for line in snippet.as_str().into_iter().flat_map(str::lines) {
        out.say(format!("    {line}"));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_step_prints_once_when_it_settles_and_titles_line_up() {
        let (mut out, stdout, _) = Out::memory();
        let mut steps = Steps::default();
        let report = |connect: &str| {
            json!([
                { "id": "resolve", "title": "Resolve", "status": "pass", "summary": "db is 172.18.0.3", "elapsedMs": 12 },
                { "id": "connect", "title": "Connect to 5432", "status": connect, "summary": if connect == "fail" { "Nothing answered" } else { "" },
                  "explanation": "db isn't listening on 5432." },
                { "id": "http", "title": "HTTP", "status": "pending", "summary": "" },
            ])
        };
        steps.show(&mut out, &report("running"));
        steps.show(&mut out, &report("running"));
        steps.show(&mut out, &report("fail"));
        assert_eq!(stdout.text(), "Resolve          db is 172.18.0.3 (12 ms)\nConnect to 5432  Nothing answered\n    db isn't listening on 5432.\n");
        let (mut terminal, stdout, _) = Out::terminal(80);
        Steps::default().show(&mut terminal, &report("fail"));
        assert!(stdout.text().starts_with("✓ Resolve          db is 172.18.0.3 (12 ms)\n✗ Connect to 5432  Nothing answered\n"), "{}", stdout.text());
    }

    #[test]
    fn a_verdict_says_what_failed_and_how_to_fix_it() {
        let (mut out, stdout, _) = Out::memory();
        let failed = verdict(
            &mut out,
            &json!({ "status": "fail", "summary": "web can't reach db.", "fix": "Put them on one network.", "snippet": "docker network connect shop_default web" }),
        );
        assert!(failed);
        assert_eq!(stdout.text(), "\nweb can't reach db.\nPut them on one network.\n    docker network connect shop_default web\n");
        let (mut out, stdout, _) = Out::memory();
        let doctor = json!({ "status": "warn", "summary": "Docker Hub answers, slowly.", "fixes": [{ "title": "Set DNS servers", "detail": "Use 1.1.1.1.", "snippet": null }] });
        assert!(!verdict(&mut out, &doctor));
        assert_eq!(stdout.text(), "\nDocker Hub answers, slowly.\nSet DNS servers: Use 1.1.1.1.\n");
        assert_eq!((took(12), took(1_400), took(125_000)), ("12 ms".into(), "1.4 s".into(), "2 min 5 s".into()));
    }
}
