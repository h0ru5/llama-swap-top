//! Runs `poll` against a fake llama-swap on a local port.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use llama_swap_top::poll::{agent, poll};
use llama_swap_top::*;

fn fx(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// Serves fixed bodies by path, 404 otherwise, and records every requested path.
struct Fake {
    url: String,
    hits: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn new(routes: &[(&str, String)]) -> Self {
        let routes: HashMap<String, String> = routes
            .iter()
            .map(|(p, b)| (p.to_string(), b.clone()))
            .collect();
        let routes = Arc::new(routes);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(Mutex::new(vec![]));
        let log = hits.clone();
        std::thread::spawn(move || {
            for sock in listener.incoming() {
                let (mut sock, routes, log) = (sock.unwrap(), routes.clone(), log.clone());
                std::thread::spawn(move || {
                    let mut lines = BufReader::new(sock.try_clone().unwrap()).lines();
                    let first = lines.next().unwrap().unwrap();
                    while !lines.next().unwrap().unwrap().is_empty() {}
                    let path = first.split(' ').nth(1).unwrap().to_string();
                    let (status, body) = match routes.get(&path) {
                        Some(b) => ("200 OK", b.as_str()),
                        None => ("404 Not Found", ""),
                    };
                    log.lock().unwrap().push(path.clone());
                    write!(sock, "HTTP/1.1 {status}\r\nConnection: close\r\n\r\n{body}").unwrap();
                    // The real event stream never ends.
                    if path == "/api/events" {
                        std::thread::park();
                    }
                });
            }
        });
        Self { url, hits }
    }

    /// A llama-swap with the given /running entries plus extra routes.
    fn swap(running: serde_json::Value, extra: &[(&str, String)]) -> Self {
        let mut routes = vec![
            (
                "/running",
                serde_json::json!({ "running": running }).to_string(),
            ),
            ("/api/events", fx("events.txt")),
            ("/api/metrics/activity", fx("activity.json")),
        ];
        routes.extend_from_slice(extra);
        Self::new(&routes)
    }

    fn hits(&self) -> Vec<String> {
        self.hits.lock().unwrap().clone()
    }
}

fn model(name: &str, state: &str, cmd: &str, proxy: &str) -> serde_json::Value {
    serde_json::json!({"model": name, "state": state, "cmd": cmd, "proxy": proxy})
}

fn poll_once(base: &str) -> (ServerState, Result<(), String>) {
    let mut st = ServerState::new("x");
    let res = poll(&agent(), base, &mut st, 1.0);
    (st, res)
}

#[test]
fn poll_reads_every_backend_through_upstream() {
    let f = Fake::swap(
        serde_json::json!([
            model("l", "ready", "llama-server", ""),
            model("v", "ready", "vllm serve", ""),
            model("c", "ready", "/opt/ComfyUI/main.py", ""),
        ]),
        &[
            ("/upstream/l/slots", fx("slots.json")),
            ("/upstream/v/metrics", fx("vllm_metrics.txt")),
            ("/upstream/c/queue", fx("comfy_queue.json")),
            ("/upstream/c/internal/logs/raw", fx("comfy_logs.json")),
            ("/upstream/c/system_stats", fx("comfy_stats.json")),
        ],
    );
    let (st, res) = poll_once(&f.url);
    assert_eq!(res, Ok(()));
    assert_eq!(st.inflight.len(), 5);
    assert_eq!(st.activity.len(), 3);
    assert_eq!(st.slots["l"].len(), 2);
    assert_eq!(st.vllm["v"].m["vllm:generation_tokens_total"], 9508.0);
    let c = &st.comfy["c"];
    assert_eq!(c.queue.running, 1);
    assert_eq!(c.phase.as_deref(), Some("Prompt executed in 47.28 seconds"));
    assert_eq!(c.vram, Some((6902518228, 25282543616)));
}

/// An /upstream request makes llama-swap load the model, so only ready ones may be asked.
#[test]
fn poll_leaves_models_alone_that_are_not_ready() {
    let f = Fake::swap(
        serde_json::json!([
            model("a", "starting", "llama-server", ""),
            model("b", "stopping", "vllm serve", ""),
        ]),
        &[],
    );
    let (st, res) = poll_once(&f.url);
    assert_eq!(res, Ok(()));
    assert_eq!(st.running.len(), 2);
    assert_eq!(
        f.hits(),
        ["/running", "/api/events", "/api/metrics/activity"]
    );
}

#[test]
fn poll_falls_back_to_the_proxy_port() {
    let backend = Fake::new(&[("/slots", fx("slots.json"))]);
    let f = Fake::swap(
        serde_json::json!([model("l", "ready", "llama-server", &backend.url)]),
        &[],
    );
    let (st, res) = poll_once(&f.url);
    assert_eq!(res, Ok(()));
    assert_eq!(st.slots["l"].len(), 2);
    assert!(f.hits().contains(&"/upstream/l/slots".to_string()));
    assert_eq!(backend.hits(), ["/slots"]);
}

#[test]
fn failing_backend_drops_its_data_but_is_no_error() {
    let f = Fake::swap(
        serde_json::json!([model("l", "ready", "llama-server", "")]),
        &[],
    );
    let mut st = ServerState::new("x");
    st.apply_slots("l", parse_slots(&fx("slots.json")).unwrap(), 1.0);
    st.apply_slots("unloaded", vec![], 1.0);
    assert_eq!(poll(&agent(), &f.url, &mut st, 1.0), Ok(()));
    assert!(st.slots.is_empty());
}

#[test]
fn unusable_llama_swap_is_an_error() {
    let not_llama_swap = Fake::new(&[("/running", "<html>".into())]);
    assert!(poll_once(&not_llama_swap.url).1.is_err());

    let closed = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    };
    assert!(poll_once(&closed).1.is_err());
}
