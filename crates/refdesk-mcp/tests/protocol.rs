//! Transcripts and names, checked against what the web version's mcp.js answered to the same input
//! (tests/fixtures, produced by running it under node).

mod common;

use common::*;
use refdesk_mcp::{Agent, Host, Reply, Server, Stop, tools};
use serde_json::{Value, json};
use std::sync::Arc;

/// The host the fixtures were made with.
struct Same;
impl Host for Same {
    fn call(&self, _: &Agent, tool: &str, _: Value, _: &Stop) -> Result<Reply, String> {
        match tool {
            "board_history" => Err("nothing to do".into()),
            _ => Ok(Reply::text(format!("did {tool}"))),
        }
    }
}

/// Leaves out what is meant to differ: the tool list, the instructions and the version.
fn strip(mut reply: Value) -> Value {
    if let Value::Array(many) = reply {
        return Value::Array(many.into_iter().map(strip).collect());
    }
    if let Some(result) = reply.get_mut("result").and_then(Value::as_object_mut) {
        for (name, with) in [("tools", "TOOLS"), ("instructions", "I")] {
            if let Some(v) = result.get_mut(name) {
                *v = json!(with);
            }
        }
        if let Some(info) = result.get_mut("serverInfo") {
            info.as_object_mut().unwrap().remove("version");
        }
        if let Some(meta) = result.get_mut("_meta") {
            meta["io.modelcontextprotocol/serverInfo"]
                .as_object_mut()
                .unwrap()
                .remove("version");
        }
    }
    reply
}

fn fixture(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn stdio_answers_as_the_web_version_did() {
    for case in fixture("transcript.json")["handled"].as_array().unwrap() {
        let mut out = Vec::new();
        let line = format!("{}\n", case["send"]);
        refdesk_mcp::serve(&Same, line.as_bytes(), &mut out).unwrap();
        let got = if out.is_empty() {
            Value::Null
        } else {
            strip(serde_json::from_slice(&out).unwrap())
        };
        assert_eq!(got, case["got"], "to {line}");
    }
}

#[test]
fn http_answers_as_the_web_version_did() {
    let mut server = Server::new(Arc::new(Same));
    let key = "k".repeat(32);
    let port = server.listen_http(&key, 0..=0).unwrap();
    for case in fixture("transcript.json")["http"].as_array().unwrap() {
        let mut headers = format!("host: localhost:{port}\r\n");
        for (name, value) in case["headers"].as_object().unwrap() {
            headers += &format!("{name}: {}\r\n", value.as_str().unwrap());
        }
        let body = case["body"].as_str().unwrap();
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let method = case["method"].as_str().unwrap();
        std::io::Write::write_all(
            &mut stream,
            format!(
                "{method} /mcp/{key} HTTP/1.1\r\n{headers}content-length: {}\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .unwrap();
        let (status, head, got) = response(stream);
        let got = if got.is_empty() {
            Value::Null
        } else {
            strip(serde_json::from_str(&got).unwrap())
        };
        assert_eq!(u64::from(status), case["status"], "{method} {body} {got}");
        assert_eq!(got, case["got"], "{method} {body}");
        assert_eq!(status == 405, head.contains("allow: POST"), "{head}");
    }
}

#[test]
fn names_are_tidied_as_the_web_version_did() {
    let host = Arc::new(Fake::default());
    let cases = fixture("names.json");
    for case in cases.as_array().unwrap() {
        let init = rpc(
            1,
            "initialize",
            json!({"clientInfo": {"name": case[0], "version": "1"}}),
        );
        let input = format!("{init}\n{}\n", tool(2, "board_read", json!({})));
        refdesk_mcp::serve(&*host, input.as_bytes(), std::io::sink()).unwrap();
        let name = host.log.lock().unwrap().last().unwrap().0.name.clone();
        assert_eq!(name, case[1].as_str().unwrap(), "for {}", case[0]);
    }
}

#[test]
fn one_tool_list_serves_old_gtk_and_web_clients() {
    let list = tools().as_array().unwrap();
    let names: Vec<&str> = list.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "board_read",
            "board_view",
            "board_edit",
            "board_add_image",
            "board_focus",
            "board_history"
        ]
    );
    let props = |name: &str| {
        let tool = list.iter().find(|t| t["name"] == name).unwrap();
        tool["inputSchema"]["properties"]
            .as_object()
            .unwrap()
            .clone()
    };
    let has = |name: &str, wanted: &[&str]| {
        let props = props(name);
        for w in wanted {
            assert!(props.contains_key(*w), "{name} lacks {w}");
        }
    };
    has("board_read", &["ids", "search", "offset", "limit"]);
    has("board_view", &["id", "ids", "all", "region", "width"]);
    has("board_edit", &["ops", "fit", "revision"]);
    has(
        "board_focus",
        &["id", "view", "group", "region", "revision"],
    );
    has("board_history", &["direction", "revision"]);
    has(
        "board_add_image",
        &["svg", "data", "path", "x", "y", "width"],
    );
    // Every field of every operation the GTK editor knew.
    let op = props("board_edit")["ops"]["items"]["properties"].clone();
    for field in [
        "op", "id", "ids", "how", "x", "y", "width", "height", "bounds", "scale", "text", "color",
        "size", "path", "points",
    ] {
        assert!(op.get(field).is_some(), "ops lack {field}");
    }
    let kinds = op["op"]["enum"].as_array().unwrap();
    assert_eq!(kinds.len(), 19);
    for kind in [
        "image",
        "crop",
        "arrange",
        "update",
        "transform",
        "rect",
        "reply",
    ] {
        assert!(kinds.contains(&json!(kind)), "{kind}");
    }
    // Nothing is advertised that this build rejects or ignores.
    let list_text = tools().to_string();
    for absent in [
        "figure",
        "pose",
        "joints",
        "paint",
        "cutout",
        "labels",
        "\"url\"",
        "\"name\":{",
        "camera",
        "\"look\"",
        // The person talks with the AI in its own app.
        "board_say",
        "board_watch",
        "\"say\"",
    ] {
        assert!(!list_text.contains(absent), "{absent}");
    }
    // What a session pays for the list, so that it does not grow unnoticed.
    let size = tools().to_string().len();
    println!("tools/list is {size} bytes");
    assert!(size < 8_000, "{size}");
}
