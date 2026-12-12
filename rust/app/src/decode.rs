//! Turning captured body bytes into text to show: decompress, charset, JSON formatting.
//! The same rules and flags as the Tauri app's `app/src/lib/traffic/decode.ts`, plus Brotli.

use std::io::Read;

pub struct DecodeInput<'a> {
    pub bytes: &'a [u8],
    /// Media type without parameters ("application/json").
    pub media_type: &'a str,
    pub charset: Option<&'a str>,
    /// `content-encoding` ("gzip", "br", …).
    pub encoding: Option<&'a str>,
    /// Max characters of text to keep.
    pub max_chars: usize,
    /// The bytes are only the start of the body (cut by the app, or the connection broke).
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// Text to show; None for binary bodies.
    pub text: Option<String>,
    /// The text as it was sent, when `text` is reformatted (JSON formatted & sorted).
    pub original: Option<String>,
    /// The text was cut at `max_chars`.
    pub cut: bool,
    /// Notes shown above the body, like "[GZIP decoded]".
    pub flags: Vec<String>,
}

fn is_binary_type(t: &str) -> bool {
    let textual_vnd = t.ends_with("+json")
        || t.ends_with("+xml")
        || (t.starts_with("application/vnd.")
            && (t.contains("json") || t.contains("xml") || t.contains("text")));
    if textual_vnd {
        return false;
    }
    ["image/", "audio/", "video/", "font/"]
        .iter()
        .any(|p| t.starts_with(p))
        || [
            "application/octet-stream",
            "application/pdf",
            "application/zip",
            "application/gzip",
            "application/x-tar",
            "application/x-7z-compressed",
            "application/wasm",
            "application/x-protobuf",
            "application/protobuf",
        ]
        .contains(&t)
        || t.starts_with("application/vnd.")
}

pub fn is_json_type(t: &str) -> bool {
    t == "application/json" || t.ends_with("+json") || t == "text/json"
}

/// JSON with object keys sorted and two-space indent, like the legacy app.
pub fn stable_stringify(value: &serde_json::Value) -> String {
    fn sort(v: &serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(map) => {
                let mut keys: Vec<_> = map.keys().collect();
                keys.sort();
                serde_json::Value::Object(
                    keys.into_iter()
                        .map(|k| (k.clone(), sort(&map[k])))
                        .collect(),
                )
            }
            serde_json::Value::Array(a) => serde_json::Value::Array(a.iter().map(sort).collect()),
            other => other.clone(),
        }
    }
    serde_json::to_string_pretty(&sort(value)).unwrap_or_default()
}

/// Decompresses as far as the data allows, up to `limit` bytes: a cut-off stream still
/// yields its start. Returns the bytes and whether the whole stream was read.
fn decompress(bytes: &[u8], encoding: &str, limit: usize) -> Option<(Vec<u8>, bool)> {
    let mut reader: Box<dyn Read> = match encoding {
        "gzip" | "x-gzip" => Box::new(flate2::read::MultiGzDecoder::new(bytes)),
        "deflate" => {
            // "deflate" is meant to be zlib-wrapped, but some servers send raw deflate.
            if bytes.first().is_some_and(|b| b & 0x0f == 8) {
                Box::new(flate2::read::ZlibDecoder::new(bytes))
            } else {
                Box::new(flate2::read::DeflateDecoder::new(bytes))
            }
        }
        "br" => Box::new(brotli_decompressor::Decompressor::new(bytes, 4096)),
        _ => return None,
    };
    let mut out = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    let mut complete = true;
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                if out.len() >= limit {
                    out.truncate(limit);
                    complete = false;
                    break;
                }
            }
            Err(_) => {
                complete = false;
                break;
            }
        }
    }
    Some((out, complete))
}

fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(1024).any(|&b| b == 0)
}

fn decode_text(bytes: &[u8], charset: Option<&str>) -> String {
    match charset.map(str::to_ascii_lowercase).as_deref() {
        Some(
            "iso-8859-1" | "latin1" | "latin-1" | "windows-1252" | "cp1252" | "us-ascii" | "ascii",
        ) => bytes.iter().map(|&b| b as char).collect(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

pub fn decode_body(input: &DecodeInput) -> Decoded {
    let mut flags = Vec::new();
    let mut bytes = std::borrow::Cow::Borrowed(input.bytes);
    let mut partial = input.partial;
    let encoding = input.encoding.unwrap_or("").trim().to_ascii_lowercase();

    if !bytes.is_empty() && !encoding.is_empty() && encoding != "identity" {
        // Up to ~4 bytes per character kept: enough for the text limit in any charset.
        match decompress(&bytes, &encoding, input.max_chars.saturating_mul(4)) {
            None => {
                flags.push(format!("[{encoding} not decoded]"));
                flags.push(format!("[binary, {} bytes]", bytes.len()));
                return Decoded::binary(flags);
            }
            Some((data, complete)) => {
                if data.is_empty() && !complete {
                    flags.push(format!(
                        "[{} could not be decoded]",
                        encoding.to_uppercase()
                    ));
                    flags.push(format!("[binary, {} bytes]", bytes.len()));
                    return Decoded::binary(flags);
                }
                let name = if encoding == "br" {
                    "BROTLI".to_owned()
                } else {
                    encoding.to_uppercase()
                };
                flags.push(if complete {
                    format!("[{name} decoded]")
                } else {
                    format!("[{name} partly decoded]")
                });
                partial |= !complete;
                bytes = std::borrow::Cow::Owned(data);
            }
        }
    }

    let t = input.media_type;
    if !bytes.is_empty() && (is_binary_type(t) || looks_binary(&bytes)) {
        flags.push(format!("[binary, {} bytes]", bytes.len()));
        return Decoded::binary(flags);
    }

    let mut text = decode_text(&bytes, input.charset);
    let mut original = None;
    if !text.is_empty() && is_json_type(t) {
        if partial {
            flags.push("[JSON not formatted: body incomplete]".to_owned());
        } else {
            match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(v) => {
                    let formatted = stable_stringify(&v);
                    if formatted != text {
                        original = Some(std::mem::replace(&mut text, formatted));
                    }
                    flags.push("[JSON formatted & sorted]".to_owned());
                }
                Err(_) => flags.push("[UNPARSABLE JSON]".to_owned()),
            }
        }
    }
    let mut cut = false;
    if text.chars().count() > input.max_chars {
        text = text.chars().take(input.max_chars).collect();
        flags.push(format!(
            "[text cut at {} characters]",
            group_thousands(input.max_chars)
        ));
        cut = true;
    }
    if let Some(o) = &mut original
        && o.chars().count() > input.max_chars
    {
        *o = o.chars().take(input.max_chars).collect();
        cut = true;
    }
    Decoded {
        text: Some(text),
        original,
        cut,
        flags,
    }
}

impl Decoded {
    fn binary(flags: Vec<String>) -> Self {
        Self {
            text: None,
            original: None,
            cut: false,
            flags,
        }
    }
}

/// 1048576 -> "1,048,576".
pub fn group_thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn input<'a>(
        bytes: &'a [u8],
        media_type: &'a str,
        encoding: Option<&'a str>,
    ) -> DecodeInput<'a> {
        DecodeInput {
            bytes,
            media_type,
            charset: None,
            encoding,
            max_chars: 1 << 20,
            partial: false,
        }
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    #[test]
    fn formats_json_sorted_like_the_legacy_app() {
        let d = decode_body(&input(
            br#"{"b":1,"a":{"d":[3,{"z":0,"y":1}],"c":null}}"#,
            "application/json",
            None,
        ));
        assert_eq!(d.flags, ["[JSON formatted & sorted]"]);
        assert_eq!(
            d.text.unwrap(),
            "{\n  \"a\": {\n    \"c\": null,\n    \"d\": [\n      3,\n      {\n        \"y\": 1,\n        \"z\": 0\n      }\n    ]\n  },\n  \"b\": 1\n}"
        );
        assert_eq!(
            decode_body(&input(b"{\"x\":", "application/json", None)).flags,
            ["[UNPARSABLE JSON]"]
        );
    }

    #[test]
    fn gunzips_and_reports_cut_streams() {
        let d = decode_body(&input(
            &gzip(br#"{"b":2,"a":1}"#),
            "application/json",
            Some("gzip"),
        ));
        assert_eq!(d.flags, ["[GZIP decoded]", "[JSON formatted & sorted]"]);
        let big: String = (0..5000).map(|i| format!("{{\"i\":{i}}},")).collect();
        let zipped = gzip(big.as_bytes());
        let mut cut = input(
            &zipped[..zipped.len() / 2],
            "application/json",
            Some("gzip"),
        );
        cut.partial = true;
        let d = decode_body(&cut);
        assert_eq!(
            d.flags,
            [
                "[GZIP partly decoded]",
                "[JSON not formatted: body incomplete]"
            ]
        );
        assert!(d.text.unwrap().starts_with("{\"i\":0},"));
    }

    #[test]
    fn keeps_the_sent_text_only_when_formatting_changed_it() {
        let d = decode_body(&input(br#"{"b":1,"a":[1,2]}"#, "application/json", None));
        assert_eq!(d.original.as_deref(), Some(r#"{"b":1,"a":[1,2]}"#));
        assert_ne!(d.text.as_deref(), d.original.as_deref());
        let already = d.text.clone().unwrap();
        let again = decode_body(&input(already.as_bytes(), "application/json", None));
        assert_eq!((again.original, again.text), (None, Some(already)));
        let plain = decode_body(&input(b"{not json", "text/plain", None));
        assert_eq!(plain.original, None);
    }

    #[test]
    fn binary_charset_and_limits() {
        let png = [0x89, b'P', b'N', b'G', 0, 0, 1, 2];
        assert_eq!(
            decode_body(&input(&png, "image/png", None)),
            Decoded::binary(vec!["[binary, 8 bytes]".into()])
        );
        assert_eq!(decode_body(&input(&png, "", None)).text, None);
        let mut latin = input(&[b'c', b'a', b'f', 0xe9], "text/plain", None);
        latin.charset = Some("ISO-8859-1");
        assert_eq!(decode_body(&latin).text.unwrap(), "café");
        let mut long = input(&[b'x'; 5000], "text/plain", None);
        long.max_chars = 1000;
        let d = decode_body(&long);
        assert_eq!(d.text.unwrap().len(), 1000);
        assert_eq!(d.flags, ["[text cut at 1,000 characters]"]);
        assert_eq!(
            decode_body(&input(&[1, 2, 3], "", Some("zstd"))).flags,
            ["[zstd not decoded]", "[binary, 3 bytes]"]
        );
    }
}
