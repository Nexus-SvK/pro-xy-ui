//! JavaScript regular expressions, as the plugins' Node code uses them: `new RegExp(p)`,
//! `re.test(s)` and `s.replace(re, replacement)`. The config's patterns are JavaScript
//! syntax, so they go through `regress`, an ECMAScript regex engine, not the `regex` crate.
//!
//! Known difference: JavaScript matches UTF-16 code units, `regress` works on the UTF-8 text.
//! They agree on everything a URL or header contains except patterns that count or split
//! characters outside the Basic Multilingual Plane (emoji) with `.` or `\uD83D`.

use std::fmt;

#[derive(Clone)]
pub struct JsRegex {
    re: regress::Regex,
    source: String,
}

impl fmt::Debug for JsRegex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "/{}/", self.source)
    }
}

impl JsRegex {
    /// `new RegExp(pattern)`: no flags. The error text is regress's, not V8's.
    pub fn new(pattern: &str) -> Result<Self, String> {
        regress::Regex::new(pattern)
            .map(|re| Self {
                re,
                source: pattern.to_owned(),
            })
            .map_err(|e| e.to_string())
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// `re.test(text)`.
    pub fn test(&self, text: &str) -> bool {
        self.re.find(text).is_some()
    }

    /// `text.replace(re, replacement)`: the first match only (a regex without the `g` flag),
    /// or every match when `global`.
    pub fn replace(&self, text: &str, replacement: &str, global: bool) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        let matches: Box<dyn Iterator<Item = regress::Match>> = if global {
            Box::new(self.re.find_iter(text))
        } else {
            Box::new(self.re.find(text).into_iter())
        };
        for m in matches {
            let range = m.range();
            out.push_str(&text[last..range.start]);
            substitute(&mut out, text, &m, replacement);
            last = range.end;
        }
        out.push_str(&text[last..]);
        out
    }
}

/// ECMAScript GetSubstitution: `$$`, `$&`, `` $` ``, `$'`, `$1`–`$99`, `$<name>`.
fn substitute(out: &mut String, text: &str, m: &regress::Match, replacement: &str) {
    let range = m.range();
    let groups = m.captures.len();
    let bytes = replacement.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'$' || i + 1 >= bytes.len() {
            let ch = replacement[i..].chars().next().unwrap_or('$');
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        match bytes[i + 1] {
            b'$' => {
                out.push('$');
                i += 2;
            }
            b'&' => {
                out.push_str(&text[range.clone()]);
                i += 2;
            }
            b'`' => {
                out.push_str(&text[..range.start]);
                i += 2;
            }
            b'\'' => {
                out.push_str(&text[range.end..]);
                i += 2;
            }
            b'0'..=b'9' => {
                // Two digits when they name an existing group, else one; `$0` and groups that
                // don't exist stay as written.
                let d1 = (bytes[i + 1] - b'0') as usize;
                let two = bytes
                    .get(i + 2)
                    .filter(|b| b.is_ascii_digit())
                    .map(|b| d1 * 10 + (b - b'0') as usize)
                    .filter(|&n| n >= 1 && n <= groups);
                let (n, len) = match two {
                    Some(n) => (n, 3),
                    None => (d1, 2),
                };
                if n >= 1 && n <= groups {
                    if let Some(r) = m.group(n) {
                        out.push_str(&text[r]);
                    }
                    i += len;
                } else {
                    out.push('$');
                    i += 1;
                }
            }
            b'<' => {
                let close = replacement[i + 2..].find('>');
                match (close, m.named_groups().next().is_some()) {
                    (Some(end), true) => {
                        let name = &replacement[i + 2..i + 2 + end];
                        if let Some(r) = m.named_group(name) {
                            out.push_str(&text[r]);
                        }
                        i += 3 + end;
                    }
                    _ => {
                        out.push('$');
                        i += 1;
                    }
                }
            }
            _ => {
                out.push('$');
                i += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn re(p: &str) -> JsRegex {
        JsRegex::new(p).unwrap()
    }

    #[test]
    fn replaces_like_javascript() {
        // Expected values from Node: "abcabc".replace(/b/, "[$&]") etc.
        assert_eq!(re("b").replace("abcabc", "[$&]", false), "a[b]cabc");
        assert_eq!(re("b").replace("abcabc", "[$&]", true), "a[b]ca[b]c");
        assert_eq!(re("(a)(b)").replace("ab", "$2$1$$", false), "ba$");
        assert_eq!(re("b").replace("abc", "$`|$'", false), "aa|cc");
        assert_eq!(re("(?<x>b)").replace("abc", "<$<x>>", false), "a<b>c");
        assert_eq!(re("b").replace("abc", "$1$0$", false), "a$1$0$c");
        // $10 is group 1 followed by "0" when there are fewer than ten groups.
        assert_eq!(re("(b)").replace("abc", "$10", false), "ab0c");
        assert_eq!(re("x*").replace("ab", "-", true), "-a-b-");
        assert_eq!(re("é").replace("café", "e", false), "cafe");
    }

    #[test]
    fn javascript_syntax_and_errors() {
        assert!(re(r"^/api/(?=v\d)").test("/api/v2"));
        assert!(re(r"(\w)\1").test("hello"));
        assert!(JsRegex::new("([unclosed").is_err());
        assert!(re("//localhost:..../x/").test("http://localhost:3000/x/"));
    }
}
