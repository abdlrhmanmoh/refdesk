//! A board that does nothing, to try the transports with other programs and to time them.
//!
//! `tiny serve SOCKET` opens both ways in and prints the HTTP address; it leaves when its input closes.
//! `tiny stdio` and `tiny forward SOCKET` are the two stdio servers. `tiny bench` times a small call.

use refdesk_mcp::{Agent, Host, Reply, Server, Stop, call, forward, new_key, serve};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

struct Tiny;

impl Host for Tiny {
    fn call(&self, agent: &Agent, tool: &str, args: Value, stop: &Stop) -> Result<Reply, String> {
        match tool {
            "board_watch" => {
                let until =
                    Instant::now() + Duration::from_secs(args["seconds"].as_u64().unwrap_or(1));
                while Instant::now() < until && !stop.is_set() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(Reply::text("Nothing new yet."))
            }
            "board_view" => Ok(Reply::text("{}").picture("image/png", vec![137, 80, 78, 71])),
            "board_history" => Err("Nothing to undo".into()),
            _ => Ok(Reply::json(
                &json!({"tool": tool, "agent": agent.name, "args": args}),
            )),
        }
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["serve", socket] => {
            let mut server = Server::new(Arc::new(Tiny));
            server.listen_socket(Path::new(socket))?;
            let key = new_key()?;
            let port = server.listen_http(&key, 0..=0)?;
            println!("http://127.0.0.1:{port}/mcp/{key}");
            io::stdin().read_to_end(&mut Vec::new())?;
        }
        ["stdio"] => serve(&Tiny, io::stdin().lock(), io::stdout())?,
        ["forward", socket] => forward(
            Path::new(socket),
            &|| None,
            None,
            io::stdin().lock(),
            io::stdout(),
        )?,
        ["bench"] => bench()?,
        _ => anyhow::bail!("tiny serve SOCKET | stdio | forward SOCKET | bench"),
    }
    Ok(())
}

fn time(what: &str, mut once: impl FnMut() -> anyhow::Result<()>) -> anyhow::Result<()> {
    let mut took = Vec::with_capacity(2000);
    for n in 0..2200 {
        let start = Instant::now();
        once()?;
        if n >= 200 {
            took.push(start.elapsed());
        }
    }
    took.sort();
    let at = |p: usize| took[took.len() * p / 100].as_secs_f64() * 1e6;
    println!("{what:<34} median {:6.0} us, p99 {:6.0} us", at(50), at(99));
    Ok(())
}

fn bench() -> anyhow::Result<()> {
    let dir = std::env::temp_dir().join(format!("refdesk-mcp-{}", std::process::id()));
    let socket = dir.join("live.sock");
    let mut server = Server::new(Arc::new(Tiny));
    server.listen_socket(&socket)?;
    let key = new_key()?;
    let port = server.listen_http(&key, 0..=0)?;

    time("socket, one-shot call", || {
        call(&socket, "board_read", json!({})).map(drop)
    })?;

    let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "board_read"}})
        .to_string();
    for how in ["forward", "stdio"] {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg(how)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if how == "forward" {
            command.arg(&socket);
        }
        let mut child = command.spawn()?;
        let mut to = child.stdin.take().unwrap();
        let mut from = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        let what = if how == "forward" {
            "stdio -> forward -> socket"
        } else {
            "stdio, board in the process"
        };
        time(what, || {
            to.write_all(format!("{message}\n").as_bytes())?;
            line.clear();
            from.read_line(&mut line)?;
            anyhow::ensure!(line.contains("board_read"), "{line}");
            Ok(())
        })?;
        drop(to);
        child.wait()?;
    }

    let request = format!(
        "POST /mcp/{key} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\ncontent-length: {}\r\n\r\n{message}",
        message.len()
    );
    time("HTTP, a connection per call", || {
        let mut stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.write_all(request.as_bytes())?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply)?;
        anyhow::ensure!(reply.contains("board_read"), "{reply}");
        Ok(())
    })?;
    drop(server);
    std::fs::remove_dir(dir)?;
    Ok(())
}
