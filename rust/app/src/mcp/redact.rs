//! Secrets masked before traffic leaves for the MCP client (ADR-024): what the tools return
//! goes into an AI model's context, and captured traffic holds session cookies, OAuth codes and
//! tokens. A tool shows them only when asked with `reveal: true`.
//!
//! Masked: the values of credential headers and cookies, sensitive URL and form parameters,
//! sensitive JSON fields, and anything shaped like a JWT. A masked value keeps its length and
//! last four characters, so two of them can still be compared ("the same session?").

/// Header names whose whole value is a credential.
const SECRET_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "x-auth-token",
    "x-access-token",
    "x-csrf-token",
    "x-xsrf-token",
];

/// URL, form and JSON field names whose value is a credential (compared ignoring case and
/// `_`/`-`).
const SECRET_FIELDS: &[&str] = &[
    "code",
    "accesstoken",
    "refreshtoken",
    "idtoken",
    "token",
    "clientsecret",
    "secret",
    "password",
    "passwd",
    "apikey",
    "sessionstate",
    "assertion",
    "samlresponse",
    "authorization",
    "csrftoken",
    "xsrftoken",
];

fn normalized(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

fn secret_field(name: &str) -> bool {
    let n = normalized(name);
    SECRET_FIELDS.contains(&n.as_str()) || n.ends_with("token") || n.ends_with("secret")
}

/// `‹hidden: 32 chars …EC0F›`; short values are hidden entirely.
pub fn mask(value: &str) -> String {
    let n = value.chars().count();
    if n == 0 {
        return String::new();
    }
    if n < 12 {
        return format!("‹hidden: {n} chars›");
    }
    let tail: String = value.chars().skip(n - 4).collect();
    format!("‹hidden: {n} chars …{tail}›")
}

/// A header's value as it may be shown.
pub fn header_value(name: &str, value: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if SECRET_HEADERS.contains(&lower.as_str()) {
        // Keep the scheme: "Bearer ‹hidden…›" still says which kind of credential.
        return match value.split_once(' ') {
            Some((scheme, rest)) if !scheme.is_empty() && scheme.len() < 20 => {
                format!("{scheme} {}", mask(rest))
            }
            _ => mask(value),
        };
    }
    if lower == "cookie" {
        return value
            .split(';')
            .map(|pair| match pair.split_once('=') {
                Some((k, v)) => format!("{k}={}", mask(v)),
                None => pair.to_owned(),
            })
            .collect::<Vec<_>>()
            .join(";");
    }
    if lower == "set-cookie" {
        // The value is secret; its attributes (Path, HttpOnly, SameSite…) are what one debugs.
        let (first, attrs) = value.split_once(';').unwrap_or((value, ""));
        let first = match first.split_once('=') {
            Some((k, v)) => format!("{k}={}", mask(v)),
            None => first.to_owned(),
        };
        return if attrs.is_empty() {
            first
        } else {
            format!("{first};{attrs}")
        };
    }
    if lower.contains("token") || lower.contains("secret") || lower.contains("password") {
        return mask(value);
    }
    text(value)
}

/// A named value of any kind (a header, a query parameter, a cookie in a HAR file).
pub fn pair_value(name: &str, value: &str) -> String {
    if secret_field(name) {
        mask(value)
    } else {
        header_value(name, value)
    }
}

/// `name=value` pairs separated by `&` (a query, a fragment, a form body): secret values masked.
fn pairs(text: &str) -> String {
    text.split('&')
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) if secret_field(&percent_decoded(k)) => format!("{k}={}", mask(v)),
            _ => pair.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("&")
}

fn percent_decoded(s: &str) -> String {
    url::form_urlencoded::parse(format!("{s}=").as_bytes())
        .next()
        .map_or_else(|| s.to_owned(), |(k, _)| k.into_owned())
}

/// A URL (or a text holding URLs, such as a Location header or a log line): secret query and
/// fragment parameters masked, and JWTs anywhere.
pub fn url(text_in: &str) -> String {
    let mut out = String::with_capacity(text_in.len());
    // Each `?` or `#` starts parameters that run to whitespace, a quote or another `#`.
    let mut rest = text_in;
    while let Some(i) = rest.find(['?', '#']) {
        out.push_str(&rest[..=i]);
        rest = &rest[i + 1..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '#'))
            .unwrap_or(rest.len());
        out.push_str(&pairs(&rest[..end]));
        rest = &rest[end..];
    }
    out.push_str(rest);
    jwts(&out)
}

/// Any text: JWTs masked, and the values of secret fields in JSON (`"token": "…"`) and in
/// `name=value&…` forms and URLs.
pub fn text(body: &str) -> String {
    let body = json_fields(body);
    let body = if looks_like_form(&body) {
        pairs(&body)
    } else {
        url(&body)
    };
    jwts(&body)
}

fn looks_like_form(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && !s.contains(char::is_whitespace)
        && !s.starts_with(['{', '[', '<'])
        && s.split('&').all(|p| p.contains('='))
}

/// `"name": "value"` with a secret name: the string value masked (any JSON layout).
fn json_fields(body: &str) -> String {
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len());
    let mut i = 0;
    let mut copied = 0;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let Some(key_end) = string_end(bytes, i + 1) else {
            break;
        };
        let key = &body[i + 1..key_end];
        let mut j = key_end + 1;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        // In JSON, "code" is usually an error code, not an OAuth code: left alone.
        if j < bytes.len() && bytes[j] == b':' && secret_field(key) && normalized(key) != "code" {
            j += 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len()
                && bytes[j] == b'"'
                && let Some(value_end) = string_end(bytes, j + 1)
            {
                out.push_str(&body[copied..=j]);
                out.push_str(&mask(&body[j + 1..value_end]));
                copied = value_end;
                i = value_end + 1;
                continue;
            }
        }
        i = key_end + 1;
    }
    out.push_str(&body[copied..]);
    out
}

/// The index of the `"` closing a JSON string that starts at `from`.
fn string_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i),
            b'\n' => return None,
            _ => i += 1,
        }
    }
    None
}

fn is_b64url(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// `eyJ….….…` (a JSON Web Token: header, payload, signature): masked wherever it appears.
fn jwts(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut i = 0;
    while let Some(off) = text[i..].find("eyJ") {
        let start = i + off;
        if start > 0 && is_b64url(bytes[start - 1]) {
            i = start + 3;
            continue;
        }
        let mut end = start;
        let mut dots = 0;
        while end < bytes.len() && (is_b64url(bytes[end]) || bytes[end] == b'.') {
            dots += usize::from(bytes[end] == b'.');
            end += 1;
        }
        if dots >= 2 && end - start > 20 {
            out.push_str(&text[copied..start]);
            out.push_str(&mask(&text[start..end]));
            copied = end;
        }
        i = end.max(start + 3);
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const JWT: &str = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";

    #[test]
    fn credential_headers_and_cookies() {
        assert_eq!(
            header_value("Authorization", &format!("Bearer {JWT}")),
            format!("Bearer ‹hidden: {} chars …sR8U›", JWT.len())
        );
        assert_eq!(
            header_value(
                "cookie",
                "JSESSIONID=47C9C8376A322E8596386F8680D9EC0F; theme=dark"
            ),
            "JSESSIONID=‹hidden: 32 chars …EC0F›; theme=‹hidden: 4 chars›"
        );
        assert_eq!(
            header_value(
                "set-cookie",
                "JSESSIONID=B0755AFCA9B5527F2B7FDCE687CB9137; Path=/uroanps/svc; HttpOnly"
            ),
            "JSESSIONID=‹hidden: 32 chars …9137›; Path=/uroanps/svc; HttpOnly"
        );
        assert_eq!(header_value("accept", "text/html"), "text/html");
        assert_eq!(header_value("x-my-token", "abc"), "‹hidden: 3 chars›");
    }

    #[test]
    fn oauth_parameters_in_urls_and_redirects() {
        let callback = "http://pro-xy:8080/svc/login/oauth2/code/uniqa?state=BnW05trDb2dO3Al&code=7a1c9e2f-1111-2222-3333-444455556666.aaa&session_state=xyz";
        let shown = url(callback);
        assert!(
            shown.contains("state=BnW05trDb2dO3Al"),
            "state is no secret: {shown}"
        );
        assert!(!shown.contains("7a1c9e2f"), "{shown}");
        assert!(shown.contains("code=‹hidden:"), "{shown}");
        assert!(shown.contains("session_state=‹hidden"), "{shown}");
        // In a fragment (implicit flow), and inside a log line.
        let line =
            "Replaced 'https://app.test/#access_token=abcdefghijklmnop&token_type=bearer' for x";
        let shown = url(line);
        assert!(!shown.contains("abcdefghijklmnop"), "{shown}");
        assert!(shown.contains("token_type=bearer"), "{shown}");
        assert_eq!(url("http://a.test/x?q=1"), "http://a.test/x?q=1");
    }

    #[test]
    fn bodies_json_forms_and_jwts() {
        let json = r#"{"access_token": "abcdefghijklmnopqrstuvwxyz", "expires_in": 300, "user": {"password":"hunter2"}, "name": "Ada"}"#;
        let shown = text(json);
        assert!(!shown.contains("abcdefghijklmnop"), "{shown}");
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(shown.contains(r#""expires_in": 300"#) && shown.contains(r#""name": "Ada""#));
        assert_eq!(
            text(r#"{"code": "INVALID_GRANT"}"#),
            r#"{"code": "INVALID_GRANT"}"#
        );
        let form = "grant_type=authorization_code&code=SplxlOBeZQQYbYS6WxSbIA&client_secret=s3cr3t-value-long&redirect_uri=http%3A%2F%2Fa";
        let shown = text(form);
        assert!(
            shown.starts_with("grant_type=authorization_code&code=‹hidden"),
            "{shown}"
        );
        assert!(!shown.contains("s3cr3t"), "{shown}");
        assert!(shown.ends_with("redirect_uri=http%3A%2F%2Fa"), "{shown}");
        let shown = text(&format!("token in text: {JWT} end"));
        assert_eq!(shown, format!("token in text: {} end", mask(JWT)));
        assert_eq!(text("plain words, no secrets"), "plain words, no secrets");
    }
}
