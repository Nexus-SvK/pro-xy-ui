//! Sending a composed or replayed request through pro-xy, so it shows in the traffic list
//! like any other request. The legacy app did this by switching NW.js's own proxy setting.

use std::io::Read;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Outgoing {
    pub method: String,
    pub url: String,
    /// In order; repeated names are sent as separate headers.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// The first `body_limit` bytes of the body, as sent (maybe gzipped).
    pub body: Vec<u8>,
    /// Bytes read, up to `body_limit + 1` (more than the limit means the body was cut).
    pub body_bytes: usize,
    pub truncated: bool,
    pub millis: u64,
}

/// Headers the HTTP client computes itself; sending the captured ones would be wrong.
const COMPUTED: &[&str] = &[
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-connection",
];

pub fn send(
    req: &Outgoing,
    proxy_url: &str,
    body_limit: usize,
    timeout: Duration,
) -> Result<Answer, String> {
    let url = reqwest::Url::parse(req.url.trim()).map_err(|e| format!("Invalid URL: {e}"))?;
    if url.scheme() != "http" {
        return Err("Only http:// URLs can go through pro-xy: it doesn't tunnel HTTPS.".to_owned());
    }
    let method = reqwest::Method::from_bytes(req.method.trim().as_bytes())
        .map_err(|_| format!("Invalid method \"{}\"", req.method))?;
    let proxy = reqwest::Proxy::http(proxy_url)
        .map_err(|e| format!("Invalid proxy address {proxy_url}: {e}"))?;
    let client = reqwest::blocking::Client::builder()
        .proxy(proxy)
        // Show redirects as they are, like the traffic list does.
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|e| e.to_string())?;

    let mut builder = client.request(method, url);
    for (name, value) in &req.headers {
        if COMPUTED.contains(&name.to_ascii_lowercase().as_str()) {
            continue;
        }
        let name = reqwest::header::HeaderName::from_bytes(name.trim().as_bytes())
            .map_err(|_| format!("Invalid header name \"{name}\""))?;
        let value = reqwest::header::HeaderValue::from_str(value.trim())
            .map_err(|_| format!("Invalid value for header \"{name}\""))?;
        builder = builder.header(name, value);
    }
    if !req.body.is_empty() {
        builder = builder.body(req.body.clone());
    }

    let started = Instant::now();
    let response = builder.send().map_err(|e| describe(&e, proxy_url))?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_owned(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect();
    let mut body = Vec::new();
    let read = response
        .take(body_limit as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|e| format!("Reading the response failed: {e}"))?;
    let truncated = read > body_limit;
    body.truncate(body_limit);
    Ok(Answer {
        status,
        headers,
        body,
        body_bytes: read,
        truncated,
        millis: started.elapsed().as_millis() as u64,
    })
}

fn describe(e: &reqwest::Error, proxy_url: &str) -> String {
    if e.is_timeout() {
        "No answer in time (the request timed out).".to_owned()
    } else if e.is_connect() {
        format!("Cannot reach pro-xy at {proxy_url}. Is it running?")
    } else {
        let mut text = e.to_string();
        let mut source = std::error::Error::source(e);
        while let Some(s) = source {
            text = format!("{text}: {s}");
            source = s.source();
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// A stand-in for pro-xy: records what arrives and answers with `reply`.
    fn fake_proxy(reply: &'static [u8]) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                head.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            head.push_str(&String::from_utf8(body).unwrap());
            tx.send(head).unwrap();
            let mut stream = stream;
            stream.write_all(reply).unwrap();
        });
        (format!("http://{addr}"), rx)
    }

    fn outgoing(url: &str) -> Outgoing {
        Outgoing {
            method: "POST".into(),
            url: url.into(),
            headers: vec![
                ("Content-Type".into(), "application/json".into()),
                ("X-Twice".into(), "a".into()),
                ("X-Twice".into(), "b".into()),
                ("Content-Length".into(), "999".into()),
            ],
            body: r#"{"a":1}"#.into(),
        }
    }

    #[test]
    fn sends_through_the_proxy_with_an_absolute_url_headers_and_body() {
        let (proxy, seen) = fake_proxy(
            b"HTTP/1.1 201 Created\r\nContent-Type: text/plain\r\nContent-Length: 5\r\n\r\nhello",
        );
        let answer = send(
            &outgoing("http://api.example.test/items?x=1"),
            &proxy,
            1024,
            Duration::from_secs(5),
        )
        .unwrap();
        let request = seen.recv().unwrap();
        assert!(
            request.starts_with("POST http://api.example.test/items?x=1 HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(
            request.contains("content-type: application/json\r\n"),
            "{request}"
        );
        assert!(
            request.contains("x-twice: a\r\n") && request.contains("x-twice: b\r\n"),
            "{request}"
        );
        // The captured content-length is replaced by the real one.
        assert!(
            request.contains("content-length: 7\r\n") && !request.contains("999"),
            "{request}"
        );
        assert!(request.ends_with(r#"{"a":1}"#), "{request}");
        assert_eq!(answer.status, 201);
        assert_eq!(answer.body, b"hello");
        assert!(!answer.truncated);
        assert!(
            answer
                .headers
                .contains(&("content-type".into(), "text/plain".into()))
        );
    }

    #[test]
    fn cuts_long_bodies_at_the_limit() {
        let (proxy, _seen) = fake_proxy(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n0123456789");
        let answer = send(
            &outgoing("http://a.test/"),
            &proxy,
            4,
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(answer.body, b"0123");
        assert!(answer.truncated);
    }

    #[test]
    fn explains_what_it_refuses() {
        let err = send(
            &outgoing("https://a.test/"),
            "http://127.0.0.1:1",
            10,
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(err.contains("doesn't tunnel HTTPS"), "{err}");
        let mut bad = outgoing("http://a.test/");
        bad.method = "GE T".into();
        assert!(
            send(&bad, "http://127.0.0.1:1", 10, Duration::from_secs(1))
                .unwrap_err()
                .contains("Invalid method")
        );
        let free = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let err = send(
            &outgoing("http://a.test/"),
            &format!("http://{free}"),
            10,
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(err.contains("Cannot reach pro-xy"), "{err}");
    }
}
