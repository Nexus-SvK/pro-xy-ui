//! Headers the way the plugins see them in Node.
//!
//! - Request headers are a JavaScript object (`req.headers`): Node lowercases the names and
//!   merges repeated headers by its own rules; plugins then read and write keys exactly as
//!   spelled. header-replace writes the name as written in the config, which can add a
//!   second, mixed-case key (see KNOWN-BUGS.md); both are sent on.
//! - Response headers follow `res.setHeader` / `res.getHeader`: case-insensitive names, a
//!   value that is one string or a list.

/// One header value: a string, or a list (`set-cookie`, or values a plugin set as a list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    One(String),
    Many(Vec<String>),
}

impl Value {
    pub fn as_list(&self) -> Vec<String> {
        match self {
            Value::One(s) => vec![s.clone()],
            Value::Many(v) => v.clone(),
        }
    }

    /// How JavaScript turns it into a string (`String(value)`): lists join with ",".
    pub fn js_string(&self) -> String {
        match self {
            Value::One(s) => s.clone(),
            Value::Many(v) => v.join(","),
        }
    }

    /// For display (the window): lists join with ", ".
    pub fn display(&self) -> String {
        match self {
            Value::One(s) => s.clone(),
            Value::Many(v) => v.join(", "),
        }
    }
}

/// Headers Node keeps only once (the first wins) when a message repeats them.
const DROP_DUPLICATES: &[&str] = &[
    "age",
    "authorization",
    "content-length",
    "content-type",
    "etag",
    "expires",
    "from",
    "host",
    "if-modified-since",
    "if-unmodified-since",
    "last-modified",
    "location",
    "max-forwards",
    "proxy-authorization",
    "referer",
    "retry-after",
    "server",
    "user-agent",
];

/// `req.headers` / `proxyRes.headers`: names lowercased, repeats merged as Node merges them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JsHeaders(Vec<(String, Value)>);

impl JsHeaders {
    /// From the raw header lines of a message, in order.
    pub fn from_raw<'a>(lines: impl IntoIterator<Item = (&'a str, String)>) -> Self {
        let mut out = JsHeaders::default();
        for (name, value) in lines {
            let key = name.to_ascii_lowercase();
            match out.0.iter_mut().find(|(k, _)| *k == key) {
                None => {
                    let v = if key == "set-cookie" {
                        Value::Many(vec![value])
                    } else {
                        Value::One(value)
                    };
                    out.0.push((key, v));
                }
                Some((_, existing)) => {
                    if DROP_DUPLICATES.contains(&key.as_str()) {
                        continue;
                    }
                    match existing {
                        Value::Many(list) => list.push(value),
                        Value::One(s) => {
                            s.push_str(if key == "cookie" { "; " } else { ", " });
                            s.push_str(&value);
                        }
                    }
                }
            }
        }
        out
    }

    /// `headers[key]`: exact key, as JavaScript looks up object properties.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// `headers[key] = value`: replaces that exact key, or adds it at the end.
    pub fn set(&mut self, key: &str, value: Value) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, v)) => *v = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.0.retain(|(k, _)| k != key);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// The header lines to send: each key once, a list as one line per value.
    pub fn lines(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().flat_map(|(k, v)| {
            let values: Vec<&str> = match v {
                Value::One(s) => vec![s.as_str()],
                Value::Many(list) => list.iter().map(String::as_str).collect(),
            };
            values.into_iter().map(move |s| (k.as_str(), s))
        })
    }
}

/// A response being built: `res.setHeader` / `res.getHeader` semantics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResHeaders(Vec<(String, Value)>);

impl ResHeaders {
    /// `res.getHeader(name)`: case-insensitive.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    }

    /// `res.setHeader(name, value)`: replaces any value under that name (any case).
    pub fn set(&mut self, name: &str, value: Value) {
        match self
            .0
            .iter_mut()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
        {
            Some(slot) => *slot = (name.to_ascii_lowercase(), value),
            None => self.0.push((name.to_ascii_lowercase(), value)),
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.0.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// The header lines to write; an empty list writes nothing, as in Node.
    pub fn lines(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().flat_map(|(k, v)| {
            let values: Vec<&str> = match v {
                Value::One(s) => vec![s.as_str()],
                Value::Many(list) => list.iter().map(String::as_str).collect(),
            };
            values.into_iter().map(move |s| (k.as_str(), s))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_repeats_like_node() {
        let h = JsHeaders::from_raw([
            ("Host", "a".to_owned()),
            ("host", "b".to_owned()),
            ("Cookie", "x=1".to_owned()),
            ("cookie", "y=2".to_owned()),
            ("Set-Cookie", "s=1".to_owned()),
            ("set-cookie", "s=2".to_owned()),
            ("X-A", "1".to_owned()),
            ("x-a", "2".to_owned()),
        ]);
        assert_eq!(h.get("host"), Some(&Value::One("a".into())));
        assert_eq!(h.get("cookie"), Some(&Value::One("x=1; y=2".into())));
        assert_eq!(
            h.get("set-cookie"),
            Some(&Value::Many(vec!["s=1".into(), "s=2".into()]))
        );
        assert_eq!(h.get("x-a"), Some(&Value::One("1, 2".into())));
        // Object lookup is exact: Node's keys are lowercase.
        assert_eq!(h.get("X-A"), None);
    }

    #[test]
    fn response_headers_are_case_insensitive_and_lists_write_one_line_each() {
        let mut r = ResHeaders::default();
        r.set("Content-Type", Value::One("text/html".into()));
        r.set("content-type", Value::One("text/plain".into()));
        r.set("Link", Value::Many(vec!["<a>".into(), "<b>".into()]));
        r.set("x-empty", Value::Many(vec![]));
        assert_eq!(
            r.get("CONTENT-TYPE"),
            Some(&Value::One("text/plain".into()))
        );
        let lines: Vec<_> = r.lines().collect();
        assert_eq!(
            lines,
            [
                ("content-type", "text/plain"),
                ("link", "<a>"),
                ("link", "<b>")
            ]
        );
    }
}
