//! MCP messages, ported from the web version's mcp.js. Nothing here knows how the messages travel.

use crate::{LONGEST_UNTOLD, LONGEST_WAIT, Reply, tools};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};

/// Versions that say hello once with "initialize", newest first.
pub const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// The version whose clients send it with every message instead.
pub const NEW: &str = "2026-07-28";
const PREFIX: &str = "io.modelcontextprotocol/";

/// The version a message names for itself, which only new clients do.
pub fn modern(m: &Value) -> Option<&Value> {
    m["params"]["_meta"]
        .get("io.modelcontextprotocol/protocolVersion")
        .filter(|v| !v.is_null())
}

fn info() -> Value {
    json!({"name": "refdesk", "title": "Refdesk", "version": env!("CARGO_PKG_VERSION")})
}

/// The progress token of a call that may wait for the person, whose client asks to be told that it is still running:
/// a board_watch, or one that can name files, which they may be asked about.
pub fn waits(m: &Value) -> Option<&Value> {
    let token = &m["params"]["_meta"]["progressToken"];
    let name = m["params"]["name"].as_str().unwrap_or_default();
    let waits = m["jsonrpc"] == "2.0"
        && m["method"] == "tools/call"
        && matches!(name, "board_watch" | "board_edit" | "board_add_image")
        && !m["id"].is_null()
        && modern(m).is_none_or(|v| v == NEW);
    (waits && (token.is_string() || token.is_i64() || token.is_u64())).then_some(token)
}

/// Shorten the wait that a board_watch asks for.
pub fn wait_at_most(m: &mut Value, seconds: u64) {
    let args = &mut m["params"]["arguments"];
    if args.is_null() {
        *args = json!({});
    }
    if let Some(args) = args.as_object_mut() {
        let asked = args.get("seconds").and_then(Value::as_u64);
        args.insert(
            "seconds".into(),
            json!(asked.unwrap_or(seconds).min(seconds)),
        );
    }
}

/// Whether a call names files, which the person may be asked about.
pub fn names_files(m: &Value) -> bool {
    let args = &m["params"]["arguments"];
    let named = |v: &Value| v["path"].is_string();
    match m["params"]["name"].as_str() {
        Some("board_add_image") => named(args),
        Some("board_edit") => args["ops"]
            .as_array()
            .is_some_and(|ops| ops.iter().any(named)),
        _ => false,
    }
}

/// Says that the call with this token still waits. Version 2024-11-05 has no `words`.
pub fn progress(token: &Value, count: u64, words: bool) -> Value {
    let mut params = json!({"progressToken": token, "progress": count});
    if words {
        params["message"] = json!("Waiting for the person");
    }
    json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": params})
}

/// Sets how long a board_watch waits: long only if its client is `told` that it is still running.
fn pace(args: &mut Value, told: bool) {
    if told && args["seconds"].is_null() {
        args["seconds"] = json!(LONGEST_WAIT);
    } else if !told && args["seconds"].as_u64().is_some_and(|s| s > LONGEST_UNTOLD) {
        args["seconds"] = json!(LONGEST_UNTOLD);
    }
}

pub fn error(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({"code": code, "message": message});
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": error})
}

/// Answers one JSON-RPC message. `call` does a tool and returns a CallToolResult. `told` says that progress is
/// being sent for this call. None when no answer is due.
pub fn handle(
    mut m: Value,
    instructions: &str,
    told: bool,
    call: impl FnOnce(&str, Value) -> Value,
) -> Option<Value> {
    let id = m.get("id").cloned().unwrap_or(Value::Null);
    let method = m["method"].as_str().map(str::to_owned);
    if m["jsonrpc"] != "2.0"
        || (method.is_none() && m.get("result").is_none() && m.get("error").is_none())
    {
        return Some(error(id, -32600, "Invalid request", None));
    }
    let method = method.filter(|_| !id.is_null())?;
    let asked = modern(&m).cloned();
    if let Some(asked) = &asked
        && asked != NEW
    {
        let supported: Vec<&str> = std::iter::once(NEW).chain(VERSIONS).collect();
        let data = json!({"supported": supported, "requested": asked});
        return Some(error(
            id,
            -32022,
            "Unsupported protocol version",
            Some(data),
        ));
    }
    let new = asked.is_some();
    // New clients may keep the lists for an hour.
    let mut cached = true;
    let result = match method.as_str() {
        "server/discover" if new => {
            let supported: Vec<&str> = std::iter::once(NEW).chain(VERSIONS).collect();
            json!({"supportedVersions": supported, "capabilities": {"tools": {}}, "instructions": instructions})
        }
        "initialize" if !new => {
            cached = false;
            let asked = m["params"]["protocolVersion"].as_str();
            let version = VERSIONS
                .into_iter()
                .find(|v| asked == Some(v))
                .unwrap_or(VERSIONS[0]);
            json!({"protocolVersion": version, "capabilities": {"tools": {"listChanged": false}}, "serverInfo": info(), "instructions": instructions})
        }
        "ping" if !new => {
            cached = false;
            json!({})
        }
        "tools/list" => json!({"tools": tools()}),
        "resources/list" => json!({"resources": []}),
        "resources/templates/list" => json!({"resourceTemplates": []}),
        "prompts/list" => json!({"prompts": []}),
        "tools/call" => {
            cached = false;
            let name = m["params"]["name"].as_str().unwrap_or_default().to_owned();
            if !tools::known(&name) {
                return Some(error(id, -32602, &format!("Unknown tool: {name}"), None));
            }
            let mut args = match m.pointer_mut("/params/arguments") {
                Some(args) if args.is_object() => args.take(),
                _ => json!({}),
            };
            if name == "board_watch" {
                pace(&mut args, told);
            }
            call(&name, args)
        }
        _ => {
            return Some(error(
                id,
                -32601,
                &format!("Method not found: {method}"),
                None,
            ));
        }
    };
    let mut result = result;
    if new {
        result["resultType"] = json!("complete");
        if cached {
            result["ttlMs"] = json!(3_600_000);
            result["cacheScope"] = json!("public");
        }
        result["_meta"] = json!({ format!("{PREFIX}serverInfo"): info() });
    }
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// What a finished call looks like in MCP.
pub fn result(done: Result<Reply, String>) -> Value {
    match done {
        Ok(reply) => {
            let mut content: Vec<Value> = reply.text.into_iter().map(block).collect();
            content.extend(reply.pictures.into_iter().map(
                |p| json!({"type": "image", "data": B64.encode(p.bytes), "mimeType": p.mime}),
            ));
            json!({"content": content})
        }
        Err(why) => failed(why),
    }
}

pub fn failed(why: impl Into<String>) -> Value {
    json!({"content": [block(why.into())], "isError": true})
}

// Not json!, which would copy the string: it can hold a whole board.
fn block(text: String) -> Value {
    let mut block = json!({"type": "text"});
    block["text"] = Value::String(text);
    block
}

/// The name an app gives for itself in this message.
pub fn name_of(m: &Value) -> Option<String> {
    let p = &m["params"];
    let client = p
        .get("clientInfo")
        .filter(|c| !c.is_null())
        .unwrap_or(&p["_meta"]["io.modelcontextprotocol/clientInfo"]);
    let text = |key: &str| client[key].as_str().filter(|s| !s.is_empty());
    let name = text("title").or_else(|| text("name"))?;
    Some(name.chars().take(60).collect())
}

/// The name people see on an AI's comments: "gemini-cli-mcp-client" becomes "Gemini Cli".
pub fn tidy(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || " ._()-".contains(*c))
        .collect();
    let kept: String = kept.trim().chars().take(60).collect();
    let known = match kept.to_lowercase().as_str() {
        "claude-ai" => Some("Claude"),
        "claude-code" => Some("Claude Code"),
        "openai-mcp" | "chatgpt" => Some("ChatGPT"),
        "cursor-vscode" => Some("Cursor"),
        "visual studio code" | "vscode" => Some("VS Code"),
        _ => None,
    };
    if let Some(known) = known {
        return known.into();
    }
    // Drop "mcp", "client" and "sdk" with the separator before them, unless they start a longer word.
    let bytes = kept.as_bytes();
    let mut rest = String::new();
    let mut at = 0;
    'next: while at < bytes.len() {
        let separated = usize::from(b"-_ ".contains(&bytes[at]));
        for skip in [separated, 0] {
            for word in ["mcp", "client", "sdk"] {
                let end = at + skip + word.len();
                if bytes
                    .get(at + skip..end)
                    .is_some_and(|b| b.eq_ignore_ascii_case(word.as_bytes()))
                    && !bytes.get(end).is_some_and(u8::is_ascii_alphabetic)
                {
                    at = end;
                    continue 'next;
                }
            }
        }
        let c = kept[at..].chars().next().unwrap_or_default();
        rest.push(c);
        at += c.len_utf8();
    }
    let spaced: String = rest
        .split(['-', '_'])
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    // Separators at either end became spaces in the original and were trimmed away.
    let spaced: String = spaced.trim().chars().take(40).collect();
    let mut titled = String::new();
    let mut start = true;
    for c in spaced.chars() {
        if start && c.is_lowercase() {
            titled.extend(c.to_uppercase());
        } else {
            titled.push(c);
        }
        start = c == ' ';
    }
    // Initials read better in capitals, but only as whole words.
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if matches!(word.as_str(), "Cli" | "Ai" | "Ide") {
            word.make_ascii_uppercase();
        }
        out.push_str(word);
        word.clear();
    };
    for c in titled.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    if out.is_empty() { "AI".into() } else { out }
}
