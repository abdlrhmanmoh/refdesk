//! The address on 127.0.0.1: what gets in, what is turned away, and what happens to calls in progress.

mod common;

use common::*;
use refdesk_mcp::{PORTS, Server, new_key};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::Shutdown,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

fn ping() -> Value {
    rpc(1, "ping", json!({}))
}

#[test]
fn only_the_right_key_host_and_origin_get_in() {
    let w = Window::open();
    let (path, port, key) = (w.path(), w.port, &w.key);
    let call = tool(1, "board_read", json!({})).to_string();
    let status = |path: &str, headers: &str| w.raw(&w.request("POST", path, headers, &call)).0;

    assert_eq!(status(&path, "host: evil.example\r\n"), 403);
    assert_eq!(
        status(&path, &format!("host: 127.0.0.1:{}\r\n", port + 1)),
        403
    );
    assert_eq!(status(&path, "host: 127.0.0.1\r\n"), 403);
    for origin in [
        "https://evil.example",
        "null",
        &format!("https://127.0.0.1:{port}"),
    ] {
        assert_eq!(
            status(&path, &format!("origin: {origin}\r\n")),
            403,
            "{origin}"
        );
    }
    let wrong = [
        format!("/mcp/{}", "a".repeat(32)),
        format!("/mcp/{}", &key[..31]),
        format!("/mcp/{key}a"),
        format!("/mcp/{key}/"),
        format!("/{key}"),
        "/mcp/".into(),
        "/".into(),
    ];
    for path in wrong {
        assert_eq!(status(&path, ""), 404, "{path}");
    }
    let no_host = format!("POST {path} HTTP/1.1\r\ncontent-length: 0\r\n\r\n");
    assert_eq!(w.raw(no_host.as_bytes()).0, 403);
    assert!(
        w.host.log.lock().unwrap().is_empty(),
        "nothing reached the board"
    );

    assert_eq!(status(&path, &format!("host: localhost:{port}\r\n")), 200);
    assert_eq!(
        status(&path, &format!("origin: http://localhost:{port}\r\n")),
        200
    );
    assert_eq!(status(&format!("{path}?x=1"), ""), 200);
    assert_eq!(w.raw(&w.request("GET", &path, "", "")).0, 405);
    assert_eq!(w.host.log.lock().unwrap().len(), 3);
}

fn chunked(w: &Window, chunks: &str) -> u16 {
    let request = format!(
        "POST {} HTTP/1.1\r\nhost: 127.0.0.1:{}\r\ntransfer-encoding: chunked\r\n\r\n{chunks}",
        w.path(),
        w.port
    );
    w.raw(request.as_bytes()).0
}

#[test]
fn chunked_bodies_and_limits() {
    let w = Window::open();
    let message = tool(1, "board_read", json!({})).to_string();
    let (a, b) = message.split_at(17);
    let good = format!(
        "{:x};ext=1\r\n{a}\r\n{:X}\r\n{b}\r\n0\r\nx-trailer: 1\r\n\r\n",
        a.len(),
        b.len()
    );
    assert_eq!(chunked(&w, &good), 200);
    assert_eq!(chunked(&w, "zz\r\n{}\r\n0\r\n\r\n"), 400);
    assert_eq!(
        chunked(&w, "2\r\n{}xx0\r\n\r\n"),
        400,
        "no line end after the data"
    );
    assert_eq!(chunked(&w, "ffffffffffffffff\r\n"), 413);
    assert_eq!(chunked(&w, "1800001\r\n"), 413);
    assert_eq!(chunked(&w, &format!("{}\r\n", "1".repeat(5000))), 400);

    let head = |headers: &str| {
        let request = format!(
            "POST {} HTTP/1.1\r\nhost: 127.0.0.1:{}\r\n{headers}\r\n",
            w.path(),
            w.port
        );
        w.raw(request.as_bytes()).0
    };
    assert_eq!(head("content-length: 25165825\r\n"), 413);
    assert_eq!(head("content-length: -1\r\n"), 400);
    assert_eq!(
        head("content-length: 2\r\ntransfer-encoding: chunked\r\n"),
        400
    );
    assert_eq!(head("content-length: 2\r\ncontent-length: 3\r\n"), 400);
    assert_eq!(head("transfer-encoding: gzip\r\n"), 400);
    assert_eq!(head("host: evil.example\r\n"), 400, "two hosts");
    assert_eq!(head(&format!("x: {}\r\n", "a".repeat(40_000))), 400);
    assert_eq!(head(&"x: 1\r\n".repeat(10_000)), 400);

    // A body larger than is allowed, actually sent: the answer still arrives.
    let big = "x".repeat((24 << 20) + 1);
    assert_eq!(w.raw(&w.request("POST", &w.path(), "", &big)).0, 413);
    assert_eq!(w.host.log.lock().unwrap().len(), 1);
}

#[test]
fn a_large_message_and_expect_continue() {
    let w = Window::open();
    let data = "A".repeat(16 << 20);
    let call = tool(1, "board_add_image", json!({"data": data})).to_string();
    let request = w.request("POST", &w.path(), "expect: 100-continue\r\n", &call);
    let mut stream = w.connect();
    let body_at = request.len() - call.len();
    stream.write_all(&request[..body_at]).unwrap();
    let mut go_on = [0; 25];
    stream.read_exact(&mut go_on).unwrap();
    assert!(go_on.starts_with(b"HTTP/1.1 100"));
    stream.write_all(&request[body_at..]).unwrap();
    assert_eq!(response(stream).0, 200);
    let log = w.host.log.lock().unwrap();
    assert_eq!(log[0].2["data"].as_str().unwrap().len(), 16 << 20);
}

#[test]
fn truncated_and_damaged_requests_do_no_harm() {
    let w = Window::open();
    let good = w.request(
        "POST",
        &w.path(),
        "",
        &tool(1, "board_read", json!({})).to_string(),
    );
    let send = |bytes: &[u8]| {
        let mut stream = w.connect();
        let _ = stream.write_all(bytes);
        let _ = stream.shutdown(Shutdown::Write);
        response(stream).0
    };
    for cut in 0..good.len() {
        let status = send(&good[..cut]);
        assert!(matches!(status, 0 | 400 | 403 | 404), "{cut}: {status}");
    }
    // Every byte damaged in turn, and some junk.
    for at in 0..good.len() {
        let mut bad = good.clone();
        bad[at] ^= 0x55 + (at % 7) as u8;
        send(&bad);
    }
    for junk in [
        &b"\xff\xfe\0\0\r\n\r\n"[..],
        b"\r\n\r\n",
        b"GET\r\n\r\n",
        &[b'['; 100_000],
    ] {
        send(junk);
    }
    let deep = "[".repeat(100_000);
    assert_eq!(w.raw(&w.request("POST", &w.path(), "", &deep)).0, 400);
    assert_eq!(send(&good), 200);
}

#[test]
fn slow_clients_are_cut_off() {
    let w = Window::open();
    let started = Instant::now();
    let mut stream = w.connect();
    let mut dripping = stream.try_clone().unwrap();
    // A byte a second keeps any per-read timeout happy.
    let drip = thread::spawn(move || {
        for byte in b"POST /mcp/aaaaaaaaaaaaaaaaaaaaaaaaaaaa" {
            if dripping.write_all(&[*byte]).is_err() {
                break;
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(9) && took < Duration::from_secs(14),
        "{took:?}"
    );
    let _ = stream.shutdown(Shutdown::Both);
    drip.join().unwrap();
}

#[test]
fn only_so_many_connections_at_once() {
    let w = Window::open();
    let idle: Vec<_> = (0..64).map(|_| w.connect()).collect();
    assert_eq!(w.post("", &ping()).0, 503, "the 65th is told so");
    assert!(
        refdesk_mcp::call(&w.socket, "board_read", json!({})).is_ok(),
        "the socket has its own room"
    );
    drop(idle);
    until(|| w.post("", &ping()).0 == 200);
}

#[test]
fn watching_and_changing_at_once_one_change_at_a_time() {
    let w = Window::open();
    let claude = "user-agent: claude-code/1.0\r\n";
    thread::scope(|s| {
        let watch = s.spawn(|| w.post(claude, &tool(1, "board_watch", json!({}))).2);
        until(|| *w.host.watching.lock().unwrap() == 1);
        // The same agent changes the board while it watches.
        assert_eq!(w.post(claude, &tool(2, "board_edit", json!({}))).0, 200);
        assert_eq!(text(&watch.join().unwrap()), "changed to 1");
    });
    thread::scope(|s| {
        for id in 0..6 {
            let w = &w;
            s.spawn(move || w.post(claude, &tool(id, "board_edit", json!({"sleep": 20}))));
        }
    });
    assert!(!*w.host.overlapped.lock().unwrap());
    let log = w.host.log.lock().unwrap();
    assert_eq!(log.len(), 8);
    assert_eq!(
        (log[0].0.id.as_str(), log[0].0.name.as_str()),
        ("Claude Code", "Claude Code")
    );
}

#[test]
fn old_clients_keep_a_session_and_can_cancel() {
    let w = Window::open();
    let init = rpc(
        1,
        "initialize",
        json!({"protocolVersion": "2025-06-18", "clientInfo": {"name": "claude-ai"}}),
    );
    let session = || {
        let (status, head, _) = w.post("", &init);
        assert_eq!(status, 200);
        let (_, id) = head.split_once("mcp-session-id: ").unwrap();
        id.lines().next().unwrap().to_owned()
    };
    let (one, two) = (session(), session());
    assert_ne!(one, two);
    let headers = format!("mcp-session-id: {one}\r\n");
    thread::scope(|s| {
        let watch = s.spawn(|| w.post(&headers, &tool(7, "board_watch", json!({}))).2);
        until(|| *w.host.watching.lock().unwrap() == 1);
        let cancel = |id: u64| json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id}});
        // Another session, or another request, does not reach it.
        assert_eq!(
            w.post(&format!("mcp-session-id: {two}\r\n"), &cancel(7)).0,
            202
        );
        assert_eq!(w.post(&headers, &cancel(8)).0, 202);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(*w.host.stopped.lock().unwrap(), 0);
        assert_eq!(w.post(&headers, &cancel(7)).0, 202);
        assert_eq!(text(&watch.join().unwrap()), "stopped");
    });
    let agent = w.host.log.lock().unwrap()[0].0.clone();
    assert_eq!(
        (agent.id.as_str(), agent.name.as_str()),
        (one.as_str(), "Claude")
    );

    // Forgotten on request: the name then has to be guessed again.
    assert_eq!(w.raw(&w.request("DELETE", &w.path(), &headers, "")).0, 200);
    w.post(&headers, &tool(2, "board_read", json!({})));
    assert_eq!(w.host.log.lock().unwrap().last().unwrap().0.id, "AI");
}

#[test]
fn a_client_that_goes_away_stops_its_call() {
    let w = Window::open();
    for (n, name) in ["board_watch", "board_edit"].into_iter().enumerate() {
        let message = tool(1, name, json!({"sleep": 30_000})).to_string();
        let mut stream = w.connect();
        stream
            .write_all(&w.request("POST", &w.path(), "", &message))
            .unwrap();
        until(|| w.host.log.lock().unwrap().len() == n + 1);
        drop(stream);
        until(|| *w.host.stopped.lock().unwrap() == n + 1);
    }
}

#[test]
fn a_failing_board_does_not_take_the_server_with_it() {
    let w = Window::open();
    let (status, _, body) = w.post("", &tool(1, "board_say", json!({"text": "panic"})));
    assert_eq!((status, &body["result"]["isError"]), (200, &json!(true)));
    let (_, _, body) = w.post("", &tool(2, "board_history", json!({})));
    assert_eq!(text(&body), "nothing to do");
    assert_eq!(body["result"]["isError"], true);
    let (_, _, body) = w.post("", &tool(3, "board_view", json!({})));
    let content = body["result"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 3);
    assert_eq!(content[1]["text"], "also this");
    assert_eq!(content[2]["mimeType"], "image/png");
    assert!(
        content[2]["data"]
            .as_str()
            .unwrap()
            .starts_with("iVBORw0KGgo")
    );
}

#[test]
fn closing_stops_calls_and_frees_the_port() {
    let w = Window::open();
    let mut stream = w.connect();
    let message = tool(1, "board_watch", json!({})).to_string();
    stream
        .write_all(&w.request("POST", &w.path(), "", &message))
        .unwrap();
    until(|| *w.host.watching.lock().unwrap() == 1);
    let (host, port, key, socket) = (w.host.clone(), w.port, w.key.clone(), w.socket.clone());
    let Window { server, dir, .. } = w;
    drop(server);
    assert!(!socket.exists());
    assert_eq!(response(stream).0, 200);
    assert_eq!(*host.stopped.lock().unwrap(), 1);
    let mut again = Server::new(host);
    assert_eq!(again.listen_http(&key, port..=port).unwrap(), port);
    drop(dir);
}

#[test]
fn ports_and_keys() {
    assert_eq!(PORTS, 4747..=4756);
    let (a, b) = (new_key().unwrap(), new_key().unwrap());
    assert_ne!(a, b);
    assert!(
        a.len() == 32
            && a.bytes()
                .all(|c| c.is_ascii_lowercase() || (b'2'..=b'7').contains(&c))
    );

    let mut server = Server::new(Arc::new(Fake::default()));
    for bad in ["", "short", &"K".repeat(32), &format!("{a}/")] {
        assert!(server.listen_http(bad, 0..=0).is_err(), "{bad}");
    }
    let first = server.listen_http(&a, 0..=0).unwrap();
    // A taken port is passed over; with none left that is an error.
    let mut other = Server::new(Arc::new(Fake::default()));
    assert!(other.listen_http(&a, first..=first).is_err());
}
