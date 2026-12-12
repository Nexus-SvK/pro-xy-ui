//! "Search requests": which captured requests contain a text, anywhere a person would look:
//! URL (and the original URL), headers, and bodies as the inspector shows them. Matching
//! ignores ASCII case, like the inspector's Ctrl+F.

use crate::store::Exchange;

/// A search term, ready to match many requests.
pub struct Term {
    lower: Vec<u8>,
    /// The first byte in both cases, for jumping to candidates.
    first: (u8, u8),
}

impl Term {
    /// None for an empty (or all-space) term: no search.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let lower = text.as_bytes().to_ascii_lowercase();
        let first = (lower[0], lower[0].to_ascii_uppercase());
        Some(Self { lower, first })
    }

    /// Whether `hay` contains the term, ignoring ASCII case.
    pub fn in_text(&self, hay: &str) -> bool {
        let (hay, n) = (hay.as_bytes(), self.lower.len());
        if hay.len() < n {
            return false;
        }
        let last_start = hay.len() - n;
        let mut from = 0;
        while from <= last_start {
            let Some(at) = memchr::memchr2(self.first.0, self.first.1, &hay[from..=last_start])
            else {
                return false;
            };
            let start = from + at;
            if hay[start..start + n].eq_ignore_ascii_case(&self.lower) {
                return true;
            }
            from = start + 1;
        }
        false
    }

    /// Whether the request contains the term anywhere the inspector shows.
    pub fn in_exchange(&self, ex: &Exchange) -> bool {
        let headers = |list: &[(String, String)]| {
            list.iter().any(|(k, v)| self.in_text(k) || self.in_text(v))
        };
        self.in_text(&ex.url)
            || ex.orig_url.as_deref().is_some_and(|u| self.in_text(u))
            || self.in_text(&ex.method)
            || ex.status.is_some_and(|s| self.in_text(&s.to_string()))
            || headers(&ex.req_headers)
            || headers(&ex.res_headers)
            || ex.req.text.as_deref().is_some_and(|t| self.in_text(t))
            || ex.res.text.as_deref().is_some_and(|t| self.in_text(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_text_ignoring_ascii_case() {
        let t = Term::new("  Order-42 ").unwrap();
        assert!(t.in_text("{\"id\": \"ORDER-42\"}"));
        assert!(t.in_text("order-42"));
        assert!(!t.in_text("order-4"));
        assert!(!t.in_text("order 42"));
        assert!(Term::new("   ").is_none());
        // Starting with a non-letter, and at the very end.
        let digits = Term::new("42}").unwrap();
        assert!(digits.in_text("{\"n\": 42}"));
        // Non-ASCII text is matched as written.
        let cafe = Term::new("café").unwrap();
        assert!(cafe.in_text("un CAFé"));
        assert!(!cafe.in_text("un CAFÉ"));
        // A repeated first byte doesn't hide a later match.
        assert!(Term::new("aab").unwrap().in_text("aaab"));
    }

    /// How long a search over a full list takes: `cargo test --release -- --ignored search_speed --nocapture`.
    #[test]
    #[ignore = "a timing, not a check"]
    fn search_speed() {
        let body: String = (0..2000)
            .map(|i| format!("{{\"id\":{i},\"name\":\"item {i}\",\"tags\":[\"a\",\"b\"]}},"))
            .collect();
        let text = &body[..100_000.min(body.len())];
        let t = Term::new("not-there-zz").unwrap();
        let started = std::time::Instant::now();
        let mut hits = 0;
        for _ in 0..1000 {
            hits += usize::from(t.in_text(text));
        }
        println!(
            "1,000 bodies of {} KB, no match: {:?} ({hits} hits)",
            text.len() / 1024,
            started.elapsed()
        );
    }
}
