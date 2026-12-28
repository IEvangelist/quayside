//! devcontainer.json is JSON with comments (JSONC), as VS Code reads it: `//` and `/* */` comments,
//! and a comma before a closing `}` or `]`. Comments and those commas become spaces, so every other
//! character keeps its line and column, and a file that still isn't JSON reports exactly where.

use serde::Serialize;
use serde_json::Value;

/// Where a file stops being JSON, for the page to point at.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    /// What's wrong, as a sentence.
    pub message: String,
    /// From 1.
    pub line: usize,
    /// From 1, in characters.
    pub column: usize,
    /// The lines around it, numbered.
    pub excerpt: Vec<ExcerptLine>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExcerptLine {
    pub number: usize,
    pub text: String,
}

/// The longest excerpt line kept; a minified file is one long line.
const MAX_EXCERPT_CHARS: usize = 160;

#[derive(Clone, Copy)]
enum State {
    Code,
    Text { escaped: bool },
    LineComment,
    BlockComment { from: usize },
}

/// The text with comments and trailing commas turned into spaces, byte for byte. Fails with the
/// byte offset of a block comment that never ends.
pub fn strip(text: &str) -> Result<String, usize> {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut state = State::Code;
    // The last comma outside a string, until something other than space or a comment follows it.
    let mut comma: Option<usize> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match state {
            State::Code => match b {
                b'"' => {
                    comma = None;
                    state = State::Text { escaped: false };
                }
                b'/' if bytes.get(i + 1) == Some(&b'/') => {
                    out[i] = b' ';
                    out[i + 1] = b' ';
                    i += 1;
                    state = State::LineComment;
                }
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    out[i] = b' ';
                    out[i + 1] = b' ';
                    state = State::BlockComment { from: i };
                    i += 1;
                }
                b',' => comma = Some(i),
                b'}' | b']' => {
                    if let Some(at) = comma.take() {
                        out[at] = b' ';
                    }
                }
                b' ' | b'\t' | b'\r' | b'\n' => {}
                _ => comma = None,
            },
            State::Text { escaped } => {
                state = match (escaped, b) {
                    (false, b'\\') => State::Text { escaped: true },
                    (false, b'"') => State::Code,
                    _ => State::Text { escaped: false },
                };
            }
            State::LineComment => {
                if b == b'\n' {
                    state = State::Code;
                } else if b != b'\r' {
                    out[i] = b' ';
                }
            }
            State::BlockComment { .. } => {
                if b == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    out[i] = b' ';
                    out[i + 1] = b' ';
                    i += 1;
                    state = State::Code;
                } else if b != b'\n' && b != b'\r' {
                    out[i] = b' ';
                }
            }
        }
        i += 1;
    }
    if let State::BlockComment { from } = state {
        return Err(from);
    }
    // Only bytes inside comments, and commas, were replaced, each with an ASCII space; a character
    // inside a comment lost all of its bytes, so this is still UTF-8.
    String::from_utf8(out).map_err(|_| 0)
}

/// Reads JSONC. A file that isn't valid says where, with the lines around it.
pub fn parse(text: &str) -> Result<Value, Problem> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Err(problem_at(text, 1, 1, "The file is empty.".into()));
    }
    let clean = strip(text).map_err(|offset| {
        let (line, column) = position(text, offset);
        problem_at(text, line, column, "This comment never ends: it's missing its closing */.".into())
    })?;
    serde_json::from_str(&clean).map_err(|e| {
        let line = e.line().max(1);
        let raw = e.to_string();
        if (raw.starts_with("expected `,` or `}`") || raw.starts_with("expected `,` or `]`"))
            && let Some(end) = comma_belongs_at(&clean, line, e.column())
        {
            let (line, column) = position(text, end);
            return problem_at(text, line, column, "A comma is missing at the end of this line.".into());
        }
        let column = char_column(text, line, e.column());
        problem_at(text, line, column, sentence(&e))
    })
}

/// serde_json notices a missing comma at the value after it, often on the next line. When a line
/// break comes between, the comma belongs right after the value before it: the byte offset there.
fn comma_belongs_at(clean: &str, line: usize, byte_column: usize) -> Option<usize> {
    let start: usize = clean.split('\n').take(line - 1).map(|l| l.len() + 1).sum();
    let at = start + byte_column.saturating_sub(1);
    let before = clean.get(..at)?.trim_end_matches([' ', '\t', '\r', '\n']);
    (!before.is_empty() && clean[before.len()..at].contains('\n')).then_some(before.len())
}

/// The 1-based line and character column of a byte offset.
fn position(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset.min(text.len())];
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (line, before[start..].chars().count() + 1)
}

/// serde_json counts columns in bytes; the page counts characters.
fn char_column(text: &str, line: usize, byte_column: usize) -> usize {
    let Some(content) = text.split('\n').nth(line - 1) else { return byte_column.max(1) };
    let mut end = byte_column.saturating_sub(1).min(content.len());
    while !content.is_char_boundary(end) {
        end -= 1;
    }
    content[..end].chars().count() + 1
}

/// serde_json's message, as a sentence a person can act on.
fn sentence(e: &serde_json::Error) -> String {
    let full = e.to_string();
    let message = full.rsplit_once(" at line ").map_or(full.as_str(), |(m, _)| m);
    match message {
        "EOF while parsing an object" => "The file ends before this object's closing }.".into(),
        "EOF while parsing a list" => "The file ends before this list's closing ].".into(),
        "EOF while parsing a string" => "A string here is missing its closing quote.".into(),
        "EOF while parsing a value" => "The file ends where a value should be.".into(),
        "expected `,` or `}`" => "Expected a comma or a closing } here.".into(),
        "expected `,` or `]`" => "Expected a comma or a closing ] here.".into(),
        "key must be a string" => "Expected a property name in double quotes here.".into(),
        "expected `:`" => "Expected a colon after the property name.".into(),
        "expected value" => "Expected a value here.".into(),
        "trailing characters" => "There's more after the end of the JSON here.".into(),
        "invalid escape" => "This string has a backslash escape JSON doesn't have.".into(),
        other => {
            let mut chars = other.chars();
            let first: String = chars.next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            format!("{first}{}.", chars.as_str().trim_end_matches('.'))
        }
    }
}

fn problem_at(text: &str, line: usize, column: usize, message: String) -> Problem {
    let lines: Vec<&str> = text.split('\n').collect();
    let from = line.saturating_sub(2).max(1);
    let to = (line + 1).min(lines.len().max(1));
    let excerpt =
        (from..=to).filter_map(|n| lines.get(n - 1).map(|l| (n, l.trim_end_matches('\r')))).map(|(number, l)| ExcerptLine { number, text: clip(l) }).collect();
    Problem { message, line, column, excerpt }
}

fn clip(line: &str) -> String {
    if line.chars().count() <= MAX_EXCERPT_CHARS {
        return line.to_string();
    }
    let mut out: String = line.chars().take(MAX_EXCERPT_CHARS).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_trailing_commas_are_legal() {
        let text = r#"// For format details, see https://aka.ms/devcontainer.json.
{
    "name": "Node.js", /* the name VS Code shows */
    "image": "mcr.microsoft.com/devcontainers/typescript-node:22",
    "features": {
        "ghcr.io/devcontainers/features/github-cli:1": {},
    },
    "forwardPorts": [3000, 9229,], // the app and its debugger
    /* "postCreateCommand": "npm ci",
       left off on purpose */
}
"#;
        let value = parse(text).unwrap();
        assert_eq!(value["name"], "Node.js");
        assert_eq!(value["forwardPorts"], serde_json::json!([3000, 9229]));
        assert!(value["features"]["ghcr.io/devcontainers/features/github-cli:1"].is_object());
        assert!(value.get("postCreateCommand").is_none());
    }

    #[test]
    fn strings_keep_what_looks_like_comments_and_commas() {
        let text = r#"{ "url": "https://example.com//x", "glob": "/*.ts", "list": ",]", "quote": "a \" // b", }"#;
        let value = parse(text).unwrap();
        assert_eq!(value["url"], "https://example.com//x");
        assert_eq!(value["glob"], "/*.ts");
        assert_eq!(value["list"], ",]");
        assert_eq!(value["quote"], "a \" // b");
    }

    #[test]
    fn a_comment_between_a_comma_and_the_bracket_still_drops_the_comma() {
        let value = parse("{\n  \"a\": [1, 2, // two\n  ],\n  \"b\": 3, /* end */\n}").unwrap();
        assert_eq!(value, serde_json::json!({ "a": [1, 2], "b": 3 }));
    }

    #[test]
    fn stripping_keeps_every_position() {
        let text = "{ // é\n\"a\": 1, }";
        let clean = strip(text).unwrap();
        assert_eq!(clean.len(), text.len());
        assert_eq!(clean.lines().nth(1), Some("\"a\": 1  }"));
    }

    #[test]
    fn a_missing_comma_says_where_in_characters() {
        let text = "{\n  \"name\": \"Café\" \"image\": \"x\"\n}";
        let problem = parse(text).unwrap_err();
        assert_eq!(problem.message, "Expected a comma or a closing } here.");
        assert_eq!((problem.line, problem.column), (2, 18), "{problem:?}");
        assert_eq!(problem.excerpt.iter().map(|l| l.number).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(problem.excerpt[1].text, "  \"name\": \"Café\" \"image\": \"x\"");
    }

    #[test]
    fn a_comma_missing_at_the_end_of_a_line_points_there() {
        let text = "{\n  \"postCreateCommand\": \"pnpm install\" // set up\n\n  \"postAttachCommand\": \"pnpm dev\"\n}";
        let problem = parse(text).unwrap_err();
        assert_eq!(problem.message, "A comma is missing at the end of this line.");
        assert_eq!((problem.line, problem.column), (2, 38), "{problem:?}");
        assert_eq!(problem.excerpt.iter().map(|l| l.number).collect::<Vec<_>>(), [1, 2, 3]);
        let list = parse("[\n  1\n  2\n]").unwrap_err();
        assert_eq!((list.line, list.column, list.message.as_str()), (2, 4, "A comma is missing at the end of this line."));
    }

    #[test]
    fn windows_line_endings_point_at_the_same_spot() {
        let text = "{\r\n  \"postCreateCommand\": \"pnpm install\" // set up\r\n\r\n  \"postAttachCommand\": \"pnpm dev\"\r\n}\r\n";
        let problem = parse(text).unwrap_err();
        assert_eq!((problem.line, problem.column), (2, 38), "{problem:?}");
        assert_eq!(problem.excerpt[1].text, "  \"postCreateCommand\": \"pnpm install\" // set up");
        assert!(problem.excerpt.iter().all(|l| !l.text.contains('\r')), "{problem:?}");
        assert_eq!(parse("{\r\n  \"a\": [1, 2,\r\n  ],\r\n}\r\n").unwrap(), serde_json::json!({ "a": [1, 2] }));
    }

    #[test]
    fn a_comment_that_never_ends_points_at_its_start() {
        let problem = parse("{\n  \"a\": 1\n  /* left open\n}").unwrap_err();
        assert_eq!((problem.line, problem.column), (3, 3));
        assert!(problem.message.contains("*/"), "{}", problem.message);
    }

    #[test]
    fn an_empty_file_and_a_byte_order_mark() {
        assert_eq!(parse("  \n").unwrap_err().message, "The file is empty.");
        assert_eq!(parse("\u{feff}{\"a\": 1}").unwrap()["a"], 1);
    }

    #[test]
    fn a_file_that_ends_early() {
        let problem = parse("{\n  \"features\": {\n").unwrap_err();
        assert_eq!(problem.message, "The file ends before this object's closing }.");
        assert_eq!(problem.line, 3);
    }
}
