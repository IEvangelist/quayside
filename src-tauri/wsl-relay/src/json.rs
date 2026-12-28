//! The little JSON the relay writes: its status and check reports, and Docker-style errors.

/// `s` as a JSON string, quotes included.
pub fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Builds a flat JSON object from fields whose values are already JSON.
#[derive(Default)]
pub struct Object(Vec<(String, String)>);

impl Object {
    pub fn raw(mut self, key: &str, json: impl Into<String>) -> Self {
        self.0.push((key.to_string(), json.into()));
        self
    }

    pub fn str(self, key: &str, value: &str) -> Self {
        self.raw(key, string(value))
    }

    pub fn opt_str(self, key: &str, value: Option<&str>) -> Self {
        let json = value.map_or_else(|| "null".to_string(), string);
        self.raw(key, json)
    }

    pub fn num(self, key: &str, value: impl std::fmt::Display) -> Self {
        self.raw(key, value.to_string())
    }

    pub fn opt_num(self, key: &str, value: Option<impl std::fmt::Display>) -> Self {
        let json = value.map_or_else(|| "null".to_string(), |v| v.to_string());
        self.raw(key, json)
    }

    pub fn bool(self, key: &str, value: bool) -> Self {
        self.raw(key, if value { "true" } else { "false" })
    }

    pub fn build(self) -> String {
        let fields: Vec<String> = self.0.iter().map(|(k, v)| format!("{}:{v}", string(k))).collect();
        format!("{{{}}}", fields.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_are_escaped() {
        assert_eq!(string(r#"say "hi" \ bye"#), r#""say \"hi\" \\ bye""#);
        assert_eq!(string("a\nb\tc\u{1}"), r#""a\nb\tc\u0001""#);
        assert_eq!(string("Ubuntu-24.04 é"), "\"Ubuntu-24.04 é\"");
    }

    #[test]
    fn objects_keep_their_order() {
        let json = Object::default().bool("running", true).num("pid", 42).opt_str("error", None).str("socket", "/home/me/.quayside/docker.sock").build();
        assert_eq!(json, r#"{"running":true,"pid":42,"error":null,"socket":"/home/me/.quayside/docker.sock"}"#);
    }
}
