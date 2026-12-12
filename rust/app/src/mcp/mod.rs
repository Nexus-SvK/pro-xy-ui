//! `pro-xy-native mcp` (ADR-024): an MCP server on stdin/stdout, so an AI assistant (Claude
//! Code, …) can look at the running proxy's traffic, check HTTPS, change rules and send
//! requests. It reaches the proxy through the control socket (ADR-022), so it works with the
//! window, `--headless` and the background service, and over SSH:
//! `claude mcp add pro-xy -- ssh work-pc pro-xy-native mcp`.
//!
//! The protocol is JSON-RPC 2.0, one message per line. Written by hand (no new dependency): only
//! initialize, ping and the tools methods are needed.

mod feed;
mod redact;
mod tools;

use std::io::{BufRead, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

const PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "pro-xy is an HTTP(S) debugging proxy on the user's machine: their browser or app sends traffic through it, and its rules (URL replace, auto responses, delays, header and cookie replace) change that traffic. Start with `status`. Look at traffic with `list_requests` and `get_request`; ask the user to reproduce a problem and catch it with `wait_for_request`. For HTTPS certificate errors use `https_check`; `logs` shows what the proxy did. `rules_*` and `set_option` edit ~/.pro-xyrc.json, which the running proxy applies within a second: say what you change. `send_request` and `replay` send requests through the proxy. Secrets (cookies, tokens, OAuth codes) are masked; pass reveal: true only when the user agrees, since they then enter this conversation.";

fn reply(out: &Mutex<std::io::Stdout>, message: &Value) {
    let mut out = out.lock().unwrap_or_else(|e| e.into_inner());
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}

fn result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn tool_list() -> Value {
    let tools: Vec<Value> = tools::list()
        .into_iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": t.schema,
                "annotations": {
                    "readOnlyHint": t.read_only,
                    "destructiveHint": false,
                    "openWorldHint": matches!(t.name, "https_check" | "send_request" | "replay"),
                },
            })
        })
        .collect();
    json!({"tools": tools})
}

/// Answers one message; None for notifications (no id) and for tool calls answered later.
fn handle(
    message: &Value,
    feed: &Arc<feed::Feed>,
    out: &Arc<Mutex<std::io::Stdout>>,
) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("");
            let version = PROTOCOLS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&PROTOCOLS[0]);
            result(
                &id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "pro-xy-native", "title": "pro-xy", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => result(&id, json!({})),
        "tools/list" => result(&id, tool_list()),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let (feed, out) = (feed.clone(), out.clone());
            // A tool may wait (wait_for_request): answer the others meanwhile.
            std::thread::spawn(move || {
                let answer = match tools::call(&feed, &name, &args) {
                    Ok(text) => {
                        json!({"content": [{"type": "text", "text": text}], "isError": false})
                    }
                    Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
                };
                reply(&out, &result(&id, answer));
            });
            return None;
        }
        "resources/list" => result(&id, json!({"resources": []})),
        "prompts/list" => result(&id, json!({"prompts": []})),
        _ => error(&id, -32601, &format!("method not found: {method}")),
    })
}

pub fn run(args: &[String], home: &Path) -> Result<ExitCode, String> {
    if let Some(a) = args.first() {
        if a == "--help" || a == "help" {
            println!(
                "pro-xy-native mcp: an MCP server (stdin/stdout) for AI assistants, on the running pro-xy.\n\n  claude mcp add pro-xy -- pro-xy-native mcp\n  claude mcp add pro-xy-work -- ssh work-pc pro-xy-native mcp\n\nTools: {}",
                tools::list()
                    .iter()
                    .map(|t| t.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return Ok(ExitCode::SUCCESS);
        }
        return Err(format!("unknown option {a} (see pro-xy-native mcp --help)"));
    }
    let feed = feed::Feed::start(home);
    let out = Arc::new(Mutex::new(std::io::stdout()));
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                reply(
                    &out,
                    &error(&Value::Null, -32700, &format!("parse error: {e}")),
                );
                continue;
            }
        };
        let messages = match message {
            Value::Array(batch) => batch,
            one => vec![one],
        };
        for m in &messages {
            if let Some(answer) = handle(m, &feed, &out) {
                reply(&out, &answer);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests;
